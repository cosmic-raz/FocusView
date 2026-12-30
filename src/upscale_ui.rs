//! Optional upscale presentation. Full pixels, sessions and copies stay on its worker.
use crate::model_input::ModelInput;
use eframe::egui::{self, Color32, TextureHandle};
use focusview_analysis::Identity;
use focusview_upscale::{Command, Output, Scale, Service};
use std::{path::PathBuf, time::Duration};
pub struct Panel {
    pub visible: bool,
    service: Option<Service>,
    stopping: bool,
    closing: bool,
    id: u64,
    requested: Option<ModelInput>,
    source: Option<Identity>,
    texture: Option<TextureHandle>,
    scale: Scale,
    reviewed: Option<Scale>,
    size: Option<[u32; 2]>,
    output: String,
    manual_output: bool,
    status: String,
    generating: bool,
    last_copy: Option<PathBuf>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            visible: false,
            service: None,
            stopping: false,
            closing: false,
            id: 0,
            requested: None,
            source: None,
            texture: None,
            scale: Scale::Two,
            reviewed: None,
            size: None,
            output: String::new(),
            manual_output: false,
            status: "Upscale is off. Generate the current image to start.".into(),
            generating: false,
            last_copy: None,
        }
    }
}
impl Panel {
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if !self.visible {
            self.deactivate();
        } else if self.service.is_none() {
            self.status = "Upscale is off. Generate the current image to start.".into();
        }
    }
    pub fn hide(&mut self) {
        if self.visible {
            self.toggle();
        }
    }
    fn clear_review(&mut self) {
        self.source = None;
        self.texture = None;
        self.reviewed = None;
        self.size = None;
        self.last_copy = None;
    }
    fn deactivate(&mut self) {
        if let Some(service) = &mut self.service {
            service.request_stop();
            self.stopping = true;
            self.status = "Stopping upscale and releasing its result…".into();
        }
        self.clear_review();
        self.requested = None;
    }
    fn busy(&self) -> bool {
        self.stopping || self.service.as_ref().is_some_and(Service::is_busy)
    }
    fn send(&mut self, command: Command) {
        let generating = matches!(
            &command,
            Command::Generate { .. } | Command::GenerateEdited { .. }
        );
        let result = (|| {
            if self.service.is_none() {
                let root = crate::model_ui::private_root()?;
                self.service = Some(Service::start(
                    root.join("realesrgan"),
                    root.join("onnx-1.24.4"),
                )?);
            }
            let next = self.id.wrapping_add(1);
            self.service.as_mut().unwrap().submit(next, command)?;
            self.id = next;
            self.generating = generating;
            Ok::<_, String>(())
        })();
        self.status = match result {
            Ok(()) => {
                if generating {
                    "Generating on this PC…".into()
                } else {
                    "Processing on this PC…".into()
                }
            }
            Err(e) => e,
        };
    }
    fn generate(&mut self, input: &ModelInput) {
        let path = input.path.as_path();
        self.clear_review();
        self.requested = Some(input.clone());
        if !self.manual_output {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            self.output = path
                .with_file_name(format!("{stem}-upscaled-{}x.png", self.scale as u8))
                .to_string_lossy()
                .into_owned();
        }
        self.send(match &input.edits {
            Some(edits) => Command::GenerateEdited {
                source: path.to_owned(),
                edits: edits.clone(),
                scale: self.scale,
            },
            None => Command::Generate {
                source: path.to_owned(),
                scale: self.scale,
            },
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let event = self.service.as_mut().and_then(Service::poll);
        if let Some(event) = event {
            if event.id == self.id && !self.stopping {
                match event.result {
                    Ok(Output::Preview(preview)) => {
                        self.texture = Some(ctx.load_texture(
                            format!("upscale-preview-{}", self.id),
                            egui::ColorImage::from_rgba_unmultiplied(
                                [preview.size[0] as usize, preview.size[1] as usize],
                                &preview.rgba,
                            ),
                            egui::TextureOptions::LINEAR,
                        ));
                        self.source = Some(preview.source);
                        self.reviewed = Some(preview.plan.scale);
                        self.size = Some(preview.plan.target);
                        self.status = format!(
                            "Ready: {} × {}. Save a Copy uses these full dimensions.",
                            preview.plan.target[0], preview.plan.target[1]
                        );
                    }
                    Ok(Output::Exported { target, size, .. }) => {
                        self.status =
                            format!("Saved {} × {} to {}", size[0], size[1], target.display());
                        self.last_copy = Some(target);
                    }
                    Ok(Output::Unloaded) => {
                        self.clear_review();
                        self.status = "Upscale model and result unloaded.".into();
                    }
                    Ok(Output::Applied(_)) => {
                        self.clear_review();
                        self.status = "Unexpected editor replacement in Upscale.".into();
                    }
                    Err(error) => {
                        self.status = error;
                        if !event.cache_valid {
                            self.clear_review();
                        }
                    }
                }
            }
            if event.fatal
                && let Some(service) = &mut self.service
            {
                service.request_stop();
                self.stopping = true;
            }
        }
        if self.stopping && self.service.as_ref().is_some_and(Service::is_finished) {
            if let Some(mut service) = self.service.take() {
                let _ = service.finish();
            }
            self.stopping = false;
            if self.visible && self.requested.is_none() {
                self.status = "Upscale is off. Generate the current image to start.".into();
            }
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        let begin = requested && !self.closing;
        self.closing = requested;
        if begin {
            self.deactivate();
        }
        self.closing.then_some(self.service.is_none())
    }
    pub fn sync_input(&mut self, current: Option<&ModelInput>) {
        if self.requested.as_ref().is_some_and(|p| Some(p) != current) {
            self.deactivate();
            self.manual_output = false;
            self.output.clear();
            self.status = "Image or edits changed. Generate to start again.".into();
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, current: Option<&ModelInput>) -> Option<PathBuf> {
        self.sync_input(current);
        if !self.visible {
            return None;
        }
        let mut open = true;
        let mut open_copy = None;
        egui::Window::new("UPSCALE")
            .id(egui::Id::new("focusview-upscale-panel"))
            .open(&mut open)
            .default_size([720., 640.])
            .max_size(ctx.content_rect().size() - egui::vec2(24., 32.))
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Enhance or enlarge on this PC. Needs UPSCALE and AI RUNTIME in Models.");
                ui.label("PNG copies use sRGB8. Alpha is kept; originals stay unchanged.");
                if current.is_some_and(|input| input.edits.is_some()) {
                    ui.label("Using the editor's current unsaved edits.");
                }
                ui.label(
                    current
                        .and_then(|input| input.path.file_name())
                        .map_or_else(
                            || "Select a still image.".into(),
                            |s| format!("Source: {}", s.to_string_lossy()),
                        ),
                );
                let busy = self.busy();
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (scale, label) in [
                            (Scale::Enhance, "ENHANCE 1X"),
                            (Scale::Two, "2X"),
                            (Scale::Four, "4X"),
                            (Scale::Eight, "8X"),
                        ] {
                            if ui.selectable_value(&mut self.scale, scale, label).changed() {
                                self.last_copy = None;
                                self.status =
                                    "Scale changed. Generate to review this choice.".into();
                            }
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!busy && current.is_some(), egui::Button::new("GENERATE"))
                        .clicked()
                    {
                        self.generate(current.unwrap());
                    }
                    if ui
                        .add_enabled(!busy && self.service.is_some(), egui::Button::new("UNLOAD"))
                        .clicked()
                    {
                        self.send(Command::Unload);
                    }
                    if busy
                        && ui.button("CANCEL").clicked()
                        && let Some(service) = &self.service
                    {
                        service.cancel();
                    }
                });
                if busy && self.generating {
                    if let Some(p) = self.service.as_ref().and_then(Service::progress) {
                        ui.add(
                            egui::ProgressBar::new(
                                (p.completed as f32 / p.total.max(1) as f32).clamp(0., 1.),
                            )
                            .text(format!(
                                "Pass {} / {} · tile {} / {}",
                                p.pass, p.passes, p.completed, p.total
                            )),
                        );
                    } else {
                        ui.spinner();
                    }
                }
                self.canvas(ui);
                ui.label(&self.status);
                if let Some([w, h]) = self.size {
                    ui.label(format!("OUTPUT: {w} × {h} · PNG / sRGB8"));
                }
                if self.texture.is_some() && self.reviewed != Some(self.scale) {
                    ui.label("Generate this scale before saving.");
                }
                ui.separator();
                let label = ui.label("Save a new PNG copy");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.output)
                            .hint_text("Absolute PNG filename")
                            .char_limit(32768)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id)
                    .changed()
                {
                    self.manual_output = true;
                }
                let ready = !busy
                    && self.source.is_some()
                    && self.reviewed == Some(self.scale)
                    && !self.output.trim().is_empty();
                if ui
                    .add_enabled(ready, egui::Button::new("SAVE A COPY"))
                    .clicked()
                {
                    self.send(Command::Export {
                        source: self.source.clone().unwrap(),
                        scale: self.scale,
                        target: PathBuf::from(self.output.trim()),
                    });
                }
                if !busy
                    && let Some(path) = &self.last_copy
                    && ui.button("OPEN COPY").clicked()
                {
                    open_copy = Some(path.clone());
                }
            });
        if !open {
            self.hide();
        }
        open_copy
    }
    fn canvas(&self, ui: &mut egui::Ui) {
        let Some(texture) = &self.texture else {
            return;
        };
        let natural = texture.size_vec2();
        let scale = (ui.available_width() / natural.x)
            .min(380. / natural.y)
            .min(1.);
        let (rect, _) = ui.allocate_exact_size(natural * scale, egui::Sense::hover());
        let painter = ui.painter_at(rect);
        for y in 0..((rect.height() / 24.).ceil() as usize) {
            for x in 0..((rect.width() / 24.).ceil() as usize) {
                let p = rect.min + egui::vec2(x as f32 * 24., y as f32 * 24.);
                painter.rect_filled(
                    egui::Rect::from_min_size(p, egui::vec2(24., 24.)).intersect(rect),
                    0.,
                    if (x + y) % 2 == 0 {
                        Color32::from_gray(22)
                    } else {
                        Color32::from_gray(38)
                    },
                );
            }
        }
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> ModelInput {
        ModelInput {
            path: std::env::temp_dir().join("model-input.png"),
            edits: Some(focusview_edit::InputEdits::Snapshot {
                orientation: Default::default(),
                recipe: Default::default(),
                source_sha256: [1; 32],
            }),
        }
    }
    #[test]
    fn recipe_or_digest_change_clears_review_copy_and_generation() {
        let original = input();
        let mut panel = Panel {
            visible: true,
            requested: Some(original.clone()),
            last_copy: Some("copy.png".into()),
            reviewed: Some(Scale::Two),
            ..Default::default()
        };
        panel.size = Some([10, 20]);
        panel.sync_input(Some(&original));
        assert!(panel.last_copy.is_some() && panel.reviewed.is_some());
        let mut changed = original.clone();
        let focusview_edit::InputEdits::Snapshot { recipe, .. } = changed.edits.as_mut().unwrap()
        else {
            panic!("expected editor snapshot");
        };
        recipe.adjustments.exposure = 1.;
        panel.sync_input(Some(&changed));
        assert!(
            panel.requested.is_none()
                && panel.reviewed.is_none()
                && panel.last_copy.is_none()
                && panel.size.is_none()
        );

        panel.requested = Some(original.clone());
        changed = original;
        let focusview_edit::InputEdits::Snapshot { source_sha256, .. } =
            changed.edits.as_mut().unwrap()
        else {
            panic!("expected editor snapshot");
        };
        source_sha256[0] ^= 1;
        panel.sync_input(Some(&changed));
        assert!(panel.requested.is_none());
    }
    #[test]
    fn invalidated_active_worker_is_stopped_and_cannot_publish_late_events() {
        let original = input();
        let mut panel = Panel {
            visible: true,
            requested: Some(original.clone()),
            service: Some(
                Service::start(
                    std::env::temp_dir().join("absent-model"),
                    std::env::temp_dir().join("absent-runtime"),
                )
                .unwrap(),
            ),
            ..Default::default()
        };
        panel.sync_input(None);
        assert!(panel.stopping && panel.requested.is_none());
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while panel.service.is_some() {
            assert!(std::time::Instant::now() < deadline);
            panel.poll(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(panel.reviewed.is_none() && panel.last_copy.is_none());
        assert_eq!(panel.guard_close(true), Some(true));
        assert_eq!(panel.guard_close(false), None);
        assert!(!panel.closing);
    }
}
