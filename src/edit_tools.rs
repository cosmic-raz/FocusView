//! Compact editor tool panels; operations are committed to recipe history.
use super::*;
use crate::ui_accessibility::focus_visible;

fn button(ui: &mut Ui, label: &str) -> egui::Response {
    let response = ui.button(label);
    if response.clicked() {
        response.request_focus();
    }
    focus_visible(response)
}

pub(super) fn choice(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    let response = ui.selectable_label(selected, label);
    if response.clicked() {
        response.request_focus();
    }
    focus_visible(response)
}

fn crop_value(
    ui: &mut Ui,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    prefix: &str,
    name: &str,
) -> egui::Response {
    let response = ui.add(egui::DragValue::new(value).range(range).prefix(prefix));
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    focus_visible(response)
}

impl EditorScreen {
    pub(super) fn geometry_ui(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("ROTATE / FLIP").strong());
        ui.horizontal_wrapped(|ui| {
            if button(ui, "ROTATE LEFT").clicked() {
                self.geometry(Geometry::CounterClockwise, "Rotate left");
            }
            if button(ui, "ROTATE RIGHT").clicked() {
                self.geometry(Geometry::Clockwise, "Rotate right");
            }
        });
        ui.horizontal_wrapped(|ui| {
            if button(ui, "FLIP HORIZONTAL").clicked() {
                self.geometry(Geometry::FlipHorizontal, "Flip horizontal");
            }
            if button(ui, "FLIP VERTICAL").clicked() {
                self.geometry(Geometry::FlipVertical, "Flip vertical");
            }
        });
        ui.separator();
        ui.label(RichText::new("CROP").strong());
        if choice(ui, self.crop_enabled, "CROP ON IMAGE").clicked() {
            self.crop_enabled = !self.crop_enabled;
            self.original_view = false;
            self.crop = [0.1, 0.1, 0.9, 0.9];
            self.view.fit();
        }
        if self.crop_enabled {
            ui.small("Drag to draw; drag inside to move; drag an edge or corner to resize.");
            let previous_aspect = self.crop_aspect;
            let aspect = focus_visible(
                egui::ComboBox::from_id_salt("edit-crop-aspect")
                    .selected_text(self.crop_preset_name())
                    .show_ui(ui, |ui| {
                        for (i, name) in super::crop_ui::CROP_PRESETS {
                            ui.selectable_value(&mut self.crop_aspect, i, name);
                        }
                    })
                    .response,
            );
            aspect
                .ctx
                .accesskit_node_builder(aspect.id, |node| node.set_label("CROP ASPECT RATIO"));
            if previous_aspect != self.crop_aspect {
                self.crop_orientation_swapped = false;
                self.fit_selected_crop();
            }
            let [w, h] = self.output_size;
            let mut bounds = self.crop_pixels();
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                changed |= crop_value(
                    ui,
                    &mut bounds[0],
                    0..=w.saturating_sub(1),
                    "X ",
                    "CROP LEFT",
                )
                .changed();
                changed |= crop_value(
                    ui,
                    &mut bounds[1],
                    0..=h.saturating_sub(1),
                    "Y ",
                    "CROP TOP",
                )
                .changed();
            });
            ui.horizontal_wrapped(|ui| {
                changed |= crop_value(ui, &mut bounds[2], 1..=w, "W ", "CROP WIDTH").changed();
                changed |= crop_value(ui, &mut bounds[3], 1..=h, "H ", "CROP HEIGHT").changed();
            });
            if changed {
                bounds[2] = bounds[2].min(w - bounds[0]);
                bounds[3] = bounds[3].min(h - bounds[1]);
                self.crop = [
                    bounds[0] as f32 / w as f32,
                    bounds[1] as f32 / h as f32,
                    (bounds[0] + bounds[2]) as f32 / w as f32,
                    (bounds[1] + bounds[3]) as f32 / h as f32,
                ];
            }
            ui.horizontal_wrapped(|ui| {
                if button(ui, "APPLY CROP").clicked() {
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
                if button(ui, "CANCEL CROP").clicked() {
                    self.crop_enabled = false;
                }
            });
        }
        ui.separator();
        ui.label(RichText::new("STRAIGHTEN").strong());
        focus_visible(
            ui.add(
                egui::Slider::new(&mut self.straighten, -45.0..=45.0)
                    .suffix("°")
                    .text("Angle"),
            ),
        );
        ui.small("Expands canvas with transparent corners; crop afterwards.");
        if button(ui, "APPLY STRAIGHTEN").clicked() && self.straighten.abs() > 0.001 {
            let angle = self.straighten;
            self.geometry(Geometry::Straighten(angle), "Straighten");
            self.straighten = 0.0;
        }
        ui.separator();
        ui.label(RichText::new("RESIZE OUTPUT").strong());
        let width_label = ui.label("OUTPUT WIDTH");
        let a = focus_visible(
            ui.add(
                egui::DragValue::new(&mut self.resize[0])
                    .range(1..=MAX_EDIT_EDGE)
                    .suffix(" px"),
            )
            .labelled_by(width_label.id),
        );
        if a.changed() && self.lock_aspect {
            self.resize[1] = (self.resize[0] as f64 * self.output_size[1] as f64
                / self.output_size[0].max(1) as f64)
                .round()
                .clamp(1.0, MAX_EDIT_EDGE as f64) as u32;
        }
        let height_label = ui.label("OUTPUT HEIGHT");
        let b = focus_visible(
            ui.add(
                egui::DragValue::new(&mut self.resize[1])
                    .range(1..=MAX_EDIT_EDGE)
                    .suffix(" px"),
            )
            .labelled_by(height_label.id),
        );
        if b.changed() && self.lock_aspect {
            self.resize[0] = (self.resize[1] as f64 * self.output_size[0] as f64
                / self.output_size[1].max(1) as f64)
                .round()
                .clamp(1.0, MAX_EDIT_EDGE as f64) as u32;
        }
        focus_visible(ui.checkbox(&mut self.lock_aspect, "Keep aspect ratio"));
        if button(ui, "APPLY RESIZE").clicked() && self.resize != self.output_size {
            self.geometry(
                Geometry::Resize {
                    width: self.resize[0],
                    height: self.resize[1],
                },
                "Resize",
            );
        }
    }
    pub(super) fn adjust_ui(&mut self, ui: &mut Ui) {
        self.super_resolution_controls(ui);
        if self.super_resolution.running() {
            return;
        }
        ui.label("Live preview; Apply groups these controls into one undo step.");
        let before = self.draft;
        let pointer_down = ui.input(|i| i.pointer.primary_down());
        let mut commit_now =
            focus_visible(ui.checkbox(&mut self.draft.auto_enhance, "AUTO ENHANCE")).changed();
        for (value, label, min, max) in [
            (&mut self.draft.exposure, "Exposure EV", -2.0, 2.0),
            (&mut self.draft.brightness, "Brightness", -100.0, 100.0),
            (&mut self.draft.contrast, "Contrast", -100.0, 100.0),
            (&mut self.draft.highlights, "Highlights", -100.0, 100.0),
            (&mut self.draft.shadows, "Shadows", -100.0, 100.0),
            (&mut self.draft.saturation, "Saturation", -100.0, 100.0),
            (&mut self.draft.warmth, "Warmth", -100.0, 100.0),
            (&mut self.draft.tint, "Tint", -100.0, 100.0),
            (&mut self.draft.fade, "Fade", 0.0, 100.0),
            (&mut self.draft.grain, "Grain", 0.0, 100.0),
            (&mut self.draft.sharpness, "Sharpness", 0.0, 100.0),
            (&mut self.draft.clarity, "Clarity", -100.0, 100.0),
            (&mut self.draft.vignette, "Vignette", 0.0, 100.0),
        ] {
            let resp = focus_visible(ui.add(egui::Slider::new(value, min..=max).text(label)));
            if resp.drag_stopped()
                || resp.double_clicked()
                || (resp.changed() && !resp.dragged() && !pointer_down)
            {
                commit_now = true;
            }
        }
        if before != self.draft {
            self.schedule();
        }
        if commit_now {
            self.commit_draft();
        }
        ui.horizontal_wrapped(|ui| {
            if button(ui, "APPLY ADJUSTMENTS").clicked() {
                self.commit_draft();
            }
            if button(ui, "REVERT CONTROLS").clicked() {
                self.draft = self.history.current.adjustments;
                self.schedule();
            }
        });
    }
    pub(super) fn filters_ui(&mut self, ui: &mut Ui) {
        ui.label("Non-destructive SDR tonal presets");
        if self.draft.filter != TonalFilter::None {
            let before = self.draft.filter_strength;
            let resp = focus_visible(
                ui.add(
                    egui::Slider::new(&mut self.draft.filter_strength, 0.0..=100.0)
                        .suffix("%")
                        .text("Strength"),
                ),
            );
            if (self.draft.filter_strength - before).abs() > f32::EPSILON {
                self.schedule();
            }
            if resp.drag_stopped()
                || resp.double_clicked()
                || (resp.changed() && !resp.dragged() && !ui.input(|i| i.pointer.primary_down()))
            {
                self.commit_draft();
            }
        }
        for filter in TonalFilter::ALL {
            if choice(ui, self.draft.filter == filter, filter.label()).clicked() {
                self.draft.filter = filter;
                if filter == TonalFilter::None {
                    self.draft.filter_strength = 100.0;
                }
                self.commit_draft();
                self.schedule();
            }
        }
        if button(ui, "APPLY FILTER").clicked() {
            self.commit_draft();
        }
    }
    pub(super) fn markup_ui(&mut self, ui: &mut Ui) {
        ui.label("Draw on the image. Erasing removes annotations, never source pixels.");
        ui.horizontal_wrapped(|ui| {
            for tool in MarkupTool::ALL {
                if choice(ui, !self.eraser && self.tool == tool, tool.label()).clicked() {
                    self.tool = tool;
                    self.eraser = false;
                    self.original_view = false;
                }
            }
            if choice(ui, self.eraser, "ERASER").clicked() {
                self.eraser = true;
            }
        });
        crate::ui_accessibility::color_button(ui, &mut self.color, "ANNOTATION COLOR");
        focus_visible(ui.add(egui::Slider::new(&mut self.thickness, 0.05..=5.0).text("Width %")));
        ui.horizontal_wrapped(|ui| {
            if button(ui, "ERASE LAST").clicked() {
                let mut r = self.effective();
                if r.strokes.pop().is_some() {
                    self.commit(r, "Erase last annotation");
                }
            }
            if button(ui, "CLEAR MARKUP").clicked() {
                let mut r = self.effective();
                r.strokes.clear();
                self.commit(r, "Clear annotations");
            }
        });
        ui.label(format!(
            "STROKES: {} / {}",
            self.history.current.strokes.len(),
            MAX_STROKES
        ));
    }
    pub(super) fn crop_pixels(&self) -> [u32; 4] {
        let [w, h] = self.output_size;
        let x = (self.crop[0] * w as f32)
            .round()
            .clamp(0.0, w.saturating_sub(1) as f32) as u32;
        let y = (self.crop[1] * h as f32)
            .round()
            .clamp(0.0, h.saturating_sub(1) as f32) as u32;
        let right = (self.crop[2] * w as f32)
            .round()
            .clamp((x + 1) as f32, w as f32) as u32;
        let bottom = (self.crop[3] * h as f32)
            .round()
            .clamp((y + 1) as f32, h as f32) as u32;
        [x, y, right - x, bottom - y]
    }
}
