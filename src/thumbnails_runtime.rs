//! Bounded viewport thumbnail work with explicit joined lifetime.
use super::*;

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
    inflight: Option<PathBuf>,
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
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stopping.store(true, Ordering::Release);
        queue.pending.clear();
        queue.wanted.clear();
        queue.inflight = None;
        let results = std::mem::take(&mut queue.results);
        drop(queue);
        drop(results);
        self.ctx.request_repaint();
    }
}
pub(super) struct Worker {
    shared: Arc<Shared>,
    join: Option<std::thread::JoinHandle<()>>,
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
            return Self::start_with_mode(ctx, true, |path, cancel| {
                if cancel() {
                    return Ok(None);
                }
                let stamp = SourceStamp::read(path)?;
                let Some(pixels) = crate::windows_imaging::shell_thumbnail::decode_in_apartment(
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
            });
        }
        #[cfg(not(windows))]
        let _ = shell;
        Self::start(ctx)
    }
    pub(super) fn start(ctx: egui::Context) -> Self {
        Self::start_with(ctx, |path, cancel| decode_thumb(path, cancel))
    }
    fn start_with(
        ctx: egui::Context,
        read: impl FnMut(&Path, &dyn Fn() -> bool) -> Result<Option<ThumbPixels>, String>
        + Send
        + 'static,
    ) -> Self {
        Self::start_with_mode(ctx, false, read)
    }
    fn start_with_mode(
        ctx: egui::Context,
        winrt_apartment: bool,
        mut read: impl FnMut(&Path, &dyn Fn() -> bool) -> Result<Option<ThumbPixels>, String>
        + Send
        + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            paused: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
        });
        let worker = Arc::clone(&shared);
        let join = std::thread::Builder::new()
            .name("focusview-visible-thumbnails".into())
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
                        queue.inflight = Some(path.clone());
                        (queue.epoch, path)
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
                    queue.inflight = None;
                    if worker.stopping.load(Ordering::Acquire) {
                        return;
                    }
                    if queue.epoch != epoch || !queue.wanted.contains(&path) {
                        continue;
                    }
                    match result {
                        Ok(None) => {
                            if queue.pending.len() < MAX_WANTED {
                                queue.pending.push_front(path);
                            }
                        }
                        other => {
                            let pixels =
                                other.and_then(|v| v.ok_or_else(|| "Cancelled thumbnail".into()));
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
        Self {
            shared,
            join: Some(join),
        }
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
            queue.inflight = None; // new epoch may request the same path as the cancelled old job
        }
        if queue.wanted != paths {
            queue.wanted = paths;
            queue.pending = queue
                .wanted
                .iter()
                .filter(|path| {
                    queue.inflight.as_ref() != Some(path)
                        && !queue.results.iter().any(|item| &item.path == *path)
                })
                .cloned()
                .collect();
        }
        self.shared.paused.store(paused, Ordering::Release);
        drop(queue);
        self.shared.wake.notify_one();
        true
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
            self.shared.wake.notify_one();
        }
        result
    }
    pub(super) fn stop(&mut self) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|p| p.into_inner());
        self.shared.stopping.store(true, Ordering::Release);
        queue.pending.clear();
        queue.wanted.clear();
        queue.inflight = None;
        drop(queue);
        self.shared.wake.notify_one();
    }
    pub(super) fn stopped(&mut self) -> bool {
        if self
            .join
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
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
#[path = "thumbnails_runtime_tests.rs"]
mod tests;
