//! One explicit library file task, bounded progress/completion and owned join.
use crate::library_jobs::{self, Progress, Report, Request};
use eframe::egui;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
pub struct Worker {
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    result: mpsc::Receiver<Report>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    pub fn discover(ctx: egui::Context) -> Result<Self, String> {
        Self::start_with(ctx, |flag, _| {
            let result = focusview_external_windows::synced_sources::discover(flag);
            let cancelled = flag.load(Ordering::Acquire);
            match result {
                Ok(sources) if !cancelled => Report {
                    effect: crate::file_actions::Effect {
                        message: format!(
                            "{} local synced photo folders found.{}",
                            sources.sources.len(),
                            if sources.limited {
                                " Discovery reached its configured-location limit."
                            } else {
                                ""
                            }
                        ),
                        ..Default::default()
                    },
                    sources: Some(sources),
                    ..Default::default()
                },
                result => Report {
                    cancelled,
                    failed: usize::from(!cancelled),
                    effect: crate::file_actions::Effect {
                        message: if cancelled {
                            "Local synced-folder discovery cancelled.".into()
                        } else {
                            result
                                .err()
                                .unwrap_or_else(|| "Local synced-folder discovery stopped.".into())
                        },
                        failed: !cancelled,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            }
        })
    }
    pub fn start(ctx: egui::Context, request: Request) -> Result<Self, String> {
        Self::start_with(ctx, move |flag, count| {
            library_jobs::run(request, flag, count)
        })
    }
    pub(crate) fn start_with(
        ctx: egui::Context,
        run: impl FnOnce(&AtomicBool, &Progress) -> Report + Send + 'static,
    ) -> Result<Self, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Progress::default());
        let flag = cancel.clone();
        let count = progress.clone();
        let (sender, result) = mpsc::sync_channel(1);
        let join = thread::Builder::new()
            .name("focusview-library-files".into())
            .spawn(move || {
                let report =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&flag, &count)))
                        .unwrap_or_else(|_| failed());
                let _ = sender.try_send(report);
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            progress,
            result,
            join: Some(join),
        })
    }
    pub fn counts(&self) -> (usize, usize) {
        (
            self.progress.inspected.load(Ordering::Acquire),
            self.progress.total.load(Ordering::Acquire),
        )
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn take(&mut self) -> Option<Report> {
        if !self.finished() {
            return None;
        }
        let join = self.join.take()?;
        let _ = join.join();
        Some(self.result.try_recv().unwrap_or_else(|_| failed()))
    }
}
fn failed() -> Report {
    Report {failed:1,effect:crate::file_actions::Effect {message:"Library file job stopped unexpectedly. Completed outputs remain; review the source and destination folders.".into(),failed:true,..Default::default()},..Default::default()}
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn owned_close_retains_committed_result_and_panic_is_visible_once() {
        let ctx = egui::Context::default();
        let (started, ready) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        let mut worker = Worker::start_with(ctx.clone(), move |cancel, progress| {
            progress.inspected.store(1, Ordering::Release);
            progress.total.store(2, Ordering::Release);
            started.send(()).unwrap();
            wait.recv().unwrap();
            assert!(cancel.load(Ordering::Acquire));
            Report {
                completed: 1,
                effect: crate::file_actions::Effect {
                    message: "Committed copy retained".into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(worker.counts(), (1, 2));
        worker.cancel();
        assert!(!worker.finished() && worker.take().is_none());
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !worker.finished() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let report = worker.take().unwrap();
        assert_eq!(report.completed, 1);
        assert_eq!(report.effect.message, "Committed copy retained");
        assert!(worker.take().is_none());
        let mut worker =
            Worker::start_with(ctx, |_, _| panic!("controlled library-job panic")).unwrap();
        while !worker.finished() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(worker.take().unwrap().effect.failed);
        assert!(worker.take().is_none());
    }
    #[test]
    fn fallback_drop_cancels_and_joins_without_a_final_gui_poll() {
        let (started, ready) = mpsc::sync_channel(1);
        let (completed, done) = mpsc::sync_channel(1);
        let worker = Worker::start_with(egui::Context::default(), move |cancel, _| {
            started.send(()).unwrap();
            while !cancel.load(Ordering::Acquire) {
                thread::yield_now();
            }
            completed.send(()).unwrap();
            Report::default()
        })
        .unwrap();
        ready.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(worker);
        done.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}
