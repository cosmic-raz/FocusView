//! Keyboard scope and viewer navigation. Modal, menu and text focus owns its input.
use super::*;
use crate::viewer_shortcuts::{Clipboard, pressed};

const APPLICATION_SHORTCUTS: [(Key, Modifiers); 11] = [
    (Key::E, Modifiers::ALT),
    (Key::I, Modifiers::ALT),
    (Key::A, Modifiers::ALT),
    (
        Key::A,
        Modifiers {
            ctrl: true,
            ..Modifiers::ALT
        },
    ),
    (Key::L, Modifiers::ALT),
    (Key::T, Modifiers::ALT),
    (Key::F11, Modifiers::NONE),
    (Key::O, Modifiers::CTRL),
    (Key::P, Modifiers::CTRL),
    (Key::F1, Modifiers::NONE),
    (Key::F, Modifiers::CTRL),
];

fn key(input: &egui::InputState, key: Key, modifiers: Modifiers) -> bool {
    pressed(&input.events, key, modifiers)
}

fn resize_grip_owns_arrows(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.memory(|memory| memory.has_focus(id))
        && ctx.input(|input| {
            !input.modifiers.any()
                && [Key::ArrowLeft, Key::ArrowRight]
                    .into_iter()
                    .any(|key| input.key_pressed(key) || input.key_down(key))
        })
}

#[derive(Clone, Copy, Default)]
struct PointerDrag {
    generation: Option<u64>,
    start: Pos2,
    last: Pos2,
    moved: bool,
}

impl Viewer {
    pub(super) fn stage_pan_delta(
        &self,
        response: &egui::Response,
        pane: Pane,
    ) -> Option<egui::Vec2> {
        self.primary_drag_delta(response, Some(self.nav.generations[pane.index()]))
    }

    pub(super) fn primary_drag_delta(
        &self,
        response: &egui::Response,
        generation: Option<u64>,
    ) -> Option<egui::Vec2> {
        let ctx = &response.ctx;
        let key = response.id.with("primary-drag");
        let (pressed, released, position, held, cancelled) = ctx.input(|input| {
            let mut pressed = None;
            let mut released = None;
            for event in &input.raw.events {
                if let egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: down,
                    ..
                } = *event
                {
                    if down {
                        pressed = Some(pos);
                        released = None;
                    } else {
                        released = Some(pos);
                    }
                }
            }
            (
                pressed,
                released,
                input.pointer.latest_pos(),
                input.pointer.primary_down(),
                input.key_pressed(Key::Escape),
            )
        });
        let saved = ctx.data_mut(|data| data.remove_temp::<PointerDrag>(key));
        if !held && released.is_none() {
            return response
                .dragged_by(egui::PointerButton::Primary)
                .then(|| response.drag_delta());
        }
        if cancelled
            || !response.enabled()
            || self.viewer_dialog_blocked(ctx)
            || egui::Popup::is_any_open(ctx)
        {
            return None;
        }
        let transform = ctx.layer_transform_from_global(response.layer_id);
        let local = |point| transform.map_or(point, |transform| transform * point);
        let mut pan = if let Some(start) = pressed {
            if ctx.layer_id_at(start) != Some(response.layer_id)
                || !response.interact_rect.contains(local(start))
            {
                return None;
            }
            PointerDrag {
                generation,
                start,
                last: start,
                moved: false,
            }
        } else {
            saved.filter(|pan| pan.generation == generation)?
        };
        // Position differences begin at the press and include the release.
        // The frame's pointer delta can include movement before the press,
        // and egui stops reporting its drag delta on the release frame.
        let point = released.or(position)?;
        let threshold = ctx.options(|options| options.input_options.max_click_dist);
        pan.moved |= point.distance_sq(pan.start) > threshold * threshold;
        let delta = pan.moved.then(|| local(point) - local(pan.last));
        if pan.moved {
            pan.last = point;
        }
        if held {
            ctx.data_mut(|data| data.insert_temp(key, pan));
        }
        delta.filter(|delta| *delta != egui::Vec2::ZERO)
    }

    pub(super) fn resized_panel_width(
        &self,
        grip: egui::Response,
        width: f32,
        bounds: std::ops::RangeInclusive<f32>,
        grow_direction: f32,
        name: &str,
    ) -> Option<f32> {
        let cursor_at_min = if grow_direction > 0. {
            egui::CursorIcon::ResizeEast
        } else {
            egui::CursorIcon::ResizeWest
        };
        let cursor_at_max = if grow_direction > 0. {
            egui::CursorIcon::ResizeWest
        } else {
            egui::CursorIcon::ResizeEast
        };
        let grip = crate::ui_accessibility::focus_visible(grip).on_hover_and_drag_cursor(
            if width <= *bounds.start() {
                cursor_at_min
            } else if width >= *bounds.end() {
                cursor_at_max
            } else {
                egui::CursorIcon::ResizeHorizontal
            },
        );
        grip.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Other, grip.enabled(), name)
        });
        let ctx = &grip.ctx;
        ctx.accesskit_node_builder(grip.id, |node| {
            node.set_role(egui::accesskit::Role::Splitter);
            node.set_description("Use Left and Right Arrow keys to resize");
        });
        if grip.clicked() {
            grip.request_focus();
        }
        let mut delta = self
            .primary_drag_delta(&grip, None)
            .map_or(0., |delta| delta.x);
        if grip.enabled() && grip.has_focus() {
            ctx.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    grip.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                );
            });
            if !self.viewer_dialog_blocked(ctx) && !egui::Popup::is_any_open(ctx) {
                delta += ctx.input_mut(|input| {
                    if input.modifiers.any() {
                        return 0.;
                    }
                    let left = input.consume_key(Modifiers::NONE, Key::ArrowLeft);
                    let right = input.consume_key(Modifiers::NONE, Key::ArrowRight);
                    (i32::from(right) - i32::from(left)) as f32 * 16.
                });
            }
        }
        if delta == 0. || bounds.start() >= bounds.end() {
            return None;
        }
        let resized = (width + delta * grow_direction).clamp(*bounds.start(), *bounds.end());
        ctx.request_repaint();
        Some(resized)
    }

    pub(super) fn viewer_keyboard_blocked(&self, ctx: &egui::Context) -> bool {
        self.viewer_non_popup_blocked(ctx) || egui::Popup::is_any_open(ctx)
    }
    fn viewer_non_popup_blocked(&self, ctx: &egui::Context) -> bool {
        self.viewer_dialog_blocked(ctx)
            || (self.agent.visible && !ctx.memory(|m| m.has_focus(self.image_stage_focus_id())))
            || self.library.visible
            || self.analysis.visible
    }
    fn viewport_unfocused(&self, ctx: &egui::Context) -> bool {
        if ctx.input(|i| i.viewport().focused != Some(false)) {
            return false;
        }
        // On Windows, showing/focusing our HWND from tray can leave `egui`'s cached
        // `viewport().focused` stale at `Some(false)` even when Windows already gave
        // our main HWND foreground keyboard focus.
        #[cfg(windows)]
        if self
            .main_hwnd
            .is_some_and(crate::quicklook::is_window_foreground)
        {
            return false;
        }
        true
    }
    pub(super) fn viewer_dialog_blocked(&self, ctx: &egui::Context) -> bool {
        if self.close_intent.requested()
            || self.viewer_export_pending()
            || self.settings_window.visible
            || self.shortcut_reference.visible
            || self.external.visible()
            || self.associations.visible
            || self.agent.settings_visible
            || self.agent.consent_open()
            || self.background.visible
            || self.upscale.visible
            || self.erase.visible
            || self.models.visible
            || self.semantic.visible
            || self.file_dialog.is_some()
            || self.canvas.picker_open()
            || self.library.modal_open()
            || self.library_jobs.modal()
            || self.handoffs.modal()
            || self.viewport_unfocused(ctx)
        {
            return true;
        }
        #[cfg(windows)]
        if self.media_close_at.is_some() || self.metadata_modal() {
            return true;
        }
        false
    }

    /// Handles QuickView-specific `Space`, `Esc`, and `Enter` directly from `egui` events
    /// before `video_keys` / `input`. On Windows, `winit` Raw Input causes the OS to route
    /// keyboard events for our own foreground window directly here instead of our same-process
    /// `WH_KEYBOARD_LL` hook, so handling both Tap and Hold Space release here ensures instant
    /// dismissal in all modes.
    pub(super) fn handle_quickview_keys(&mut self, ctx: &egui::Context) -> bool {
        if !self.quicklook_preview
            || self.viewer_keyboard_blocked(ctx)
            || egui::Popup::is_any_open(ctx)
            || ctx.text_edit_focused()
        {
            return false;
        }
        let pane_idx = self.nav.active.index();
        #[cfg(windows)]
        let active_is_media = self.videos[pane_idx].is_some()
            || self
                .nav
                .selected_path(self.nav.active)
                .is_some_and(|p| crate::m5_formats::playback(p))
            || self
                .opening
                .as_ref()
                .is_some_and(|o| crate::m5_formats::playback(&o.requested_path));
        #[cfg(not(windows))]
        let active_is_media = false;
        let hold_mode = self.preferences.quickview_hold_space;

        enum Action {
            None,
            Dismiss { from_space_down: bool },
            Promote,
        }

        let action = ctx.input_mut(|i| {
            if key(i, Key::Escape, Modifiers::NONE) {
                return Action::Dismiss {
                    from_space_down: false,
                };
            }
            if key(i, Key::Enter, Modifiers::NONE) {
                return Action::Promote;
            }
            if hold_mode {
                let mut space_released = false;
                i.events.retain(|ev| match *ev {
                    egui::Event::Key {
                        key: Key::Space,
                        pressed: false,
                        ..
                    } => {
                        space_released = true;
                        false
                    }
                    // Strip Space keydown autorepeat while holding Space so video does not
                    // toggle play/pause while the user holds Space to preview.
                    egui::Event::Key {
                        key: Key::Space,
                        pressed: true,
                        ..
                    } => false,
                    _ => true,
                });
                if space_released {
                    return Action::Dismiss {
                        from_space_down: false,
                    };
                }
            } else if !active_is_media && key(i, Key::Space, Modifiers::NONE) {
                return Action::Dismiss {
                    from_space_down: true,
                };
            }
            Action::None
        });

        match action {
            Action::Dismiss { from_space_down } => {
                if from_space_down {
                    self.quicklook.swallow_next_space_up();
                }
                self.held_navigation.reset();
                self.hide_to_tray(ctx);
                true
            }
            Action::Promote => {
                self.held_navigation.reset();
                self.promote_quicklook_to_app(ctx);
                true
            }
            Action::None => false,
        }
    }
    pub(super) fn editor_shortcuts(&mut self, ctx: &egui::Context) {
        let Some(editor) = &self.editor else { return };
        if editor.viewer_export()
            || editor.tools_blocked()
            || self.viewer_dialog_blocked(ctx)
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        if !self.application_shortcut(ctx)
            && (!self.agent.visible
                || ctx.memory(|m| m.has_focus(egui::Id::new(crate::edit_ui::CANVAS_ID))))
            && !ctx.text_edit_focused()
            && ctx.input(|i| key(i, Key::S, Modifiers::NONE))
        {
            self.component_action(
                "filmstrip.toggle",
                focusview_components::actions::Source::Keyboard,
            );
        }
    }

    pub(super) fn explorer_has_focus(&self, ctx: &egui::Context) -> bool {
        self.explorer
            && (browser_ui::text_has_focus(ctx)
                || ctx
                    .memory(|m| m.focused())
                    .and_then(|id| ctx.read_response(id))
                    .is_some_and(|widget| {
                        self.browser
                            .explorer_bounds
                            .is_some_and(|rect| rect.contains(widget.rect.center()))
                    }))
    }

    fn application_shortcut(&mut self, ctx: &egui::Context) -> bool {
        use focusview_components::catalog;
        if self.viewer_dialog_blocked(ctx) || egui::Popup::is_any_open(ctx) {
            return false;
        }
        let shortcut = ctx.input_mut(|i| {
            // egui-winit emits a Text event immediately after printable key presses.
            // Drop the matching text even on repeat so a held shortcut cannot type.
            let mut preceding_alt_key: Option<Key> = None;
            i.events.retain(|event| {
                let preceding_key = preceding_alt_key.take();
                match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.matches_exact(Modifiers::ALT)
                        && APPLICATION_SHORTCUTS.contains(&(*key, Modifiers::ALT)) =>
                    {
                        preceding_alt_key = Some(*key);
                        true
                    }
                    egui::Event::Text(text) => {
                        !preceding_key.is_some_and(|key| text.eq_ignore_ascii_case(key.name()))
                    }
                    _ => true,
                }
            });
            APPLICATION_SHORTCUTS
                .into_iter()
                .find_map(|(button, modifiers)| key(i, button, modifiers).then_some(button))
        });
        match shortcut {
            Some(Key::E) => {
                if self.component_access(catalog::EXPLORER) {
                    self.explorer = !self.explorer;
                }
            }
            Some(Key::I) => self.toggle_info(),
            Some(Key::A) => {
                if self.component_access(catalog::AGENT) {
                    self.toggle_agent();
                }
            }
            Some(Key::L) if self.editor.is_none() => {
                self.request_workspace(ctx, workspace::Workspace::Library)
            }
            Some(Key::T) if self.editor.is_none() => {
                self.request_workspace(ctx, workspace::Workspace::Analysis)
            }
            Some(Key::F11) => self.toggle_fullscreen(ctx),
            Some(Key::O) => self.pick_file(),
            Some(Key::P) => {
                if self.handoff_ready() {
                    self.request_handoff(ctx, focusview_external_apps::Handoff::Print);
                }
            }
            Some(Key::F1) => self.shortcut_reference.open(ctx),
            Some(Key::F) if self.library.visible => self.library.focus_search(ctx),
            Some(Key::F)
                if self.explorer_has_focus(ctx)
                    && !self.agent.visible
                    && !self.analysis.visible =>
            {
                ctx.memory_mut(|memory| memory.request_focus(browser_ui::filter_id()));
            }
            _ => return false,
        }
        true
    }
    fn browse_shortcuts(&mut self, ctx: &egui::Context, refresh_enabled: bool) {
        if self.folder_loading || !self.explorer_has_focus(ctx) {
            return;
        }
        let (back, forward, parent, refresh) = ctx.input(|i| {
            (
                key(i, Key::ArrowLeft, Modifiers::ALT),
                key(i, Key::ArrowRight, Modifiers::ALT),
                key(i, Key::ArrowUp, Modifiers::ALT),
                refresh_enabled && key(i, Key::F5, Modifiers::NONE),
            )
        });
        if back && let Some((index, path)) = self.browser.history.back() {
            self.browse_action(BrowserAction::History(index, path));
        }
        if forward && let Some((index, path)) = self.browser.history.forward() {
            self.browse_action(BrowserAction::History(index, path));
        }
        if parent
            && let Some(path) = self
                .browser
                .directory
                .as_ref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf)
        {
            self.open_target(&path);
        }
        if refresh {
            self.browse_action(BrowserAction::Refresh);
        }
    }
    pub(super) fn input(&mut self, ctx: &egui::Context) {
        let available = !self.viewer_keyboard_blocked(ctx)
            && !browser_ui::text_has_focus(ctx)
            && !ctx.text_edit_focused();
        let clipboard = ctx.input(|i| self.shortcuts.observe(&i.events, available));
        // Give the focused Wipe control first access to horizontal arrows.
        if egui::Popup::is_any_open(ctx)
            && !self.viewer_non_popup_blocked(ctx)
            && crate::ui_accessibility::wipe_owns_arrows(ctx, &self.nav)
        {
            crate::ui_accessibility::wipe_input(ctx, &mut self.nav);
            self.held_navigation.reset();
            return;
        }
        if self.application_shortcut(ctx) {
            self.held_navigation.reset();
            return;
        }
        if !self.viewer_dialog_blocked(ctx)
            && !egui::Popup::is_any_open(ctx)
            && self.optional_workspace_shortcut(ctx)
        {
            self.held_navigation.reset();
            return;
        }
        if self.viewer_keyboard_blocked(ctx) {
            self.held_navigation.reset();
            return;
        }
        // egui surrenders focus before delivering an Escape frame. The
        // address edit remains open until its own cancel route runs.
        if self.explorer
            && self.browser.address_open
            && ctx.input(|i| key(i, Key::Escape, Modifiers::NONE))
        {
            self.browser.cancel_address_edit();
            self.held_navigation.reset();
            return;
        }
        // Ctrl+L must work even when the filter or address already owns focus.
        if self.explorer_has_focus(ctx) && ctx.input(|i| key(i, Key::L, Modifiers::CTRL)) {
            if !self.component_access(focusview_components::catalog::EXPLORER) {
                return;
            }
            self.browser.focus_path = true;
            self.held_navigation.reset();
            return;
        }
        self.browser.editing = browser_ui::text_has_focus(ctx);
        if self.browser.editing {
            self.browse_shortcuts(ctx, false);
            if ctx.input(|i| key(i, Key::Escape, Modifiers::NONE)) {
                ctx.memory_mut(|m| {
                    m.surrender_focus(browser_ui::address_id());
                    m.surrender_focus(browser_ui::filter_id());
                });
                self.browser.editing = false;
            }
            self.held_navigation.reset();
            return;
        }
        if ctx.text_edit_focused() {
            self.held_navigation.reset();
            return;
        }
        #[cfg(windows)]
        if ctx.input(|i| key(i, Key::F5, Modifiers::NONE)) && self.retry_failed_media() {
            self.held_navigation.reset();
            return;
        }
        if self.slideshow_input(ctx) {
            self.held_navigation.reset();
            return;
        }
        if crate::ui_accessibility::wipe_input(ctx, &mut self.nav)
            || crate::ui_accessibility::wipe_owns_arrows(ctx, &self.nav)
            || (self.info && resize_grip_owns_arrows(ctx, super::info_ui::resize_grip_id()))
            || (self.explorer && resize_grip_owns_arrows(ctx, browser_ui::explorer_resize_id()))
        {
            self.held_navigation.reset();
            return;
        }
        if ctx.input(|i| key(i, Key::Escape, Modifiers::NONE)) {
            self.held_navigation.reset();
            if self.quicklook_preview {
                self.hide_to_tray(ctx);
            } else if self.fullscreen {
                self.toggle_fullscreen(ctx);
            } else if !self.nav.files.is_empty()
                || self.folder_loading
                || self.panes[0].loading
                || !self.panes[0].message.is_empty()
            {
                let id = self.image_stage_focus_id();
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            return;
        }
        if self.quicklook_preview {
            let pane_idx = self.nav.active.index();
            #[cfg(windows)]
            let active_is_media = self.videos[pane_idx].is_some();
            #[cfg(not(windows))]
            let active_is_media = false;
            if !active_is_media && ctx.input(|i| key(i, Key::Space, Modifiers::NONE)) {
                self.held_navigation.reset();
                self.hide_to_tray(ctx);
                return;
            }
            if ctx.input(|i| key(i, Key::Enter, Modifiers::NONE)) {
                self.held_navigation.reset();
                self.promote_quicklook_to_app(ctx);
                return;
            }
        }

        use crate::file_actions::FileCommand as FC;
        let export = ctx.input(|i| {
            if key(i, Key::S, Modifiers::CTRL) {
                Some(crate::edit_ui::ExportCommand::SaveCopy)
            } else if key(i, Key::S, Modifiers::CTRL | Modifiers::SHIFT) {
                Some(crate::edit_ui::ExportCommand::Copy)
            } else {
                None
            }
        });
        if let Some(command) = export {
            self.held_navigation.reset();
            self.request_native_export(ctx, command);
            return;
        }
        if ctx.input(|i| key(i, Key::E, Modifiers::CTRL)) {
            self.held_navigation.reset();
            self.start_editor(ctx);
            return;
        }
        let focused_file = self
            .browser
            .focused_file
            .as_ref()
            .filter(|(id, _)| ctx.memory(|m| m.has_focus(*id)))
            .map(|(_, p)| p.clone());
        let pane = self.nav.active.index();
        let still_stage = self.animations[pane].is_none() && !self.slideshow.active();
        #[cfg(windows)]
        let still_stage = still_stage && self.videos[pane].is_none();
        let viewer_scope = focused_file.is_none() && still_stage;
        if still_stage
            && self.panes[pane].presented.is_some()
            && ctx.input(|i| key(i, Key::B, Modifiers::NONE))
        {
            self.canvas.cycle(ctx);
        }
        if viewer_scope
            && ctx.input(|i| key(i, Key::R, Modifiers::NONE) || key(i, Key::R, Modifiers::CTRL))
        {
            self.change_orientation(orientation::Change::Rotate);
            self.held_navigation.reset();
            return;
        }
        let explorer_focus = self.explorer_has_focus(ctx);
        let shift_delete = if explorer_focus {
            FC::Recycle
        } else {
            FC::PermanentDelete
        };
        let file_command = clipboard
                .map(|command| match command {
                    Clipboard::Copy => {
                        if focused_file.is_some() {
                            FC::CopyFile
                        } else {
                            FC::CopyImage
                        }
                    }
                    Clipboard::CopyPath => FC::CopyPath,
                    Clipboard::Cut => FC::CutFile,
                    Clipboard::ShiftDelete => shift_delete,
                    Clipboard::Paste => FC::Paste,
                })
                .or_else(|| {
                    ctx.input(|i| {
                        if key(i, Key::F2, Modifiers::NONE) {
                            Some(FC::Rename)
                        } else if key(i, Key::Delete, Modifiers::NONE) {
                            Some(FC::Recycle)
                        } else if key(i, Key::Delete, Modifiers::SHIFT) {
                            Some(shift_delete)
                        } else if key(i, Key::D, Modifiers::CTRL) {
                            Some(FC::Favorite)
                        } else if key(i, Key::N, Modifiers::CTRL | Modifiers::SHIFT) {
                            Some(FC::NewFolder)
                        } else {
                            None
                        }
                    })
                });
        if let Some(command) = file_command {
            let target = if matches!(command, FC::Paste | FC::NewFolder) {
                None
            } else {
                focused_file
            };
            self.file_command(command, target);
            return;
        }
        let slider_owns_arrows = {
            #[cfg(windows)]
            {
                motion::focused_slider_owns_arrows(ctx)
            }
            #[cfg(not(windows))]
            {
                false
            }
        };
        if still_stage
            && !slider_owns_arrows
            && let Some(nudge) = ctx.input(crate::viewer_shortcuts::pan_nudge)
        {
            self.held_navigation.reset();
            if let (Some(source), Some(bounds)) = (
                self.panes[pane]
                    .presented
                    .as_ref()
                    .map(|image| self.displayed_size(image)),
                self.active_stage_rect(ctx),
            ) {
                let ppp = ctx.pixels_per_point();
                let smooth_at =
                    (self.smooth_zoom_enabled() && nudge.smooth).then(|| ctx.input(|i| i.time));
                let view = &mut self.panes[pane].view;
                let scale =
                    view.display_size(source, bounds, ppp).x * ppp / source[0].max(1) as f32;
                view.keyboard_pan(nudge.delta * scale, source, bounds, ppp, smooth_at);
                ctx.request_repaint();
                self.sync_view();
            }
            return;
        }
        self.browse_shortcuts(ctx, true);
        let component_shortcut = ctx.input(|i| crate::components_ui::shortcut(&i.events));
        let (
            fit,
            actual,
            fullscreen,
            explorer,
            filmstrip,
            info,
            compare,
            link,
            wipe,
            switch_pane,
            zoom_factor,
        ) = ctx.input(|i| {
            (
                component_shortcut == Some("viewer.fit"),
                component_shortcut == Some("viewer.actual-size"),
                key(i, Key::F, Modifiers::NONE),
                key(i, Key::E, Modifiers::NONE),
                component_shortcut == Some("filmstrip.toggle"),
                key(i, Key::I, Modifiers::NONE),
                key(i, Key::C, Modifiers::NONE),
                key(i, Key::L, Modifiers::NONE),
                key(i, Key::W, Modifiers::NONE),
                key(i, Key::Tab, Modifiers::CTRL),
                crate::viewer_shortcuts::zoom_factor(&i.events),
            )
        });
        // Key-down is owned by the app rather than Windows auto-repeat.
        // key_pressed also accepts a very quick key-down/up pair in one frame.
        let media_arrows_seek_active = {
            #[cfg(windows)]
            {
                self.preferences.media_arrows_seek && self.videos[pane].is_some() && !explorer_focus
            }
            #[cfg(not(windows))]
            {
                false
            }
        };
        let direction = ctx.input(|i| {
            if media_arrows_seek_active
                || slider_owns_arrows
                || i.modifiers.any()
                || (still_stage && i.key_down(Key::Space))
            {
                None
            } else {
                let right = i.key_down(Key::ArrowRight) || key(i, Key::ArrowRight, Modifiers::NONE);
                let left = i.key_down(Key::ArrowLeft) || key(i, Key::ArrowLeft, Modifiers::NONE);
                match (left, right) {
                    (true, false) => Some(-1),
                    (false, true) => Some(1),
                    _ => None,
                }
            }
        });
        let now = Instant::now();
        if self.folder_loading {
            self.held_navigation.reset();
            if let Some(direction) = direction
                && let Some(opening) = &mut self.opening
                && opening.deferred_arrow.is_none()
                && ctx.input(|i| {
                    key(
                        i,
                        if direction < 0 {
                            Key::ArrowLeft
                        } else {
                            Key::ArrowRight
                        },
                        Modifiers::NONE,
                    )
                })
            {
                opening.deferred_arrow = Some(direction);
                self.diagnostics.startup_arrow(direction, false);
            }
        } else {
            let raster_ready = self.held_raster_ready(self.nav.active);
            if let Some(step) = self.held_navigation.advance(direction, now, raster_ready) {
                self.move_active(step);
            }
            if let Some(delay) = self
                .held_navigation
                .next_repaint_delay(now, self.held_raster_ready(self.nav.active))
            {
                ctx.request_repaint_after(delay);
            }
        }
        if fit {
            self.component_action(
                "viewer.fit",
                focusview_components::actions::Source::Keyboard,
            );
        }
        if actual {
            self.component_action(
                "viewer.actual-size",
                focusview_components::actions::Source::Keyboard,
            );
        }
        if fullscreen {
            self.toggle_fullscreen(ctx);
        }
        if explorer && self.component_access(focusview_components::catalog::EXPLORER) {
            self.explorer = !self.explorer;
        }
        if filmstrip {
            self.component_action(
                "filmstrip.toggle",
                focusview_components::actions::Source::Keyboard,
            );
        }
        if info {
            self.toggle_info();
        }
        if ctx.input(|i| key(i, Key::P, Modifiers::NONE)) {
            self.toggle_color_picker();
        }
        if ctx.input(|i| key(i, Key::H, Modifiers::NONE)) {
            self.preferences.histogram = !self.preferences.histogram;
        }
        if compare {
            self.toggle_compare();
        }
        if link {
            self.toggle_link();
        }
        if wipe {
            self.toggle_wipe();
        }
        if switch_pane {
            self.nav.switch_active();
            self.held_navigation.reset();
        }
        if let Some(factor) = zoom_factor
            && let Some(image) = &self.panes[pane].presented
            && let Some(bounds) = self.active_stage_rect(ctx)
        {
            let factor = self.panes[pane].view.keyboard_zoom_factor(
                factor,
                self.displayed_size(image),
                bounds,
                ctx.pixels_per_point(),
            );
            self.zoom_active(ctx, factor, None, Some(bounds));
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        #[cfg(windows)]
        if self.try_route_dropped_subtitles(ctx, &dropped) {
            return;
        }
        if let Some(path) = dropped.first() {
            self.open_target(path);
        }
    }

    fn optional_workspace_shortcut(&mut self, ctx: &egui::Context) -> bool {
        if self.library.visible && ctx.input(|i| key(i, Key::F5, Modifiers::NONE)) {
            self.library.refresh_current_query();
            return true;
        }
        if ctx.text_edit_focused() || !ctx.input(|i| key(i, Key::Escape, Modifiers::NONE)) {
            return false;
        }
        if self.library.visible {
            self.library.toggle();
        } else if self.analysis.visible {
            self.analysis.toggle();
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_zoom_and_pan_use_the_active_pane_and_respect_input_ownership() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let paths = ["primary.png", "compare.png"].map(PathBuf::from);
        viewer.nav.replace_folder(paths.to_vec(), Some(0));
        viewer.nav.compare = true;
        viewer.nav.selected[1] = Some(1);
        viewer.nav.active = Pane::Compare;
        let stamp =
            decoder::SourceStamp::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
                .unwrap();
        let frame = Arc::new(decoder::DecodedFrame {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
            original_width: 1800,
            original_height: 1200,
            file_bytes: 0,
            stamp,
            backend: decoder::DecodeBackend::Portable,
            description: String::new(),
            editor_safe: false,
        });
        for (pane, path) in paths.into_iter().enumerate() {
            viewer.panes[pane].presented = Some(presentation(&ctx, path, 0, pane, &frame, false));
            viewer.panes[pane].view.actual();
        }
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
        viewer.last_stage = Some(screen);
        let key = |key, pressed, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        let tap = |button, modifiers| [key(button, true, modifiers), key(button, false, modifiers)];
        let frame = |viewer: &mut Viewer, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| viewer.input(ui.ctx()),
            );
            out.textures_delta.clear();
        };
        use crate::geometry::Zoom;
        frame(&mut viewer, tap(Key::ArrowUp, Modifiers::NONE).to_vec());
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.25));
        assert_eq!(viewer.panes[0].view.zoom, Zoom::Pixels(1.0));

        frame(&mut viewer, tap(Key::ArrowDown, Modifiers::NONE).to_vec());
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.0));
        frame(&mut viewer, tap(Key::ArrowRight, Modifiers::SHIFT).to_vec());
        assert_eq!(viewer.panes[1].view.pan, vec2(-120., 0.));

        frame(&mut viewer, vec![key(Key::Space, true, Modifiers::NONE)]);
        let mut events = tap(Key::ArrowDown, Modifiers::NONE).to_vec();
        events.push(key(Key::Space, false, Modifiers::NONE));
        frame(&mut viewer, events);
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.0));
        assert_eq!(viewer.panes[1].view.pan, vec2(-120., -60.));
        assert_eq!(viewer.nav.selected, [Some(0), Some(1)]);

        let thumbnail = egui::Id::new("zoom-test-thumbnail");
        viewer.browser.focused_file = Some((thumbnail, viewer.nav.files[1].clone()));
        ctx.memory_mut(|memory| memory.request_focus(thumbnail));
        let mut events = tap(Key::Plus, Modifiers::NONE).to_vec();
        events.extend(tap(Key::ArrowDown, Modifiers::NONE));
        frame(&mut viewer, events);
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.0));
        frame(&mut viewer, tap(Key::ArrowUp, Modifiers::NONE).to_vec());
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.25));
        frame(&mut viewer, tap(Key::Minus, Modifiers::NONE).to_vec());
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.0));
        let pan = viewer.panes[1].view.pan;

        viewer.settings_window.visible = true;
        frame(&mut viewer, tap(Key::ArrowUp, Modifiers::NONE).to_vec());
        frame(&mut viewer, tap(Key::ArrowLeft, Modifiers::SHIFT).to_vec());
        assert_eq!(viewer.panes[1].view.zoom, Zoom::Pixels(1.0));
        assert_eq!(viewer.panes[1].view.pan, pan);
    }

    #[test]
    fn stage_pan_uses_press_and_release_positions_across_frame_boundaries() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800., 500.));
        let frame = |events| {
            let mut delta = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let stage = ui.interact(
                        ui.max_rect(),
                        egui::Id::new("test-pan-stage"),
                        Sense::click_and_drag(),
                    );
                    delta = viewer.stage_pan_delta(&stage, Pane::Primary);
                    egui::Area::new(egui::Id::new("test-pan-overlay"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(pos2(20., 20.))
                        .show(ui.ctx(), |ui| ui.allocate_space(vec2(100., 100.)));
                },
            );
            output.textures_delta.clear();
            delta
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let gesture = |start, end| {
            vec![
                egui::Event::PointerMoved(start),
                button(start, true),
                egui::Event::PointerMoved(end),
                button(end, false),
            ]
        };
        frame(vec![]);
        frame(vec![]);
        assert_eq!(
            frame(gesture(pos2(360., 250.), pos2(480., 280.))),
            Some(vec2(120., 30.))
        );
        assert_eq!(frame(gesture(pos2(360., 250.), pos2(362., 252.))), None);
        assert_eq!(frame(gesture(pos2(60., 60.), pos2(230., 240.))), None);

        let start = pos2(360., 250.);
        let middle = pos2(420., 265.);
        let end = pos2(480., 280.);
        assert_eq!(frame(vec![egui::Event::PointerMoved(end)]), None);
        assert_eq!(
            frame(vec![egui::Event::PointerMoved(start), button(start, true)]),
            None
        );
        assert_eq!(
            frame(vec![egui::Event::PointerMoved(end), button(end, false)]),
            Some(vec2(120., 30.))
        );

        assert_eq!(
            frame(vec![egui::Event::PointerMoved(start), button(start, true)]),
            None
        );
        assert_eq!(
            frame(vec![egui::Event::PointerMoved(middle)]),
            Some(vec2(60., 15.))
        );
        assert_eq!(
            frame(vec![egui::Event::PointerMoved(end), button(end, false)]),
            Some(vec2(60., 15.))
        );
    }
}
