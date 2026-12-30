//! Session-only canvas appearance. One repeating4KiB tile replaces the original
//! capped2048-square checker bitmap; image textures and exports are untouched.
use eframe::egui::{self, Color32, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Black,
    White,
    Gray,
    Checkerboard,
    Custom([u8; 3]),
}
#[derive(Default)]
pub struct Canvas {
    mode: Mode,
    checker: Option<egui::TextureHandle>,
    draft: Option<[u8; 3]>,
    focus: bool,
}
impl Canvas {
    pub fn cycle(&mut self, ctx: &egui::Context) {
        let next = match self.mode {
            Mode::Black => Mode::White,
            Mode::White => Mode::Checkerboard,
            Mode::Checkerboard | Mode::Gray | Mode::Custom(_) => Mode::Black,
        };
        self.set(ctx, next);
    }

    fn set(&mut self, ctx: &egui::Context, mode: Mode) {
        if mode == Mode::Checkerboard && self.checker.is_none() {
            let pixels = (0..32)
                .flat_map(|y| {
                    (0..32).map(move |x| {
                        Color32::from_gray(if (x / 16 + y / 16) % 2 == 0 { 62 } else { 42 })
                    })
                })
                .collect();
            self.checker = Some(ctx.load_texture(
                "viewer-checkerboard",
                egui::ColorImage::new([32, 32], pixels),
                egui::TextureOptions::NEAREST_REPEAT,
            ));
        } else if mode != Mode::Checkerboard {
            self.checker = None;
        }
        self.mode = mode;
    }
    fn color(&self) -> Color32 {
        match self.mode {
            Mode::Black => crate::ui_chrome::CANVAS,
            Mode::White => Color32::WHITE,
            Mode::Gray => Color32::from_gray(96),
            Mode::Checkerboard => Color32::from_gray(42),
            Mode::Custom([r, g, b]) => Color32::from_rgb(r, g, b),
        }
    }
    pub fn foreground(&self) -> Color32 {
        let [r, g, b, _] = self.color().to_array();
        let linear = |v: u8| {
            let v = f32::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        if 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b) > 0.179 {
            Color32::BLACK
        } else {
            crate::ui_chrome::TEXT_PRIMARY
        }
    }
    pub fn paint(&self, painter: &egui::Painter, stage: Rect, still_presented: bool) {
        if let Some(checker) = &self.checker {
            let extent = egui::vec2(
                stage.width().ceil().clamp(1., 2048.) / 32.,
                stage.height().ceil().clamp(1., 2048.) / 32.,
            );
            painter.image(
                checker.id(),
                stage,
                Rect::from_min_size(egui::Pos2::ZERO, extent),
                Color32::WHITE,
            );
        } else {
            // The pinned still presentation has a distinct matte from its shell
            // and software animation stage in the matched SDR captures.
            let color = if self.mode == Mode::Black && still_presented {
                Color32::from_gray(14)
            } else {
                self.color()
            };
            painter.rect_filled(stage, 0., color);
        }
    }
    pub fn menu(&mut self, ui: &mut egui::Ui, indent: f32) {
        crate::ui_accessibility::clipped_submenu(
            ui,
            "Viewer background",
            "\u{e81e}",
            indent,
            |ui| {
                let centered = indent > 0.;
                let content = |ui: &mut egui::Ui| self.menu_rows(ui, centered, false);
                if centered {
                    crate::ui_accessibility::command_menu_sized(
                        ui,
                        "viewer-canvas-scroll",
                        "Viewer background",
                        egui::vec2(164., 150.),
                        content,
                    );
                } else {
                    crate::ui_accessibility::command_menu(
                        ui,
                        "viewer-canvas-scroll",
                        "Viewer background",
                        content,
                    );
                }
            },
        );
    }
    pub(crate) fn menu_rows(&mut self, ui: &mut egui::Ui, centered: bool, focus_first: bool) {
        crate::ui_chrome::style_menu_popup(ui);
        if centered {
            let spacing = ui.spacing_mut();
            spacing.interact_size.y = 28.;
            spacing.item_spacing.y = 0.;
            spacing.button_padding = egui::vec2(10., 4.);
        }
        let mut focus = crate::ui_accessibility::CommandMenuFocus::new(ui);
        for (mode, label) in [
            (Mode::Black, "Black"),
            (Mode::White, "White"),
            (Mode::Gray, "Mid gray"),
            (Mode::Checkerboard, "Checkerboard"),
        ] {
            let selected = self.mode == mode;
            let response = if centered {
                let response = ui.button(label);
                if selected {
                    crate::ui_chrome::paint_selection_indicator(ui.painter(), response.rect);
                }
                response.ctx.accesskit_node_builder(response.id, |node| {
                    node.set_role(egui::accesskit::Role::MenuItem);
                    node.set_toggled(selected.into());
                });
                response
            } else {
                crate::ui_chrome::menu_selectable(ui, selected, label)
            };
            if focus_first && mode == Mode::Black {
                response.request_focus();
            }
            if focus.track(response).clicked() {
                self.set(ui.ctx(), mode);
                ui.close();
            }
        }
        let label = if centered {
            "Custom..."
        } else {
            "Custom color…"
        };
        let custom = ui.button(label);
        custom
            .ctx
            .accesskit_node_builder(custom.id, |node| node.set_label("Custom color…"));
        if focus.track(custom).clicked() {
            self.draft = Some([96; 3]);
            self.focus = true;
            ui.close();
        }
        focus.finish(ui);
    }
    pub fn picker_open(&self) -> bool {
        self.draft.is_some()
    }
    pub fn show_picker(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.draft else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let mut focus = None;
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("viewer-background-color"),
            "VIEWER BACKGROUND",
            380.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                let footer = 36. + 2. * ui.spacing().item_spacing.y;
                let first = egui::ScrollArea::vertical()
                    .id_salt("canvas-color-body")
                    .animated(false)
                    .min_scrolled_height(24.)
                    .max_height(crate::ui_accessibility::dialog_body_height(ui, footer))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label("Choose an opaque canvas color.");
                        let picker = crate::ui_accessibility::focus_visible(
                            ui.color_edit_button_srgb(&mut draft),
                        );
                        picker.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                "Choose canvas RGB color",
                            )
                        });
                        for (index, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                            crate::ui_accessibility::focus_visible(
                                ui.add(egui::Slider::new(&mut draft[index], 0..=255).text(label)),
                            );
                        }
                        picker.id
                    })
                    .inner;
                ui.horizontal(|ui| {
                    let yes = ui.button("Apply");
                    if self.focus {
                        yes.request_focus();
                        self.focus = false;
                    }
                    apply = yes.clicked();
                    let no = ui.button("Cancel");
                    cancel = no.clicked();
                    focus = Some((first, no.id));
                });
            },
        );
        if let Some((first, last)) = focus {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if cancel || modal.should_close() {
            self.draft = None;
        } else if apply {
            self.set(ctx, Mode::Custom(draft));
            self.draft = None;
        } else {
            self.draft = Some(draft);
        }
    }
}

#[cfg(test)]
#[path = "viewer_background_tests.rs"]
mod tests;
