//! Typed UI coordination only. Optional jobs, protocols and media stay outside.
use super::*;
impl Viewer {
    pub(super) fn toggle_agent(&mut self) {
        if !self.agent.visible && self.editor.is_none() {
            self.info = false;
            if self.semantic.visible {
                self.semantic.hide(&mut self.library);
            }
            if self.library.visible {
                self.library.toggle();
            }
            if self.analysis.visible {
                self.analysis.toggle();
            }
        }
        self.agent.toggle();
    }

    pub(super) fn show_agent_dock(&mut self, ui: &mut Ui) {
        if self.settings_ready() {
            self.agent.show_dock(ui, &mut self.preferences.agent_width);
        }
    }

    pub(super) fn toggle_info(&mut self) {
        if !self.info && self.agent.visible {
            self.agent.hide();
        }
        self.info = !self.info;
    }

    pub(super) fn show_agent(
        &mut self,
        ctx: &egui::Context,
        input: Option<crate::model_input::ModelInput>,
    ) {
        if !self.agent.needs_ui() {
            return;
        }
        let source = input.map(|input| focusview_agent::media::Input {
            path: input.path,
            edits: input.edits,
        });
        let context=serde_json::json!({
            "current_name":self.nav.selected_path(self.nav.active).and_then(|p|p.file_name()).map(|p|p.to_string_lossy()),
            "folder_name":self.browser.directory.as_ref().and_then(|p|p.file_name()).map(|p|p.to_string_lossy()),
            "recognized_items":self.nav.files.len(),
            "filename_sample":self.nav.files.iter().take(24).filter_map(|p|p.file_name()).map(|p|p.to_string_lossy().chars().take(256).collect::<String>()).collect::<Vec<_>>()
        }).to_string();
        let is_video_active = self.editor.is_none()
            && self.videos[self.nav.active.index()]
                .as_ref()
                .is_some_and(|v| !v.audio);
        let compare_inputs = if self.nav.compare && self.editor.is_none() {
            let left = self.nav.selected_path(Pane::Primary).cloned();
            let right = self.nav.selected_path(Pane::Compare).cloned();
            match (left, right) {
                (Some(l), Some(r))
                    if crate::m5_formats::image(&l) && crate::m5_formats::image(&r) =>
                {
                    Some((
                        focusview_agent::media::Input {
                            path: l,
                            edits: None,
                        },
                        focusview_agent::media::Input {
                            path: r,
                            edits: None,
                        },
                    ))
                }
                _ => None,
            }
        } else {
            None
        };
        let active_pane = self.nav.active;
        let active_path = self.nav.selected_path(active_pane).cloned();
        let active_index = self.nav.selected[active_pane.index()];
        let presented = self.panes[active_pane.index()].presented.as_ref();
        let current_file = active_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let folder_name = self
            .browser
            .directory
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let folder_path = self
            .browser
            .directory
            .as_ref()
            .map(|p| crate::browser::display_path(p));
        let sibling_files: Vec<String> = self
            .nav
            .files
            .iter()
            .take(250)
            .filter_map(|p| p.file_name())
            .map(|n| n.to_string_lossy().chars().take(128).collect())
            .collect();
        let compare_file = if self.nav.compare && self.editor.is_none() {
            let other = if active_pane == Pane::Primary {
                Pane::Compare
            } else {
                Pane::Primary
            };
            self.nav
                .selected_path(other)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        } else {
            None
        };
        let is_favorite = active_path
            .as_ref()
            .is_some_and(|p| self.preferences.favorite_images.contains(p));
        let stage_mode = self.effective_stage_mode();
        let workspace_selected_paths: Vec<PathBuf> = match stage_mode {
            crate::ai_workspace::StageMode::Folder => self
                .ai_workspace
                .folder_selected
                .iter()
                .filter(|p| crate::m5_formats::image(p))
                .cloned()
                .collect(),
            crate::ai_workspace::StageMode::File => Vec::new(),
        };
        let selected_files: Vec<String> = workspace_selected_paths
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        let workspace_inputs: Vec<focusview_agent::media::Input> = workspace_selected_paths
            .into_iter()
            .take(10)
            .map(|path| focusview_agent::media::Input { path, edits: None })
            .collect();
        let viewport = crate::agent_ui::ViewportContext {
            current_file,
            index_in_folder: active_index.map(|i| (i + 1, self.nav.files.len())),
            folder_name,
            folder_path,
            dimensions: presented.map(|p| p.source_size),
            file_bytes: presented
                .map(|p| p.file_bytes)
                .or_else(|| active_index.map(|i| self.browser.file_facts(i).bytes)),
            is_favorite,
            in_editor: self.editor.is_some(),
            compare_file,
            sibling_files,
            stage_mode: stage_mode.label().to_owned(),
            selected_files,
        };
        let annotation_target = if self.editor.is_none()
            && !self.quicklook_preview
            && stage_mode == crate::ai_workspace::StageMode::File
        {
            self.nav
                .selected_path(Pane::Primary)
                .filter(|p| crate::m5_formats::image(p))
                .map(PathBuf::as_path)
        } else {
            None
        };
        self.ai_workspace.sync_annotation_target(annotation_target);
        if !self.agent.visible {
            self.ai_workspace.annotate_tool = None;
            self.ai_workspace.draft_annotation = None;
        }
        self.agent.sync_annotations(
            self.ai_workspace.annotation_path.clone(),
            self.ai_workspace.annotations.clone(),
        );
        self.agent.sync_viewport(viewport);
        self.agent.sync_workspace_selection(workspace_inputs);
        self.agent
            .sync_viewer_context(is_video_active, compare_inputs);
        self.agent.sync_input(source, context);
        match self.agent.show_dialogs(ctx) {
            Some(crate::agent_ui::Action::FocusViewer) => {
                let id = if self.editor.is_some() {
                    egui::Id::new(crate::edit_ui::CANVAS_ID)
                } else {
                    self.image_stage_focus_id()
                };
                ctx.memory_mut(|m| m.request_focus(id));
            }
            Some(crate::agent_ui::Action::Open(path)) => {
                if let Some(editor) = &mut self.editor {
                    editor.request_open(path);
                } else {
                    self.open_target(&path);
                }
            }
            Some(crate::agent_ui::Action::SaveGeneratedToFolder(src)) => {
                self.save_generated_image_to_folder(&src, ctx);
            }
            Some(crate::agent_ui::Action::ToggleFavorite) => {
                if let Some(path) = self.nav.selected_path(self.nav.active).cloned() {
                    match self.preferences.toggle_image_favorite(path.clone()) {
                        Ok(now_fav) => {
                            self.library
                                .sync_favorites(&self.preferences.favorite_images);
                            self.agent.status = if now_fav {
                                "Marked current photo as favorite.".into()
                            } else {
                                "Removed current photo from favorites.".into()
                            };
                        }
                        Err(err) => self.agent.status = err,
                    }
                    ctx.request_repaint();
                }
            }
            Some(crate::agent_ui::Action::OpenSibling(name)) => {
                if let Some(index) = self.nav.files.iter().position(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&name))
                }) {
                    if let Some(editor) = &mut self.editor {
                        editor.request_open(self.nav.files[index].clone());
                    } else {
                        self.request(self.nav.active, index);
                    }
                    self.agent.status = format!("Opened {name}.");
                    ctx.request_repaint();
                } else {
                    self.agent.status = format!("{name} is not in the current folder.");
                }
            }
            Some(crate::agent_ui::Action::CompareSibling(name)) => {
                if let Some(index) = self.nav.files.iter().position(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&name))
                }) {
                    if self.editor.is_none() {
                        let target = self.nav.files[index].clone();
                        let prev_cmp = self.nav.selected[Pane::Compare.index()];
                        let was_cmp = self.nav.compare;
                        self.compare_with_thumbnail(&target);
                        if self.nav.compare
                            && (!was_cmp || self.nav.selected[Pane::Compare.index()] != prev_cmp)
                        {
                            self.agent.status = format!("Comparing with {name}.");
                        } else if !self.global_message.is_empty() {
                            self.agent.status = self.global_message.clone();
                        }
                    } else {
                        self.agent.status = "Exit Editor to compare side-by-side.".into();
                    }
                    ctx.request_repaint();
                } else {
                    self.agent.status = format!("{name} is not in the current folder.");
                }
            }
            Some(crate::agent_ui::Action::WriteMetadata { title, keywords }) => {
                #[cfg(windows)]
                {
                    let (prop, initial) = if let Some(t) = title {
                        (focusview_metadata_edit::value::Property::Title, t)
                    } else if let Some(k) = keywords {
                        (focusview_metadata_edit::value::Property::Keywords, k)
                    } else {
                        return;
                    };
                    let pane = self.nav.active;
                    if let Some(path) = self.nav.selected_path(pane).cloned() {
                        let stamp_res = self.panes[pane.index()]
                            .presented
                            .as_ref()
                            .filter(|shown| crate::live_folder::same_path(&shown.path, &path))
                            .map(|shown| Ok(shown.stamp))
                            .unwrap_or_else(|| crate::decoder::SourceStamp::read(&path));
                        match stamp_res {
                            Ok(stamp) => {
                                let capture = crate::metadata_runtime::Capture {
                                    pane: pane.index(),
                                    generation: self.nav.generations[pane.index()],
                                    path,
                                    stamp,
                                };
                                self.agent.status = "Reading image metadata…".into();
                                self.metadata
                                    .request_agent_edit(ctx, capture, prop, initial);
                                ctx.request_repaint();
                            }
                            Err(err) => {
                                self.agent.status =
                                    format!("Metadata write unavailable for this file: {err}");
                            }
                        }
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = (title, keywords);
                }
            }
            Some(crate::agent_ui::Action::ApplyBatchRename {
                card_index,
                proposal,
            }) => {
                self.execute_agent_batch_rename(card_index, &proposal, ctx);
            }
            Some(crate::agent_ui::Action::UndoLastRename) => {
                self.undo_agent_batch_rename(ctx);
            }
            Some(crate::agent_ui::Action::CaptureVideoFrame { auto_prompt }) => {
                #[cfg(windows)]
                self.capture_video_frame_for_agent(ctx, auto_prompt);
                #[cfg(not(windows))]
                {
                    let _ = auto_prompt;
                }
            }
            Some(crate::agent_ui::Action::ApplyGrade(adjustments)) => {
                if self.editor.is_none()
                    && let Some(path) = self.editor_source_path()
                {
                    self.shortcuts = crate::viewer_shortcuts::State::default();
                    self.telemetry.sync(ctx, None);
                    if self.semantic.visible {
                        self.semantic.hide(&mut self.library);
                    }
                    if self.library.visible {
                        self.library.toggle();
                    }
                    if self.analysis.visible {
                        self.analysis.toggle();
                    }
                    if self.models.visible {
                        self.models.toggle();
                    }
                    self.background.hide();
                    self.upscale.hide();
                    self.erase.hide();
                    self.prefetch.cancel();
                    self.invalidate_refinement();
                    #[cfg(windows)]
                    self.suspend_media_for_modal_or_editor();
                    self.cancel_animation(Pane::Primary);
                    self.cancel_animation(Pane::Compare);
                    self.held_navigation.reset();
                    self.thumbnails.begin_frame(ctx, false);
                    self.thumbnails.end_frame(ctx, true);
                    self.stop_slideshow();
                    let orientation = self.orientation.confirmed.get(&path);
                    self.editor = Some(crate::edit_ui::EditorScreen::new(ctx, path, orientation));
                }
                if let Some(editor) = &mut self.editor {
                    editor.apply_ai_grade(adjustments);
                    self.agent.status =
                        "Applied AI color grade in Editor (non-destructive).".into();
                    ctx.request_repaint();
                } else {
                    self.agent.status = "Open a still image first to apply a color grade.".into();
                }
            }
            Some(crate::agent_ui::Action::ComparePreview(path)) => {
                if self.editor.is_none() {
                    if let Some(index) = self
                        .nav
                        .files
                        .iter()
                        .position(|p| crate::live_folder::same_path(p, &path))
                    {
                        let target = self.nav.files[index].clone();
                        self.compare_with_thumbnail(&target);
                    } else {
                        self.open_target(&path);
                    }
                } else if let Some(editor) = &mut self.editor {
                    editor.request_open(path);
                }
                ctx.request_repaint();
            }
            Some(crate::agent_ui::Action::Viewer(call)) => {
                self.component_availability();
                let result = if let Some(id) = focusview_agent::turn::viewer_action_id(&call.name) {
                    let args = call
                        .arguments
                        .as_object()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                        .unwrap_or_default();
                    self.components.invoke_arguments(
                        id,
                        args,
                        focusview_components::actions::Source::Agent,
                    )
                } else {
                    focusview_components::actions::ActionResult::new(
                        focusview_components::actions::Outcome::Denied,
                        "tool-not-allowlisted",
                    )
                };
                self.apply_component_commands();
                self.agent.viewer_result(focusview_cloud::chat::ToolOutput{id:call.id,name:call.name,output:serde_json::json!({"outcome":format!("{:?}",result.outcome),"code":result.code})});
            }
            None => {}
        }
        if self.agent.settings_visible && !self.external.visible() {
            self.agent.settings_visible = false;
            self.open_settings_window(ctx, settings_window::Page::Providers);
        }
    }

    fn save_generated_image_to_folder(&mut self, src: &Path, ctx: &egui::Context) {
        if !crate::agent_ui::cards::is_safe_generated_preview_file(src) {
            self.agent.status =
                "Refused to copy file outside FocusView's generated preview sandbox.".into();
            return;
        }
        let Some(dir) = self.browser.directory.clone() else {
            self.agent.status = "Open a folder first to save this image into it.".into();
            return;
        };
        if let Ok(dmeta) = std::fs::symlink_metadata(&dir) {
            if !dmeta.is_dir() || focusview_file_identity::is_reparse_or_link(&dir, &dmeta) {
                self.agent.status = "Destination must be a real folder, not a link.".into();
                return;
            }
        } else {
            self.agent.status = "Destination folder is unavailable.".into();
            return;
        }
        if src
            .parent()
            .is_some_and(|parent| crate::live_folder::same_path(parent, &dir))
        {
            self.browse_action(BrowserAction::Refresh);
            self.open_target(src);
            self.agent.status = "Image is already in the current folder.".into();
            ctx.request_repaint();
            return;
        }
        let stem: String = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "generated".into())
            .chars()
            .filter(|c| {
                !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                    && !c.is_control()
            })
            .take(120)
            .collect();
        let stem = stem.trim().trim_matches('.').trim();
        let stem = if stem.is_empty() { "generated" } else { stem };
        let ext: String = src
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "png".into())
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        let ext = if ext.is_empty() { "png" } else { ext.as_str() };
        let base_name = format!("{stem}.{ext}");
        if crate::file_actions::validate_name(&base_name).is_err() {
            self.agent.status = "Generated image filename is invalid on Windows.".into();
            return;
        }
        let mut dst = dir.join(&base_name);
        let mut suffix = 2u32;
        while dst.exists() && suffix < 10_000 {
            dst = dir.join(format!("{stem}_{suffix}.{ext}"));
            suffix += 1;
        }
        let copy_res: Result<(), String> = {
            #[cfg(windows)]
            {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                crate::native_shell::copy_no_replace(src, &dst, &cancel)
            }
            #[cfg(not(windows))]
            {
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&dst)
                    .and_then(|mut out| {
                        let mut inp = std::fs::File::open(src)?;
                        std::io::copy(&mut inp, &mut out)?;
                        out.sync_all()
                    })
                    .map_err(|e| e.to_string())
            }
        };
        match copy_res {
            Ok(()) => {
                let saved_name = dst
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.browse_action(BrowserAction::Refresh);
                self.open_target(&dst);
                self.agent.status = format!("Saved {saved_name} to folder.");
                self.global_message = format!("Saved {saved_name} to folder.");
                ctx.request_repaint();
            }
            Err(err) => {
                self.agent.status = format!("Could not save image to folder: {err}");
            }
        }
    }

    fn execute_agent_batch_rename(
        &mut self,
        card_index: usize,
        proposal: &crate::agent_ui::cards::RenameProposal,
        ctx: &egui::Context,
    ) {
        let Some(dir) = self.browser.directory.clone() else {
            self.agent.status = "Open a folder before running batch rename.".into();
            return;
        };
        let folder_names: Vec<String> = self
            .nav
            .files
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        let selected_names: Vec<String> = self
            .ai_workspace
            .folder_selected
            .iter()
            .filter_map(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        let plan = proposal.preview_pairs(&folder_names, &selected_names);
        if plan.is_empty() {
            self.agent.status = "No matching files needed renaming.".into();
            return;
        }
        // Map filenames back to exact existing regular (non-reparse) files in `self.nav.files`.
        let mut moves: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(plan.len());
        let mut source_keys = std::collections::BTreeSet::new();
        for (old_name, new_name) in &plan {
            if crate::file_actions::validate_name(new_name).is_err() {
                continue;
            }
            let Some(src) = self.nav.files.iter().find(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(old_name))
            }) else {
                continue;
            };
            let Ok(meta) = std::fs::symlink_metadata(src) else {
                self.agent.status = format!(
                    "Rename cancelled: '{}' is no longer accessible.",
                    src.file_name().unwrap_or_default().to_string_lossy()
                );
                return;
            };
            if !meta.is_file() || focusview_file_identity::is_reparse_or_link(src, &meta) {
                self.agent.status = format!(
                    "Rename cancelled: '{}' is a link or reparse point.",
                    src.file_name().unwrap_or_default().to_string_lossy()
                );
                return;
            }
            let dst = dir.join(new_name);
            source_keys.insert(src.to_string_lossy().to_ascii_lowercase());
            moves.push((src.clone(), dst));
        }
        if moves.is_empty() {
            self.agent.status = "Could not match files in the current folder.".into();
            return;
        }
        // Abort safely before touching disk if any destination collides with a non-participating file.
        for (_, dst) in &moves {
            let key = dst.to_string_lossy().to_ascii_lowercase();
            if !source_keys.contains(&key) && dst.exists() {
                self.agent.status = format!(
                    "Rename cancelled: '{}' already exists in this folder.",
                    dst.file_name().unwrap_or_default().to_string_lossy()
                );
                return;
            }
        }
        match run_two_phase_rename(&dir, &moves) {
            Ok(undo_pairs) => {
                let count = undo_pairs.len();
                self.ai_workspace.last_rename_undo = Some((dir, undo_pairs));
                self.ai_workspace.clear_folder_selection();
                self.agent.applied_rename_cards.insert(card_index);
                self.agent.has_rename_undo = true;
                self.agent.status = format!("Renamed {count} files.");
                self.global_message = format!("Renamed {count} files.");
                self.browse_action(BrowserAction::Refresh);
                ctx.request_repaint();
            }
            Err(err) => {
                self.agent.status = format!("Batch rename failed: {err}");
                self.global_message = format!("Batch rename failed: {err}");
                self.browse_action(BrowserAction::Refresh);
            }
        }
    }

    fn undo_agent_batch_rename(&mut self, ctx: &egui::Context) {
        let Some((undo_dir, undo_pairs)) = self.ai_workspace.last_rename_undo.take() else {
            self.agent.has_rename_undo = false;
            self.agent.status = "Nothing to undo.".into();
            return;
        };
        let mut source_keys = std::collections::BTreeSet::new();
        for (src, _) in &undo_pairs {
            let Ok(meta) = std::fs::symlink_metadata(src) else {
                let name = src
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.ai_workspace.last_rename_undo = Some((undo_dir, undo_pairs));
                self.agent.status = format!("Cannot undo: '{name}' was moved or deleted.");
                return;
            };
            if !meta.is_file() || focusview_file_identity::is_reparse_or_link(src, &meta) {
                let name = src
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.ai_workspace.last_rename_undo = Some((undo_dir, undo_pairs));
                self.agent.status = format!("Cannot undo: '{name}' is a link or reparse point.");
                return;
            }
            source_keys.insert(src.to_string_lossy().to_ascii_lowercase());
        }
        for (_, dst) in &undo_pairs {
            let key = dst.to_string_lossy().to_ascii_lowercase();
            if !source_keys.contains(&key) && dst.exists() {
                let name = dst
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.ai_workspace.last_rename_undo = Some((undo_dir, undo_pairs));
                self.agent.status = format!("Cannot undo: '{name}' already exists in folder.");
                return;
            }
        }
        match run_two_phase_rename(&undo_dir, &undo_pairs) {
            Ok(restored) => {
                let count = restored.len();
                self.agent.has_rename_undo = false;
                self.agent.applied_rename_cards.clear();
                self.agent.status = format!("Undid rename ({count} files restored).");
                self.global_message = format!("Restored {count} original filenames.");
                if self
                    .browser
                    .directory
                    .as_ref()
                    .is_some_and(|cur| crate::live_folder::same_path(cur, &undo_dir))
                {
                    self.browse_action(BrowserAction::Refresh);
                }
                ctx.request_repaint();
            }
            Err(err) => {
                self.ai_workspace.last_rename_undo = Some((undo_dir, undo_pairs));
                self.agent.status = format!("Could not undo rename: {err}");
                self.browse_action(BrowserAction::Refresh);
            }
        }
    }
}

fn rename_step(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::native_shell::rename_no_replace(from, to)
    }
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err("Destination already exists".into());
        }
        std::fs::rename(from, to).map_err(|e| e.to_string())
    }
}

/// Collision-safe two-phase rename in a single directory: moves every source to a unique
/// temporary name first using non-replacing `MoveFileW`, then moves each temp file to its
/// final destination. Rolls back automatically if any step fails.
fn run_two_phase_rename(
    dir: &Path,
    moves: &[(PathBuf, PathBuf)],
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let dir_meta = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if !dir_meta.is_dir() || focusview_file_identity::is_reparse_or_link(dir, &dir_meta) {
        return Err("Folder must be a real directory, not a link.".into());
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::with_capacity(moves.len());
    // Phase 1: move each source to a unique temporary path in `dir`.
    for (idx, (src, dst)) in moves.iter().enumerate() {
        let tmp = dir.join(format!(".__fv_rename_{nonce}_{idx}.tmp"));
        if let Err(err) = rename_step(src, &tmp) {
            for (orig, tmp_done, _) in staged.iter().rev() {
                let _ = rename_step(tmp_done, orig);
            }
            return Err(format!(
                "Could not stage '{}': {err}",
                src.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        staged.push((src.clone(), tmp, dst.clone()));
    }
    // Phase 2: move each temp path to its final target name.
    let mut completed: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(staged.len());
    for (idx, (orig, tmp, dst)) in staged.iter().enumerate() {
        if let Err(err) = rename_step(tmp, dst) {
            // Roll back already-completed and remaining staged files cleanly.
            for (new_done, orig_done) in completed.iter().rev() {
                let _ = rename_step(new_done, orig_done);
            }
            for (orig_rem, tmp_rem, _) in staged[idx..].iter().rev() {
                let _ = rename_step(tmp_rem, orig_rem);
            }
            return Err(format!(
                "Could not rename to '{}': {err}",
                dst.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
        completed.push((dst.clone(), orig.clone()));
    }
    Ok(completed)
}
