//! Bounded reusable animation decoding with joined shutdown.
use super::{Sequence, decode};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug)]
struct Job {
    ticket: u64,
    generation: u64,
    path: PathBuf,
    stamp: crate::decoder::SourceStamp,
}
struct State {
    pending: Mutex<Option<Job>>,
    completed: Mutex<Option<ResultMessage>>,
    wake: Condvar,
    ticket: AtomicU64,
    stop: AtomicBool,
}
pub struct ResultMessage {
    pub generation: u64,
    pub path: PathBuf,
    pub stamp: crate::decoder::SourceStamp,
    pub sequence: Result<Option<Sequence>, String>,
}
pub struct Worker {
    shared: Arc<State>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    pub fn start(ctx: eframe::egui::Context) -> Self {
        Self::start_with(ctx, |path, cancel| decode(path, cancel))
    }
    fn start_with(
        ctx: eframe::egui::Context,
        read: impl FnMut(&Path, &dyn Fn() -> bool) -> Result<Option<Sequence>, String> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(State {
            pending: Mutex::new(None),
            completed: Mutex::new(None),
            wake: Condvar::new(),
            ticket: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        });
        let worker = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name("focusview-animation-decoder".into())
            .spawn(move || work_loop(worker, ctx, read))
            .expect("animation worker creation failed");
        Self {
            shared,
            join: Some(join),
        }
    }
    pub fn request(
        &self,
        generation: u64,
        path: PathBuf,
        stamp: crate::decoder::SourceStamp,
    ) -> Result<(), String> {
        let mut pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if self.shared.stop.load(Ordering::Acquire)
            || self
                .join
                .as_ref()
                .is_none_or(std::thread::JoinHandle::is_finished)
        {
            return Err(
                "Animation decoder is stopping or unavailable; still preview retained.".into(),
            );
        }
        let ticket = self
            .shared
            .ticket
            .load(Ordering::Acquire)
            .checked_add(1)
            .ok_or("Animation request sequence exhausted")?;
        self.shared.ticket.store(ticket, Ordering::Release);
        *pending = Some(Job {
            ticket,
            generation,
            path,
            stamp,
        });
        *self
            .shared
            .completed
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
        self.shared.wake.notify_one();
        Ok(())
    }
    pub fn cancel(&self) {
        self.shared.ticket.fetch_add(1, Ordering::AcqRel);
        *self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        *self
            .shared
            .completed
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
    pub fn take(&self) -> Option<ResultMessage> {
        self.shared
            .completed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
    fn stop(&mut self) {
        let mut pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.shared.stop.store(true, Ordering::Release);
        self.shared.ticket.fetch_add(1, Ordering::AcqRel);
        pending.take();
        self.shared.wake.notify_one();
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.stop();
        if self
            .join
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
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
struct Exit {
    shared: Arc<State>,
    ctx: eframe::egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        let mut pending = self
            .shared
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.shared.stop.store(true, Ordering::Release);
        pending.take();
        drop(pending);
        let result = self
            .shared
            .completed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        drop(result);
        self.ctx.request_repaint();
    }
}
fn work_loop(
    state: Arc<State>,
    ctx: eframe::egui::Context,
    mut read: impl FnMut(&Path, &dyn Fn() -> bool) -> Result<Option<Sequence>, String>,
) {
    let _exit = Exit {
        shared: state.clone(),
        ctx: ctx.clone(),
    };
    loop {
        let job = {
            let mut pending = state.pending.lock().unwrap_or_else(|e| e.into_inner());
            while pending.is_none() && !state.stop.load(Ordering::Acquire) {
                pending = state.wake.wait(pending).unwrap_or_else(|e| e.into_inner());
            }
            if state.stop.load(Ordering::Acquire) {
                return;
            }
            pending.take().expect("animation pending")
        };
        let superseded = || {
            state.stop.load(Ordering::Acquire) || state.ticket.load(Ordering::Acquire) != job.ticket
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            read(&job.path, &superseded)
        }))
        .unwrap_or_else(|_| Err("Animation decoding failed; still preview retained.".into()));
        if superseded() {
            continue;
        }
        // Do not queue an unbounded set of finished sequences.
        let stamp = crate::decoder::SourceStamp::read(&job.path);
        let sequence = match stamp {
            Ok(current) if current == job.stamp => result,
            _ => Err("Animation source changed during decoding".into()),
        };
        {
            let mut completed = state.completed.lock().unwrap_or_else(|e| e.into_inner());
            if superseded() {
                continue;
            }
            *completed = Some(ResultMessage {
                generation: job.generation,
                path: job.path,
                stamp: job.stamp,
                sequence,
            });
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
#[path = "m5_animation_runtime_tests.rs"]
mod tests;
