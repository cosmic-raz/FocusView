//! Visible Info state. Native property access and source proof stay off the UI.
use crate::metadata_runtime::{Capture, Worker};
use eframe::egui;
use focusview_metadata_edit::MISSING;
use focusview_metadata_windows::info::Info;
use std::sync::Arc;

#[derive(Default)]
pub struct Panel {
    worker: Option<Worker>,
    capture: Option<Capture>,
    info: Option<Arc<Info>>,
    fields: Vec<(&'static str, String)>,
    message: String,
    closing: bool,
    edit: Option<(Arc<Info>, focusview_metadata_edit::value::Property)>,
}
impl Panel {
    #[cfg(test)]
    pub(crate) fn with_worker(worker: Worker) -> Self {
        Self {
            worker: Some(worker),
            ..Default::default()
        }
    }
    pub fn sync(&mut self, ctx: &egui::Context, capture: Option<Capture>) {
        if self.closing {
            return;
        }
        if self.capture != capture {
            self.capture = capture.clone();
            self.info = None;
            self.edit = None;
            self.fields.clear();
            self.message.clear();
            if let Some(worker) = &self.worker {
                worker.cancel();
            }
            if let Some(capture) = capture {
                if self.worker.is_none() {
                    match Worker::start(ctx.clone()) {
                        Ok(worker) => self.worker = Some(worker),
                        Err(error) => {
                            self.message = error;
                            return;
                        }
                    }
                }
                self.message = "Reading image information…".into();
                if let Err(error) = self.worker.as_ref().expect("Info worker").submit(capture) {
                    self.message = error;
                }
            }
        }
        if self.info.is_none() && self.worker.as_ref().is_some_and(Worker::unavailable) {
            self.message = "Image information worker is unavailable.".into();
        }
        if let Some(completed) = self.worker.as_ref().and_then(Worker::take)
            && self.capture.as_ref() == Some(&completed.capture)
        {
            match completed.info {
                Ok(info) => {
                    self.fields = fields(&info);
                    self.info = Some(info);
                    self.message.clear();
                }
                Err(error) => {
                    self.message = format!("Image information unavailable · {error}");
                }
            }
        }
    }
    pub fn take_edit(&mut self) -> Option<(Arc<Info>, focusview_metadata_edit::value::Property)> {
        self.edit.take()
    }

    pub fn summary(&self) -> Option<([u32; 2], [&str; 3])> {
        let info = self.info.as_ref()?;
        Some((
            [info.width, info.height],
            [&info.technical[0], &info.technical[1], &info.technical[2]],
        ))
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.capture.is_none() {
            return;
        }
        if !self.message.is_empty() {
            crate::ui_accessibility::announce(ui.label(&self.message));
        }
        let Some(info) = self.info.as_ref() else {
            return;
        };
        use focusview_metadata_edit::value::Property;
        let rows = [
            (0, "TITLE", Some((Property::Title, info.title.is_ok()))),
            (1, "TAGS", Some((Property::Keywords, info.keywords.is_ok()))),
            (
                2,
                "MAKER",
                Some((
                    Property::CameraManufacturer,
                    info.camera_manufacturer.is_ok(),
                )),
            ),
            (
                3,
                "MODEL",
                Some((Property::CameraModel, info.camera_model.is_ok())),
            ),
            (5, "DATE CREATED", None),
            (4, "DATE TAKEN", Some((Property::DateTaken, true))),
            (6, "DATE MODIFIED", None),
            (10, "ISO", None),
            (11, "FOCAL LENGTH", None),
            (12, "APERTURE", None),
            (13, "SHUTTER", None),
        ];
        for (index, caption, property) in rows {
            if let Some(heading) = match index {
                2 => Some("CAMERA"),
                10 => Some("EXPOSURE"),
                _ => None,
            } {
                ui.separator();
                crate::ui_chrome::section_heading(ui, heading);
            }
            let (label, value) = &self.fields[index];
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                crate::ui_chrome::field_caption(ui, caption);
                crate::ui_fonts::request(ui.ctx(), value);
                let text = egui::RichText::new(value).size(12.).line_height(Some(14.));
                if let Some((property, readable)) = property {
                    let enabled = !self.closing && readable;
                    ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                    ui.spacing_mut().interact_size.y = 14.;
                    let response = crate::ui_accessibility::focus_visible(
                        ui.add_enabled(enabled, egui::Button::new(text).frame(false).truncate()),
                    )
                    .on_hover_text(value);
                    response.widget_info(|| {
                        let name = if readable && value != "—" {
                            format!("Edit {label}, current value {value}")
                        } else {
                            format!("Edit {label}")
                        };
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name)
                    });
                    response.ctx.accesskit_node_builder(response.id, |node| {
                        node.set_description(value.as_str());
                    });
                    if response.clicked() {
                        self.edit = Some((info.clone(), property));
                    }
                } else {
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(value);
                }
            });
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.worker
            .as_mut()
            .map_or(Some(true), |worker| worker.guard_close(true))
    }
}

#[cfg(test)]
#[path = "metadata_ui_tests.rs"]
mod tests;
fn text(value: &Result<String, String>, blank: bool) -> String {
    match value {
        Ok(value) if !(value.is_empty() || (blank && value.trim().is_empty())) => value.clone(),
        Ok(_) => MISSING.into(),
        Err(error) => format!("Read only · {error}"),
    }
}
fn fields(info: &Info) -> Vec<(&'static str, String)> {
    let keywords = info
        .keywords
        .as_ref()
        .map(|values| values.join(", "))
        .map_err(Clone::clone);
    let mut fields = vec![
        ("Title", text(&info.title, true)),
        ("Keywords", text(&keywords, false)),
        ("Camera maker", text(&info.camera_manufacturer, false)),
        ("Camera model", text(&info.camera_model, false)),
        ("Date taken", info.date_taken_label.clone()),
        ("Created", info.created_label.clone()),
        ("Modified", info.modified_label.clone()),
    ];
    for (label, value) in [
        "Horizontal resolution",
        "Vertical resolution",
        "Bit depth",
        "ISO",
        "Focal length",
        "Aperture",
        "Exposure",
    ]
    .into_iter()
    .zip(&info.technical)
    {
        fields.push((label, value.clone()));
    }
    fields
}
