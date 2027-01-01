//! Bounded viewport thumbnail pool with explicit joined lifetime.
use super::*;

const BROWSER_WORKERS: usize = 3;

pub(super) struct Completion {
    pub(super) epoch: u64,
    pub(super) path: PathBuf,
    pub(super) pixels: Result<ThumbPixels, String>,
}
#[derive(Default)]
struct Queue {
    epoch: u64,
    wanted: Vec<PathBuf>,
    pending: VecDeque<PathBuf>,
    inflight: HashSet<(u64, PathBuf)>,
    results: VecDeque<Completion>,
}
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    paused: AtomicBool,
    stopping: AtomicBool,
}
struct Exit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        if self.shared.stopping.load(Ordering::Acquire) {
            let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
            queue.pending.clear();
            queue.wanted.clear();
            queue.inflight.clear();
            let results = std::mem::take(&mut queue.results);
            drop(queue);
            drop(results);
            self.ctx.request_repaint();
        }
    }
}
pub(super) struct Worker {
    shared: Arc<Shared>,
    joins: Vec<std::thread::JoinHandle<()>>,
}
pub(super) fn wanted_paths(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|p| seen.insert(p.clone()))
        .take(MAX_WANTED)
        .collect()
}
impl Worker {
    pub(super) fn start_browser(ctx: egui::Context, shell: bool) -> Self {
        #[cfg(windows)]
        if shell {
            return Self::start_pool(
                ctx,
                BROWSER_WORKERS,
                true,
                Arc::new(|path, cancel| {
                    if cancel() {
                        return Ok(None);
                    }
                    // Decode local still images directly in-process (direct WIC / pure Rust) so
                    // Filmstrip and Explorer never block on Windows Explorer's RuntimeBroker
                    // Shell thumbnail IPC. Skip direct file open for cloud placeholders/offline
                    // files so scrolling a 10,000-file OneDrive folder never triggers mass recall.
                    if crate::m5_formats::image(path)
                        && !crate::windows_imaging::is_cloud_placeholder_or_offline(path)
                    {
                        match decode_thumb(path, cancel) {
                            Ok(Some(pixels)) => return Ok(Some(pixels)),
                            Ok(None) => return Ok(None),
                            Err(_) => {
                                if cancel() {
                                    return Ok(None);
                                }
                            }
                        }
                    }
                    let stamp = SourceStamp::read(path)?;
                    let Some(pixels) =
                        crate::windows_imaging::shell_thumbnail::decode_in_apartment(
                            path, THUMB_EDGE, cancel,
                        )?
                    else {
                        return Ok(None);
                    };
                    if SourceStamp::read(path)? != stamp {
                        return Err("Media changed while loading Windows thumbnail".into());
                    }
                    Ok(Some(ThumbPixels {
                        size: [pixels.width as usize, pixels.height as usize],
                        rgba: pixels.rgba,
                        stamp,
                    }))
                }),
            );
        }
        #[cfg(not(windows))]
        let _ = shell;
        Self::start(ctx)
    }
    pub(super) fn start(ctx: egui::Context) -> Self {
        Self::start_pool(
            ctx,
            BROWSER_WORKERS,
            false,
            Arc::new(|path, cancel| decode_thumb(path, cancel)),
        )
    }
    #[cfg(test)]
    fn start_with(
        ctx: egui::Context,
        read: impl Fn(&Path, &dyn Fn() -> bool) -> Result<Option<ThumbPixels>, String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::start_pool(ctx, 1, false, Arc::new(read))
    }
    fn start_pool(
        ctx: egui::Context,
        threads: usize,
        winrt_apartment: bool,
        read: Arc<
            dyn Fn(&Path, &dyn Fn() -> bool) -> Result<Option<ThumbPixels>, String> + Send + Sync,
        >,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            paused: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
        });
        let mut joins = Vec::with_capacity(threads);
        for index in 0..threads.max(1) {
            let worker = Arc::clone(&shared);
            let ctx = ctx.clone();
            let read = Arc::clone(&read);
            let join = std::thread::Builder::new()
                .name(format!("focusview-thumb-{index}"))
                .spawn(move || {
                    let _exit = Exit {
                        shared: worker.clone(),
                        ctx: ctx.clone(),
                    };
                    #[cfg(windows)]
                    let mut _apartment: Option<crate::windows_imaging::Apartment> = None;
                    #[cfg(not(windows))]
                    let _ = winrt_apartment;
                    loop {
                        let (epoch, path) = {
                            let mut queue = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                            while !worker.stopping.load(Ordering::Acquire)
                                && (worker.paused.load(Ordering::Acquire)
                                    || queue.pending.is_empty()
                                    || queue.results.len() >= MAX_RESULTS)
                            {
                                queue = worker.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
                            }
                            if worker.stopping.load(Ordering::Acquire) {
                                return;
                            }
                            let path = queue.pending.pop_front().expect("nonempty pending queue");
                            let epoch = queue.epoch;
                            queue.inflight.insert((epoch, path.clone()));
                            (epoch, path)
                        };
                        #[cfg(windows)]
                        if winrt_apartment && _apartment.is_none() {
                            match crate::windows_imaging::Apartment::enter() {
                                Ok(apt) => _apartment = Some(apt),
                                Err(err) => {
                                    tracing::warn!(%err, "Thumbnail worker could not initialize WinRT apartment");
                                }
                            }
                        }
                        let cancel = || {
                            if worker.stopping.load(Ordering::Acquire)
                                || worker.paused.load(Ordering::Acquire)
                            {
                                return true;
                            }
                            let queue = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                            queue.epoch != epoch || !queue.wanted.contains(&path)
                        };
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            read(&path, &cancel)
                        }))
                        .unwrap_or_else(|_| {
                            Err("Thumbnail decode failed; the image can still be opened.".into())
                        });
                        let mut queue = worker.queue.lock().unwrap_or_else(|e| e.into_inner());
                        queue.inflight.remove(&(epoch, path.clone()));
                        if worker.stopping.load(Ordering::Acquire) {
                            return;
                        }
                        if queue.epoch != epoch || !queue.wanted.contains(&path) {
                            continue;
                        }
                        match result {
                            Ok(None) if worker.paused.load(Ordering::Acquire) => {
                                if queue.pending.len() < MAX_WANTED
                                    && !queue.pending.iter().any(|p| p == &path)
                                {
                                    queue.pending.push_front(path);
                                }
                            }
                            other => {
                                let pixels = other.and_then(|v| {
                                    v.ok_or_else(|| "No thumbnail available".into())
                                });
                                if queue.results.len() < MAX_RESULTS {
                                    queue.results.push_back(Completion {
                                        epoch,
                                        path,
                                        pixels,
                                    });
                                }
                                drop(queue);
                                ctx.request_repaint();
                            }
                        }
                    }
                })
                .expect("thumbnail worker creation");
            joins.push(join);
        }
        Self { shared, joins }
    }
    pub(super) fn submit(&self, epoch: u64, paths: Vec<PathBuf>, paused: bool) -> bool {
        let paths = wanted_paths(paths);
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if self.shared.stopping.load(Ordering::Acquire) {
            return false;
        }
        if queue.epoch != epoch {
            queue.epoch = epoch;
            queue.results.clear();
            queue.wanted.clear();
            queue.pending.clear();
            // Keep `queue.inflight` intact across epoch changes so in-flight workers
            // finish draining without spawning duplicate concurrent decodes on the same file.
        }
        if queue.wanted != paths {
            queue.wanted = paths;
            queue.pending = queue
                .wanted
                .iter()
                .filter(|path| {
                    !queue.inflight.contains(&(epoch, (*path).clone()))
                        && !queue.results.iter().any(|item| &item.path == *path)
                })
                .cloned()
                .collect();
        }
        self.shared.paused.store(paused, Ordering::Release);
        drop(queue);
        self.shared.wake.notify_all();
        true
    }
    pub(super) fn has_results(&self) -> bool {
        !self
            .shared
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .results
            .is_empty()
    }
    pub(super) fn has_unfinished_work(&self) -> bool {
        let queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        !queue.pending.is_empty() || !queue.inflight.is_empty() || !queue.results.is_empty()
    }
    pub(super) fn take(&self) -> Option<Completion> {
        let result = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .results
            .pop_front();
        if result.is_some() {
            self.shared.wake.notify_all();
        }
        result
    }
    pub(super) fn stop(&mut self) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stopping.store(true, Ordering::Release);
        queue.pending.clear();
        queue.wanted.clear();
        queue.inflight.clear();
        drop(queue);
        self.shared.wake.notify_all();
    }
    pub(super) fn stopped(&mut self) -> bool {
        let mut remaining = Vec::new();
        for join in self.joins.drain(..) {
            if join.is_finished() {
                let _ = join.join();
            } else {
                remaining.push(join);
            }
        }
        self.joins = remaining;
        self.joins.is_empty()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let already_stopping = self.shared.stopping.load(Ordering::Acquire);
        self.stop();
        let grace = if already_stopping {
            std::time::Duration::from_millis(250)
        } else {
            std::time::Duration::from_secs(3)
        };
        let deadline = std::time::Instant::now() + grace;
        while !self.stopped() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
#[path = "thumbnails_runtime_tests.rs"]
mod tests;
