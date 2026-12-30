//! Guarded copy/leave dialogs. Pixel jobs and immutable source ownership stay in the editor worker.
use super::*;
use crate::ui_accessibility::focus_visible;
impl EditorScreen {
    pub(super) fn save_ui(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.save_dialog.as_mut() else {
            return;
        };
        let mut choose = false;
        let mut export = false;
        let mut cancel = false;
        let mut focus_cycle = None;
        let old_format = dialog.format;
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("editor-save-copy"),
            "SAVE A COPY · ORIGINAL PROTECTED",
            540.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                if self.saving {
                    ui.spinner();
                    ui.label("Saving atomically… edits are locked until completion.");
                    if ui.button("CANCEL EXPORT").clicked() {
                        self.worker.cancel();
                    }
                    return;
                }
                let gap = ui.spacing().item_spacing.y;
                let failure_height = if self.error.is_empty() {
                    0.
                } else {
                    ui.text_style_height(&egui::TextStyle::Body) + gap
                };
                let height =
                    crate::ui_accessibility::dialog_body_height(ui, 36. + gap + failure_height);
                let first = egui::ScrollArea::vertical()
                    .id_salt("editor-save-copy-body")
                    .animated(false)
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!self.saving, |ui| {
                            ui.label("Full edited pixels, not the reduced preview. Existing files are never overwritten.");
                            let format = egui::ComboBox::from_id_salt("editor-export-format")
                                .selected_text(dialog.format.label())
                                .show_ui(ui, |ui| {
                                    for format in ExportFormat::ALL {
                                        ui.selectable_value(&mut dialog.format, format, format.label());
                                    }
                                });
                            let first = focus_visible(format.response).id;
                            let path_id = egui::Id::new("focusview-editor-export-filename");
                            crate::browser_ui::accept_accessible_value(ui.ctx(), path_id, &mut dialog.path, 32760);
                            let path_label = ui.label("EXPORT FILENAME");
                            let filename = focus_visible(ui.add(
                                egui::TextEdit::singleline(&mut dialog.path)
                                    .id(path_id).char_limit(32760).desired_width(f32::INFINITY),
                            ).labelled_by(path_label.id));
                            if dialog.focus {
                                filename.request_focus();
                                dialog.focus = false;
                            }
                            ui.ctx().accesskit_node_builder(path_id, |node| {
                                node.set_label("EXPORT FILENAME");
                                node.set_value(dialog.path.clone());
                                node.add_action(egui::accesskit::Action::SetValue);
                            });
                            if focus_visible(ui.button("CHOOSE FILE…")).clicked() {
                                choose = true;
                            }
                            if matches!(dialog.format, ExportFormat::Jpeg | ExportFormat::Bmp) {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Transparency matte");
                                    crate::ui_accessibility::color_button(ui, &mut dialog.matte, "TRANSPARENCY MATTE");
                                });
                            }
                            if dialog.format == ExportFormat::Jpeg {
                                focus_visible(ui.add(egui::Slider::new(&mut dialog.quality, 1..=100).text("JPEG quality")));
                                ui.label("JPEG is lossy and cannot retain alpha.");
                            }
                            focus_visible(ui.checkbox(&mut dialog.allow_changed, "Export the loaded snapshot even if the source changed externally"));
                            ui.small("8-bit sRGB pixels. PNG has an explicit sRGB tag. Original EXIF/GPS and other source metadata are not copied; orientation is already applied.");
                            first
                        }).inner
                    }).inner;
                if !self.error.is_empty() {
                    crate::ui_fonts::request(ui.ctx(), &self.error);
                    crate::ui_accessibility::announce(ui.add(
                        egui::Label::new(RichText::new(&self.error).color(ACCENT)).truncate(),
                    ))
                    .on_hover_text(&self.error);
                }
                if !self.saving {
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("EXPORT COPY").strong()).clicked() {
                            export = true;
                        }
                        let last = ui.button("CANCEL");
                        if last.clicked() {
                            cancel = true;
                        }
                        focus_cycle = Some((first, last.id));
                    });
                }
            },
        );
        if let Some((first, last)) = focus_cycle {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        cancel |= !self.saving && modal.should_close();
        if old_format != dialog.format {
            dialog.path = PathBuf::from(&dialog.path)
                .with_extension(dialog.format.extension())
                .to_string_lossy()
                .into_owned();
        }
        if choose {
            let p = PathBuf::from(&dialog.path);
            let filename = p.file_name().unwrap_or_default().to_string_lossy();
            let mut picker = crate::viewer::native_file_dialog()
                .set_file_name(filename.as_ref())
                .add_filter(dialog.format.label(), &[dialog.format.extension()]);
            if let Some(parent) = p.parent() {
                picker = picker.set_directory(parent);
            }
            if let Some(path) = picker.save_file() {
                dialog.path = display_path(&path);
            }
        }
        if cancel {
            self.save_dialog = None;
            self.saved_output_overwrite = None;
            self.save_then_leave = false;
            self.leave_focus = self.confirm_leave;
            return;
        }
        if export {
            let options = ExportOptions {
                path: PathBuf::from(dialog.path.trim()),
                format: dialog.format,
                quality: dialog.quality,
                matte: dialog.matte,
                allow_changed_source: dialog.allow_changed,
            };
            let resize = dialog.resize;
            self.submit_export_copy(options, resize);
        }
    }
    pub(crate) fn leave_review_visible(&self) -> bool {
        self.confirm_leave && self.save_dialog.is_none()
    }

    pub(super) fn leave_ui(&mut self, ctx: &egui::Context) {
        if !self.leave_review_visible() {
            return;
        }
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        let mut focus_cycle = None;
        let title = "UNSAVED EDITS";
        let border = Stroke::new(1., Color32::from_gray(34));
        let padding = crate::ui_accessibility::dialog_padding(ctx);
        let modal = crate::ui_accessibility::dialog_shell(ctx, egui::Id::new("editor-unsaved"))
            .show(ctx, |ui| {
                let width =
                    (ctx.content_rect().width() - f32::from(padding) * 2. - 20.).clamp(136., 278.);
                let stacked = width < 278.;
                let section_gap = f32::from(padding);
                let button_gap = 8.;
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(button_gap, 0.);
                crate::ui_accessibility::label_dialog(ui, title);
                crate::ui_chrome::section_heading(ui, title);
                if self.saving {
                    ui.add_space(10.);
                    ui.label("An export is running. Cancel it or wait before leaving.");
                    ui.add_space(button_gap);
                    if ui
                        .add_sized([width, 36.], egui::Button::new("CANCEL EXPORT"))
                        .clicked()
                    {
                        self.worker.cancel();
                    }
                    return;
                }

                ui.add_space(10.);
                let actions_height = if stacked {
                    3. * 36. + 2. * button_gap
                } else {
                    36.
                };
                let height = crate::ui_accessibility::dialog_body_height(
                    ui,
                    actions_height + 2. * section_gap + 1.,
                );
                let filename = self
                    .source_path
                    .file_name()
                    .unwrap_or(self.source_path.as_os_str())
                    .to_string_lossy();
                crate::ui_fonts::request(ui.ctx(), &filename);
                egui::ScrollArea::vertical()
                    .id_salt("editor-unsaved-body")
                    .animated(false)
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(filename.as_ref())
                                .monospace()
                                .size(11.)
                                .color(CREAM),
                        );
                        ui.add_space(10.);
                        ui.label(
                            RichText::new("This image has changes that haven't been saved.")
                                .size(11.)
                                .color(Color32::from_gray(142)),
                        );
                    });

                ui.add_space(section_gap);
                let (separator, _) = ui.allocate_exact_size(vec2(width, 1.), Sense::hover());
                ui.painter().hline(
                    separator.x_range().expand(f32::from(padding)),
                    separator.center().y,
                    border,
                );
                ui.add_space(section_gap);

                let actions = |ui: &mut Ui| {
                    let button_width = |natural| if stacked { width } else { natural };
                    let first = ui.add(
                        egui::Button::new(
                            RichText::new("SAVE A COPY")
                                .size(12.)
                                .strong()
                                .color(crate::ui_chrome::TEXT_PRIMARY),
                        )
                        .min_size(vec2(button_width(106.), 36.))
                        .corner_radius(4)
                        .fill(crate::ui_chrome::ACCENT_SURFACE)
                        .stroke(Stroke::new(1., ACCENT)),
                    );
                    save |= first.clicked();
                    if stacked {
                        ui.add_space(button_gap);
                    }
                    let secondary = |text, width| {
                        egui::Button::new(RichText::new(text).size(12.).color(CREAM))
                            .min_size(vec2(button_width(width), 36.))
                            .corner_radius(4)
                            .fill(Color32::TRANSPARENT)
                            .stroke(border)
                    };
                    discard |= ui.add(secondary("DISCARD", 82.)).clicked();
                    if stacked {
                        ui.add_space(button_gap);
                    }
                    let last = ui.add(secondary("CANCEL", 74.));
                    if self.leave_focus {
                        // The underlying Close button may have opened the
                        // modal during this pointer release. Let that click
                        // finish before transferring focus to Cancel.
                        if ui.input(|input| input.pointer.any_released()) {
                            ui.ctx().request_repaint();
                        } else {
                            last.request_focus();
                            self.leave_focus = false;
                        }
                    }
                    cancel |= last.clicked();
                    focus_cycle = Some((first.id, last.id));
                };
                if stacked {
                    ui.vertical(actions);
                } else {
                    ui.horizontal(actions);
                }
            });
        if let Some((first, last)) = focus_cycle {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        cancel |= !self.saving && modal.should_close();
        if save {
            self.open_save();
            if self.save_dialog.is_some() {
                self.save_then_leave = true;
            }
        }
        if discard {
            self.worker.cancel();
            self.completed = self.leave.take();
            self.confirm_leave = false;
        }
        if cancel {
            self.leave = None;
            self.confirm_leave = false;
            self.save_then_leave = false;
        }
    }
}
