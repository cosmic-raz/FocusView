//! Viewer translation for external-app settings receipts. Platform I/O stays in its adapter.
use super::*;
impl Viewer {
    pub(super) fn poll_external(&mut self, ctx: &egui::Context) {
        if let Some(message) = self.external.poll(ctx) {
            self.global_message = message;
        }
    }
    pub(super) fn settings_writable(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|settings| settings.loaded && !settings.readonly)
    }
    pub(super) fn show_external(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.external.show(ctx, self.settings_writable()) {
            self.apply_external_settings_action(ctx, action);
        }
    }
    pub(super) fn apply_external_settings_action(
        &mut self,
        ctx: &egui::Context,
        crate::external_ui::Action::Save(config): crate::external_ui::Action,
    ) {
        if self.external.pending() {
            return;
        }
        let before = self.preferences.external_apps.clone();
        self.preferences.external_apps = config.clone();
        let snapshot = self.settings_snapshot();
        if let Some(id) = self
            .settings
            .as_mut()
            .and_then(|settings| settings.queue(snapshot))
        {
            self.external.begin_save(id, before, config);
            ctx.request_repaint();
        } else {
            self.preferences.external_apps = before;
            self.external.save_unavailable();
        }
    }
}
