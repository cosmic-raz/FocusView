//! Translation only: component host/action/lifecycle policy is outside Viewer.
use super::*;
impl Viewer {
    pub(super) fn component_access(&mut self, id: &str) -> bool {
        if !self.settings_ready() {
            self.global_message =
                "Saved settings are still loading; try this feature again shortly.".into();
            return false;
        }
        if self.components.enabled(id) {
            true
        } else {
            self.global_message =
                "This feature is disabled. Enable it in Components and restart FocusView.".into();
            false
        }
    }
    pub(super) fn component_availability(&self) {
        self.components.begin_frame(
            self.editor.is_none() && self.panes[self.nav.active.index()].presented.is_some(),
            self.file_dialog.is_none()
                && self
                    .editor
                    .as_ref()
                    .is_none_or(|editor| !editor.tools_blocked()),
        );
    }
    #[cfg(windows)]
    pub(super) fn poll_media_component(&mut self, ctx: &egui::Context) {
        if let Some(outcome) = self.components.poll_media(ctx) {
            match outcome {
                Ok(_receipt) => {
                    self.global_message = "Media Playback add-on installed and ready.".into();
                    self.sync_browser_media_gate();
                    self.activate_waiting_media_sessions();
                    ctx.request_repaint();
                }
                Err(error) => {
                    self.global_message = error;
                    ctx.request_repaint();
                }
            }
        }
    }
    pub(super) fn begin_components(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        self.poll_media_component(ctx);
        self.component_availability();
        if self.editor.is_none() && self.settings_ready() {
            if !self.shortcut_reference.visible
                && ctx.input(|i| {
                    i.events.iter().any(|event| {
                        matches!(event,
                egui::Event::Key{key:Key::Comma,pressed:true,repeat:false,modifiers,..}
                    if modifiers.matches_exact(Modifiers::CTRL))
                    })
                })
            {
                self.open_settings_window(ctx, settings_window::Page::General);
            }
            self.filmstrip = self.components.sync_filmstrip(self.filmstrip);
        }
        self.apply_component_commands();
    }
    pub(super) fn component_action(
        &mut self,
        name: &str,
        source: focusview_components::actions::Source,
    ) {
        if !self.settings_ready() && !matches!(name, "viewer.fit" | "viewer.actual-size") {
            self.global_message =
                "Saved settings are still loading; try this feature again shortly.".into();
            return;
        }
        self.component_availability();
        let result = self.components.invoke(name, source);
        if result.outcome != focusview_components::actions::Outcome::Succeeded {
            self.global_message = self.components.message.clone();
        }
        self.apply_component_commands();
    }
    pub(super) fn apply_component_commands(&mut self) {
        for command in self.components.drain() {
            match command {
                crate::components_ui::Command::Fit => self.fit_active(),
                crate::components_ui::Command::ActualSize => self.actual_active(),
                crate::components_ui::Command::ToggleFilmstrip => self.filmstrip = !self.filmstrip,
                crate::components_ui::Command::HideFilmstrip => self.filmstrip = false,
                crate::components_ui::Command::UninstallMediaEngine => {
                    #[cfg(windows)]
                    self.uninstall_media_engine_cleanly();
                }
            }
        }
        if self.editor.is_none() {
            self.filmstrip = self.components.sync_filmstrip(self.filmstrip);
        }
    }
}
