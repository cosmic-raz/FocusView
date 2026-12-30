//! One lazy, bounded Info reader. Navigation cancels; accepted close joins.
use crate::decoder::SourceStamp;
use eframe::egui;
use focusview_metadata_windows::info::Info;
use std::{
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capture {
    pub pane: usize,
    pub generation: u64,
    pub path: PathBuf,
    pub stamp: SourceStamp,
}
struct Job {
    capture: Capture,
    cancel: Arc<AtomicBool>,
}
#[derive(Default)]
struct State {
    pending: Option<Job>,
    active: Option<Arc<AtomicBool>>,
    result: Option<Completion>,
    stopping: bool,
}
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}
pub struct Completion {
    pub capture: Capture,
    pub info: Result<Arc<Info>, String>,
}
struct Exit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        state.stopping = true;
        state.pending.take();
        state.active.take();
        let result = state.result.take();
        drop(state);
        drop(result);
        self.ctx.request_repaint();
    }
}
pub struct Worker {
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}
impl Worker {
    #[cfg(test)]
    pub(crate) fn controlled(
        ctx: egui::Context,
        read: impl FnMut(&Capture, &AtomicBool) -> Result<Arc<Info>, String> + Send + 'static,
    ) -> Result<Self, String> {
        Self::start_with(ctx, read)
    }
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        Self::start_with(ctx, |capture, cancel| {
            if SourceStamp::read(&capture.path)? != capture.stamp {
                return Err("The source changed before reading image information.".into());
            }
            let decimal = focusview_metadata_windows::locale::decimal()?;
            let info = focusview_metadata_windows::info::read(&capture.path, cancel, &decimal)?;
            if SourceStamp::read(&capture.path)? != capture.stamp {
                return Err("The source changed while reading image information.".into());
            }
            Ok(Arc::new(info))
        })
    }
    fn start_with(
        ctx: egui::Context,
        mut read: impl FnMut(&Capture, &AtomicBool) -> Result<Arc<Info>, String> + Send + 'static,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
        });
        let worker = shared.clone();
        let join = thread::Builder::new()
            .name("focusview-image-information".into())
            .spawn(move || {
                let _exit = Exit {
                    shared: worker.clone(),
                    ctx: ctx.clone(),
                };
                loop {
                    let job = {
                        let mut state = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                        while state.pending.is_none() && !state.stopping {
                            state = worker.wake.wait(state).unwrap_or_else(|p| p.into_inner());
                        }
                        if state.stopping {
                            return;
                        }
                        let job = state.pending.take().expect("pending Info request");
                        state.active = Some(job.cancel.clone());
                        job
                    };
                    let info = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        read(&job.capture, &job.cancel)
                    }))
                    .unwrap_or_else(|_| {
                        Err(
                            "Image information is unavailable; the image can still be viewed."
                                .into(),
                        )
                    });
                    let mut state = worker.state.lock().unwrap_or_else(|p| p.into_inner());
                    state.active = None;
                    if state.stopping {
                        return;
                    }
                    if job.cancel.load(Ordering::Acquire) {
                        continue;
                    }
                    state.result = Some(Completion {
                        capture: job.capture,
                        info,
                    });
                    drop(state);
                    ctx.request_repaint();
                }
            })
            .map_err(|error| format!("Image information worker is unavailable: {error}"))?;
        Ok(Self {
            shared,
            join: Some(join),
        })
    }
    pub fn submit(&self, capture: Capture) -> Result<(), String> {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.stopping || self.join.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err("Image information is stopping or unavailable.".into());
        }
        Self::cancel_state(&mut state);
        state.result = None;
        state.pending = Some(Job {
            capture,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        drop(state);
        self.shared.wake.notify_one();
        Ok(())
    }
    fn cancel_state(state: &mut State) {
        if let Some(active) = &state.active {
            active.store(true, Ordering::Release);
        }
        if let Some(pending) = state.pending.take() {
            pending.cancel.store(true, Ordering::Release);
        }
    }
    pub fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        Self::cancel_state(&mut state);
        state.result = None;
    }
    pub fn unavailable(&self) -> bool {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stopping
    }
    pub fn take(&self) -> Option<Completion> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .result
            .take()
    }
    fn stop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
        state.stopping = true;
        Self::cancel_state(&mut state);
        drop(state);
        self.shared.wake.notify_one();
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.stop();
        if self.join.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        Some(self.join.is_none())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
#[path = "metadata_runtime_tests.rs"]
mod tests;
