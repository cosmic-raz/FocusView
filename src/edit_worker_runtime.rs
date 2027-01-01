//! Joined editor task ownership. The GUI can stop and poll without blocking;
//! Drop joins as a fallback without holding task/result locks.
use super::{EditSource, FilterThumbKey, Job, Outcome, execute, render_filter_thumbnails};
use eframe::egui;
use image::RgbaImage;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

pub enum ThumbSource {
    Source(Arc<EditSource>),
    Pixels(Arc<RgbaImage>),
}

impl ThumbSource {
    fn pixels(&self) -> &RgbaImage {
        match self {
            Self::Source(source) => &source.pixels,
            Self::Pixels(pixels) => pixels,
        }
    }
}

#[derive(Default)]
struct WorkerQueue {
    primary: Option<(u64, Job)>,
    thumbnails: Option<(u64, FilterThumbKey, ThumbSource)>,
}

enum WorkItem {
    Primary(u64, Job),
    Thumbnails(u64, FilterThumbKey, ThumbSource),
}

struct Shared {
    queue: Mutex<WorkerQueue>,
    result: Mutex<Option<(u64, Result<Outcome, String>)>>,
    thumb_result: Mutex<Option<(FilterThumbKey, Box<[RgbaImage; 16]>)>>,
    wake: Condvar,
    latest: AtomicU64,
    thumb_latest: AtomicU64,
    cancel: AtomicBool,
    stop: AtomicBool,
}

struct WorkerExit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}
impl Drop for WorkerExit {
    fn drop(&mut self) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        if !self.shared.stop.swap(true, Ordering::AcqRel) {
            self.shared.cancel.store(true, Ordering::Release);
            queue.primary.take();
            queue.thumbnails.take();
            *self.shared.result.lock().unwrap_or_else(|p| p.into_inner()) = Some((
                self.shared.latest.load(Ordering::Acquire),
                Err("The editor worker stopped unexpectedly. Edits are retained.".into()),
            ));
        }
        drop(queue);
        self.ctx.request_repaint();
    }
}

pub struct EditWorker {
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}
impl EditWorker {
    pub fn new(ctx: egui::Context) -> Self {
        Self::start_with(ctx, |job, cancel| execute(job, &|| cancel()))
    }
    fn start_with(
        ctx: egui::Context,
        mut run: impl FnMut(Job, &dyn Fn() -> bool) -> Result<Outcome, String> + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(WorkerQueue::default()),
            result: Mutex::new(None),
            thumb_result: Mutex::new(None),
            wake: Condvar::new(),
            latest: AtomicU64::new(0),
            thumb_latest: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let worker = shared.clone();
        let join = thread::Builder::new()
            .name("focusview-nondestructive-editor".into())
            .spawn(move || {
                let _exit = WorkerExit {
                    shared: worker.clone(),
                    ctx: ctx.clone(),
                };
                loop {
                    let item = {
                        let mut queue = worker.queue.lock().unwrap_or_else(|p| p.into_inner());
                        while queue.primary.is_none()
                            && queue.thumbnails.is_none()
                            && !worker.stop.load(Ordering::Acquire)
                        {
                            queue = worker.wake.wait(queue).unwrap_or_else(|p| p.into_inner());
                        }
                        if worker.stop.load(Ordering::Acquire) {
                            break;
                        }
                        if let Some((id, job)) = queue.primary.take() {
                            WorkItem::Primary(id, job)
                        } else if let Some((seq, key, pixels)) = queue.thumbnails.take() {
                            WorkItem::Thumbnails(seq, key, pixels)
                        } else {
                            continue;
                        }
                    };
                    match item {
                        WorkItem::Primary(id, job) => {
                            let cancelled = || {
                                worker.stop.load(Ordering::Acquire)
                                    || worker.cancel.load(Ordering::Acquire)
                                    || worker.latest.load(Ordering::Acquire) != id
                            };
                            let result = run(job, &cancelled);
                            // A successfully published copy remains success if stop/cancel
                            // races the final no-replace rename. Do not replace it with cancellation.
                            if worker.latest.load(Ordering::Acquire) == id
                                && (!worker.stop.load(Ordering::Acquire)
                                    || matches!(&result, Ok(Outcome::Exported { .. })))
                            {
                                *worker.result.lock().unwrap_or_else(|p| p.into_inner()) =
                                    Some((id, result));
                                ctx.request_repaint();
                            }
                        }
                        WorkItem::Thumbnails(seq, key, thumb_source) => {
                            let cancelled = || {
                                worker.stop.load(Ordering::Acquire)
                                    || worker.thumb_latest.load(Ordering::Acquire) != seq
                            };
                            if let Ok(images) =
                                render_filter_thumbnails(thumb_source.pixels(), &cancelled)
                                && !worker.stop.load(Ordering::Acquire)
                                && worker.thumb_latest.load(Ordering::Acquire) == seq
                            {
                                *worker
                                    .thumb_result
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner()) = Some((key, images));
                                ctx.request_repaint();
                            }
                        }
                    }
                }
            })
            .expect("editor worker");
        Self {
            shared,
            join: Some(join),
        }
    }
    pub fn submit(&self, job: Job) -> Result<u64, String> {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopping() || self.join.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err("The editor worker is stopping or unavailable.".into());
        }
        let id = self
            .shared
            .latest
            .load(Ordering::Acquire)
            .checked_add(1)
            .ok_or("Editor request sequence exhausted")?;
        self.shared.latest.store(id, Ordering::Release);
        self.shared.cancel.store(false, Ordering::Release);
        queue.primary = Some((id, job));
        *self.shared.result.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.shared.wake.notify_one();
        Ok(id)
    }
    pub fn request_filter_thumbnails(&self, key: FilterThumbKey, source: ThumbSource) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopping() || self.join.as_ref().is_none_or(JoinHandle::is_finished) {
            return;
        }
        let seq = self.shared.thumb_latest.fetch_add(1, Ordering::AcqRel) + 1;
        queue.thumbnails = Some((seq, key, source));
        self.shared.wake.notify_one();
    }
    pub fn take_filter_thumbnails(&self) -> Option<(FilterThumbKey, Box<[RgbaImage; 16]>)> {
        self.shared
            .thumb_result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Release);
    }
    pub fn take(&self) -> Option<(u64, Result<Outcome, String>)> {
        self.shared
            .result
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }
    pub fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
    }
    pub fn stop(&mut self) {
        // Serialize stop against request admission; no new task can follow it.
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stop.store(true, Ordering::Release);
        self.cancel();
        queue.primary.take();
        queue.thumbnails.take();
        self.shared.wake.notify_one();
    }
    pub fn stopped(&mut self) -> bool {
        if self.join.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
    }
    #[cfg(test)]
    pub(crate) fn controlled(
        ctx: egui::Context,
        run: impl FnMut(Job, &dyn Fn() -> bool) -> Result<Outcome, String> + Send + 'static,
    ) -> Self {
        Self::start_with(ctx, run)
    }
}
impl Drop for EditWorker {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
#[path = "edit_worker_lifecycle_tests.rs"]
mod lifecycle_tests;
