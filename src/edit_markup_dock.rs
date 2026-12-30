//! Minimalist Draw dock: Photoshop-style inline vector tool icon bar,
//! circular color swatches with white+dark active double ring, hairline Thickness
//! slider, and compact Undo stroke / Clear actions.
use super::*;
use crate::ui_accessibility::focus_visible;
use crate::ui_chrome::{self, Icon};
use controls::SliderFormat;

pub(super) const MARKUP_COLORS: [(&str, [u8; 3]); 6] = [
    ("Red", [255, 59, 48]),
    ("Yellow", [255, 214, 10]),
    ("Blue", [10, 132, 255]),
    ("Green", [48, 209, 88]),
    ("White", [255, 255, 255]),
    ("Black", [0, 0, 0]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawToolChoice {
    Markup(MarkupTool),
    Eraser,
}

const TOOL_CHOICES: [(DrawToolChoice, &str, Icon); 6] = [
    (DrawToolChoice::Markup(MarkupTool::Pen), "Pen", Icon::Pen),
    (
        DrawToolChoice::Markup(MarkupTool::Pencil),
        "Pencil",
        Icon::Pencil,
    ),
    (
        DrawToolChoice::Markup(MarkupTool::Highlighter),
        "Highlighter",
        Icon::Highlighter,
    ),
    (DrawToolChoice::Markup(MarkupTool::Line), "Line", Icon::Line),
    (
        DrawToolChoice::Markup(MarkupTool::Arrow),
        "Arrow",
        Icon::Arrow,
    ),
    (DrawToolChoice::Eraser, "Eraser", Icon::Eraser),
];

impl EditorScreen {
    pub(super) fn markup_dock_ui(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 10.0;
        controls::section(ui, "TOOL");
        self.draw_tool_icon_bar(ui);

        controls::group_divider(ui);
        controls::section(ui, "COLOR");
        self.draw_color_swatches(ui);

        controls::group_divider(ui);
        controls::hairline_slider(
            ui,
            &mut self.thickness,
            0.1..=2.5,
            0.6,
            "Thickness",
            "Markup thickness",
            0.1,
            SliderFormat::DecimalPercent,
        );

        ui.add(
            egui::Label::new(
                RichText::new(
                    "Draw directly on the canvas. Scroll to zoom; hold Space while dragging to pan.",
                )
                .size(11.0)
                .color(ui_chrome::TEXT_SECONDARY),
            )
            .wrap(),
        );

        let has_strokes = !self.history.current.strokes.is_empty();
        let text_color = if has_strokes {
            ui_chrome::TEXT_PRIMARY
        } else {
            ui_chrome::TEXT_SECONDARY
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let width = ((ui.available_width() - 8.0) * 0.5).max(40.0);
            if focus_visible(
                ui.add_sized(
                    vec2(width, 28.0),
                    egui::Button::new(RichText::new("Undo stroke").size(12.0).color(text_color))
                        .corner_radius(4),
                ),
            )
            .clicked()
            {
                let mut recipe = self.effective();
                if recipe.strokes.pop().is_some() {
                    self.commit(recipe, "Erase last annotation");
                }
            }
            if focus_visible(
                ui.add_sized(
                    vec2(width, 28.0),
                    egui::Button::new(RichText::new("Clear").size(12.0).color(text_color))
                        .corner_radius(4),
                ),
            )
            .clicked()
            {
                let mut recipe = self.effective();
                if !recipe.strokes.is_empty() {
                    recipe.strokes.clear();
                    self.commit(recipe, "Clear annotations");
                }
            }
        });
    }

    fn draw_tool_icon_bar(&mut self, ui: &mut Ui) {
        let current = if self.eraser {
            DrawToolChoice::Eraser
        } else {
            DrawToolChoice::Markup(self.tool)
        };
        let gap = 4.0;
        let count = TOOL_CHOICES.len() as f32;
        let total_w = ui.available_width().max(140.0);
        let btn_w = ((total_w - gap * (count - 1.0)) / count).floor().max(28.0);
        let btn_h = 32.0;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (choice, label, icon) in TOOL_CHOICES {
                let active = current == choice;
                let (rect, response) = ui.allocate_exact_size(vec2(btn_w, btn_h), Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
                });
                response.ctx.accesskit_node_builder(response.id, |node| {
                    node.set_toggled(active.into());
                });

                let (fill, stroke, icon_color) = if !ui.is_enabled() {
                    (
                        ui_chrome::SURFACE,
                        Stroke::new(1.0, ui_chrome::BORDER),
                        ui_chrome::TEXT_MUTED,
                    )
                } else if active {
                    (
                        ui_chrome::ACCENT_SURFACE,
                        Stroke::new(1.0, ui_chrome::ACCENT),
                        ui_chrome::ACCENT,
                    )
                } else if response.hovered() {
                    (
                        ui_chrome::SURFACE_HOVER,
                        Stroke::new(1.0, Color32::from_rgb(56, 56, 64)),
                        ui_chrome::TEXT_PRIMARY,
                    )
                } else {
                    (
                        ui_chrome::SURFACE,
                        Stroke::new(1.0, ui_chrome::BORDER),
                        ui_chrome::TEXT_SECONDARY,
                    )
                };

                ui.painter()
                    .rect(rect, 4.0, fill, stroke, egui::StrokeKind::Inside);
                if response.has_focus() && !active {
                    ui.painter().rect_stroke(
                        rect.shrink(1.0),
                        3.5,
                        Stroke::new(1.0, ui_chrome::ACCENT_HAIRLINE),
                        egui::StrokeKind::Inside,
                    );
                }
                ui_chrome::icons::paint(ui.painter(), rect, 15.0, icon, icon_color);

                if focus_visible(response).on_hover_text(label).clicked() {
                    match choice {
                        DrawToolChoice::Markup(tool) => {
                            self.tool = tool;
                            self.eraser = false;
                        }
                        DrawToolChoice::Eraser => {
                            self.eraser = true;
                        }
                    }
                    self.original_view = false;
                }
            }
        });
    }

    fn draw_color_swatches(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(!self.eraser, |ui| {
            ui.horizontal(|ui| {
                let count = MARKUP_COLORS.len() as f32;
                let slot_size = 28.0;
                let extra = (ui.available_width() - count * slot_size).max(0.0);
                let gap = (extra / (count - 1.0).max(1.0)).clamp(4.0, 14.0);
                ui.spacing_mut().item_spacing.x = gap;

                for (name, rgb) in MARKUP_COLORS {
                    let selected = self.color == rgb;
                    let swatch_label = format!("{name} color");
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(slot_size, slot_size), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            response.enabled(),
                            &swatch_label,
                        )
                    });
                    response.ctx.accesskit_node_builder(response.id, |node| {
                        node.set_toggled(selected.into());
                    });

                    let center = rect.center();
                    let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                    let painter = ui.painter();
                    painter.circle_filled(center, 9.0, fill);
                    // Subtle border so pure Black/White swatches stay crisp against dark surfaces.
                    painter.circle_stroke(
                        center,
                        9.0,
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
                    );

                    if selected {
                        // Crisp dark + white double ring around the active color swatch.
                        painter.circle_stroke(center, 10.2, Stroke::new(1.6, ui_chrome::CANVAS));
                        painter.circle_stroke(
                            center,
                            11.8,
                            Stroke::new(1.5, ui_chrome::TEXT_PRIMARY),
                        );
                    } else if response.hovered() {
                        painter.circle_stroke(
                            center,
                            11.0,
                            Stroke::new(1.0, ui_chrome::TEXT_SECONDARY),
                        );
                    }
                    if response.has_focus() && !selected {
                        painter.circle_stroke(center, 12.0, Stroke::new(1.0, ui_chrome::ACCENT));
                    }

                    if focus_visible(response).on_hover_text(name).clicked() {
                        self.color = rgb;
                        self.original_view = false;
                    }
                }
            });
        });
    }
}
