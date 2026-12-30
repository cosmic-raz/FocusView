//! Captured metadata draft and confirmation. No source or catalog I/O here.
use eframe::egui;
use focusview_metadata_edit::value::Property;
use focusview_metadata_windows::{info::Info, staged::WriteValue};
use std::sync::Arc;
pub struct Dialog {
    pub captured: Arc<Info>,
    property: Property,
    text: String,
    focus: bool,
    error: String,
}

#[cfg(test)]
#[path = "metadata_edit_ui_tests.rs"]
mod tests;
pub enum Action {
    Pending,
    Cancel,
    Save(WriteValue),
    SaveDate(String),
}
impl Dialog {
    pub fn set_error(&mut self, error: String) {
        self.error = error;
    }
    pub fn new(captured: Arc<Info>, property: Property) -> Result<Self, String> {
        let text = match property {
            Property::Title => captured.title.clone()?,
            Property::Keywords => captured
                .keywords
                .as_ref()
                .map(|v| v.join(", "))
                .map_err(Clone::clone)?,
            Property::CameraManufacturer => captured.camera_manufacturer.clone()?,
            Property::CameraModel => captured.camera_model.clone()?,
            Property::DateTaken => captured.date_taken_label.clone(),
        };
        Ok(Self {
            captured,
            property,
            text,
            focus: true,
            error: String::new(),
        })
    }
    pub fn new_with_initial_text(
        captured: Arc<Info>,
        property: Property,
        initial: String,
    ) -> Self {
        Self {
            captured,
            property,
            text: initial,
            focus: true,
            error: String::new(),
        }
    }
    pub fn show(&mut self, ctx: &egui::Context) -> Action {
        let label = match self.property {
            Property::Title => "TITLE",
            Property::Keywords => "KEYWORDS",
            Property::CameraManufacturer => "CAMERA MAKER",
            Property::CameraModel => "CAMERA MODEL",
            Property::DateTaken => "DATE TAKEN",
        };
        let mut action = Action::Pending;
        let mut cycle = None;
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("metadata-edit-dialog"),
            "EDIT IMAGE METADATA",
            520.,
            |ui| {
                ui.spacing_mut().interact_size.y = 36.;
                let footer = 36. + 2. * ui.spacing().item_spacing.y;
                let mut submit_value = false;
                let first = egui::ScrollArea::vertical()
                    .id_salt("metadata-edit-body")
                    .animated(false)
                    .min_scrolled_height(24.)
                    .max_height(crate::ui_accessibility::dialog_body_height(ui, footer))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.label(crate::browser::display_path(self.captured.source.path()));
                        ui.label("Saving changes this file. A recovery copy will be retained.");
                        let id = egui::Id::new("metadata-edit-value");
                        let limit = if self.property == Property::DateTaken {
                            1024
                        } else {
                            focusview_metadata_edit::MAX_TEXT_UNITS
                        };
                        crate::browser_ui::accept_accessible_value(ctx, id, &mut self.text, limit);
                        submit_value = ctx.memory(|m| m.has_focus(id))
                            && ctx.input(|i| {
                                crate::viewer_shortcuts::pressed(
                                    &i.events,
                                    egui::Key::Enter,
                                    egui::Modifiers::NONE,
                                )
                            });
                        let caption = ui.label(label);
                        let input = crate::ui_accessibility::focus_visible(
                            ui.add(
                                egui::TextEdit::singleline(&mut self.text)
                                    .id(id)
                                    .char_limit(limit)
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(caption.id),
                        );
                        ctx.accesskit_node_builder(id, |node| {
                            node.set_label(label);
                            node.set_value(self.text.clone());
                            node.add_action(egui::accesskit::Action::SetValue);
                        });
                        if self.focus {
                            input.request_focus();
                            self.focus = false;
                        }
                        if self.property == Property::Keywords {
                            ui.small("Separate keywords with commas.");
                        }
                        if !self.error.is_empty() {
                            crate::ui_accessibility::announce(
                                ui.colored_label(egui::Color32::from_rgb(245, 85, 26), &self.error),
                            );
                        }
                        input.id
                    })
                    .inner;
                let last = ui
                    .horizontal(|ui| {
                        if ui.button("SAVE METADATA").clicked() || submit_value {
                            if self.property == Property::DateTaken {
                                match focusview_metadata_edit::value::normalize(
                                    self.property,
                                    &self.text,
                                ) {
                                    Ok(Some(_)) => action = Action::SaveDate(self.text.clone()),
                                    Ok(None) => action = Action::Cancel,
                                    Err(error) => self.error = error,
                                }
                            } else {
                                match WriteValue::normalized(self.property, &self.text) {
                                    Ok(Some(value)) => action = Action::Save(value),
                                    Ok(None) => action = Action::Cancel,
                                    Err(error) => self.error = error,
                                }
                            }
                        }
                        let cancel = ui.button("CANCEL");
                        if cancel.clicked() {
                            action = Action::Cancel;
                        }
                        cancel.id
                    })
                    .inner;
                cycle = Some((first, last));
            },
        );
        if let Some((first, last)) = cycle {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if modal.should_close() {
            action = Action::Cancel;
        }
        action
    }
}
