//! GUI ownership for immutable favorite order. Native collation stays on the joined worker.
use crate::{
    favorite_paths::Snapshot,
    favorite_projection_runtime::{Capture, Projected, Runtime},
};
use eframe::egui;
use std::{sync::Arc, time::Duration};
struct Cache {
    folders: Snapshot,
    images: Snapshot,
    data: Arc<Projected>,
}
#[cfg(test)]
#[path = "favorite_projection_ui_tests.rs"]
mod tests;
#[derive(Default)]
pub struct Owner {
    runtime: Option<Runtime>,
    current: Option<Capture>,
    request: Option<u64>,
    data: Option<Arc<Projected>>,
    cache: Option<Cache>,
    error: Option<String>,
    failed: bool,
    closing: bool,
    revision: u64,
}
impl Owner {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn data(&self) -> Option<&Projected> {
        self.data.as_deref()
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn hide(&mut self) {
        if self.current.is_some() || self.data.is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
        self.current = None;
        self.request = None;
        self.data = None;
        self.error = None;
        self.failed = false;
        if let Some(runtime) = &mut self.runtime {
            runtime.stop();
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        match runtime.poll() {
            Ok(events) => {
                for event in events {
                    if self.current.is_none() || self.request != Some(event.id) {
                        continue;
                    }
                    match event.result {
                        Ok(projected) => {
                            let data = Arc::new(projected);
                            let capture = self.current.as_ref().unwrap();
                            self.cache = Some(Cache {
                                folders: capture.folders.snapshot(),
                                images: capture.images.snapshot(),
                                data: data.clone(),
                            });
                            self.data = Some(data);
                            self.error = None;
                            self.revision = self.revision.wrapping_add(1);
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.failed = true;
                            self.revision = self.revision.wrapping_add(1);
                        }
                    }
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.failed = true;
                self.data = None;
                runtime.stop();
                self.revision = self.revision.wrapping_add(1);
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
    pub fn sync(&mut self, ctx: &egui::Context, capture: Capture) {
        self.poll(ctx);
        if self.closing {
            self.hide();
            return;
        }
        if !self
            .current
            .as_ref()
            .is_some_and(|current| current.same(&capture))
        {
            self.current = Some(capture);
            self.request = None;
            self.data = None;
            self.error = None;
            self.failed = false;
            self.revision = self.revision.wrapping_add(1);
        }
        if self.data.is_some() || self.failed || self.request.is_some() {
            return;
        }
        let current = self.current.as_ref().unwrap();
        if let Some(cache) = &self.cache
            && cache.folders.matches(&current.folders)
            && cache.images.matches(&current.images)
        {
            self.data = Some(cache.data.clone());
            self.revision = self.revision.wrapping_add(1);
            if let Some(runtime) = &mut self.runtime {
                runtime.stop();
            }
            return;
        }
        if current.folders.is_empty() && current.images.is_empty() {
            let data = Arc::new(Projected::default());
            self.cache = Some(Cache {
                folders: current.folders.snapshot(),
                images: current.images.snapshot(),
                data: data.clone(),
            });
            self.data = Some(data);
            self.revision = self.revision.wrapping_add(1);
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
                    self.error = Some(error);
                    self.failed = true;
                    return;
                }
            }
        }
        match self.runtime.as_mut().unwrap().request(current.clone()) {
            Ok(id) => self.request = Some(id),
            Err(error) => {
                self.error = Some(error);
                self.failed = true;
                self.runtime.as_mut().unwrap().stop();
            }
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        self.closing = requested;
        if !requested {
            return None;
        }
        self.hide();
        self.runtime.as_mut().map(Runtime::stopped)
    }
}
