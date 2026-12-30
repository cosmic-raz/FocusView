//! Legacy edge navigation composition over the primary image stage.
use super::*;
impl Viewer {
    pub(super) fn edge_navigation(&mut self, ctx: &egui::Context) {
        let Some(stage) = self.last_stage else {
            return;
        };
        #[cfg(windows)]
        if self.active_media_docked() {
            return;
        }
        if self.nav.files.is_empty() || self.primary_video_visible() {
            return;
        }
        for (name, glyph, delta, x) in [
            ("Previous image", "\u{e76b}", -1, stage.left() + 18.),
            ("Next image", "\u{e76c}", 1, stage.right() - 60.),
        ] {
            egui::Area::new(egui::Id::new(("viewer-edge", name)))
                .order(egui::Order::Foreground)
                .fixed_pos(pos2(x, stage.center().y - 29.))
                .movable(false)
                .show(ctx, |ui| {
                    ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                    ui.spacing_mut().interact_size = vec2(42., 58.);
                    ui.set_opacity(0.86);
                    let response = ui
                        .add_enabled_ui(!self.folder_loading, |ui| {
                            ui.add_sized(
                                vec2(42., 58.),
                                egui::Button::new(
                                    RichText::new(glyph)
                                        .font(crate::ui_chrome::font(18.))
                                        .color(CREAM),
                                )
                                .fill(PANEL)
                                .stroke(Stroke::new(1., DIVIDER))
                                .corner_radius(7),
                            )
                        })
                        .inner;
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            response.enabled(),
                            name,
                        )
                    });
                    if response.on_hover_text(name).clicked() {
                        self.move_active(delta);
                    }
                });
        }
    }
}
