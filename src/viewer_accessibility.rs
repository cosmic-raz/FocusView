//! Accessible image identity and focus coordination, separate from image painting.
use super::*;
impl Viewer {
    fn pane_description(&self, pane: Pane) -> String {
        let surface = &self.panes[pane.index()];
        let selected = self.nav.selected_path(pane);
        let current = surface.presented.as_ref().filter(|shown| {
            selected.is_some_and(|path| crate::live_folder::same_path(path, &shown.path))
        });
        let filename = selected
            .and_then(|path| path.file_name())
            .unwrap_or_default()
            .to_string_lossy();
        if selected.is_some_and(|p| crate::m5_formats::audio(p)) {
            return format!(
                "{} audio pane, {}, {filename}{}",
                pane.name(),
                if self.nav.active == pane {
                    "active"
                } else {
                    "inactive"
                },
                if surface.loading {
                    ", loading"
                } else if !surface.message.is_empty() {
                    ", unavailable"
                } else {
                    ", audio playback"
                }
            );
        }
        let content = if surface.loading {
            format!("Loading {filename}")
        } else if !surface.message.is_empty() {
            format!("{filename}: {}", surface.message)
        } else if let Some(shown) = current {
            let size = self.displayed_size(shown);
            format!(
                "{}, {} by {} pixels, {}",
                shown.path.file_name().unwrap_or_default().to_string_lossy(),
                size[0],
                size[1],
                surface.view.label()
            )
        } else {
            "No image presented".into()
        };
        format!(
            "{} image pane, {}, {content}",
            pane.name(),
            if self.nav.active == pane {
                "active"
            } else {
                "inactive"
            }
        )
    }
    pub(super) fn accessible_pane(&mut self, response: &egui::Response, pane: Pane) {
        if response.clicked()
            || response.dragged_by(egui::PointerButton::Primary)
            || (response.gained_focus()
                && !response
                    .ctx
                    .input(|i| i.pointer.button_down(egui::PointerButton::Middle)))
        {
            self.nav.activate(pane);
        }
        response.ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                response.enabled(),
                self.nav.active == pane,
                self.pane_description(pane),
            )
        });
        let surface = &self.panes[pane.index()];
        let failed = !surface.loading && !surface.message.is_empty();
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_keyboard_shortcut("Ctrl+Tab");
            if self.nav.selected_path(pane).is_some_and(|p| crate::m5_formats::audio(p)) {
                node.set_description("Audio playback. Space plays or pauses when the stage has focus. Left and Right navigate media. Tab reaches transport controls.");
            } else {
            node.set_description("Tab to an image pane to activate it. Ctrl+Tab switches comparison panes. Left and Right change images. Up and Down zoom. Hold Shift or Space with an arrow to pan a still image. Hold the middle mouse button over the image to inspect actual pixels.");
            }
            if failed {
                node.set_live(egui::accesskit::Live::Polite);
            }
        });
    }
    pub(super) fn wipe_divider(&mut self, response: &egui::Response, bounds: egui::Rect) {
        use egui::accesskit::{Action, ActionData, Role};
        let ctx = &response.ctx;
        if response.is_pointer_button_down_on() {
            response.request_focus();
        }
        // Native input can deliver the press, movement and release within
        // one frame. Use the same event capture as stage panning.
        if self.stage_pan_delta(response, self.nav.active).is_some()
            && let Some(pointer) = ctx.input(|input| input.pointer.interact_pos())
        {
            response.request_focus();
            self.nav
                .set_wipe_fraction((pointer.x - bounds.left()) / bounds.width());
        }
        ctx.input(|input| {
            for request in input.accesskit_action_requests(response.id, Action::SetValue) {
                if let Some(ActionData::NumericValue(value)) = request.data {
                    self.nav.set_wipe_fraction(value as f32 / 100.);
                }
            }
        });
        ctx.accesskit_node_builder(response.id, |node| {
            node.set_role(Role::Slider);
            node.set_label("Compare wipe position");
            node.set_keyboard_shortcut("Left/Right");
            node.set_min_numeric_value(2.);
            node.set_max_numeric_value(98.);
            node.set_numeric_value((self.nav.wipe_fraction as f64 * 100.).round());
            node.set_numeric_value_step(2.);
            node.add_action(Action::SetValue);
        });
    }

    pub(super) fn accessible_wipe(&self, response: &egui::Response) {
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                format!(
                    "Comparison wipe view, {} percent left image coverage. {}. {}.",
                    (self.nav.wipe_fraction * 100.).round(),
                    self.pane_description(Pane::Primary),
                    self.pane_description(Pane::Compare)
                ),
            )
        });
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_keyboard_shortcut("Ctrl+Tab");
        });
    }
}

#[cfg(test)]
#[path = "viewer_accessibility_tests.rs"]
mod tests;
