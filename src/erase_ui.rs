//! Optional mask presentation. The worker owns source proofs, inference and copies.
use crate::model_input::ModelInput;
use eframe::egui::{self, Color32, TextureHandle};
use focusview_analysis::Identity;
use focusview_erase::{Command, Output, Service};
use focusview_matte::{Point, erase::Stroke};
use std::{path::PathBuf, time::Duration};
const ORANGE: Color32 = Color32::from_rgb(245, 85, 26);
pub struct Panel {
    pub visible: bool,
    service: Option<Service>,
    stopping: bool,
    closing: bool,
    id: u64,
    requested: Option<ModelInput>,
    source: Option<Identity>,
    original: Option<TextureHandle>,
    result: Option<TextureHandle>,
    size: Option<[u32; 2]>,
    review: Option<u64>,
    strokes: Vec<Stroke>,
    drawing: Option<Stroke>,
    radius_percent: f32,
    output: String,
    manual_output: bool,
    status: String,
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
            original: None,
            result: None,
            size: None,
            review: None,
            strokes: Vec::new(),
            drawing: None,
            radius_percent: 2.5,
            output: String::new(),
            manual_output: false,
            status: "Erase is off. Open Canvas to mark the current image.".into(),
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
            self.status = "Erase is off. Open Canvas to mark the current image.".into();
        }
    }
    pub fn hide(&mut self) {
        if self.visible {
            self.toggle();
        }
    }
    fn clear_review(&mut self) {
        self.result = None;
        self.review = None;
        self.last_copy = None;
    }
    fn clear_canvas(&mut self) {
        self.clear_review();
        self.original = None;
        self.source = None;
        self.size = None;
        self.strokes.clear();
        self.drawing = None;
    }
    fn deactivate(&mut self) {
        if let Some(s) = &mut self.service {
            s.request_stop();
            self.stopping = true;
            self.status = "Stopping erase and releasing the canvas…".into();
        }
        self.clear_canvas();
        self.requested = None;
    }
    fn busy(&self) -> bool {
        self.stopping || self.service.as_ref().is_some_and(Service::is_busy)
    }
    fn send(&mut self, command: Command) {
        let preparing = matches!(
            &command,
            Command::Prepare(_) | Command::PrepareEdited { .. }
        );
        let result = (|| {
            if self.service.is_none() {
                let root = crate::model_ui::private_root()?;
                self.service = Some(Service::start(root.join("lama"), root.join("onnx-1.24.4"))?);
            }
            let id = self.id.wrapping_add(1);
            self.service.as_mut().unwrap().submit(id, command)?;
            self.id = id;
            Ok::<_, String>(())
        })();
        self.status = match result {
            Ok(()) => {
                if preparing {
                    "Opening canvas on this PC…".into()
                } else {
                    "Processing on this PC…".into()
                }
            }
            Err(e) => e,
        };
    }
    fn prepare(&mut self, input: &ModelInput) {
        let path = input.path.as_path();
        self.clear_canvas();
        self.requested = Some(input.clone());
        if !self.manual_output {
            self.output = path
                .with_file_name(format!(
                    "{}-erased.png",
                    path.file_stem().unwrap_or_default().to_string_lossy()
                ))
                .to_string_lossy()
                .into_owned();
        }
        self.send(match &input.edits {
            Some(edits) => Command::PrepareEdited {
                source: path.to_owned(),
                edits: edits.clone(),
            },
            None => Command::Prepare(path.to_owned()),
        });
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(e) = self.service.as_mut().and_then(Service::poll) {
            if e.id == self.id && !self.stopping {
                match e.result {
                    Ok(Output::Preview(p)) => {
                        let tex = ctx.load_texture(
                            format!("erase-{}-{}", self.id, p.review.is_some()),
                            egui::ColorImage::from_rgba_unmultiplied(
                                [p.size[0] as usize, p.size[1] as usize],
                                &p.rgba,
                            ),
                            egui::TextureOptions::LINEAR,
                        );
                        self.size = Some(p.full_size);
                        if let Some(review) = p.review {
                            self.review = Some(review);
                            self.result = Some(tex);
                            self.status = "Review the filled area, then Save a Copy.".into();
                        } else {
                            self.clear_canvas();
                            self.source = Some(p.source);
                            self.original = Some(tex);
                            self.size = Some(p.full_size);
                            self.status = "Canvas ready. Mark an area, then choose ERASE.".into();
                        }
                    }
                    Ok(Output::Exported { target, size, .. }) => {
                        self.status =
                            format!("Saved {} × {} to {}", size[0], size[1], target.display());
                        self.last_copy = Some(target);
                    }
                    Ok(Output::Unloaded) => {
                        self.clear_canvas();
                        self.requested = None;
                        self.status = "Erase model and canvas unloaded.".into();
                    }
                    Ok(Output::Applied(_)) => {
                        self.status = "Unexpected editor-only erase result.".into();
                    }
                    Err(error) => {
                        self.status = error;
                        if !e.cache_valid {
                            self.clear_review();
                        }
                        if !e.prepared {
                            self.clear_canvas();
                        }
                    }
                }
            }
            if e.fatal
                && let Some(s) = &mut self.service
            {
                s.request_stop();
                self.stopping = true;
            }
        }
        if self.stopping && self.service.as_ref().is_some_and(Service::is_finished) {
            if let Some(mut s) = self.service.take() {
                let _ = s.finish();
            }
            self.stopping = false;
            if self.visible && self.requested.is_none() {
                self.status = "Erase is off. Open Canvas to mark the current image.".into();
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
            self.status = "Image or edits changed. Open Canvas to start again.".into();
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, current: Option<&ModelInput>) -> Option<PathBuf> {
        self.sync_input(current);
        if !self.visible {
            return None;
        }
        let mut open = true;
        let mut open_copy = None;
        egui::Window::new("ERASE")
            .id(egui::Id::new("focusview-erase-panel"))
            .open(&mut open)
            .default_size([760., 720.])
            .max_size(ctx.content_rect().size() - egui::vec2(24., 32.))
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Remove marked areas on this PC. Needs ERASE and AI RUNTIME in Models.");
                ui.label(
                    "AI fills the marked area and feathers its edges. PNG copies are opaque sRGB8.",
                );
                if current.is_some_and(|input| input.edits.is_some()) {
                    ui.label("Using the editor's current unsaved edits.");
                }
                ui.label(
                    current
                        .and_then(|input| input.path.file_name())
                        .map_or_else(
                            || "Select a still image.".into(),
                            |p| format!("Source: {}", p.to_string_lossy()),
                        ),
                );
                let busy = self.busy();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!busy && current.is_some(), egui::Button::new("OPEN CANVAS"))
                        .clicked()
                    {
                        self.prepare(current.unwrap());
                    }
                    if ui
                        .add_enabled(
                            !busy
                                && self.source.is_some()
                                && !self.strokes.is_empty()
                                && self.drawing.is_none(),
                            egui::Button::new("ERASE"),
                        )
                        .clicked()
                    {
                        self.clear_review();
                        self.send(Command::Generate {
                            source: self.source.clone().unwrap(),
                            strokes: self.strokes.clone(),
                        });
                    }
                    if ui
                        .add_enabled(!busy && self.service.is_some(), egui::Button::new("UNLOAD"))
                        .clicked()
                    {
                        self.send(Command::Unload);
                    }
                    if busy
                        && ui.button("CANCEL").clicked()
                        && let Some(s) = &self.service
                    {
                        s.cancel();
                    }
                });
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        if let Some(stage) = self.service.as_ref().and_then(Service::progress) {
                            ui.label(match stage {
                                focusview_erase::Stage::Preparing => "Preparing image…",
                                focusview_erase::Stage::Inpainting => "Filling marked area…",
                                focusview_erase::Stage::Composing => "Finishing image…",
                            });
                        }
                    });
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.radius_percent, 0.25..=25.)
                            .text("Brush radius %"),
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.strokes.is_empty(), egui::Button::new("UNDO STROKE"))
                            .clicked()
                        {
                            self.strokes.pop();
                            self.clear_review();
                            self.status = "Mask changed. Choose ERASE to review it.".into();
                        }
                        if ui
                            .add_enabled(
                                !self.strokes.is_empty() || self.drawing.is_some(),
                                egui::Button::new("CLEAR MASK"),
                            )
                            .clicked()
                        {
                            self.strokes.clear();
                            self.drawing = None;
                            self.clear_review();
                            self.status = "Mask cleared. Mark an area to erase.".into();
                        }
                    });
                });
                if let Some(original) = self.original.clone() {
                    ui.label("MARK THE ORIGINAL");
                    self.canvas(ui, &original, !busy);
                }
                ui.label(format!(
                    "STROKES: {} / {}",
                    self.strokes.len(),
                    focusview_matte::MAX_STROKES
                ));
                if let Some(result) = &self.result {
                    ui.label("REVIEW RESULT");
                    paint(ui, result, egui::Sense::hover());
                }
                ui.label(&self.status);
                if let Some([w, h]) = self.size {
                    ui.label(format!("OUTPUT: {w} × {h} · PNG / sRGB8"));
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
                if ui
                    .add_enabled(
                        !busy
                            && self.review.is_some()
                            && self.source.is_some()
                            && !self.output.trim().is_empty(),
                        egui::Button::new("SAVE A COPY"),
                    )
                    .clicked()
                {
                    self.send(Command::Export {
                        source: self.source.clone().unwrap(),
                        review: self.review.unwrap(),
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
    fn canvas(&mut self, ui: &mut egui::Ui, texture: &TextureHandle, enabled: bool) {
        let (rect, response) = paint(
            ui,
            texture,
            if enabled {
                egui::Sense::drag()
            } else {
                egui::Sense::hover()
            },
        );
        let total: usize = self.strokes.iter().map(|s| s.points.len()).sum();
        if enabled && response.drag_started_by(egui::PointerButton::Primary) {
            if self.strokes.len() < focusview_matte::MAX_STROKES
                && total < focusview_matte::MAX_POINTS
            {
                self.clear_review();
                self.drawing = Some(Stroke {
                    radius: self.radius_percent / 100.,
                    points: Vec::new(),
                });
            } else {
                self.status = "Mask limit reached. Undo a stroke or Clear Mask.".into();
            }
        }
        if enabled
            && (response.dragged_by(egui::PointerButton::Primary)
                || response.drag_started_by(egui::PointerButton::Primary))
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(s) = &mut self.drawing
            && s.points.len() < 4096
            && total + s.points.len() < focusview_matte::MAX_POINTS
        {
            let p = (pos - rect.min) / rect.size();
            let point = Point {
                x: p.x.clamp(0., 1.),
                y: p.y.clamp(0., 1.),
            };
            if s.points
                .last()
                .is_none_or(|p| (p.x - point.x).abs() + (p.y - point.y).abs() > 0.0001)
            {
                s.points.push(point);
            }
        }
        if enabled
            && response.drag_stopped_by(egui::PointerButton::Primary)
            && let Some(s) = self.drawing.take()
            && !s.points.is_empty()
        {
            self.strokes.push(s);
            self.status = "Mask changed. Choose ERASE to review it.".into();
        }
        let painter = ui.painter_at(rect);
        for s in self.strokes.iter().chain(self.drawing.iter()) {
            let points: Vec<_> = s
                .points
                .iter()
                .map(|p| rect.min + egui::vec2(p.x * rect.width(), p.y * rect.height()))
                .collect();
            let radius = s.radius * rect.width().min(rect.height());
            if let (Some(&first), Some(&last)) = (points.first(), points.last()) {
                painter.circle_filled(first, radius, ORANGE);
                painter.circle_filled(last, radius, ORANGE);
                if points.len() > 1 {
                    painter.add(egui::Shape::line(
                        points,
                        egui::Stroke::new(radius * 2., ORANGE),
                    ));
                }
            }
        }
    }
}
fn paint(
    ui: &mut egui::Ui,
    texture: &TextureHandle,
    sense: egui::Sense,
) -> (egui::Rect, egui::Response) {
    let natural = texture.size_vec2();
    let scale = (ui.available_width() / natural.x).min(320. / natural.y);
    let (rect, response) = ui.allocate_exact_size(natural * scale, sense);
    let p = ui.painter_at(rect);
    for y in 0..(rect.height() / 24.).ceil() as usize {
        for x in 0..(rect.width() / 24.).ceil() as usize {
            p.rect_filled(
                egui::Rect::from_min_size(
                    rect.min + egui::vec2(x as f32 * 24., y as f32 * 24.),
                    egui::vec2(24., 24.),
                )
                .intersect(rect),
                0.,
                if (x + y) % 2 == 0 {
                    Color32::from_gray(22)
                } else {
                    Color32::from_gray(38)
                },
            );
        }
    }
    p.image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
        Color32::WHITE,
    );
    (rect, response)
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
    fn recipe_or_digest_change_clears_review_copy_and_mask() {
        let original = input();
        let mut panel = Panel {
            visible: true,
            requested: Some(original.clone()),
            last_copy: Some("copy.png".into()),
            review: Some(7),
            ..Default::default()
        };
        panel.size = Some([10, 20]);
        panel.strokes = vec![Stroke {
            radius: 0.1,
            points: vec![Point { x: 0.5, y: 0.5 }],
        }];
        panel.sync_input(Some(&original));
        assert!(panel.last_copy.is_some() && panel.review.is_some());
        let mut changed = original.clone();
        let focusview_edit::InputEdits::Snapshot { recipe, .. } = changed.edits.as_mut().unwrap()
        else {
            panic!("expected editor snapshot");
        };
        recipe.adjustments.exposure = 1.;
        panel.sync_input(Some(&changed));
        assert!(
            panel.requested.is_none()
                && panel.review.is_none()
                && panel.last_copy.is_none()
                && panel.size.is_none()
        );
        assert!(panel.strokes.is_empty() && panel.drawing.is_none());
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
        assert!(panel.review.is_none() && panel.last_copy.is_none());
        assert_eq!(panel.guard_close(true), Some(true));
        assert_eq!(panel.guard_close(false), None);
        assert!(!panel.closing);
    }
}
