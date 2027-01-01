//! Composition only: subscriptions and catalog mutations remain on their workers.
use super::*;
impl LibraryPanel {
    pub(super) fn stop_watch(&mut self) {
        self.watch_enabled = false;
        if self.watch_job.take().is_some()
            && let Some(service) = &self.service
        {
            service.cancel();
        }
        if let Some(watch) = &mut self.watch {
            watch.begin_shutdown();
        }
    }
    pub(super) fn poll_watch(&mut self, ctx: &egui::Context) {
        if !self.enabled {
            self.stop_watch();
        }
        if !self.watch_enabled {
            if self.watch.as_mut().is_some_and(|w| w.finish()) {
                self.watch = None;
            }
            if self.watch.is_some() {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            return;
        }
        let Some(watch) = &self.watch else { return };
        if let Some(view) = &self.view
            && let Err(error) = watch.set_roots(view.roots.clone())
        {
            self.status = error;
        }
        // User commands and retained-filter work take priority. Events arriving
        // during scans remain bounded pending hints, not queued catalog jobs.
        if !self.busy
            && self.query_at.is_none()
            && !self.stopping
            && let Some(change) = watch.take_due()
            && let Some(service) = &self.service
        {
            let command = if let Some(paths) = &change.paths {
                Command::ReconcilePaths {
                    root: change.root.clone(),
                    paths: paths.clone(),
                }
            } else {
                Command::ReconcileRoot(change.root.clone())
            };
            match service.submit(command) {
                Ok(()) => {
                    self.watch_job = Some(change);
                    self.busy = true;
                    self.status = "Reconciling watched folder…".into();
                }
                Err(error) => {
                    self.status = error;
                    watch.retry(change);
                }
            }
        }
        if let Some(delay) = watch.next_due_in() {
            if self.busy || self.query_at.is_some() || self.stopping {
                ctx.request_repaint_after(delay.max(Duration::from_millis(120)));
            } else if delay.is_zero() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }
}
