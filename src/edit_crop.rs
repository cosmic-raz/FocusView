//! Crop presentation and pending-rectangle state. Pixel ratios and recipes live
//! in the pure edit crate; no source file or image worker is owned here.
use super::*;
use crate::ui_accessibility::focus_visible;
use crate::ui_chrome::{self, Icon};
use controls::SliderFormat;

pub(super) const CROP_PRESETS: [(usize, &str); 16] = [
    (0, "Free"),
    (1, "Original"),
    (2, "Square · 1:1"),
    (6, "Portrait · 9:16"),
    (5, "Widescreen · 16:9"),
    (7, "4:5"),
    (8, "5:4"),
    (9, "3:4"),
    (3, "4:3"),
    (10, "2:3"),
    (4, "3:2"),
    (11, "5:7"),
    (12, "7:5"),
    (13, "1:2"),
    (14, "2:1"),
    (15, "Cinema · 21:9"),
];

impl EditorScreen {
    pub(super) fn crop_ratio(&self) -> Option<f32> {
        crop_aspect_ratio(self.crop_aspect, self.output_size).map(|r| {
            if self.crop_orientation_swapped {
                r.recip()
            } else {
                r
            }
        })
    }
    pub(super) fn fit_selected_crop(&mut self) {
        self.crop = fit_crop_ratio(self.crop, self.output_size, self.crop_ratio());
        self.crop_enabled = self.crop != [0., 0., 1., 1.];
    }
    pub(super) fn crop_preset_name(&self) -> &'static str {
        CROP_PRESETS
            .iter()
            .find(|(i, _)| *i == self.crop_aspect)
            .map_or("Free", |(_, name)| *name)
    }
    pub(super) fn crop_dock_ui(&mut self, ui: &mut Ui) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            controls::section(ui, "ASPECT RATIO");
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().item_spacing.x = 8.0;
                let old = self.crop_aspect;
                let aspect = egui::ComboBox::from_id_salt("edit-crop-aspect")
                    .width((ui.available_width() - 44.0).max(80.0))
                    .selected_text(self.crop_preset_name())
                    .show_ui(ui, |ui| {
                        ui_chrome::style_menu_popup(ui);
                        for (index, name) in CROP_PRESETS {
                            ui_chrome::menu_selectable_value(
                                ui,
                                &mut self.crop_aspect,
                                index,
                                name,
                            );
                        }
                    })
                    .response;
                aspect
                    .ctx
                    .accesskit_node_builder(aspect.id, |n| n.set_label("Crop aspect ratio"));
                if old != self.crop_aspect {
                    self.crop_orientation_swapped = false;
                    self.fit_selected_crop();
                }
                let swap = focus_visible(
                    ui.add_sized(vec2(36.0, 28.0), egui::Button::new("").corner_radius(4)),
                );
                ui_chrome::icons::paint(
                    ui.painter(),
                    swap.rect,
                    14.0,
                    Icon::FlipHorizontal,
                    if !swap.enabled() {
                        ui_chrome::TEXT_MUTED
                    } else if swap.hovered() {
                        ui_chrome::TEXT_PRIMARY
                    } else {
                        ui_chrome::TEXT_SECONDARY
                    },
                );
                swap.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        swap.enabled(),
                        "Swap crop orientation",
                    )
                });
                if swap.on_hover_text("Swap orientation").clicked() {
                    self.crop_orientation_swapped = !self.crop_orientation_swapped;
                    let center = [
                        (self.crop[0] + self.crop[2]) * 0.5,
                        (self.crop[1] + self.crop[3]) * 0.5,
                    ];
                    let extent = [center[0].min(1. - center[0]), center[1].min(1. - center[1])];
                    self.crop = [
                        center[0] - extent[0],
                        center[1] - extent[1],
                        center[0] + extent[0],
                        center[1] + extent[1],
                    ];
                    self.fit_selected_crop();
                }
            });
            ui.label(
                RichText::new("Drag inside the crop to move it. Drag a corner to resize.")
                    .size(11.0)
                    .color(ui_chrome::TEXT_SECONDARY),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let width = (ui.available_width() - 60.0).max(40.0);
                let apply_btn = ui.add_sized(
                    vec2(width, 28.0),
                    egui::Button::new(RichText::new("Apply crop").size(12.0))
                        .fill(if self.crop_enabled {
                            ui_chrome::ACCENT_SURFACE
                        } else {
                            ui_chrome::SURFACE
                        })
                        .stroke(Stroke::new(
                            1.0,
                            if self.crop_enabled {
                                ui_chrome::ACCENT
                            } else {
                                ui_chrome::BORDER
                            },
                        ))
                        .corner_radius(4),
                );
                if focus_visible(apply_btn).clicked() && self.crop_enabled {
                    let [x, y, width, height] = self.crop_pixels();
                    self.geometry(
                        Geometry::Crop {
                            x,
                            y,
                            width,
                            height,
                        },
                        "Crop",
                    );
                }
                if focus_visible(ui.add_sized(
                    vec2(52.0, 28.0),
                    egui::Button::new(RichText::new("Reset").size(12.0)).corner_radius(4),
                ))
                .clicked()
                {
                    self.crop = [0., 0., 1., 1.];
                    self.fit_selected_crop();
                }
            });

            controls::group_divider(ui);
            controls::section(ui, "STRAIGHTEN");
            controls::hairline_slider(
                ui,
                &mut self.straighten,
                -45.0..=45.0,
                0.0,
                "Straighten",
                "Straighten angle",
                0.1,
                SliderFormat::Degrees,
            );
            let active_straighten = self.straighten.abs() > 0.001;
            let straighten_btn = ui.add_sized(
                vec2(ui.available_width(), 28.0),
                egui::Button::new(RichText::new("Apply straighten").size(12.0))
                    .fill(if active_straighten {
                        ui_chrome::ACCENT_SURFACE
                    } else {
                        ui_chrome::SURFACE
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if active_straighten {
                            ui_chrome::ACCENT
                        } else {
                            ui_chrome::BORDER
                        },
                    ))
                    .corner_radius(4),
            );
            if focus_visible(straighten_btn).clicked() && active_straighten {
                self.geometry(Geometry::Straighten(self.straighten), "Straighten");
                self.straighten = 0.0;
            }
        });
    }
}
