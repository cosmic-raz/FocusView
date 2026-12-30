//! Info histogram state. No source reads, pixel calculations or native work on
//! the GUI thread. The optional worker borrows the already loaded bitmap.
use crate::telemetry_runtime::{Capture, Runtime};
use eframe::egui::{self, TextureHandle};
use std::time::Duration;

#[derive(Default)]
pub struct Panel {
    runtime: Option<Runtime>,
    current: Option<Capture>,
    request: Option<u64>,
    texture: Option<TextureHandle>,
    message: String,
    closing: bool,
    failed_start: bool,
}
impl Panel {
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        match runtime.poll() {
            Ok(events) => {
                for event in events {
                    if self.request != Some(event.id) || self.current.is_none() {
                        continue;
                    }
                    match event.result {
                        Ok(pixels) => {
                            self.texture = Some(ctx.load_texture(
                                "focusview-rgb-histogram",
                                egui::ColorImage::from_rgba_unmultiplied([256, 100], &pixels),
                                egui::TextureOptions::LINEAR,
                            ));
                            self.message.clear();
                        }
                        Err(error) => {
                            self.texture = None;
                            self.message = error;
                        }
                    }
                }
            }
            Err(error) => {
                self.texture = None;
                self.message = error;
                self.failed_start = true;
                runtime.stop();
            }
        }
        if runtime.stopping() {
            if runtime.stopped() {
                self.runtime = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(10));
            }
        }
    }
    pub fn sync(&mut self, ctx: &egui::Context, capture: Option<Capture>) {
        self.poll(ctx);
        let capture = if self.closing { None } else { capture };
        let same = match (&self.current, &capture) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.current = capture;
            self.request = None;
            self.texture = None;
            self.message.clear();
            self.failed_start = false;
        }
        if self.current.is_none() {
            if let Some(runtime) = &mut self.runtime {
                runtime.stop();
                ctx.request_repaint_after(Duration::from_millis(10));
            }
            return;
        }
        if self.failed_start || self.request.is_some() {
            return;
        }
        if self.runtime.as_ref().is_some_and(Runtime::stopping) {
            ctx.request_repaint_after(Duration::from_millis(10));
            return;
        }
        if self.runtime.is_none() {
            match Runtime::start(ctx.clone()) {
                Ok(runtime) => self.runtime = Some(runtime),
                Err(error) => {
                    self.message = error;
                    self.failed_start = true;
                    return;
                }
            }
        }
        match self
            .runtime
            .as_mut()
            .unwrap()
            .request(self.current.as_ref().unwrap().clone())
        {
            Ok(id) => {
                self.request = Some(id);
                self.message = "Calculating histogram…".into();
            }
            Err(error) => {
                self.message = error;
                self.failed_start = true;
                self.runtime.as_mut().unwrap().stop();
            }
        }
    }
    pub fn show(&self, ui: &mut egui::Ui) {
        if let Some(texture) = &self.texture {
            let width = ui.available_width().min(256.);
            ui.add(
                egui::Image::new((texture.id(), egui::vec2(width, width * 100. / 256.)))
                    .alt_text("Loaded image red, green and blue histogram"),
            );
        } else {
            crate::ui_accessibility::announce(ui.label(if self.message.is_empty() {
                "Waiting for a loaded image"
            } else {
                &self.message
            }));
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        self.closing = requested;
        if !requested {
            return None;
        }
        self.current = None;
        self.request = None;
        self.texture = None;
        self.runtime.as_mut().map(|runtime| {
            runtime.stop();
            runtime.stopped()
        })
    }
}
