//! Accepted leave decisions retain the editor until its owned worker has joined.
//! Maintenance performs no layout/painting and also runs while the window is hidden.
use super::*;
impl EditorScreen {
    pub fn request_quit(&mut self) {
        self.request_leave(EditorEvent::Quit);
    }
    #[cfg(test)]
    pub(crate) fn with_controlled_worker(
        ctx: &egui::Context,
        worker: EditWorker,
        dirty: bool,
    ) -> Self {
        let path = std::env::temp_dir().join(format!(
            "focusview-lifecycle-absent-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut editor = Self::new(ctx, path.clone(), Default::default());
        editor.worker = worker;
        editor.loading = false;
        editor.source = Some(Arc::new(EditSource {
            path,
            sha256: [23; 32],
            pixels: image::RgbaImage::new(6, 4),
            orientation: Default::default(),
        }));
        editor.request = editor
            .worker
            .submit(Job::Preview {
                source: editor.source.as_ref().unwrap().clone(),
                recipe: Default::default(),
            })
            .unwrap();
        if dirty {
            editor.geometry(Geometry::Clockwise, "Rotate");
            editor.render_due = None;
        }
        editor
    }
    pub(super) fn leaving(&self) -> bool {
        matches!(
            self.completed,
            Some(
                EditorEvent::Exit
                    | EditorEvent::Open(_)
                    | EditorEvent::Navigate(_)
                    | EditorEvent::Saved { .. }
                    | EditorEvent::Quit
                    | EditorEvent::Workspace(_)
            )
        )
    }
    pub fn quit_accepted(&self) -> bool {
        matches!(self.completed, Some(EditorEvent::Quit))
    }
    pub fn maintain(&mut self, ctx: &egui::Context) -> Option<EditorEvent> {
        self.poll(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_leave(EditorEvent::Quit);
        }
        self.poll_local_erase(ctx);
        self.poll_super_resolution(ctx);
        self.finish_leave(ctx)
    }
    pub(super) fn finish_leave(&mut self, ctx: &egui::Context) -> Option<EditorEvent> {
        if !self.leaving() {
            return None;
        }
        self.render_due = None;
        self.worker.stop();
        let stopped = self.worker.stopped();
        let erase_stopped = self.erase_tool.stop();
        let upscale_stopped = self.super_resolution.stop();
        if stopped && erase_stopped && upscale_stopped {
            // Observe a copy committed concurrently with cancellation before
            // releasing its source/draft and returning the accepted leave event.
            self.poll(ctx);
            self.completed.take()
        } else {
            ctx.request_repaint_after(Duration::from_millis(30));
            None
        }
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.render_due = None;
        self.worker.stop();
        let stopped = self.worker.stopped();
        let erase_stopped = self.erase_tool.stop();
        let upscale_stopped = self.super_resolution.stop();
        Some(stopped && erase_stopped && upscale_stopped)
    }
}

#[cfg(test)]
#[path = "edit_lifecycle_tests.rs"]
mod tests;
