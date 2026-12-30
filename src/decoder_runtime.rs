//! Joined foreground/prefetch owners with fixed per-pane request/result slots.
//! Threads capture shared task data, never the external lifetime owner.
use super::*;
use crate::worker_slots::Slots;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Condvar,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Reader = dyn Fn(&Path, SourceStamp, PreviewSize, &dyn Fn() -> bool) -> Result<Option<DecodedFrame>, String>
    + Send
    + Sync;

const PREFETCH_JOIN_WAIT: Duration = Duration::from_millis(40);

struct DecodeJob {
    request: DecodeRequest,
    target: PreviewSize,
}

struct PrefetchPlan {
    ticket: u64,
    candidates: Vec<(PathBuf, PreviewSize)>,
}

struct PrefetchFlight {
    path: PathBuf,
    stamp: SourceStamp,
    target: PreviewSize,
    epoch: u64,
    requested: [Option<u64>; 2],
}

struct PrefetchMailbox {
    pending: Mutex<Option<PrefetchPlan>>,
    wake: Condvar,
    ticket: AtomicU64,
    completed: AtomicU64,
    foreground_busy: AtomicUsize,
    cache_epoch: AtomicU64,
    stopping: AtomicBool,
}
impl PrefetchMailbox {
    fn stop(&self) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        self.stopping.store(true, Ordering::Release);
        self.ticket.fetch_add(1, Ordering::AcqRel);
        *pending = None;
        drop(pending);
        self.wake.notify_one();
    }
}
struct Shared {
    requests: Slots<DecodeJob, 2>,
    results: Slots<DecodeResult, 2>,
    latest: Arc<[AtomicU64; 2]>,
    mailbox: Arc<PrefetchMailbox>,
    cache: Arc<Mutex<PreviewCache>>,
    flight: Mutex<Option<PrefetchFlight>>,
    flight_finished: Condvar,
    fit_edge: AtomicU32,
    stop: AtomicBool,
    failed: AtomicBool,
    ctx: eframe::egui::Context,
}

impl Shared {
    fn flight(&self) -> std::sync::MutexGuard<'_, Option<PrefetchFlight>> {
        self.flight
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn cancel_plan(&self) {
        let mut pending = self
            .mailbox
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.mailbox.ticket.fetch_add(1, Ordering::AcqRel);
        *pending = None;
    }

    fn prioritize(&self, request: &DecodeRequest, target: PreviewSize) {
        let mut active = self.flight();
        if let Some(flight) = active.as_mut() {
            flight.requested[request.pane.index()] = (flight.path == request.path
                && flight.target == target)
                .then_some(request.generation);
        }
        self.cancel_plan();
    }

    fn promoted_frame(
        &self,
        request: &DecodeRequest,
        stamp: SourceStamp,
        target: PreviewSize,
        epoch: u64,
        cancelled: impl Fn() -> bool,
    ) -> Option<Arc<DecodedFrame>> {
        let pane = request.pane.index();
        let deadline = Instant::now() + PREFETCH_JOIN_WAIT;
        let mut active = self.flight();
        while let Some(flight) = active.as_mut() {
            if flight.path != request.path || flight.requested[pane] != Some(request.generation) {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if flight.stamp != stamp || flight.epoch != epoch || cancelled() || remaining.is_zero()
            {
                flight.requested[pane] = None;
                break;
            }
            (active, _) = self
                .flight_finished
                .wait_timeout(active, remaining.min(Duration::from_millis(5)))
                .unwrap_or_else(|poison| poison.into_inner());
        }
        if !cancelled() && self.mailbox.cache_epoch.load(Ordering::Acquire) == epoch {
            lock_cache(&self.cache).get_sized(&request.path, stamp, target)
        } else {
            None
        }
    }
}

struct ActiveFlight<'a>(&'a Shared);

impl Drop for ActiveFlight<'_> {
    fn drop(&mut self) {
        *self.0.flight() = None;
        self.0.flight_finished.notify_all();
    }
}

struct Owner {
    shared: Arc<Shared>,
    joins: Mutex<Vec<JoinHandle<()>>>,
}
impl Owner {
    fn stop(&self) {
        if !self.shared.stop.swap(true, Ordering::AcqRel) {
            self.shared.requests.close();
            self.shared.mailbox.stop();
        }
    }
    fn stopped(&self) -> bool {
        let mut joins = self.joins.lock().unwrap_or_else(|p| p.into_inner());
        let mut finished = Vec::new();
        let mut i = 0;
        while i < joins.len() {
            if joins[i].is_finished() {
                finished.push(joins.swap_remove(i));
            } else {
                i += 1;
            }
        }
        let ready = joins.is_empty();
        drop(joins);
        for join in finished {
            let _ = join.join();
        }
        ready
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.stop();
        let joins = std::mem::take(self.joins.get_mut().unwrap_or_else(|p| p.into_inner()));
        for join in joins {
            let _ = join.join();
        }
    }
}
struct Exit {
    shared: Arc<Shared>,
    foreground: bool,
}
impl Drop for Exit {
    fn drop(&mut self) {
        if self.foreground {
            if !self.shared.stop.load(Ordering::Acquire) {
                self.shared.failed.store(true, Ordering::Release);
            }
            self.shared.requests.close();
            self.shared.results.close();
        } else {
            self.shared.mailbox.stop();
        }
        self.shared.ctx.request_repaint();
    }
}

#[derive(Clone)]
pub struct Requests(Arc<Owner>);
impl Requests {
    pub fn send(&self, request: DecodeRequest) -> Result<(), mpsc::SendError<DecodeRequest>> {
        self.send_with_fit(request, None)
    }

    pub fn send_with_fit(
        &self,
        request: DecodeRequest,
        fit: Option<PreviewSize>,
    ) -> Result<(), mpsc::SendError<DecodeRequest>> {
        let shared = &self.0.shared;
        let target = presentation_size(shared, &request.path, fit);
        shared.prioritize(&request, target);
        shared
            .requests
            .send(request.pane.index(), DecodeJob { request, target })
            .map_err(|mpsc::SendError(job)| mpsc::SendError(job.request))
    }
}
#[derive(Clone)]
pub struct PrefetchControl(Arc<Owner>);
impl PrefetchControl {
    pub fn set_fit_edge(&self, edge: u32) {
        self.0.shared.fit_edge.store(edge, Ordering::Release);
    }

    #[cfg(windows)]
    pub fn invalidate_display(&self) {
        self.cancel();
        self.0
            .shared
            .mailbox
            .cache_epoch
            .fetch_add(1, Ordering::AcqRel);
        let mut cache = lock_cache(&self.0.shared.cache);
        cache.entries.clear();
        cache.used = 0;
    }
    #[cfg(test)]
    pub fn schedule(&self, paths: Vec<PathBuf>) {
        self.schedule_fitted(paths.into_iter().map(|path| (path, None)));
    }

    pub fn schedule_fitted(&self, paths: impl IntoIterator<Item = (PathBuf, Option<PreviewSize>)>) {
        let mailbox = &self.0.shared.mailbox;
        let mut pending = mailbox.pending.lock().unwrap_or_else(|p| p.into_inner());
        if mailbox.stopping.load(Ordering::Acquire) {
            return;
        }
        let ticket = mailbox
            .ticket
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        *pending = Some(PrefetchPlan {
            ticket,
            candidates: paths
                .into_iter()
                .take(4)
                .map(|(path, fit)| {
                    let target = presentation_size(&self.0.shared, &path, fit);
                    (path, target)
                })
                .collect(),
        });
        drop(pending);
        mailbox.wake.notify_one();
    }
    pub fn cancel(&self) {
        let shared = &self.0.shared;
        let mut active = shared.flight();
        if let Some(flight) = active.as_mut() {
            flight.requested = [None; 2];
        }
        shared.cancel_plan();
        shared.flight_finished.notify_all();
    }
    pub fn invalidate(&self, changes: &crate::live_folder::ChangeSet) {
        self.cancel();
        self.0
            .shared
            .mailbox
            .cache_epoch
            .fetch_add(1, Ordering::AcqRel);
        let mut cache = lock_cache(&self.0.shared.cache);
        let remove: Vec<_> = cache
            .entries
            .keys()
            .filter(|p| changes.affects(p))
            .cloned()
            .collect();
        for path in remove {
            cache.remove(&path);
        }
    }
    pub fn failed(&self) -> bool {
        self.0.shared.failed.load(Ordering::Acquire)
    }
    pub fn guard_close(&self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.0.stop();
        Some(self.0.stopped())
    }
    #[cfg(test)]
    pub fn completed(&self) -> u64 {
        self.0.shared.mailbox.completed.load(Ordering::Acquire)
    }
    #[cfg(test)]
    pub(super) fn test_cache(&self) -> Arc<Mutex<PreviewCache>> {
        self.0.shared.cache.clone()
    }
    #[cfg(test)]
    pub(super) fn test_epoch(&self) -> u64 {
        self.0.shared.mailbox.cache_epoch.load(Ordering::Acquire)
    }
}
fn lock_cache(cache: &Mutex<PreviewCache>) -> std::sync::MutexGuard<'_, PreviewCache> {
    cache.lock().unwrap_or_else(|p| p.into_inner())
}
struct Busy<'a>(&'a AtomicUsize);
impl<'a> Busy<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count)
    }
}
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn reduced_jpeg(path: &Path) -> bool {
    cfg!(windows)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ["jpg", "jpeg", "jpe", "jfif"]
                    .iter()
                    .any(|item| ext.eq_ignore_ascii_case(item))
            })
}

fn presentation_size(shared: &Shared, path: &Path, fit: Option<PreviewSize>) -> PreviewSize {
    if cfg!(windows) && crate::m5_formats::classify(path) == Some(crate::m5_formats::Route::Native)
    {
        let root = PreviewSize::square(shared.fit_edge.load(Ordering::Acquire));
        if reduced_jpeg(path) {
            fit.unwrap_or(root)
        } else {
            root
        }
    } else {
        PreviewSize::square(MAX_PREVIEW_EDGE)
    }
}

fn foreground(shared: Arc<Shared>, read: Arc<Reader>) {
    let _exit = Exit {
        shared: shared.clone(),
        foreground: true,
    };
    while let Some(pending) = shared.requests.wait_batch() {
        for DecodeJob {
            request: req,
            target,
        } in pending.into_iter().flatten()
        {
            let cancelled = || {
                shared.stop.load(Ordering::Acquire)
                    || shared.latest[req.pane.index()].load(Ordering::Acquire) != req.generation
            };
            if cancelled() {
                continue;
            }
            let began = Instant::now();
            let cache_epoch = shared.mailbox.cache_epoch.load(Ordering::Acquire);
            let busy = Busy::new(&shared.mailbox.foreground_busy);
            let mut cache_hit = false;
            let frame = catch_unwind(AssertUnwindSafe(|| {
                SourceStamp::read(&req.path).and_then(|stamp| {
                    if let Some(hit) = lock_cache(&shared.cache).get_sized(&req.path, stamp, target)
                    {
                        cache_hit = true;
                        return Ok(hit);
                    }
                    let mut decoded = None;
                    if target != PreviewSize::square(MAX_PREVIEW_EDGE) && reduced_jpeg(&req.path) {
                        let quick_target = target.quick();
                        if let Ok(Some(quick)) = read(&req.path, stamp, quick_target, &cancelled)
                            && !cancelled()
                        {
                            if target.is_satisfied_by(&quick) {
                                decoded = Some(quick);
                            } else if shared
                                .results
                                .send(
                                    req.pane.index(),
                                    DecodeResult {
                                        pane: req.pane,
                                        generation: req.generation,
                                        path: req.path.clone(),
                                        frame: Ok(Arc::new(quick)),
                                        provisional: true,
                                        cache_hit: false,
                                        worker_ms: began.elapsed().as_millis() as u64,
                                    },
                                )
                                .is_ok()
                            {
                                shared.ctx.request_repaint();
                            }
                        }
                    }
                    if decoded.is_none()
                        && let Some(hit) =
                            shared.promoted_frame(&req, stamp, target, cache_epoch, cancelled)
                    {
                        cache_hit = true;
                        return Ok(hit);
                    }
                    let decoded = match decoded {
                        Some(ready) => Some(ready),
                        None => read(&req.path, stamp, target, &cancelled)?,
                    };
                    let Some(decoded) = decoded else {
                        return Err("Superseded image request".into());
                    };
                    if cancelled() {
                        return Err("Superseded image request".into());
                    }
                    let frame = Arc::new(decoded);
                    let mut cache = lock_cache(&shared.cache);
                    if shared.mailbox.cache_epoch.load(Ordering::Acquire) == cache_epoch {
                        cache.insert(req.path.clone(), stamp, frame.clone());
                    }
                    Ok(frame)
                })
            }))
            .unwrap_or_else(|_| {
                Err("Image decoder failed; the source is unchanged. Reopen to retry.".into())
            });
            drop(busy);
            if cancelled() {
                continue;
            }
            let slot = req.pane.index();
            if shared
                .results
                .send(
                    slot,
                    DecodeResult {
                        pane: req.pane,
                        generation: req.generation,
                        path: req.path,
                        frame,
                        provisional: false,
                        cache_hit,
                        worker_ms: began.elapsed().as_millis() as u64,
                    },
                )
                .is_err()
            {
                return;
            }
            shared.ctx.request_repaint();
        }
    }
}
fn prefetch(shared: Arc<Shared>, read: Arc<Reader>) {
    let _exit = Exit {
        shared: shared.clone(),
        foreground: false,
    };
    let mailbox = &shared.mailbox;
    loop {
        let plan = {
            let mut pending = mailbox.pending.lock().unwrap_or_else(|p| p.into_inner());
            while pending.is_none() && !mailbox.stopping.load(Ordering::Acquire) {
                pending = mailbox
                    .wake
                    .wait(pending)
                    .unwrap_or_else(|p| p.into_inner());
            }
            if mailbox.stopping.load(Ordering::Acquire) {
                return;
            }
            pending.take().expect("prefetch plan present")
        };
        thread::sleep(Duration::from_millis(90));
        let superseded = || {
            mailbox.stopping.load(Ordering::Acquire)
                || mailbox.ticket.load(Ordering::Acquire) != plan.ticket
        };
        if superseded() {
            continue;
        }
        let mut seen = std::collections::HashSet::new();
        for (path, target) in plan.candidates {
            while mailbox.foreground_busy.load(Ordering::Acquire) != 0 && !superseded() {
                thread::sleep(Duration::from_millis(5));
            }
            if superseded() {
                break;
            }
            if !seen.insert(path.clone()) {
                continue;
            }
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let cache_epoch = mailbox.cache_epoch.load(Ordering::Acquire);
                let Ok(stamp) = SourceStamp::read(&path) else {
                    return;
                };
                if lock_cache(&shared.cache)
                    .get_sized(&path, stamp, target)
                    .is_some()
                {
                    return;
                }
                const MODERN_PREFETCH_MAX_BYTES: u64 = 64 * 1024 * 1024;
                match image::image_dimensions(&path) {
                    Ok((width, height)) => {
                        let pixel_limit =
                            if reduced_jpeg(&path) && target.longest() < MAX_PREVIEW_EDGE {
                                2 * PREFETCH_MAX_SOURCE_PIXELS
                            } else {
                                PREFETCH_MAX_SOURCE_PIXELS
                            };
                        if u64::from(width).saturating_mul(u64::from(height)) > pixel_limit {
                            return;
                        }
                    }
                    Err(_) => {
                        let modern_still = matches!(
                            crate::m5_formats::classify(&path),
                            Some(
                                crate::m5_formats::Route::RustAvif
                                    | crate::m5_formats::Route::RustJxl
                                    | crate::m5_formats::Route::OptionalWindows
                            )
                        );
                        if !modern_still || stamp.len > MODERN_PREFETCH_MAX_BYTES {
                            return;
                        }
                    }
                }
                {
                    let mut active = shared.flight();
                    if superseded()
                        || mailbox.foreground_busy.load(Ordering::Acquire) != 0
                        || mailbox.cache_epoch.load(Ordering::Acquire) != cache_epoch
                    {
                        return;
                    }
                    *active = Some(PrefetchFlight {
                        path: path.clone(),
                        stamp,
                        target,
                        epoch: cache_epoch,
                        requested: [None; 2],
                    });
                }
                let _flight = ActiveFlight(&shared);
                let cancelled = || {
                    if mailbox.stopping.load(Ordering::Acquire)
                        || mailbox.cache_epoch.load(Ordering::Acquire) != cache_epoch
                    {
                        return true;
                    }
                    (superseded() || mailbox.foreground_busy.load(Ordering::Acquire) != 0)
                        && !shared.flight().as_ref().is_some_and(|flight| {
                            flight.requested.iter().zip(shared.latest.iter()).any(
                                |(request, generation)| {
                                    *request == Some(generation.load(Ordering::Acquire))
                                },
                            )
                        })
                };
                let Ok(Some(frame)) = read(&path, stamp, target, &cancelled) else {
                    return;
                };
                if cancelled() {
                    return;
                }
                let mut cache = lock_cache(&shared.cache);
                if mailbox.cache_epoch.load(Ordering::Acquire) == cache_epoch {
                    cache.insert(path, stamp, Arc::new(frame));
                    mailbox.completed.fetch_add(1, Ordering::Release);
                }
            }));
        }
    }
}
pub fn start_worker(
    ctx: eframe::egui::Context,
) -> (
    Requests,
    Slots<DecodeResult, 2>,
    Arc<[AtomicU64; 2]>,
    PrefetchControl,
) {
    start_with(
        ctx,
        Arc::new(|path, stamp, target, cancel| decode_at_edge(path, stamp, target, cancel)),
    )
}
fn start_with(
    ctx: eframe::egui::Context,
    read: Arc<Reader>,
) -> (
    Requests,
    Slots<DecodeResult, 2>,
    Arc<[AtomicU64; 2]>,
    PrefetchControl,
) {
    let shared = Arc::new(Shared {
        requests: Slots::default(),
        results: Slots::default(),
        latest: Arc::new([AtomicU64::new(0), AtomicU64::new(0)]),
        mailbox: Arc::new(PrefetchMailbox {
            pending: Mutex::new(None),
            wake: Condvar::new(),
            ticket: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            foreground_busy: AtomicUsize::new(0),
            cache_epoch: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
        }),
        cache: Arc::new(Mutex::new(PreviewCache::new(PREVIEW_CACHE_BYTES))),
        flight: Mutex::new(None),
        flight_finished: Condvar::new(),
        fit_edge: AtomicU32::new(MAX_PREVIEW_EDGE),
        stop: AtomicBool::new(false),
        failed: AtomicBool::new(false),
        ctx,
    });
    let owner = Arc::new(Owner {
        shared: shared.clone(),
        joins: Mutex::new(Vec::new()),
    });
    let worker = shared.clone();
    let decoder = read.clone();
    let join = thread::Builder::new()
        .name("focusview-neighbor-prefetch".into())
        .spawn(move || prefetch(worker, decoder))
        .expect("neighbor prefetch worker");
    owner
        .joins
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(join);
    let worker = shared.clone();
    let join = thread::Builder::new()
        .name("focusview-image-decoder".into())
        .spawn(move || foreground(worker, read))
        .expect("foreground decoder worker");
    owner
        .joins
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(join);
    (
        Requests(owner.clone()),
        shared.results.clone(),
        shared.latest.clone(),
        PrefetchControl(owner),
    )
}

#[cfg(test)]
#[path = "decoder_runtime_tests.rs"]
mod tests;
