//! M3 integration: live catalogue reconciliation and guarded file-command UI.
//! Native filesystem/Shell/clipboard work is delegated to a bounded worker.
use super::*;
use crate::{
    file_actions::{Effect, FileCommand, Operation, PasteOffer},
    live_folder::{ChangeSet, reconciled_index, same_path},
};
#[path = "file_dialog.rs"]
mod dialog_ui;
pub(crate) use dialog_ui::{
    current_owner_hwnd, native_file_dialog, native_file_dialog_for, set_main_window_handle,
};

pub(super) struct Refresh {
    pub generation: u64,
    pub changes: ChangeSet,
}
pub(super) enum Dialog {
    Rename {
        source: PathBuf,
        name: String,
        expected: Option<decoder::SourceStamp>,
        focus: bool,
    },
    NewFolder {
        directory: PathBuf,
        name: String,
        focus: bool,
    },
    PermanentDelete {
        source: PathBuf,
        file: std::fs::File,
    },
    Recycle {
        source: PathBuf,
        expected: Option<decoder::SourceStamp>,
    },
    Transfer {
        source: PathBuf,
        destination: PathBuf,
        moving: bool,
    },
    Paste(PasteOffer),
}

impl Viewer {
    pub(super) fn queue_changes(&mut self, mut changes: ChangeSet) {
        if !self
            .browser
            .directory
            .as_ref()
            .is_some_and(|root| same_path(root, &changes.directory))
        {
            return;
        }
        if let Some(old) = self.pending_changes.take() {
            changes.full |= old.full;
            changes.attachment_scan |= old.attachment_scan;
            changes.changed.extend(old.changed);
            let mut renames = old.renames;
            renames.extend(changes.renames);
            changes.renames = renames;
            if changes.changed.len() > 512 || changes.renames.len() > 256 {
                changes.full = true;
                changes.changed.clear();
                changes.renames.truncate(256);
            }
        }
        self.pending_changes = Some(changes);
    }
    pub(super) fn poll_file_result(&mut self) {
        if let Some(result) = self.file_worker.take() {
            match result {
                Ok(effect) => self.accept_file_effect(effect),
                Err(error) => self.global_message = format!("FILE ACTION FAILED · {error}"),
            }
        }
    }
    pub(super) fn poll_files_and_watch(&mut self, ctx: &egui::Context) {
        self.poll_file_result();
        if let Some(changes) = self.monitor.take_ready() {
            self.queue_changes(changes)
        }
        if !self.folder_loading
            && self.live_refresh.is_none()
            && !self.file_worker.busy
            && !self.orientation.pending()
            && self.file_dialog.is_none()
            && self.opening.is_none()
            && Instant::now() >= self.refresh_retry_at
            && let Some(changes) = self.pending_changes.take()
        {
            self.folder_generation = self.folder_generation.wrapping_add(1).max(1);
            self.folder_ticket
                .store(self.folder_generation, Ordering::Release);
            let generation = self.folder_generation;
            let target = changes.directory.clone();
            self.live_refresh = Some(Refresh {
                generation,
                changes,
            });
            if self
                .folder_tx
                .send(folder_index::FolderRequest { generation, target })
                .is_err()
            {
                self.live_refresh = None;
                self.global_message = "Folder refresh worker unavailable".into();
            }
        }
        for pane in [Pane::Primary, Pane::Compare] {
            let i = pane.index();
            if self.live_retry_at[i].is_some_and(|at| Instant::now() >= at) && !self.folder_loading
            {
                self.live_retry_at[i] = None;
                if let Some(index) = self.nav.selected[i] {
                    let remaining = self.live_retries[i];
                    let view = self.panes[i].view;
                    self.request(pane, index);
                    self.panes[i].view.copy_position_from(view);
                    self.live_retries[i] = remaining;
                    self.force_pixels[i] = true;
                }
            }
        }
        // Notification callbacks wake the UI immediately on filesystem events; only
        // schedule a short polling heartbeat while an async file op, debounce, or
        // retry deadline is actually in flight so idle CPU stays at 0%.
        let pending_work = self.file_worker.busy
            || self.pending_changes.is_some()
            || self.live_refresh.is_some()
            || self.live_retry_at.iter().any(Option::is_some)
            || self.monitor.has_pending();
        if pending_work {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
    pub(super) fn accept_live_result(&mut self, completed: folder_index::FolderResult) -> bool {
        let Some(refresh) = self.live_refresh.take() else {
            return false;
        };
        if completed.generation != refresh.generation {
            self.live_refresh = Some(refresh);
            return false;
        }
        match completed.result {
            Ok(snapshot) => {
                if !self
                    .browser
                    .directory
                    .as_ref()
                    .is_some_and(|p| same_path(p, &snapshot.directory))
                {
                    return true;
                }
                self.refresh_failures = 0;
                let changes = refresh.changes;
                let previous_files = std::mem::take(&mut self.nav.files);
                let previous_selection = self.nav.selected;
                let previous_facts =
                    previous_selection.map(|i| i.map(|i| self.browser.file_facts(i)));
                let previous_paths: [Option<PathBuf>; 2] = std::array::from_fn(|i| {
                    previous_selection[i]
                        .and_then(|n| previous_files.get(n))
                        .cloned()
                });
                let selection = std::array::from_fn(|i| {
                    reconciled_index(
                        &previous_files,
                        previous_selection[i],
                        &snapshot.files,
                        &changes,
                    )
                });
                let old_message = self.global_message.clone();
                self.browser
                    .refresh(snapshot.directory, snapshot.directories, &snapshot.files);
                self.browser.set_facts(snapshot.facts);
                self.browser.drive_space = snapshot.drive_space;
                self.nav.files = snapshot.files;
                self.nav.selected = selection;
                self.invalidate_refinement();
                for generation in &mut self.nav.generations {
                    *generation = generation.wrapping_add(1);
                }
                self.invalidate_both();
                self.prefetch.invalidate(&changes);
                self.recent_gpu.invalidate(|path| changes.affects(path));
                for (old, new) in &changes.renames {
                    self.browser.history.relocate(old, new);
                    self.relocate_preferences(old, new);
                }
                self.thumbnails.invalidate(&changes);
                let mut reloaded = 0;
                if self.nav.files.is_empty() {
                    self.nav.compare = false;
                    self.nav.wipe = false;
                    self.nav.linked = false;
                    self.nav.active = Pane::Primary;
                } else if self.nav.compare {
                    let primary_invalid = self.nav.files.len() < 2
                        || self.nav.selected[0]
                            .is_none_or(|i| crate::m5_formats::audio(&self.nav.files[i]));
                    if primary_invalid {
                        self.nav.compare = false;
                        self.nav.wipe = false;
                        self.nav.linked = false;
                        self.nav.active = Pane::Primary;
                        self.nav.selected[1] = None;
                    } else if let Some(primary) = self.nav.selected[0] {
                        let compare_invalid = self.nav.selected[1].is_none_or(|j| {
                            j == primary || crate::m5_formats::audio(&self.nav.files[j])
                        });
                        if compare_invalid {
                            let replacement = (1..self.nav.files.len())
                                .filter_map(|step| {
                                    self.browser.adjacent(Some(primary), step as isize)
                                })
                                .find(|&j| {
                                    j != primary && !crate::m5_formats::audio(&self.nav.files[j])
                                })
                                .or_else(|| {
                                    (0..self.nav.files.len()).find(|&j| {
                                        j != primary
                                            && !crate::m5_formats::audio(&self.nav.files[j])
                                    })
                                });
                            if let Some(j) = replacement {
                                self.nav.selected[1] = Some(j);
                            } else {
                                self.nav.compare = false;
                                self.nav.wipe = false;
                                self.nav.linked = false;
                                self.nav.active = Pane::Primary;
                                self.nav.selected[1] = None;
                            }
                        }
                        if self.nav.wipe
                            && [0, 1].into_iter().any(|p| {
                                self.nav.selected[p].is_some_and(|idx| {
                                    crate::m5_formats::playback(&self.nav.files[idx])
                                })
                            })
                        {
                            self.nav.wipe = false;
                        }
                    }
                }
                for pane in [Pane::Primary, Pane::Compare] {
                    let i = pane.index();
                    if pane == Pane::Compare && !self.nav.compare {
                        #[cfg(windows)]
                        {
                            self.videos[i] = None;
                        }
                        self.panes[i] = PaneSurface::default();
                        continue;
                    }
                    let Some(index) = self.nav.selected[i] else {
                        #[cfg(windows)]
                        {
                            self.videos[i] = None;
                            if pane == Pane::Primary {
                                self.audio_queue = None;
                            }
                        }
                        self.panes[i] = PaneSurface::default();
                        continue;
                    };
                    let path = &self.nav.files[index];
                    let identity_same = previous_paths[i]
                        .as_ref()
                        .is_some_and(|old| same_path(&changes.mapped(old), path));
                    // Retain active video/audio sessions, PiP, and audio queues across ALL live
                    // folder refreshes (`attachment_scan`, `full`, sibling edits/exports) whenever
                    // the active file still exists at `path` with unchanged identity & facts (`C1`).
                    let facts = self.browser.file_facts(index);
                    #[cfg(windows)]
                    {
                        let generation = self.nav.generations[i];
                        let previous_generation = generation.wrapping_sub(1);
                        let facts_unchanged = previous_facts[i].is_none_or(|before| {
                            before.bytes == facts.bytes
                                && before.modified == facts.modified
                                && before.created == facts.created
                        });
                        let explicit_file_change_hint =
                            changes.changed.iter().any(|p| same_path(p, path))
                                || previous_paths[i].as_ref().is_some_and(|old| {
                                    changes.changed.iter().any(|p| same_path(p, old))
                                });
                        if identity_same
                            && facts_unchanged
                            && self.videos[i].as_mut().is_some_and(|video| {
                                video.retain_across_live_refresh(
                                    path,
                                    previous_generation,
                                    generation,
                                    facts,
                                    explicit_file_change_hint,
                                )
                            })
                        {
                            if self.panes[i].painted_generation == Some(previous_generation) {
                                self.panes[i].painted_generation = Some(generation);
                            }
                            if pane == Pane::Primary
                                && let Some(queue) = &mut self.audio_queue
                            {
                                queue.rebind_live_refresh(
                                    previous_generation,
                                    generation,
                                    path,
                                    &self.nav.files,
                                );
                            }
                            self.live_retry_at[i] = None;
                            self.live_retries[i] = 0;
                            self.diagnostics.retain_on_rescan(i, generation, path);
                            tracing::debug!(
                                attachment_scan = changes.attachment_scan,
                                full = changes.full,
                                "Retained unchanged active media across live folder refresh"
                            );
                            continue;
                        }
                    }
                    let attachment_requires_reload = changes.attachment_scan
                        && !(crate::m5_formats::classify(path)
                            == Some(crate::m5_formats::Route::Native)
                            && self.panes[i].presented.as_ref().is_some_and(|shown| {
                                same_path(&shown.path, path)
                                    && shown.stamp.agrees_with(facts)
                                    && previous_facts[i]
                                        .is_some_and(|before| before.created == facts.created)
                            }));
                    let needs_reload = self.panes[i].loading
                        || self.panes[i].presented.is_none()
                        || !identity_same
                        || attachment_requires_reload
                        || changes.requires_reload(path)
                        || previous_paths[i]
                            .as_ref()
                            .is_some_and(|old| changes.requires_reload(old));
                    if needs_reload {
                        reloaded += 1;
                        let view = self.panes[i].view;
                        self.request(pane, index);
                        if identity_same {
                            self.panes[i].view.copy_position_from(view);
                        }
                        self.live_retries[i] = 3;
                        self.force_pixels[i] = true;
                    } else if changes.attachment_scan {
                        self.diagnostics
                            .retain_on_rescan(i, self.nav.generations[i], path);
                    }
                }
                if changes.attachment_scan && reloaded == 0 {
                    self.schedule_neighbors(self.nav.active);
                }
                self.global_message = if self.nav.files.is_empty() {
                    "Folder contains no supported images".into()
                } else {
                    old_message
                };
                tracing::info!(
                    count = self.nav.files.len(),
                    attachment_scan = changes.attachment_scan,
                    reloaded,
                    "live folder reconciled without resetting the session"
                );
            }
            Err(error) => {
                self.refresh_failures = self.refresh_failures.saturating_add(1);
                if self
                    .browser
                    .directory
                    .as_ref()
                    .is_some_and(|dir| !dir.exists())
                {
                    self.monitor.set_directory(None);
                }
                self.global_message =
                    format!("Folder temporarily unavailable · {error} · F5 to retry");
                if self.refresh_failures <= 3 {
                    self.refresh_retry_at = Instant::now()
                        + Duration::from_millis(500 * u64::from(self.refresh_failures));
                    self.queue_changes(refresh.changes);
                }
            }
        }
        true
    }
    fn submit_file(&mut self, operation: Operation) {
        match self.file_worker.submit(operation) {
            Ok(()) => {
                self.global_message = "Working on files…".into();
                self.held_navigation.reset();
            }
            Err(error) => self.global_message = error,
        }
    }
    fn expected_stamp(&self, path: &Path) -> Option<decoder::SourceStamp> {
        self.panes
            .iter()
            .filter_map(|p| p.presented.as_ref())
            .find(|p| same_path(&p.path, path))
            .map(|p| p.stamp)
    }
    pub(super) fn file_command(&mut self, command: FileCommand, path: Option<PathBuf>) {
        if self.canvas.picker_open() || self.library_jobs.modal() || self.handoffs.modal() {
            self.global_message = "Finish or cancel the current dialog first.".into();
            return;
        }
        #[cfg(windows)]
        if self.metadata_modal() {
            self.global_message = "Finish or cancel the metadata edit first.".into();
            return;
        }
        if self.folder_loading {
            self.global_message =
                "Wait for the new folder to finish indexing before changing files".into();
            return;
        }
        if self.orientation.pending() {
            self.global_message =
                "Wait for the viewer orientation save before a file command.".into();
            return;
        }
        if self.file_worker.busy || self.file_dialog.is_some() {
            self.global_message = "Finish or cancel the current file operation first".into();
            return;
        }
        if matches!(command, FileCommand::Paste | FileCommand::NewFolder) {
            let Some(directory) = path.or_else(|| self.browser.directory.clone()) else {
                self.global_message = "Open a folder first".into();
                return;
            };
            if command == FileCommand::Paste {
                self.submit_file(Operation::PreparePaste(directory));
            } else {
                self.file_dialog = Some(Dialog::NewFolder {
                    directory,
                    name: "New folder".into(),
                    focus: true,
                });
            }
            return;
        }
        let Some(source) = path.or_else(|| self.nav.selected_path(self.nav.active).cloned()) else {
            self.global_message = "Select an image first".into();
            return;
        };
        let expected = self.expected_stamp(&source);
        match command {
            FileCommand::CopyFile | FileCommand::CutFile => {
                self.submit_file(Operation::CopyPaths {
                    paths: vec![source],
                    cut: command == FileCommand::CutFile,
                })
            }
            FileCommand::CopyPath => {
                self.submit_file(Operation::CopyText(crate::browser::display_path(&source)))
            }
            FileCommand::CopyImage => {
                let orientation = self.orientation.confirmed.get(&source);
                self.submit_file(Operation::CopyImage {
                    path: source,
                    orientation,
                    expected,
                });
            }
            FileCommand::OpenWith => {
                if self.settings_ready() {
                    self.external.open_source(source);
                } else {
                    self.global_message = "Wait for application settings to load.".into();
                }
            }
            FileCommand::Favorite => {
                let result = if self.browser.folders.iter().any(|p| same_path(p, &source))
                    || self
                        .browser
                        .directory
                        .as_ref()
                        .is_some_and(|p| same_path(p, &source))
                {
                    self.preferences.toggle_favorite(source)
                } else {
                    self.preferences.toggle_image_favorite(source)
                };
                self.global_message = result
                    .map(|_| "Favorites updated".into())
                    .unwrap_or_else(|error| error);
            }
            FileCommand::Reveal => self.submit_file(Operation::Reveal(source)),
            FileCommand::Rename => {
                let name = source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.file_dialog = Some(Dialog::Rename {
                    source,
                    name,
                    expected,
                    focus: true,
                });
            }
            FileCommand::PermanentDelete => {
                match crate::file_actions::prepare_permanent_delete(&source, expected) {
                    Ok(file) => self.file_dialog = Some(Dialog::PermanentDelete { source, file }),
                    Err(error) => self.global_message = error,
                }
            }
            FileCommand::Recycle => self.file_dialog = Some(Dialog::Recycle { source, expected }),
            FileCommand::CopyTo | FileCommand::MoveTo => {
                let mut dialog =
                    dialog_ui::native_file_dialog().set_title(if command == FileCommand::CopyTo {
                        "Copy to folder"
                    } else {
                        "Move to folder"
                    });
                if let Some(parent) = source.parent() {
                    dialog = dialog.set_directory(parent);
                }
                if let Some(destination) = dialog.pick_folder() {
                    self.file_dialog = Some(Dialog::Transfer {
                        source,
                        destination,
                        moving: command == FileCommand::MoveTo,
                    });
                }
            }
            FileCommand::NewFolder | FileCommand::Paste => {}
        }
    }
    pub(super) fn accept_file_effect(&mut self, effect: Effect) {
        if let Some(paste) = effect.paste {
            if !self.close_intent.requested() {
                self.file_dialog = Some(Dialog::Paste(paste));
            }
            return;
        }
        self.global_message = if effect.failed {
            format!("PARTIAL FILE OPERATION · {}", effect.message)
        } else {
            effect.message
        };
        for (old, new) in &effect.renames {
            self.browser.history.relocate(old, new);
            self.relocate_preferences(old, new);
        }
        for path in &effect.removed {
            self.remove_orientation(path);
        }
        if let Some(directory) = self.browser.directory.clone()
            && effect.changed.iter().any(|p| {
                p.parent()
                    .is_some_and(|parent| same_path(parent, &directory))
            })
        {
            self.queue_changes(ChangeSet {
                epoch: 0,
                directory,
                changed: effect.changed.into_iter().collect(),
                renames: effect.renames,
                full: false,
                attachment_scan: false,
            });
        }
    }
    pub(super) fn file_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let choice = dialog.show(ctx);
        if choice == dialog_ui::Choice::Cancel {
            return;
        }
        if choice == dialog_ui::Choice::Confirm {
            let operation = match dialog {
                Dialog::Rename {
                    source,
                    name,
                    expected,
                    ..
                } => Operation::Rename {
                    source,
                    name,
                    expected,
                },
                Dialog::NewFolder {
                    directory, name, ..
                } => Operation::NewFolder { directory, name },
                Dialog::PermanentDelete { source, file } => {
                    Operation::PermanentDelete { source, file }
                }
                Dialog::Recycle { source, expected } => Operation::Recycle { source, expected },
                Dialog::Transfer {
                    source,
                    destination,
                    moving,
                } => Operation::Transfer {
                    sources: vec![source],
                    destination,
                    moving,
                    clipboard_sequence: None,
                },
                Dialog::Paste(offer) => Operation::Transfer {
                    sources: offer.paths,
                    destination: offer.destination,
                    moving: offer.cut,
                    clipboard_sequence: Some(offer.sequence),
                },
            };
            self.submit_file(operation);
        } else {
            self.file_dialog = Some(dialog)
        }
    }
    pub(super) fn file_menu(&mut self, ui: &mut Ui) {
        crate::ui_accessibility::clipped_submenu(ui, "File", "\u{e8b7}", 0., |ui| {
            crate::ui_chrome::style_menu_popup(ui);
            crate::ui_accessibility::command_menu(
                ui,
                "viewer-file-scroll",
                "File commands",
                |ui| {
                    let mut focus = crate::ui_accessibility::CommandMenuFocus::new(ui);
                    let selected = self.nav.selected_path(self.nav.active).cloned();
                    let captured = selected.as_ref().map(|path| {
                        crate::browser_ui::captured_external_target(
                            ui.ctx(),
                            ui.id().with("toolbar-file-target"),
                            path,
                            false,
                        )
                    });
                    ui.add_enabled_ui(selected.is_some() && !self.file_worker.busy, |ui| {
                        for command in [
                            FileCommand::CopyFile,
                            FileCommand::CutFile,
                            FileCommand::CopyPath,
                            FileCommand::CopyImage,
                            FileCommand::OpenWith,
                            FileCommand::Favorite,
                            FileCommand::Reveal,
                            FileCommand::Rename,
                            FileCommand::CopyTo,
                            FileCommand::MoveTo,
                            FileCommand::Recycle,
                        ] {
                            if focus.track(ui.button(command.label())).clicked() {
                                self.file_command(
                                    command,
                                    if command == FileCommand::OpenWith {
                                        captured.clone()
                                    } else {
                                        selected.clone()
                                    },
                                );
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    ui.add_enabled_ui(
                        self.browser.directory.is_some() && !self.file_worker.busy,
                        |ui| {
                            for command in [FileCommand::Paste, FileCommand::NewFolder] {
                                if focus.track(ui.button(command.label())).clicked() {
                                    self.file_command(command, self.browser.directory.clone());
                                    ui.close();
                                }
                            }
                        },
                    );
                    focus.finish(ui);
                },
            );
        });
        if self.file_worker.busy {
            ui.spinner();
            if ui.button("Cancel file operation").clicked() {
                self.file_worker.cancel();
            }
        }
    }
}
