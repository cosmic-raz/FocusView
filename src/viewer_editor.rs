//! Viewer composition for retained editor ownership and accepted leave events.
use super::*;
impl Viewer {
    pub(super) fn request_native_export(
        &mut self,
        ctx: &egui::Context,
        command: crate::edit_ui::ExportCommand,
    ) {
        if self.editor.is_none() {
            let Some(path) = self.editor_source_path() else {
                return;
            };
            self.held_navigation.reset();
            self.stop_slideshow();
            #[cfg(windows)]
            self.suspend_media_for_modal_or_editor();
            let orientation = self.orientation.confirmed.get(&path);
            self.editor = Some(crate::edit_ui::EditorScreen::for_viewer_export(
                ctx,
                path,
                orientation,
            ));
        }
        if let Some(editor) = &mut self.editor {
            editor.queue_native_export(command);
            ctx.request_repaint();
        }
    }

    pub(super) fn viewer_export_pending(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(crate::edit_ui::EditorScreen::viewer_export)
    }

    pub(super) fn show_viewer_export(&mut self, ctx: &egui::Context) -> bool {
        let Some(editor) = self.editor.as_mut().filter(|editor| editor.viewer_export()) else {
            return false;
        };
        let event = editor.viewer_export_ui(ctx);
        let accepted = editor.quit_accepted();
        let quit = self.apply_editor_event(ctx, event);
        self.finish_close(ctx, true, accepted || quit);
        true
    }

    pub(super) fn show_editor(&mut self, ui: &mut Ui) -> bool {
        if self.editor.is_none() || self.viewer_export_pending() {
            return false;
        }
        let ctx = ui.ctx().clone();
        let smooth_zoom = self.smooth_zoom_enabled();
        if let Some(editor) = &mut self.editor {
            editor.smooth_zoom = smooth_zoom;
        }
        let disabled_alpha = ui.visuals().disabled_alpha;
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.leave_review_visible())
        {
            // The leave dialog supplies the backdrop. Disabled editor controls
            // and canvas stay at their original opacity beneath that backdrop.
            ui.visuals_mut().disabled_alpha = 1.;
        }
        if let Some(changes) = self.monitor.take_ready() {
            if let Some(editor) = self.editor.as_mut()
                && changes.affects(&editor.source_path)
            {
                editor.external_change = true;
            }
            self.queue_changes(changes);
        }
        // Filmstrip stays full-width below the contextual editor. All selections
        // route through request/open guards before changing a retained draft.
        self.thumbnails
            .begin_frame(&ctx, self.explorer || self.filmstrip);
        self.filmstrip_panel(ui);
        if self.panes[self.nav.active.index()].loading {
            // Editor navigation also requests a viewer preview. Let its result
            // reach the canvas while the independent edit source is prepared.
            self.poll_decoder(&ctx);
        }
        let selected = self.nav.selected[self.nav.active.index()];
        let neighbors = [-1isize, 1].map(|delta| {
            self.browser
                .adjacent(selected, delta)
                .and_then(|index| self.nav.files.get(index))
                .cloned()
        });
        let keyboard_available = !self.viewer_dialog_blocked(&ctx)
            && (!self.agent.visible
                || ctx.memory(|m| m.has_focus(egui::Id::new(crate::edit_ui::CANVAS_ID))));
        let frame = self.editor.as_mut().expect("editor present").begin_ui(
            ui,
            neighbors,
            keyboard_available,
        );
        if matches!(frame, crate::edit_ui::EditorFrame::Canvas { .. }) {
            let blocked = self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.tools_blocked())
                || self.handoffs.modal()
                || self.agent.consent_open()
                || self.settings_window.visible;
            if blocked {
                let opacity = ui.opacity();
                ui.disable();
                if self
                    .editor
                    .as_ref()
                    .is_some_and(|editor| editor.generating_pixels())
                {
                    // The edit remains visible at full opacity during local inference.
                    // Controls keep their disabled input state while the worker owns it.
                    ui.set_opacity(opacity);
                }
            }
            self.explorer_panel(ui);
            self.info_panel(ui);
            self.show_agent_dock(ui);
        }
        let source = &self.editor.as_ref().expect("editor retained").source_path;
        let pane = &self.panes[self.nav.active.index()];
        let entry_preview = pane
            .provisional
            .as_ref()
            .map(|preview| &preview.image)
            .into_iter()
            .chain(pane.presented.as_ref())
            .find(|image| crate::live_folder::same_path(&image.path, source))
            .map(|image| crate::edit_ui::EntryPreview {
                texture: image.texture.id(),
                source_size: image.source_size,
                orientation: self.orientation.confirmed.get(source),
            });
        let event =
            self.editor
                .as_mut()
                .expect("editor retained")
                .finish_ui(ui, frame, entry_preview);
        if let Some(editor) = &self.editor {
            self.last_stage = editor.canvas_bounds();
        }
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| !editor.tools_blocked())
            && !self.handoffs.modal()
            && !self.agent.consent_open()
            && !self.settings_window.visible
        {
            // The existing navigation request retains the draft and asks for
            // an unsaved decision before changing the selected file.
            self.edge_navigation(&ctx);
        }
        let blocked = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.tools_blocked())
            || self.handoffs.modal()
            || self.agent.consent_open()
            || self.settings_window.visible;
        ui.add_enabled_ui(!blocked, |ui| self.bottom_bar(ui));
        ui.visuals_mut().disabled_alpha = disabled_alpha;
        self.thumbnails.end_frame(&ctx, false);
        let quit = self.apply_editor_event(&ctx, event);
        if let Some(editor) = &mut self.editor {
            let input = editor.model_input();
            self.upscale.sync_input(input.as_ref());
            self.erase.sync_input(input.as_ref());
            if !editor.tools_blocked() {
                let open = self
                    .upscale
                    .show(&ctx, input.as_ref())
                    .or_else(|| self.erase.show(&ctx, input.as_ref()));
                if let Some(path) = open {
                    editor.request_open(path);
                    ctx.request_repaint();
                }
            }
        }
        if self.editor.as_ref().is_some_and(|e| !e.tools_blocked()) {
            let input = self.editor.as_ref().and_then(|e| e.model_input());
            self.show_agent(&ctx, input);
        }
        let quit = quit || self.editor.as_ref().is_some_and(|e| e.quit_accepted());
        self.models.show(&ctx);
        self.show_management_windows(&ctx);
        self.finish_close(&ctx, true, quit);
        true
    }
    pub(super) fn apply_editor_event(
        &mut self,
        ctx: &egui::Context,
        event: Option<crate::edit_ui::EditorEvent>,
    ) -> bool {
        let mut quit = false;
        match event {
            Some(crate::edit_ui::EditorEvent::Handoff(kind)) => self.request_handoff(ctx, kind),
            Some(crate::edit_ui::EditorEvent::ChooseExportFile { resize }) => {
                if let Some(editor) = &mut self.editor {
                    editor.pick_export_file(resize);
                    ctx.request_repaint();
                }
            }
            Some(crate::edit_ui::EditorEvent::Upscale) => {
                self.erase.hide();
                self.upscale.toggle();
            }
            Some(crate::edit_ui::EditorEvent::EraseModels) => {
                self.models.show_erase_model();
            }
            Some(crate::edit_ui::EditorEvent::UpscaleModels) => {
                self.models.show_upscale_model();
            }
            Some(crate::edit_ui::EditorEvent::Agent) => {
                if self.component_access(focusview_components::catalog::AGENT) {
                    self.toggle_agent();
                }
            }
            Some(crate::edit_ui::EditorEvent::Navigate(path)) => {
                let previous = self.editor.take();
                self.shortcuts = crate::viewer_shortcuts::State::default();
                self.upscale.hide();
                self.erase.hide();
                if let Some(index) = self
                    .nav
                    .files
                    .iter()
                    .position(|file| crate::live_folder::same_path(file, &path))
                {
                    self.request(self.nav.active, index);
                    if let Some(previous) = previous
                        && matches!(
                            crate::m5_formats::classify(&path),
                            Some(crate::m5_formats::Route::Native)
                        )
                    {
                        let orientation = self.orientation.confirmed.get(&path);
                        self.editor = Some(previous.reopen_for_navigation(ctx, path, orientation));
                    }
                } else {
                    self.open_target(&path);
                }
                ctx.request_repaint();
            }
            Some(event) => {
                let viewer_export = self.viewer_export_pending();
                if viewer_export
                    && matches!(event, crate::edit_ui::EditorEvent::Exit)
                    && let Some(editor) = &mut self.editor
                {
                    let error = editor.take_export_error();
                    if !error.is_empty() {
                        self.global_message = error;
                    }
                }
                self.shortcuts = crate::viewer_shortcuts::State::default();
                self.editor = None;
                self.upscale.hide();
                self.erase.hide();
                if !viewer_export
                    && !matches!(event, crate::edit_ui::EditorEvent::Quit)
                    && let Some(directory) = self.browser.directory.clone()
                {
                    self.queue_changes(crate::live_folder::ChangeSet::full(directory));
                }
                match event {
                    crate::edit_ui::EditorEvent::Exit => {}
                    crate::edit_ui::EditorEvent::Workspace(workspace) => {
                        self.open_workspace(workspace)
                    }
                    crate::edit_ui::EditorEvent::Open(path) => self.open_target(&path),
                    crate::edit_ui::EditorEvent::Saved { path, overwrite } => {
                        let _ = overwrite;
                        self.remove_orientation(&path);
                        self.open_target(&path);
                    }
                    crate::edit_ui::EditorEvent::Quit => quit = true,
                    crate::edit_ui::EditorEvent::Upscale
                    | crate::edit_ui::EditorEvent::UpscaleModels
                    | crate::edit_ui::EditorEvent::EraseModels
                    | crate::edit_ui::EditorEvent::Agent => unreachable!(),
                    crate::edit_ui::EditorEvent::Handoff(_) => unreachable!(),
                    crate::edit_ui::EditorEvent::ChooseExportFile { .. } => unreachable!(),
                    crate::edit_ui::EditorEvent::Navigate(_) => unreachable!(),
                }
                ctx.request_repaint();
            }
            None => {}
        }
        quit
    }
}

#[cfg(test)]
#[path = "viewer_editor_tests.rs"]
mod tests;
