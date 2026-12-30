//! Viewer composition. Core policy and explicit local preparation stay separate.
use super::*;
use focusview_slideshow::{Direction, Playlist, same_path};
#[derive(Default)]
pub(super) struct State {
    clock: focusview_slideshow::Slideshow,
    epoch: u64,
    preparation: Option<(u64, focusview_slideshow_io::Task)>,
    playlist: Option<Playing>,
}
struct Playing {
    items: Playlist,
    cursor: usize,
    pending: bool,
    starting: bool,
    attempts: usize,
    direction: Direction,
}
impl std::ops::Deref for State {
    type Target = focusview_slideshow::Slideshow;
    fn deref(&self) -> &Self::Target {
        &self.clock
    }
}
impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.clock
    }
}
impl State {
    pub(super) fn active(&self) -> bool {
        self.clock.active()
            || self.playlist.is_some()
            || self
                .preparation
                .as_ref()
                .is_some_and(|(epoch, _)| *epoch == self.epoch)
    }
    pub(super) fn stop(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if let Some((_, task)) = &self.preparation {
            task.cancel();
        }
        self.playlist = None;
        self.clock.stop();
    }
    pub(super) fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.stop();
        Some(self.preparation.is_none())
    }
    fn waiting(&self) -> bool {
        self.preparation.is_some() || self.playlist.as_ref().is_some_and(|p| p.pending)
    }
}
impl Viewer {
    fn slideshow_visual_indices(&self) -> Vec<usize> {
        let ordered = self.browser.names.len() == self.nav.files.len();
        let count = if ordered {
            self.browser.len()
        } else {
            self.nav.files.len()
        };
        (0..count)
            .filter_map(|i| {
                if ordered {
                    self.browser.index(i)
                } else {
                    Some(i)
                }
            })
            .filter(|&i| {
                self.nav
                    .files
                    .get(i)
                    .is_some_and(|p| !crate::m5_formats::audio(p))
            })
            .collect()
    }
    fn slideshow_position(&self) -> (Option<usize>, usize) {
        if let Some(list) = &self.slideshow.playlist {
            return (Some(list.cursor), list.items.len());
        }
        let selected = self.nav.selected[0];
        let indices = self.slideshow_visual_indices();
        (
            indices.iter().position(|i| Some(*i) == selected),
            indices.len(),
        )
    }
    fn slideshow_request(&mut self, position: usize, direction: Direction) {
        if let Some(list) = &mut self.slideshow.playlist {
            list.cursor = position;
            list.pending = true;
            list.attempts += 1;
            list.direction = direction;
            let path = list
                .items
                .get(position)
                .expect("validated playlist index")
                .to_owned();
            self.open_playlist_target(&path);
        } else {
            let index = self.slideshow_visual_indices().get(position).copied();
            if let Some(index) = index {
                self.request(Pane::Primary, index);
            }
        }
    }
    fn open_playlist_target(&mut self, path: &Path) {
        if let Some(index) = self.nav.files.iter().position(|p| same_path(p, path)) {
            self.request(Pane::Primary, index);
        } else {
            self.open_target_inner(path, false);
        }
    }
    pub(super) fn start_selected_slideshow(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if self.editor.is_some()
            || self.nav.compare
            || self.folder_loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
        {
            self.global_message="Finish the current operation and exit compare mode before starting a selected slideshow.".into();
            return;
        }
        if self.slideshow.preparation.is_some() {
            self.global_message =
                "The previous slideshow check is stopping. Try again after it finishes.".into();
            return;
        }
        let paths = paths
            .into_iter()
            .filter(|p| !crate::m5_formats::audio(p))
            .collect();
        self.stop_slideshow();
        let epoch = self.slideshow.epoch;
        let context = ctx.clone();
        match focusview_slideshow_io::Task::start(paths, move || context.request_repaint()) {
            Ok(task) => {
                self.slideshow.preparation = Some((epoch, task));
                self.global_message = "Checking selected slideshow items…".into();
            }
            Err(error) => self.global_message = error,
        }
    }
    pub(super) fn poll_slideshow_preparation(&mut self, ctx: &egui::Context) {
        let Some((_, task)) = &mut self.slideshow.preparation else {
            return;
        };
        let Some(result) = task.poll() else {
            ctx.request_repaint_after(Duration::from_millis(20));
            return;
        };
        let (epoch, _) = self.slideshow.preparation.take().unwrap();
        if epoch != self.slideshow.epoch {
            return;
        }
        if self.editor.is_some()
            || self.nav.compare
            || ctx.input(|i| i.viewport().close_requested())
        {
            self.stop_slideshow();
            return;
        }
        match result {
            Ok(items) => {
                let path = items.get(0).unwrap().to_owned();
                self.slideshow.playlist = Some(Playing {
                    items,
                    cursor: 0,
                    pending: true,
                    starting: true,
                    attempts: 1,
                    direction: Direction::Forward,
                });
                self.global_message = "Opening selected slideshow…".into();
                self.open_playlist_target(&path);
            }
            Err(error) => {
                self.stop_slideshow();
                self.global_message = error;
            }
        }
    }
    pub(super) fn stop_slideshow(&mut self) {
        self.slideshow.stop();
    }

    pub(super) fn start_slideshow(&mut self, now: Instant) {
        if self.editor.is_some()
            || self.folder_loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
            || self.slideshow.preparation.is_some()
        {
            self.global_message =
                "Finish the current operation before starting a slideshow.".into();
            return;
        }
        self.stop_slideshow();
        let (current, count) = self.slideshow_position();
        if current.is_none() && count >= 2 {
            self.global_message =
                "Choose an image in the current view before starting a slideshow.".into();
            return;
        }
        match self.slideshow.clock.start(now, count, self.nav.compare) {
            Ok(()) => {
                self.held_navigation.reset();
                self.global_message = "Slideshow started · Space pauses · Escape exits.".into();
            }
            Err(error) => self.global_message = error.into(),
        }
    }
    fn finish_slideshow(&mut self) {
        self.stop_slideshow();
        self.global_message = "Slideshow finished.".into();
    }
    fn slideshow_step(&mut self, direction: Direction) {
        if self.folder_loading
            || self.panes[0].loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
            || self.slideshow.waiting()
        {
            return;
        }
        let (current, count) = self.slideshow_position();
        if let Some(list) = &mut self.slideshow.playlist {
            list.attempts = 0;
        }
        if let Some(position) = self.slideshow.clock.step(current, count, direction) {
            self.slideshow_request(position, direction);
        }
        if !self.slideshow.clock.active() {
            self.finish_slideshow();
        }
    }
    pub(super) fn slideshow_input(&mut self, ctx: &egui::Context) -> bool {
        if !self.slideshow.active() || ctx.text_edit_focused() {
            return false;
        }
        let key = ctx.input_mut(|i| {
            [Key::Escape, Key::Space, Key::ArrowLeft, Key::ArrowRight]
                .into_iter()
                .find(|&key| i.consume_key(Modifiers::NONE, key))
        });
        match key {
            Some(Key::Escape) => {
                self.stop_slideshow();
                self.global_message = "Slideshow stopped.".into();
            }
            Some(Key::Space) if self.slideshow.clock.active() => {
                self.slideshow.clock.pause_or_resume(Instant::now());
                #[cfg(windows)]
                self.sync_slideshow_video_pause();
            }
            Some(Key::Space) => {}
            Some(Key::ArrowLeft) => self.slideshow_step(Direction::Backward),
            Some(Key::ArrowRight) => self.slideshow_step(Direction::Forward),
            _ => return false,
        }
        true
    }
    pub(super) fn poll_slideshow(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.slideshow.active() {
            return;
        }
        if self.editor.is_some()
            || self.nav.compare
            || ctx.input(|i| i.viewport().close_requested())
        {
            self.stop_slideshow();
            return;
        }
        if self.slideshow.playlist.as_ref().is_some_and(|p| p.pending)
            && !self.folder_loading
            && !self.panes[0].loading
        {
            let list = self.slideshow.playlist.as_ref().unwrap();
            let path = list.items.get(list.cursor).unwrap();
            #[cfg(windows)]
            let video_ready = self.primary_video_ready(path);
            #[cfg(not(windows))]
            let video_ready = false;
            let success = self.panes[0].message.is_empty()
                && self
                    .nav
                    .selected_path(Pane::Primary)
                    .is_some_and(|p| same_path(p, path))
                && (self.panes[0]
                    .presented
                    .as_ref()
                    .is_some_and(|p| same_path(&p.path, path))
                    || video_ready);
            if success {
                let list = self.slideshow.playlist.as_mut().unwrap();
                list.pending = false;
                list.attempts = 0;
                if list.starting {
                    list.starting = false;
                    let count = list.items.len();
                    self.slideshow
                        .clock
                        .start(now, count, false)
                        .expect("validated playlist");
                    self.global_message =
                        "Selected slideshow started · Space pauses · Escape exits.".into();
                }
            } else {
                let list = self.slideshow.playlist.as_ref().unwrap();
                if list.starting || list.attempts >= list.items.len() {
                    let first = list.starting;
                    self.stop_slideshow();
                    self.global_message = if first {
                        "The selected slideshow could not be opened."
                    } else {
                        "The remaining selected slideshow items are unavailable."
                    }
                    .into();
                    return;
                }
                let (current, count, direction) =
                    (Some(list.cursor), list.items.len(), list.direction);
                if let Some(next) = self.slideshow.clock.step(current, count, direction) {
                    self.slideshow_request(next, direction);
                } else {
                    self.finish_slideshow();
                }
                ctx.request_repaint();
                return;
            }
        }
        let (current, count) = self.slideshow_position();
        #[cfg(windows)]
        let video_playing = self.primary_video_playing_in_slideshow();
        #[cfg(not(windows))]
        let video_playing = false;
        let busy = self.folder_loading
            || self.panes[0].loading
            || self.file_worker.busy
            || self.file_dialog.is_some()
            || self.slideshow.waiting()
            || video_playing;
        let direction = self.slideshow.direction();
        #[cfg(windows)]
        if !busy && !self.slideshow.paused() && self.primary_video_eof_in_slideshow() {
            self.slideshow_step(direction);
            ctx.request_repaint();
            return;
        }
        if let Some(position) = self.slideshow.clock.poll(now, current, count, busy) {
            if let Some(list) = &mut self.slideshow.playlist {
                list.attempts = 0;
            }
            self.slideshow_request(position, direction);
        }
        if self.slideshow.playlist.as_ref().is_some_and(|p| p.starting) {
            ctx.request_repaint_after(Duration::from_millis(20));
        } else if !self.slideshow.clock.active() && self.slideshow.preparation.is_none() {
            self.finish_slideshow();
        }
        if let Some(delay) = self.slideshow.repaint_after(now) {
            ctx.request_repaint_after(delay);
        }
    }
    pub(super) fn slideshow_bar(&mut self, ui: &mut Ui) {
        use crate::ui_chrome::separator;

        let stage = self
            .last_stage
            .unwrap_or_else(|| ui.available_rect_before_wrap());
        let bottom = self.slideshow_bar_bottom(stage);
        let narrow = stage.width() < 382.;
        let content_width = (stage.width() - 28.).clamp(104., if narrow { 204. } else { 341. });
        let enabled = ui.is_enabled();
        egui::Area::new(egui::Id::new("focusview-slideshow"))
            .order(if enabled && !self.library.visible {
                egui::Order::Foreground
            } else {
                egui::Order::Middle
            })
            .default_width(content_width + 18.)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(stage.center().x, bottom))
            .movable(false)
            .enabled(enabled)
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1., DIVIDER))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_width(content_width);
                        ui.spacing_mut().item_spacing.x = 8.;
                        if self.slideshow.preparation.is_some() {
                            crate::ui_accessibility::announce(ui.label("Checking selection…"));
                        } else if let Some(list) = &self.slideshow.playlist {
                            crate::ui_accessibility::announce(ui.label(format!(
                                "Selected slides {}/{}",
                                list.cursor + 1,
                                list.items.len()
                            )));
                        }
                        ui.horizontal_wrapped(|ui| {
                            self.slideshow_navigation(ui);
                            if !narrow {
                                separator(ui);
                                self.slideshow_options(ui);
                            }
                        });
                        if narrow {
                            ui.horizontal_wrapped(|ui| self.slideshow_options(ui));
                        }
                    });
            });
    }

    fn slideshow_bar_bottom(&self, stage: Rect) -> f32 {
        #[cfg(windows)]
        if self.primary_video_visible() && self.panes[0].presented.is_some() {
            return stage.bottom() - 72.;
        }
        stage.bottom() - 24.
    }

    fn slideshow_navigation(&mut self, ui: &mut Ui) {
        use crate::ui_chrome::action;

        let ready = !self.slideshow.waiting() && !self.folder_loading && !self.panes[0].loading;
        if action(ui, ready, "\u{e72b}", "Previous slide", "Left Arrow", false).clicked() {
            self.slideshow_step(Direction::Backward);
        }
        let (icon, label) = if self.slideshow.paused() {
            ("\u{e768}", "Resume slideshow")
        } else {
            ("\u{e769}", "Pause slideshow")
        };
        if action(
            ui,
            self.slideshow.clock.active(),
            icon,
            label,
            "Space",
            false,
        )
        .clicked()
        {
            self.slideshow.pause_or_resume(Instant::now());
            #[cfg(windows)]
            self.sync_slideshow_video_pause();
        }
        if action(ui, ready, "\u{e72a}", "Next slide", "Right Arrow", false).clicked() {
            self.slideshow_step(Direction::Forward);
        }
    }

    fn slideshow_options(&mut self, ui: &mut Ui) {
        use crate::ui_chrome::action;

        let (icon, direction) = match self.slideshow.direction() {
            Direction::Forward => ("\u{e72a}", "Forward"),
            Direction::Backward => ("\u{e72b}", "Backward"),
        };
        let reverse = action(ui, true, icon, "Reverse slideshow direction", "", false);
        reverse.ctx.accesskit_node_builder(reverse.id, |node| {
            node.set_description(direction);
        });
        if reverse.clicked() {
            self.slideshow.reverse();
        }
        let looping = self.slideshow.looping();
        let loop_control = ui
            .scope(|ui| {
                if !looping {
                    ui.multiply_opacity(0.35);
                }
                action(ui, true, "\u{e8ee}", "Toggle slideshow loop", "", false)
            })
            .inner;
        loop_control
            .ctx
            .accesskit_node_builder(loop_control.id, |node| {
                node.set_toggled(looping.into());
            });
        if loop_control.clicked() {
            self.slideshow.set_looping(!looping);
        }
        let current = self.slideshow.seconds();
        let intervals = focusview_slideshow::INTERVALS;
        let (trigger, interval) = ui
            .scope(|ui| {
                ui.spacing_mut().interact_size.y = 32.;
                ui.spacing_mut().button_padding.x = 12.;
                let inactive = &mut ui.visuals_mut().widgets.inactive;
                inactive.weak_bg_fill = Color32::from_gray(32);
                inactive.bg_fill = Color32::from_gray(32);
                inactive.bg_stroke = Stroke::new(1., DIVIDER);
                inactive.corner_radius = 4.into();
                crate::ui_chrome::choice_picker(
                    ui,
                    "Slideshow interval",
                    &format!("{current} sec"),
                    84.,
                    &intervals,
                    intervals
                        .iter()
                        .position(|seconds| *seconds == current)
                        .unwrap_or(1),
                    |seconds| format!("{seconds} sec"),
                )
            })
            .inner;
        if let Some(seconds) = interval.filter(|seconds| *seconds != current) {
            let _ = self.slideshow.set_seconds(seconds, Instant::now());
        }
        trigger.ctx.accesskit_node_builder(trigger.id, |node| {
            node.set_value(format!("{} seconds", self.slideshow.seconds()));
        });
        if action(ui, true, "\u{e711}", "Exit slideshow", "Escape", false).clicked() {
            self.stop_slideshow();
            self.global_message = "Slideshow stopped.".into();
        }
    }
}

#[cfg(test)]
#[path = "viewer_slideshow_tests.rs"]
mod lifecycle_tests;

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn viewer() -> (Viewer, egui::Context) {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let root = std::env::temp_dir().join("focusview-synthetic-slideshow-policy-only");
        viewer.nav.replace_folder(
            vec![
                root.join("slide1.png"),
                root.join("slide2.png"),
                root.join("slide3.png"),
            ],
            Some(0),
        );
        viewer.browser.commit(root, vec![], &viewer.nav.files);
        (viewer, ctx)
    }

    #[test]
    fn m9_visual_slideshow_skips_audio_and_refuses_audio_start() {
        let (mut viewer, ctx) = viewer();
        let root = std::env::temp_dir().join("focusview-synthetic-slideshow-policy-only");
        viewer.nav.replace_folder(
            ["01.jpg", "02.mp3", "03.jpg", "04.wav"]
                .map(|p| root.join(p))
                .to_vec(),
            Some(0),
        );
        viewer.browser.commit(root, vec![], &viewer.nav.files);
        let now = Instant::now();
        assert_eq!(viewer.slideshow_visual_indices(), vec![0, 2]);
        viewer.start_slideshow(now);
        assert!(viewer.slideshow.active());
        viewer.poll_slideshow(&ctx, now + Duration::from_secs(3));
        assert_eq!(viewer.nav.selected[0], Some(2));
        viewer.stop_slideshow();
        viewer.nav.selected[0] = Some(1);
        viewer.start_slideshow(now);
        assert!(!viewer.slideshow.active());
    }
    #[test]
    fn timer_follows_current_browser_order_and_busy_requests_are_not_superseded() {
        let (mut viewer, ctx) = viewer();
        let now = Instant::now();
        viewer.browser.descending = true;
        viewer.browser.query = "slide1".into();
        viewer.browser.rebuild_if_changed();
        assert_eq!(viewer.browser.explorer_indices(), [0]);
        viewer.start_slideshow(now);
        viewer.poll_slideshow(&ctx, now + Duration::from_secs(3));
        assert_eq!(viewer.nav.selected[0], Some(2));
        let generation = viewer.nav.generations[0];
        viewer.poll_slideshow(&ctx, now + Duration::from_secs(6));
        assert_eq!(viewer.nav.generations[0], generation);
        viewer.panes[0].loading = false;
        viewer.poll_slideshow(&ctx, now + Duration::from_secs(7));
        assert_eq!(viewer.nav.generations[0], generation);
        viewer.poll_slideshow(&ctx, now + Duration::from_secs(9));
        assert_eq!(viewer.nav.selected[0], Some(1));
    }
    #[test]
    fn compare_dialog_and_editor_entry_barriers_keep_the_timer_dormant() {
        let (mut viewer, _) = viewer();
        let now = Instant::now();
        viewer.nav.compare = true;
        viewer.start_slideshow(now);
        assert!(!viewer.slideshow.active());
        viewer.nav.compare = false;
        viewer.folder_loading = true;
        viewer.start_slideshow(now);
        assert!(!viewer.slideshow.active());
        viewer.folder_loading = false;
        viewer.start_slideshow(now);
        assert!(viewer.slideshow.active());
        viewer.toggle_compare();
        assert!(!viewer.slideshow.active());
    }
    #[test]
    fn slideshow_keys_work_with_button_focus_and_consume_the_key_once() {
        let (mut viewer, ctx) = viewer();
        viewer.start_slideshow(Instant::now());
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.button("Focused viewer control").request_focus();
        });
        output.textures_delta.clear();
        assert!(ctx.egui_wants_keyboard_input());
        for key in [Key::Space, Key::Escape] {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| {
                    assert!(viewer.slideshow_input(ui.ctx()));
                    assert!(!ui.ctx().input(|i| i.key_pressed(key)));
                },
            );
            output.textures_delta.clear();
            if key == Key::Space {
                assert!(viewer.slideshow.paused());
            } else {
                assert!(!viewer.slideshow.active());
            }
        }
    }
    #[test]
    fn all_slideshow_controls_render_inside_narrow_and_wide_scaled_viewports() {
        let (mut viewer, _) = viewer();
        viewer.start_slideshow(Instant::now());
        for scale in [1., 1.5, 2.] {
            for width in [600., 1050.] {
                let ctx = egui::Context::default();
                Viewer::set_theme(&ctx);
                ctx.enable_accesskit();
                ctx.set_pixels_per_point(scale);
                let owner =
                    Rect::from_min_size(Pos2::ZERO, egui::vec2(width / scale, 500. / scale));
                viewer.last_stage = Some(owner);
                let mut nodes = std::collections::HashMap::new();
                for time in [0., 1., 2., 3.] {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            time: Some(time),
                            screen_rect: Some(owner),
                            ..Default::default()
                        },
                        |ui| viewer.slideshow_bar(ui),
                    );
                    output.textures_delta.clear();
                    if let Some(tree) = output.platform_output.accesskit_update {
                        nodes.extend(tree.nodes);
                    }
                }
                for label in [
                    "Previous slide",
                    "Pause slideshow",
                    "Next slide",
                    "Reverse slideshow direction",
                    "Toggle slideshow loop",
                    "Slideshow interval",
                    "Exit slideshow",
                ] {
                    let node = nodes
                        .values()
                        .find(|node| node.label() == Some(label))
                        .unwrap_or_else(|| panic!("{label} missing at {scale}/{width}"));
                    let bounds = node.bounds().expect("control must have native bounds");
                    assert!(
                        bounds.x0 >= -1.
                            && bounds.y0 >= -1.
                            && bounds.x1 <= f64::from(owner.width()) + 1.
                            && bounds.y1 <= f64::from(owner.height()) + 1.,
                        "scale {scale}/width {width}: {label} outside owner at {bounds:?}"
                    );
                }
            }
        }
    }
}
