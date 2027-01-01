//! GUI settings composition. The worker owns disk/schema/transaction lifetime.
use super::*;
use crate::{
    preferences_file::{Loaded, Snapshot},
    preferences_runtime::Event,
};
impl Viewer {
    pub(super) fn settings_snapshot(&mut self) -> Snapshot {
        self.preferences.explorer = self.explorer;
        self.preferences.component_enabled = self.components.preferences();
        self.preferences.agent = self.agent.settings.clone().sanitize();
        self.preferences.filmstrip = self.filmstrip;
        self.preferences.info = self.info;
        self.preferences.descending = self.browser.descending;
        self.preferences.sort_field = self.browser.sort_field;
        Snapshot {
            preferences: self.preferences.clone(),
            window: self
                .settings
                .as_ref()
                .filter(|s| s.loaded)
                .and(self.window_access.as_ref())
                .and_then(|w| w.capture()),
            merge_with_loaded: self.settings.as_ref().is_some_and(|s| !s.loaded),
        }
    }
    pub(super) fn poll_settings(&mut self, ctx: &egui::Context) {
        let events = self.settings.as_mut().map(|s| s.poll()).unwrap_or_default();
        let mut restored_intent = false;
        for event in events {
            if let Event::Saved { id, result, .. } = &event {
                restored_intent |= self.orientation_receipt(*id, result);
                restored_intent |= self.external.receipt(
                    ctx,
                    *id,
                    result
                        .as_ref()
                        .map(|receipt| &receipt.preferences.external_apps)
                        .map_err(String::as_str),
                    &mut self.preferences.external_apps,
                );
            }
            match event {
                Event::Loaded(loaded) => self.apply_settings(*loaded, ctx),
                Event::Saved {
                    id,
                    result: Err(error),
                    ..
                } => {
                    tracing::warn!(?id, %error, "Settings save rejected");
                    self.global_message = format!("Settings were not saved: {error}")
                }
                Event::Saved {
                    id,
                    result: Ok(receipt),
                    ..
                } => {
                    tracing::debug!(
                        ?id,
                        schema = receipt.preferences.schema,
                        "Settings save confirmed"
                    );
                    if let focusview_storage::SaveRecord::Saved {
                        diagnostic: Some(message),
                    } = receipt.record
                    {
                        self.global_message = message;
                    }
                }
            }
        }
        if restored_intent {
            let snapshot = self.settings_snapshot();
            let _ = self.settings.as_mut().unwrap().queue(snapshot);
        } else if !self.in_tray && self.settings.as_ref().is_some_and(|s| s.due()) {
            let snapshot = self.settings_snapshot();
            let _ = self.settings.as_mut().unwrap().queue_if_changed(snapshot);
        }
        if let Some(settings) = &mut self.settings {
            settings.dispatch();
        }
        if !self.in_tray
            && self
                .settings
                .as_ref()
                .is_some_and(|s| !s.readonly && !s.closing)
        {
            ctx.request_repaint_after(Duration::from_secs(20));
        }
    }
    fn apply_settings(&mut self, loaded: Loaded, ctx: &egui::Context) {
        tracing::info!(source=?loaded.source, readonly=loaded.readonly, "Viewer settings loaded");
        let current = self.settings_snapshot().preferences;
        let preferences =
            Preferences::merge_changes(&Preferences::default(), &current, loaded.preferences);
        self.explorer = preferences.explorer
            && preferences
                .component_enabled
                .get(focusview_components::catalog::EXPLORER)
                .copied()
                .unwrap_or(true);
        self.filmstrip = preferences.filmstrip
            && preferences
                .component_enabled
                .get(focusview_components::catalog::FILMSTRIP)
                .copied()
                .unwrap_or(true);
        self.info = preferences.info;
        self.browser.sort_field = preferences.sort_field;
        self.browser.descending = preferences.descending;
        self.browser.rebuild_if_changed();
        self.components = crate::components_ui::Panel::new(&preferences.component_enabled);
        self.agent.settings = preferences.agent.clone();
        self.external
            .set_confirmed(ctx, preferences.external_apps.clone());
        self.set_confirmed_orientation(preferences.viewer_transforms.clone());
        self.preferences = preferences;
        self.sync_browser_media_gate();
        if let Some(window) = loaded.window.as_ref()
            && let Some(access) = &self.window_access
            && access.restore_if_untouched(window)
        {
            self.fullscreen = window.fullscreen;
        }
        if let Some(message) = loaded.diagnostic {
            self.global_message = message;
        }
    }
    pub(super) fn settings_ready(&self) -> bool {
        self.settings.as_ref().is_none_or(|s| s.loaded)
    }
    pub(super) fn guard_settings_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        let snapshot = self.settings_snapshot();
        self.settings
            .as_mut()
            .and_then(|s| s.guard_close(true, snapshot))
    }
    pub(super) fn is_multi_window_settings_lock(&self) -> bool {
        let msg = self
            .settings_error
            .as_deref()
            .or_else(|| self.settings.as_ref().and_then(|s| s.diagnostic.as_deref()));
        msg.is_some_and(|m| m.contains("is in use by another window/process"))
    }

    pub(super) fn show_titlebar_settings_warning(&self) -> bool {
        if self.is_multi_window_settings_lock() {
            return false;
        }
        self.settings_error.is_some() || self.settings.as_ref().is_some_and(|s| s.readonly)
    }

    pub(super) fn settings_status(&self, ui: &mut Ui) {
        fn label(ui: &mut Ui, status: &str, color: Color32, detail: &str) {
            let text = if ui.available_width() < 150. {
                "!"
            } else {
                status
            };
            let response = ui.label(RichText::new(text).small().color(color));
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_value(status);
            });
            response.on_hover_text(format!("{status} · {detail}"));
        }
        if let Some(error) = &self.settings_error {
            label(ui, "SETTINGS READ-ONLY", ACCENT, error);
        } else if let Some(settings) = &self.settings {
            if !settings.loaded {
                label(
                    ui,
                    "SETTINGS LOADING",
                    QUIET,
                    "Waiting for the existing settings worker.",
                );
            } else if settings.readonly {
                label(
                    ui,
                    "SETTINGS READ-ONLY",
                    ACCENT,
                    settings
                        .diagnostic
                        .as_deref()
                        .unwrap_or("Existing settings will not be overwritten."),
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "viewer_preferences_tests.rs"]
mod tests;
