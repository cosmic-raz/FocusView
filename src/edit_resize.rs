//! Resize-copy review. The chosen dimensions affect only the export recipe.
use super::*;
use crate::ui_accessibility::{dialog_body_height, focus_visible, modal_focus_wrap};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Pixels,
    Percent,
}

pub(super) struct ResizeDialog {
    original: [u32; 2],
    pixels: [u32; 2],
    percent: f64,
    mode: Mode,
    lock_aspect: bool,
    focus: bool,
}

impl ResizeDialog {
    fn dimensions(&self) -> [u32; 2] {
        match self.mode {
            Mode::Pixels => self.pixels,
            Mode::Percent => self.original.map(|dimension| {
                (f64::from(dimension) * self.percent / 100.)
                    .round_ties_even()
                    .max(1.) as u32
            }),
        }
    }

    fn pixel_fields(&mut self, ui: &mut Ui) {
        let width = (ui.available_width() - 12.) * 0.5;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.;
            for (axis, label) in ["Width", "Height"].into_iter().enumerate() {
                let edited = ui
                    .vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 5.;
                        let caption = ui.label(label);
                        focus_visible(ui.add_sized(
                            vec2(width, 32.),
                            egui::DragValue::new(&mut self.pixels[axis]).range(1..=MAX_EDIT_EDGE),
                        ))
                        .labelled_by(caption.id)
                        .changed()
                    })
                    .inner;
                if edited && self.lock_aspect {
                    let other = 1 - axis;
                    self.pixels[other] =
                        (f64::from(self.pixels[axis]) * f64::from(self.original[other])
                            / f64::from(self.original[axis]))
                        .round_ties_even()
                        .clamp(1., f64::from(MAX_EDIT_EDGE)) as u32;
                }
            }
        });
        focus_visible(ui.checkbox(&mut self.lock_aspect, "Lock aspect ratio"));
    }
}

impl EditorScreen {
    pub(super) fn request_resize_copy(&mut self) {
        if self.tools_blocked() || !self.export_ready() {
            return;
        }
        let source = self.source.as_ref().expect("export source is ready");
        match self.effective().output_size(source.size()) {
            Ok(original) => {
                self.resize_dialog = Some(ResizeDialog {
                    original,
                    pixels: original,
                    percent: 100.,
                    mode: Mode::Pixels,
                    lock_aspect: true,
                    focus: true,
                })
            }
            Err(error) => self.error = error,
        }
    }

    pub(super) fn resize_copy_ui(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.resize_dialog else {
            return;
        };
        let modal = crate::ui_accessibility::dialog_shell(ctx, egui::Id::new("resize-copy")).show(
            ctx,
            |ui| {
                ui.set_width(272.0_f32.min((ctx.content_rect().width() - 60.).max(150.)));
                ui.style_mut().override_font_id = Some(FontId::proportional(12.));
                ui.spacing_mut().item_spacing.y = 12.;
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(egui::accesskit::Role::Dialog);
                    node.set_label("Resize a copy");
                    node.set_modal();
                });
                ui.label(
                    RichText::new("RESIZE A COPY")
                        .size(11.)
                        .extra_letter_spacing(2.),
                );
                let first = egui::ScrollArea::vertical()
                    .id_salt("resize-copy-fields")
                    .max_height(dialog_body_height(ui, 80.))
                    .animated(false)
                    .show(ui, |ui| {
                        let mode = ui
                            .vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 5.;
                                let caption = ui.label("Resize mode");
                                ui.spacing_mut().interact_size.y = 32.;
                                let mode = focus_visible(
                                    egui::ComboBox::from_id_salt("resize-mode")
                                        .width(ui.available_width())
                                        .selected_text(match dialog.mode {
                                            Mode::Pixels => "Pixels",
                                            Mode::Percent => "Percent",
                                        })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut dialog.mode,
                                                Mode::Pixels,
                                                "Pixels",
                                            );
                                            ui.selectable_value(
                                                &mut dialog.mode,
                                                Mode::Percent,
                                                "Percent",
                                            );
                                        })
                                        .response,
                                )
                                .labelled_by(caption.id);
                                if dialog.focus {
                                    mode.request_focus();
                                    dialog.focus = false;
                                }
                                mode.id
                            })
                            .inner;
                        match dialog.mode {
                            Mode::Pixels => dialog.pixel_fields(ui),
                            Mode::Percent => {
                                let caption = ui.label("Percentage");
                                focus_visible(ui.add_sized(
                                    vec2(ui.available_width(), 32.),
                                    egui::DragValue::new(&mut dialog.percent).range(1.0..=1000.0),
                                ))
                                .labelled_by(caption.id);
                            }
                        }
                        let [width, height] = dialog.original;
                        ui.label(
                            RichText::new(format!("Original: {width} x {height} pixels"))
                                .color(Color32::from_gray(142)),
                        );
                        mode
                    })
                    .inner;
                ui.separator();
                let size = dialog.dimensions();
                let valid = check_size(size).is_ok();
                if !valid {
                    ui.label("Choose smaller output dimensions.");
                }
                ui.add_space(20.);
                ui.horizontal(|ui| {
                    let width = ui.available_width() - ui.spacing().item_spacing.x;
                    let choose_width = width * 0.55;
                    let choose = focus_visible(
                        ui.add_enabled(
                            valid,
                            egui::Button::new(RichText::new("Choose destination").color(BG))
                                .fill(ACCENT)
                                .min_size(vec2(choose_width, 32.)),
                        ),
                    );
                    let cancel = focus_visible(
                        ui.add(
                            egui::Button::new("Cancel")
                                .fill(PANEL)
                                .min_size(vec2(width - choose_width, 32.)),
                        ),
                    );
                    (
                        first,
                        cancel.id,
                        choose.clicked().then_some(size),
                        cancel.clicked(),
                    )
                })
                .inner
            },
        );
        let (first, last, chosen, cancel) = modal.inner;
        modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        if let Some(size) = chosen {
            self.resize_dialog = None;
            self.completed = Some(EditorEvent::ChooseExportFile { resize: Some(size) });
        } else if cancel || modal.should_close() {
            self.resize_dialog = None;
        }
    }
}
