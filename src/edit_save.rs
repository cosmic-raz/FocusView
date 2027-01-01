//! Legacy save/revert commands and explicit overwrite consent. Name selection,
//! encoding and atomic filesystem commits stay on the owned editor worker.
use super::*;

fn choose_export_file(
    source: &std::path::Path,
    suffix: &str,
) -> Result<Option<ExportOptions>, &'static str> {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let Some(path) = crate::viewer::native_file_dialog()
        .set_title("Save As")
        .set_file_name(format!("{stem}_{suffix}.jpg"))
        .add_filter("JPEG image", &["jpg", "jpeg"])
        .add_filter("PNG image", &["png"])
        .add_filter("WebP image", &["webp"])
        .add_filter("TIFF image", &["tif", "tiff"])
        .add_filter("Bitmap image", &["bmp"])
        .save_file()
    else {
        return Ok(None);
    };
    let format = ExportFormat::for_path(&path)
        .ok_or("Choose a supported image extension for the exported copy.")?;
    Ok(Some(ExportOptions {
        format,
        path,
        quality: 95,
        matte: [255; 3],
        allow_changed_source: false,
    }))
}

impl EditorScreen {
    pub(crate) fn can_request_native_export(&self) -> bool {
        self.source.is_some()
            && !self.loading
            && !self.tools_blocked()
            && self.drawing.is_empty()
            && !self.crop_enabled
    }

    pub(super) fn request_native_save_as(&mut self) {
        if !self.tools_blocked() && self.export_ready() {
            self.completed = Some(EditorEvent::ChooseExportFile { resize: None });
        }
    }

    pub fn pick_export_file(&mut self, resize: Option<[u32; 2]>) {
        if self.tools_blocked() || !self.export_ready() {
            return;
        }
        let suffix = if resize.is_some() {
            "resized"
        } else if self.dirty() {
            "edited"
        } else {
            "copy"
        };
        match choose_export_file(&self.source_path, suffix) {
            Ok(Some(options)) => self.start_picked_export(options, resize),
            Ok(None) => {}
            Err(error) => self.error = error.into(),
        }
    }

    fn start_picked_export(&mut self, options: ExportOptions, resize: Option<[u32; 2]>) {
        self.save_dialog = Some(SaveDialog {
            focus: true,
            path: display_path(&options.path),
            format: options.format,
            quality: options.quality,
            matte: options.matte,
            allow_changed: false,
            resize,
        });
        self.saved_output_overwrite = Some(false);
        self.submit_export_copy(options, resize);
    }

    pub(super) fn submit_export_copy(&mut self, options: ExportOptions, resize: Option<[u32; 2]>) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.render_due = None;
        self.commit_draft();
        let mut recipe = self.effective();
        if let Some([width, height]) = resize {
            recipe.geometry.push(Geometry::Resize { width, height });
        }
        match self.worker.submit(Job::Export {
            source,
            recipe,
            options,
        }) {
            Ok(id) => {
                self.request = id;
                self.saving = true;
                self.rendering = false;
                self.error.clear();
            }
            Err(error) => self.error = error,
        }
    }

    fn legacy_save_ready(&mut self) -> bool {
        if self.loading || self.source.is_none() || self.tools_blocked() {
            return false;
        }
        if !self.dirty() {
            self.show_command_status("There are no edits to save.", false);
            return false;
        }
        if self.crop_enabled || !self.drawing.is_empty() {
            self.error =
                "Apply or cancel the pending crop and finish the drawing gesture before saving."
                    .into();
            return false;
        }
        true
    }

    pub(super) fn save_legacy_copy(&mut self) {
        if self.legacy_save_ready() {
            self.start_legacy_save(false);
        }
    }

    pub(super) fn request_overwrite(&mut self) {
        if self.legacy_save_ready() {
            self.confirm_overwrite = true;
            self.overwrite_focus = true;
        }
    }

    fn start_legacy_save(&mut self, overwrite: bool) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.commit_draft();
        let recipe = self.effective();
        let job = if overwrite {
            Job::Overwrite { source, recipe }
        } else {
            Job::SaveCopy { source, recipe }
        };
        match self.worker.submit(job) {
            Ok(id) => {
                self.request = id;
                self.render_due = None;
                self.rendering = false;
                self.saving = true;
                self.saved_output_overwrite = Some(overwrite);
                self.error.clear();
                self.command_status = None;
            }
            Err(error) => self.error = error,
        }
    }

    pub(super) fn revert_and_close(&mut self) {
        if self.tools_blocked() {
            return;
        }
        self.worker.cancel();
        self.render_due = None;
        self.drawing.clear();
        self.completed = Some(EditorEvent::Exit);
    }

    pub(super) fn overwrite_ui(&mut self, ctx: &egui::Context) {
        if !self.confirm_overwrite {
            return;
        }
        let mut overwrite = false;
        let mut cancel = false;
        let mut cycle = None;
        let filename = self
            .source_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let modal = crate::ui_accessibility::dialog_frame(
            ctx,
            egui::Id::new("editor-overwrite"),
            "Overwrite original image?",
            460.,
            |ui| {
                ui.label("Saving these edits will replace the original file (JPEG/PNG camera & text metadata are preserved with updated orientation; TIFF/BMP/WebP write clean pixel data). FocusView cannot undo this.");
                ui.add_space(6.);
                crate::ui_fonts::request(ctx, &filename);
                let row = egui::Frame::new()
                    .fill(Color32::from_gray(30))
                    .corner_radius(4)
                    .inner_margin(8);
                row.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(egui::RichText::new(filename.as_ref()).strong())
                            .truncate(),
                    )
                    .on_hover_text(self.source_path.display().to_string());
                });
                ui.add_space(8.);
                ui.separator();
                ui.add_space(4.);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let width =
                            ((ui.available_width() - ui.spacing().item_spacing.x) * 0.5).min(100.);
                        let button = crate::ui_accessibility::destructive_button("Overwrite");
                        let replace = crate::ui_accessibility::focus_visible(
                            ui.add_sized([width, 36.], button),
                        );
                        let keep = crate::ui_accessibility::focus_visible(
                            ui.add_sized([width, 36.], egui::Button::new("Cancel")),
                        );
                        if self.overwrite_focus {
                            keep.request_focus();
                            self.overwrite_focus = false;
                        }
                        overwrite = replace.clicked();
                        cancel = keep.clicked();
                        cycle = Some((replace.id, keep.id));
                    },
                );
            },
        );
        if let Some((first, last)) = cycle {
            crate::ui_accessibility::modal_focus_wrap(ctx, first, last, modal.response.layer_id);
        }
        if cancel || modal.should_close() {
            self.confirm_overwrite = false;
        } else if overwrite {
            self.confirm_overwrite = false;
            self.start_legacy_save(true);
        }
    }
}
