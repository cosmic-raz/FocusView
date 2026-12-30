//! Optional subject surface. Owns UI intent/texture only; the independent worker
//! owns source validation, sessions, masks, refinement and protected output.
use eframe::egui::{self, Color32, TextureHandle};
use focusview_analysis::Identity;
use focusview_background::{Command, Effect, Output, Service};
use focusview_matte::{Mode, Point, Stroke};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
pub struct Panel {
    pub visible: bool,
    service: Option<Service>,
    stopping: bool,
    closing: bool,
    id: u64,
    pending_render: bool,
    source: Option<Identity>,
    requested: Option<PathBuf>,
    texture: Option<TextureHandle>,
    kind: u8,
    sigma: f64,
    color: [u8; 4],
    mode: Mode,
    radius: f32,
    strokes: Vec<Stroke>,
    drawing: Option<Stroke>,
    dirty: bool,
    output: String,
    status: String,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            visible: false,
            service: None,
            stopping: false,
            closing: false,
            id: 0,
            pending_render: false,
            source: None,
            requested: None,
            texture: None,
            kind: 0,
            sigma: 6.,
            color: [0x22, 0x44, 0x66, 255],
            mode: Mode::Protect,
            radius: 0.025,
            strokes: Vec::new(),
            drawing: None,
            dirty: false,
            output: String::new(),
            status: "Subject tool is off. No model loaded.".into(),
        }
    }
}
impl Panel {
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        if !self.visible {
            self.deactivate();
        } else if self.service.is_none() {
            self.status = "Subject tool is off. Detect the current image to start.".into();
        }
    }
    pub fn hide(&mut self) {
        if self.visible {
            self.toggle();
        }
    }
    fn deactivate(&mut self) {
        if let Some(service) = &mut self.service {
            service.request_stop();
            self.stopping = true;
        }
        self.source = None;
        self.requested = None;
        self.texture = None;
        self.strokes.clear();
        self.drawing = None;
    }
    fn effect(&self) -> Effect {
        match self.kind {
            1 => Effect::Blur { sigma: self.sigma },
            2 => Effect::Replace(self.color),
            _ => Effect::Remove,
        }
    }
    fn busy(&self) -> bool {
        self.stopping || self.service.as_ref().is_some_and(Service::is_busy)
    }
    fn send(&mut self, command: Command) {
        let render_request = matches!(&command, Command::Detect { .. } | Command::Preview { .. });
        let result = (|| {
            if self.service.is_none() {
                let root = crate::model_ui::private_root()?;
                self.service = Some(Service::start(
                    root.join("isnet"),
                    root.join("onnx-1.24.4"),
                )?);
            }
            let next = self.id.wrapping_add(1);
            self.service.as_mut().unwrap().submit(next, command)?;
            self.id = next;
            self.pending_render = render_request;
            Ok::<_, String>(())
        })();
        self.status = match result {
            Ok(()) => "Processing on this PC…".into(),
            Err(e) => e,
        };
    }
    fn preview(&mut self) {
        if let Some(source) = self.source.clone() {
            self.send(Command::Preview {
                source,
                effect: self.effect(),
                strokes: self.strokes.clone(),
            });
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(service) = &mut self.service {
            if let Some(event) = service.poll() {
                if event.id == self.id {
                    match event.result {
                        Ok(Output::Preview {
                            source,
                            image,
                            detected,
                        }) if !self.stopping => {
                            self.texture = Some(ctx.load_texture(
                                format!("subject-preview-{}", self.id),
                                egui::ColorImage::from_rgba_unmultiplied(
                                    [image.width as usize, image.height as usize],
                                    &image.rgba,
                                ),
                                egui::TextureOptions::LINEAR,
                            ));
                            self.source = Some(source);
                            self.drawing = None;
                            self.dirty = false;
                            self.status = format!(
                                "{} Preview {} × {}. Save a Copy exports source dimensions.",
                                if detected {
                                    "Subject detected."
                                } else {
                                    "Selection updated."
                                },
                                image.width,
                                image.height
                            );
                        }
                        Ok(Output::Exported { target, size, .. }) => {
                            self.status =
                                format!("Saved {} × {} to {}", size[0], size[1], target.display())
                        }
                        Ok(Output::Unloaded) => {
                            self.source = None;
                            self.texture = None;
                            self.strokes.clear();
                            self.drawing = None;
                            self.status = "Subject model and selection unloaded.".into();
                        }
                        Ok(_) => {}
                        Err(error) => {
                            self.status = error;
                            // A destination/copy failure does not change the
                            // reviewed mask or effect. Choosing a new filename
                            // can retry without recomputing the preview.
                            self.dirty |= self.pending_render;
                        }
                    }
                }
                if event.fatal {
                    service.request_stop();
                    self.stopping = true;
                }
            }
            if self.stopping && service.is_finished() {
                let _ = service.finish();
                self.service = None;
                self.stopping = false;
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
    pub fn show(&mut self, ctx: &egui::Context, current: Option<&Path>) {
        if !self.visible {
            return;
        }
        if self
            .requested
            .as_deref()
            .is_some_and(|p| Some(p) != current)
        {
            self.deactivate();
            self.status = "Selection changed. Detect the current image to start again.".into();
        }
        let mut open = true;
        egui::Window::new("SUBJECT / BACKGROUND").id(egui::Id::new("focusview-subject-panel")).open(&mut open).default_size([720.,650.]).max_size(ctx.content_rect().size()-egui::vec2(24.,32.)).vscroll(true).show(ctx,|ui|{
   ui.label("Remove, blur or replace the background on this PC. Needs SUBJECT and AI RUNTIME in Models.");
   ui.label("Preview and PNG copies use sRGB8. Originals stay unchanged; CMYK is normalized to RGB before effects.");
   ui.label(current.and_then(Path::file_name).map_or_else(||"Select a still image.".into(),|s|format!("Source: {}",s.to_string_lossy())));
   let busy=self.busy();
   ui.horizontal_wrapped(|ui|{
    if ui.add_enabled(!busy&&current.is_some(),egui::Button::new("DETECT SUBJECT")).clicked(){
     let source=current.unwrap().to_owned();self.requested=Some(source.clone());self.source=None;self.texture=None;self.strokes.clear();self.drawing=None;
     if self.output.is_empty(){self.output=source.with_file_name(format!("{}_subject.png",source.file_stem().unwrap_or_default().to_string_lossy())).display().to_string();}
     self.send(Command::Detect{source,effect:self.effect()});
    }
    if ui.add_enabled(!busy&&self.service.is_some(),egui::Button::new("UNLOAD")).clicked(){self.send(Command::Unload);}
    if busy&&ui.button("CANCEL").clicked()&&let Some(service)=&self.service{service.cancel();}
   });
   ui.add_enabled_ui(!self.busy(),|ui|{
    ui.horizontal_wrapped(|ui|{
     self.dirty|=ui.selectable_value(&mut self.kind,0,"REMOVE").changed();self.dirty|=ui.selectable_value(&mut self.kind,1,"BLUR").changed();self.dirty|=ui.selectable_value(&mut self.kind,2,"REPLACE").changed();
     if self.kind==1{self.dirty|=ui.add(egui::Slider::new(&mut self.sigma,1.0..=64.0).text("Blur")).changed();}
     if self.kind==2{let label=ui.label("Replacement color");self.dirty|=ui.color_edit_button_srgba_unmultiplied(&mut self.color).labelled_by(label.id).changed();}
    });
    ui.horizontal_wrapped(|ui|{
     ui.selectable_value(&mut self.mode,Mode::Protect,"PROTECT SUBJECT");ui.selectable_value(&mut self.mode,Mode::Remove,"REMOVE BACKGROUND");
     ui.add(egui::Slider::new(&mut self.radius,0.001..=0.25).text("Brush radius").logarithmic(true));
    });
    ui.label("Brush marks refine the selection; they are not painted into the copy.");
    ui.horizontal_wrapped(|ui|{
     if ui.add_enabled(self.source.is_some(),egui::Button::new("UPDATE PREVIEW")).clicked(){self.preview();}
     if ui.add_enabled(!self.strokes.is_empty(),egui::Button::new("UNDO CORRECTION")).clicked(){self.strokes.pop();self.dirty=true;self.preview();}
     if ui.add_enabled(!self.strokes.is_empty(),egui::Button::new("RESET SELECTION")).clicked(){self.strokes.clear();self.dirty=true;self.preview();}
     ui.label(format!("CORRECTIONS: {} / 128",self.strokes.len()));
    });
   });
   self.canvas(ui);
   ui.label(&self.status);
   ui.separator();
   let output_label=ui.label("Save a new PNG copy");
   ui.add(egui::TextEdit::singleline(&mut self.output).hint_text("Absolute PNG filename").char_limit(32768).desired_width(f32::INFINITY)).labelled_by(output_label.id);
   if self.dirty&&self.source.is_some(){ui.label("Update the preview to review your changes before saving.");}
   if ui.add_enabled(!self.busy()&&!self.dirty&&self.source.is_some()&&!self.output.trim().is_empty(),egui::Button::new("SAVE A COPY")).clicked(){self.send(Command::Export{source:self.source.clone().unwrap(),effect:self.effect(),strokes:self.strokes.clone(),target:PathBuf::from(self.output.trim())});}
  });
        if !open {
            self.hide();
        }
    }
    fn canvas(&mut self, ui: &mut egui::Ui) {
        let Some(texture) = &self.texture else {
            return;
        };
        let natural = texture.size_vec2();
        let scale = (ui.available_width() / natural.x)
            .min(320. / natural.y)
            .min(1.);
        let (rect, response) = ui.allocate_exact_size(natural * scale, egui::Sense::drag());
        let painter = ui.painter_at(rect);
        for y in 0..((rect.height() / 24.).ceil() as usize) {
            for x in 0..((rect.width() / 24.).ceil() as usize) {
                let start = rect.min + egui::vec2(x as f32 * 24., y as f32 * 24.);
                painter.rect_filled(
                    egui::Rect::from_min_size(start, egui::vec2(24., 24.)).intersect(rect),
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
        if !self.busy() && self.source.is_some() {
            if response.drag_started_by(egui::PointerButton::Primary)
                && self.strokes.len() < focusview_matte::MAX_STROKES
            {
                self.drawing = Some(Stroke {
                    mode: self.mode,
                    radius: self.radius,
                    points: Vec::new(),
                });
            }
            let total: usize = self.strokes.iter().map(|s| s.points.len()).sum();
            if (response.dragged_by(egui::PointerButton::Primary)
                || response.drag_started_by(egui::PointerButton::Primary))
                && let Some(pos) = response.interact_pointer_pos()
                && let Some(stroke) = &mut self.drawing
                && stroke.points.len() < 4096
                && total + stroke.points.len() < focusview_matte::MAX_POINTS
            {
                let normalized = (pos - rect.min) / rect.size();
                let point = Point {
                    x: normalized.x.clamp(0., 1.),
                    y: normalized.y.clamp(0., 1.),
                };
                if stroke
                    .points
                    .last()
                    .is_none_or(|p| (p.x - point.x).abs() + (p.y - point.y).abs() > 0.0001)
                {
                    stroke.points.push(point);
                }
            }
            if response.drag_stopped_by(egui::PointerButton::Primary)
                && let Some(stroke) = self.drawing.take()
                && !stroke.points.is_empty()
            {
                self.strokes.push(stroke);
                self.dirty = true;
                self.preview();
            }
        }
        if let Some(stroke) = &self.drawing {
            let points: Vec<_> = stroke
                .points
                .iter()
                .map(|p| rect.min + egui::vec2(p.x * rect.width(), p.y * rect.height()))
                .collect();
            if points.len() > 1 {
                painter.add(egui::Shape::line(
                    points,
                    egui::Stroke::new(
                        2.,
                        if stroke.mode == Mode::Protect {
                            Color32::LIGHT_GREEN
                        } else {
                            Color32::from_rgb(245, 85, 26)
                        },
                    ),
                ));
            }
        }
    }
}
