//! Explicit, bounded, session-only audio queue with case-insensitive Windows path
//! matching, EQ/DSP preservation across track transitions, and minimized EOF advance.
use super::*;
use crate::{
    audio_sessions::{MAX_POSITION_MS, MAX_TRACKS, Repeat, Session},
    live_folder::same_path,
};
use focusview_media::{EqualizerConfig, InitialMediaSettings, MediaStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Start,
    Previous,
    Next,
    Stop,
    Select(usize),
    PlaySelected,
    MoveUp,
    MoveDown,
    Remove,
    AddBack(usize),
    CycleRepeat,
    ShuffleUpcoming,
    Ended,
    SaveSession,
    ResumeSession,
    ForgetSession,
}

pub(super) struct Queue {
    tracks: Vec<PathBuf>,
    cursor: usize,
    generation: u64,
    settings: InitialMediaSettings,
    selected: usize,
    removed: Vec<PathBuf>,
    repeat: Repeat,
    finished: bool,
}

impl Queue {
    fn new(tracks: Vec<PathBuf>, current: &Path, generation: u64) -> Result<Self, &'static str> {
        if tracks.len() > MAX_TRACKS {
            return Err("Audio queue exceeds 1024 tracks.");
        }
        let cursor = tracks
            .iter()
            .position(|p| same_path(p, current))
            .ok_or("Current audio is not in the folder queue.")?;
        if tracks.len() < 2 {
            return Err("Choose a folder with at least two audio tracks.");
        }
        Ok(Self {
            tracks,
            cursor,
            generation,
            settings: InitialMediaSettings::default(),
            selected: cursor,
            removed: Vec::new(),
            repeat: Repeat::Off,
            finished: false,
        })
    }

    pub(super) fn position(&self) -> (usize, usize) {
        (self.cursor + 1, self.tracks.len())
    }

    pub(super) fn repeat_mode(&self) -> Repeat {
        self.repeat
    }

    pub(super) fn settings_for(
        &self,
        generation: u64,
        path: &Path,
    ) -> Option<InitialMediaSettings> {
        self.current(generation, path).then_some(self.settings)
    }

    pub(super) fn remember(&mut self, status: &MediaStatus) {
        self.settings = InitialMediaSettings {
            volume_percent: status.volume_percent,
            muted: status.muted,
            compare_muted: false,
            rate: status.rate,
            equalizer: status.equalizer,
            normalize_loudness: status.normalize_loudness,
            audio_channel_mode: status.audio_channel_mode,
            ..InitialMediaSettings::default()
        };
    }

    pub(super) fn current(&self, generation: u64, path: &Path) -> bool {
        self.generation == generation
            && self
                .tracks
                .get(self.cursor)
                .is_some_and(|track| same_path(track, path))
    }

    /// Rebinds the active queue across ANY live folder refresh where the active track
    /// remained valid and unchanged on disk, updating canonical track paths.
    pub(super) fn rebind_live_refresh(
        &mut self,
        previous_generation: u64,
        new_generation: u64,
        current_path: &Path,
        folder_files: &[PathBuf],
    ) -> bool {
        if !self.current(previous_generation, current_path) {
            return false;
        }
        // Keep surviving queued tracks in user playlist order with refreshed spellings.
        let selected_before = self.tracks.get(self.selected).cloned();
        let mut refreshed = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            if let Some(found) = folder_files.iter().find(|f| same_path(f, track)) {
                refreshed.push(found.clone());
            } else if same_path(track, current_path) {
                refreshed.push(current_path.to_path_buf());
            }
        }
        let Some(new_cursor) = refreshed.iter().position(|p| same_path(p, current_path)) else {
            return false;
        };
        self.tracks = refreshed;
        self.cursor = new_cursor;
        self.selected = selected_before
            .and_then(|sel| self.tracks.iter().position(|p| same_path(p, &sel)))
            .unwrap_or(new_cursor);
        self.generation = new_generation;
        true
    }

    pub(super) fn can_step(&self, action: Action) -> bool {
        self.target(action).is_some()
    }

    fn edit(&mut self, action: Action) -> bool {
        let mut unfinish_step = false;
        match action {
            Action::Select(i) if i < self.tracks.len() => self.selected = i,
            Action::CycleRepeat => {
                self.repeat = match self.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                // Fix H6: Switching Repeat::Off -> Repeat::All (or Repeat::One) while finished at EOF
                // clears `finished` and triggers immediate continuation!
                if self.finished && self.repeat != Repeat::Off {
                    self.finished = false;
                    unfinish_step = true;
                }
            }
            Action::MoveUp | Action::MoveDown => {
                let target = if action == Action::MoveUp {
                    self.selected.checked_sub(1)
                } else {
                    self.selected
                        .checked_add(1)
                        .filter(|i| *i < self.tracks.len())
                };
                if let Some(target) = target {
                    let old = self.selected;
                    self.tracks.swap(old, target);
                    if self.cursor == old {
                        self.cursor = target;
                    } else if self.cursor == target {
                        self.cursor = old;
                    }
                    self.selected = target;
                }
            }
            Action::Remove if self.selected != self.cursor && self.tracks.len() > 1 => {
                self.removed.push(self.tracks.remove(self.selected));
                if self.selected < self.cursor {
                    self.cursor -= 1;
                }
                self.selected = self.selected.min(self.tracks.len() - 1);
            }
            Action::AddBack(i) if i < self.removed.len() && self.tracks.len() < MAX_TRACKS => {
                self.tracks.push(self.removed.remove(i));
                self.selected = self.tracks.len() - 1;
                if self.finished && self.cursor + 1 < self.tracks.len() {
                    self.finished = false;
                }
            }
            Action::ShuffleUpcoming => {
                use std::hash::{BuildHasher, RandomState};
                let start = self.cursor + 1;
                if self.tracks.len() - start > 1 {
                    let selected = self.tracks[self.selected].clone();
                    let before = self.tracks[start..].to_vec();
                    let random = RandomState::new();
                    self.tracks[start..].sort_by_cached_key(|path| {
                        random.hash_one(crate::live_folder::path_key(path))
                    });
                    if self.tracks[start..] == before {
                        self.tracks[start..].rotate_left(1);
                    }
                    self.selected = self
                        .tracks
                        .iter()
                        .position(|path| same_path(path, &selected))
                        .unwrap_or(self.cursor);
                }
            }
            _ => {}
        }
        unfinish_step
    }

    fn target(&self, action: Action) -> Option<usize> {
        match action {
            Action::Previous => self.cursor.checked_sub(1).or_else(|| {
                (self.repeat == Repeat::All && self.tracks.len() > 1)
                    .then_some(self.tracks.len() - 1)
            }),
            Action::Next | Action::Ended => {
                if action == Action::Ended && self.repeat == Repeat::One {
                    Some(self.cursor)
                } else {
                    self.cursor
                        .checked_add(1)
                        .filter(|i| *i < self.tracks.len())
                        .or_else(|| {
                            (self.repeat == Repeat::All && !self.tracks.is_empty()).then_some(0)
                        })
                }
            }
            Action::PlaySelected => (self.selected < self.tracks.len()).then_some(self.selected),
            _ => None,
        }
    }
}

impl Queue {
    pub(super) fn can_shuffle_upcoming(&self) -> bool {
        self.tracks.len().saturating_sub(self.cursor) > 2
    }

    pub(super) fn drawer_body(&self, ui: &mut egui::Ui, avail_height: f32) -> Option<Action> {
        use crate::ui_chrome::{
            ACCENT, ACCENT_HAIRLINE, ACCENT_SURFACE, BORDER, SURFACE, TEXT_MUTED, TEXT_PRIMARY,
            TEXT_SECONDARY, paint_selection_indicator,
        };
        let mut action = None;

        if self.finished {
            ui.label(
                egui::RichText::new("Queue finished")
                    .size(10.5)
                    .color(ACCENT),
            );
        }

        let row_h = 28.0;
        let list_h = (avail_height - 76.0).max(84.0);
        egui::ScrollArea::vertical()
            .id_salt("audio-upnext-drawer-rows")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show_rows(ui, row_h, self.tracks.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 1.5;
                for i in range {
                    ui.push_id(i, |ui| {
                        let name = self.tracks[i]
                            .file_stem()
                            .or_else(|| self.tracks[i].file_name())
                            .unwrap_or_default()
                            .to_string_lossy();
                        crate::ui_fonts::request(ui.ctx(), &name);
                        let is_playing = i == self.cursor;
                        let is_sel = i == self.selected;

                        let (rect, resp) = ui
                            .allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                        let fill = if is_sel {
                            ACCENT_SURFACE
                        } else if resp.hovered() {
                            crate::ui_chrome::SURFACE_HOVER
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, 4.0, fill);
                        if is_playing {
                            paint_selection_indicator(ui.painter(), rect);
                        } else if is_sel {
                            ui.painter().rect_stroke(
                                rect,
                                4.0,
                                Stroke::new(1.0, ACCENT_HAIRLINE),
                                egui::StrokeKind::Inside,
                            );
                        }

                        let num_text = format!("{:02}", i + 1);
                        ui.painter().text(
                            pos2(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            num_text,
                            FontId::monospace(10.0),
                            if is_playing { ACCENT } else { TEXT_MUTED },
                        );

                        let title_rect = Rect::from_min_max(
                            pos2(rect.left() + 30.0, rect.top()),
                            pos2(rect.right() - 8.0, rect.bottom()),
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(title_rect), |ui| {
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(name.as_ref()).size(11.5).color(
                                                if is_playing || is_sel {
                                                    TEXT_PRIMARY
                                                } else {
                                                    TEXT_SECONDARY
                                                },
                                            ),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                        });

                        resp.ctx.accesskit_node_builder(resp.id, |node| {
                            node.set_role(egui::accesskit::Role::Button);
                            node.set_label(format!("Select track {name}"));
                        });
                        let resp = resp.on_hover_text(if is_playing {
                            format!("{name} · Now playing (double-click to replay)")
                        } else {
                            format!("{name} (double-click to play)")
                        });
                        if resp.clicked() {
                            action = Some(Action::Select(i));
                        }
                        if resp.double_clicked() {
                            action = Some(Action::PlaySelected);
                        }
                    });
                }
            });

        ui.add_space(4.0);
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0, BORDER),
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("Play").size(11.0))
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER)),
                )
                .on_hover_text("Play selected track")
                .clicked()
            {
                action = Some(Action::PlaySelected);
            }
            if motion::overlays::media_icon_button(
                ui,
                self.selected > 0,
                crate::ui_chrome::Icon::ArrowUp,
                "Move track up",
                "",
                false,
                false,
                26.0,
                11.5,
            )
            .clicked()
            {
                action = Some(Action::MoveUp);
            }
            if motion::overlays::media_icon_button(
                ui,
                self.selected + 1 < self.tracks.len(),
                crate::ui_chrome::Icon::ArrowDown,
                "Move track down",
                "",
                false,
                false,
                26.0,
                11.5,
            )
            .clicked()
            {
                action = Some(Action::MoveDown);
            }
            if motion::overlays::media_icon_button(
                ui,
                self.selected != self.cursor && self.tracks.len() > 1,
                crate::ui_chrome::Icon::Close,
                "Remove from queue",
                "",
                false,
                false,
                26.0,
                11.0,
            )
            .clicked()
            {
                action = Some(Action::Remove);
            }
            if !self.removed.is_empty()
                && ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(format!("+{}", self.removed.len())).size(10.5),
                        )
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER)),
                    )
                    .on_hover_text("Restore last removed track")
                    .clicked()
            {
                action = Some(Action::AddBack(self.removed.len() - 1));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Stop").size(10.5).color(TEXT_SECONDARY),
                        )
                        .frame(false),
                    )
                    .on_hover_text("Stop folder queue")
                    .clicked()
                {
                    action = Some(Action::Stop);
                }
            });
        });

        action
    }
}

impl Viewer {
    pub(super) fn audio_queue_action(&mut self, action: Action) {
        if self.close_intent.requested()
            || self.folder_loading
            || self.editor.is_some()
            || self.nav.compare
            || self.file_worker.busy
        {
            return;
        }
        match action {
            Action::SaveSession => self.save_audio_session(),
            Action::ResumeSession => self.restore_audio_session(),
            Action::ForgetSession => {
                if !self.audio_session_controls().0 {
                    return;
                }
                if let Some(folder) = self
                    .nav
                    .selected_path(Pane::Primary)
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
                {
                    self.preferences.audio_sessions.forget(&folder);
                    self.queue_audio_settings_save();
                }
            }
            Action::Start => {
                let Some(current) = self.nav.selected_path(Pane::Primary) else {
                    return;
                };
                if !crate::m5_formats::audio(current) {
                    return;
                }
                let ordered = self.browser.names.len() == self.nav.files.len();
                let tracks: Vec<_> = (0..self.nav.files.len())
                    .filter_map(|i| {
                        if ordered {
                            self.browser.index(i)
                        } else {
                            Some(i)
                        }
                    })
                    .filter_map(|i| self.nav.files.get(i))
                    .filter(|p| crate::m5_formats::audio(p))
                    .take(MAX_TRACKS + 1)
                    .cloned()
                    .collect();
                match Queue::new(tracks, current, self.nav.generations[0]) {
                    Ok(mut queue) => {
                        queue.settings = self.default_media_initial_settings();
                        if let Some((_, _, status)) = self.audio_queue_status() {
                            queue.remember(&status);
                            if status.eof_reached {
                                if let Some(index) = self.nav.selected[0] {
                                    self.request(Pane::Primary, index);
                                    queue.generation = self.nav.generations[0];
                                }
                            } else if !status.playing {
                                self.resume_queue_audio();
                            }
                        }
                        self.audio_queue = Some(queue);
                        self.audio_drawer_open = true;
                        self.global_message = "Folder audio queue started.".into();
                    }
                    Err(error) => self.global_message = error.into(),
                }
            }
            Action::Stop => {
                self.audio_queue = None;
                self.pause_queue_audio();
                self.global_message = "Audio queue stopped.".into();
            }
            Action::Previous | Action::Next | Action::PlaySelected => {
                self.step_audio_queue(action);
            }
            Action::Ended => {}
            _ => {
                let should_advance_after_unfinish = if let Some(queue) = &mut self.audio_queue
                    && self
                        .nav
                        .selected_path(Pane::Primary)
                        .is_some_and(|p| queue.current(self.nav.generations[0], p))
                {
                    queue.edit(action)
                } else {
                    false
                };
                if should_advance_after_unfinish
                    && self
                        .audio_queue_status()
                        .is_some_and(|(_, _, status)| status.eof_reached)
                {
                    self.step_audio_queue(Action::Ended);
                }
            }
        }
    }

    fn queue_audio_settings_save(&mut self) {
        let snapshot = self.settings_snapshot();
        if let Some(settings) = &mut self.settings
            && settings.queue(snapshot).is_some()
        {
            self.global_message = "Audio session settings submitted for saving.".into();
            return;
        }
        self.global_message = "Audio session settings not saved to disk.".into();
    }

    pub(super) fn audio_session_controls(&self) -> (bool, bool) {
        let writable = self
            .settings
            .as_ref()
            .is_some_and(|s| s.loaded && !s.readonly);
        let saved = self
            .nav
            .selected_path(Pane::Primary)
            .and_then(|p| p.parent())
            .is_some_and(|p| self.preferences.audio_sessions.get(p).is_some());
        (writable, saved)
    }

    fn save_audio_session(&mut self) {
        if !self.audio_session_controls().0 {
            return;
        }
        let Some(queue) = self.audio_queue.as_ref() else {
            return;
        };
        let Some((generation, path, status)) = self.audio_queue_status() else {
            return;
        };
        if !queue.current(generation, path) || !status.opened || status.error.is_some() {
            return;
        }
        let Some(folder) = path.parent() else {
            return;
        };
        let session = Session {
            version: 1,
            folder: folder.to_path_buf(),
            tracks: queue.tracks.clone(),
            current: path.to_path_buf(),
            position_ms: if status.eof_reached {
                0
            } else {
                status.position.as_millis().min(MAX_POSITION_MS as u128) as u64
            },
            volume: (status.volume_percent / 100.0).clamp(0.0, 1.5),
            muted: status.muted,
            rate: status.rate,
            repeat: queue.repeat,
            equalizer: status.equalizer.gains_db,
        };
        match self.preferences.audio_sessions.save(session) {
            Ok(()) => self.queue_audio_settings_save(),
            Err(e) => self.global_message = e.into(),
        }
    }

    fn restore_audio_session(&mut self) {
        let Some(folder) = self
            .nav
            .selected_path(Pane::Primary)
            .and_then(|p| p.parent())
        else {
            return;
        };
        let Some(saved) = self.preferences.audio_sessions.get(folder).cloned() else {
            return;
        };
        let Some((tracks, cursor, position_ms)) = saved.resolve(&self.nav.files) else {
            self.global_message = "No saved audio tracks remain in this folder.".into();
            return;
        };
        let Some(index) = self
            .nav
            .files
            .iter()
            .position(|p| same_path(p, &tracks[cursor]))
        else {
            return;
        };
        let missing = saved.tracks.len().saturating_sub(tracks.len());
        let eq = EqualizerConfig::new(saved.equalizer);
        let volume_percent = (saved.volume * 100.0).clamp(0.0, 150.0);
        self.media_volume_percent = volume_percent;
        self.media_muted = saved.muted;
        self.media_rate = saved.rate;
        self.media_equalizer = eq;

        let previous = self.nav.generations[0];
        self.request(Pane::Primary, index);
        if self.nav.generations[0] == previous {
            return;
        }
        self.audio_queue = Some(Queue {
            tracks,
            cursor,
            generation: self.nav.generations[0],
            selected: cursor,
            removed: Vec::new(),
            repeat: saved.repeat,
            finished: false,
            settings: InitialMediaSettings {
                volume_percent,
                muted: saved.muted,
                compare_muted: false,
                rate: saved.rate,
                equalizer: eq,
                resume_position: Duration::from_millis(position_ms),
                ..InitialMediaSettings::default()
            },
        });
        self.audio_drawer_open = true;
        self.global_message = match missing {
            0 => "Saved audio session restored.".into(),
            1 => "Saved session restored (1 missing track skipped).".into(),
            n => format!("Saved session restored ({n} missing tracks skipped)."),
        };
    }

    pub(super) fn step_audio_queue(&mut self, action: Action) -> bool {
        let Some(mut queue) = self.audio_queue.take() else {
            return false;
        };
        let Some(current) = self.nav.selected_path(Pane::Primary) else {
            return false;
        };
        if !queue.current(self.nav.generations[0], current) {
            return false;
        }
        let Some(target) = queue.target(action) else {
            self.audio_queue = Some(queue);
            return false;
        };
        let Some(index) = self
            .nav
            .files
            .iter()
            .position(|p| same_path(p, &queue.tracks[target]))
        else {
            self.global_message =
                "Audio queue stopped: queued file is no longer in this folder.".into();
            return false;
        };
        if let Some((generation, path, status)) = self.audio_queue_status()
            && queue.current(generation, path)
        {
            queue.remember(&status);
            self.remember_media_defaults(&status);
        }
        let generation = self.nav.generations[0];
        self.request(Pane::Primary, index);
        if self.nav.generations[0] != generation
            && self
                .nav
                .selected_path(Pane::Primary)
                .is_some_and(|p| same_path(p, &queue.tracks[target]))
        {
            queue.cursor = target;
            queue.selected = target;
            queue.finished = false;
            queue.generation = self.nav.generations[0];
            self.audio_queue = Some(queue);
            return true;
        }
        false
    }

    pub(super) fn poll_audio_queue(&mut self) -> bool {
        let Some(queue) = self.audio_queue.as_ref() else {
            return false;
        };
        if self.close_intent.requested()
            || self.nav.compare
            || self.editor.is_some()
            || !self
                .nav
                .selected_path(Pane::Primary)
                .is_some_and(|p| queue.current(self.nav.generations[0], p))
        {
            self.audio_queue = None;
            return false;
        }
        if self.folder_loading || self.file_worker.busy || self.file_dialog.is_some() {
            return false;
        }
        if !self.panes[0].message.is_empty() {
            self.audio_queue = None;
            self.global_message = "Audio queue stopped at an unreadable track.".into();
            return false;
        }
        let Some((generation, path, status)) = self.audio_queue_status() else {
            return false;
        };
        if !queue.current(generation, path) || !status.opened || status.error.is_some() {
            return false;
        }
        if !status.eof_reached {
            if let Some(queue) = &mut self.audio_queue {
                queue.finished = false;
            }
            return false;
        }
        if queue.finished {
            return false;
        }
        if queue.target(Action::Ended).is_some() {
            self.step_audio_queue(Action::Ended)
        } else {
            if let Some(queue) = &mut self.audio_queue {
                queue.finished = true;
            }
            self.global_message = "Audio queue finished.".into();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m9_b1_queue_order_bounds_and_generation() {
        let paths = ["a.wav", "b.mp3", "c.flac"].map(PathBuf::from).to_vec();
        let mut q = Queue::new(paths.clone(), &paths[1], 7).unwrap();
        assert_eq!(q.position(), (2, 3));
        assert_eq!(q.target(Action::Previous), Some(0));
        assert_eq!(q.target(Action::Next), Some(2));
        assert!(q.current(7, &paths[1]));
        assert!(!q.current(6, &paths[1]));
        assert!(!q.current(7, &paths[0]));
        q.cursor = 2;
        assert_eq!(q.target(Action::Next), None);
        q.cursor = 0;
        assert_eq!(q.target(Action::Previous), None);
        assert!(Queue::new(vec![paths[0].clone()], &paths[0], 1).is_err());
        assert!(Queue::new(vec![paths[0].clone(); MAX_TRACKS + 1], &paths[0], 1).is_err());
    }

    #[test]
    fn m9_b2_edit_preserves_current_identity_and_never_removes_current() {
        let paths = ["a.wav", "b.mp3", "c.flac", "d.wav"]
            .map(PathBuf::from)
            .to_vec();
        let mut q = Queue::new(paths.clone(), &paths[1], 9).unwrap();
        q.edit(Action::Remove);
        assert_eq!(q.tracks, paths);
        q.edit(Action::Select(0));
        q.edit(Action::MoveDown);
        assert_eq!(q.cursor, 0);
        assert!(q.current(9, &paths[1]));
        q.edit(Action::Remove);
        assert_eq!(q.tracks.len(), 3);
        assert_eq!(q.removed, vec![paths[0].clone()]);
        q.edit(Action::AddBack(0));
        assert_eq!(q.tracks.last(), Some(&paths[0]));
        assert!(q.removed.is_empty());
        assert!(q.current(9, &paths[1]));
        q.edit(Action::Select(1000));
        q.edit(Action::AddBack(1000));
        assert_eq!(q.tracks.len(), 4);
    }

    #[test]
    fn repeat_cycle_at_eof_unfinishes_queue_and_eq_settings_persist_across_tracks() {
        let paths = ["a.wav", "b.mp3", "c.flac", "d.wav"]
            .map(PathBuf::from)
            .to_vec();
        let mut q = Queue::new(paths.clone(), &paths[1], 3).unwrap();

        // EQ config persists across `remember` when advancing tracks!
        let eq = EqualizerConfig::new([5, 4, 3, 0, 0, 0, 0, 0, 2, 3]);
        let status = MediaStatus {
            volume_percent: 135.0,
            muted: false,
            rate: 1.5,
            equalizer: eq,
            ..Default::default()
        };
        q.remember(&status);
        let remembered = q.settings_for(3, &paths[1]).unwrap();
        assert_eq!(remembered.equalizer, eq);
        assert_eq!(remembered.volume_percent, 135.0);
        assert_eq!(remembered.rate, 1.5);

        // Repeat::Off at EOF marks finished; cycling to Repeat::All clears finished and returns true!
        q.cursor = 3;
        q.finished = true;
        assert_eq!(q.target(Action::Ended), None);
        assert!(q.edit(Action::CycleRepeat));
        assert!(!q.finished);
        assert_eq!(q.repeat, Repeat::All);
        assert_eq!(q.target(Action::Ended), Some(0));
        assert_eq!(q.target(Action::Next), Some(0));
        q.edit(Action::CycleRepeat);
        assert_eq!(q.target(Action::Ended), Some(3));
        assert_eq!(q.target(Action::Next), None);
        q.edit(Action::CycleRepeat);
        assert_eq!(q.target(Action::Ended), None);
    }

    #[test]
    fn restore_message_omits_zero_missing_tracks_suffix_and_matches_case_insensitively() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut v = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-restore-msg-policy");
        let files = vec![root.join("01.wav"), root.join("02.mp3")];
        v.nav.replace_folder(files.clone(), Some(0));
        v.browser.commit(root.clone(), vec![], &v.nav.files);

        v.preferences
            .audio_sessions
            .save(Session {
                version: 1,
                folder: root,
                tracks: vec![
                    PathBuf::from(files[0].to_string_lossy().to_uppercase()),
                    PathBuf::from(files[1].to_string_lossy().to_uppercase()),
                ],
                current: PathBuf::from(files[1].to_string_lossy().to_uppercase()),
                position_ms: 1500,
                volume: 1.2,
                muted: false,
                rate: 1.0,
                repeat: Repeat::All,
                equalizer: [3, 2, 1, 0, 0, 0, 0, 0, 0, 0],
            })
            .unwrap();

        v.audio_queue_action(Action::ResumeSession);
        assert_eq!(v.global_message, "Saved audio session restored.");
        assert_eq!(
            v.media_equalizer,
            EqualizerConfig::new([3, 2, 1, 0, 0, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn m9_b1_viewer_queue_only_explicit_and_manual_navigation_cancels() {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut v = Viewer::new(&cc, None, crate::performance::Trace::default());
        let files = ["01.wav", "02.png", "03.mp3", "04.mp4", "05.flac"].map(PathBuf::from);
        v.nav.replace_folder(files.to_vec(), Some(0));
        v.browser.commit(PathBuf::from("."), vec![], &v.nav.files);
        assert!(v.audio_queue.is_none());
        v.audio_queue_action(Action::Start);
        assert_eq!(v.audio_queue.as_ref().unwrap().position(), (1, 3));
        v.audio_queue_action(Action::Next);
        assert_eq!(v.nav.selected[0], Some(2));
        assert_eq!(v.audio_queue.as_ref().unwrap().position(), (2, 3));
        v.audio_queue_action(Action::Previous);
        assert_eq!(v.nav.selected[0], Some(0));
        v.audio_queue_action(Action::Stop);
        assert!(v.audio_queue.is_none());
        v.audio_queue_action(Action::Start);
        v.request(Pane::Primary, 1);
        assert!(v.audio_queue.is_none());
        assert_eq!(v.nav.selected[0], Some(1));
        v.audio_queue_action(Action::Start);
        assert!(v.audio_queue.is_none());
    }
}
