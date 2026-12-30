//! One latest folder request/result, with joined lifetime owned by request handles.
use super::*;
use crate::worker_slots::Slots;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, atomic::AtomicBool, mpsc},
    thread::{self, JoinHandle},
};
struct Shared {
    requests: Slots<FolderRequest, 1>,
    results: Slots<FolderResult, 1>,
    generation: Arc<AtomicU64>,
    progress: Arc<AtomicUsize>,
    stop: AtomicBool,
    ctx: eframe::egui::Context,
}
struct Owner {
    shared: Arc<Shared>,
    join: Mutex<Option<JoinHandle<()>>>,
}
impl Owner {
    fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.requests.close();
    }
    fn stopped(&self) -> bool {
        let mut slot = self.join.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(JoinHandle::is_finished) {
            let join = slot.take();
            drop(slot);
            if let Some(join) = join {
                let _ = join.join();
            }
            true
        } else {
            slot.is_none()
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.stop();
        let join = self
            .join
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(join) = join {
            let _ = join.join();
        }
    }
}
struct Exit(Arc<Shared>);
impl Drop for Exit {
    fn drop(&mut self) {
        self.0.requests.close();
        self.0.results.close();
        self.0.ctx.request_repaint();
    }
}
#[derive(Clone)]
pub struct Requests(Arc<Owner>);
impl Requests {
    pub fn send(&self, request: FolderRequest) -> Result<(), mpsc::SendError<FolderRequest>> {
        self.0.shared.requests.send(0, request)
    }
    pub fn guard_close(&self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.0.stop();
        Some(self.0.stopped())
    }
}
pub fn start_worker(
    ctx: eframe::egui::Context,
) -> (
    Requests,
    Slots<FolderResult, 1>,
    Arc<AtomicU64>,
    Arc<AtomicUsize>,
) {
    start_with(ctx, |path, cancel, progress| {
        scan_target(path, cancel, progress)
    })
}
#[cfg(test)]
pub(crate) fn controlled(
    ctx: eframe::egui::Context,
    scan: impl FnMut(
        &Path,
        &dyn Fn() -> bool,
        &mut dyn FnMut(usize),
    ) -> Result<Option<FolderSnapshot>, String>
    + Send
    + 'static,
) -> (
    Requests,
    Slots<FolderResult, 1>,
    Arc<AtomicU64>,
    Arc<AtomicUsize>,
) {
    start_with(ctx, scan)
}
fn start_with(
    ctx: eframe::egui::Context,
    mut scan: impl FnMut(
        &Path,
        &dyn Fn() -> bool,
        &mut dyn FnMut(usize),
    ) -> Result<Option<FolderSnapshot>, String>
    + Send
    + 'static,
) -> (
    Requests,
    Slots<FolderResult, 1>,
    Arc<AtomicU64>,
    Arc<AtomicUsize>,
) {
    let shared = Arc::new(Shared {
        requests: Slots::default(),
        results: Slots::default(),
        generation: Arc::new(AtomicU64::new(0)),
        progress: Arc::new(AtomicUsize::new(0)),
        stop: AtomicBool::new(false),
        ctx,
    });
    let worker = shared.clone();
    let join = thread::Builder::new()
        .name("focusview-folder-indexer".into())
        .spawn(move || {
            let _exit = Exit(worker.clone());
            while let Some([Some(request)]) = worker.requests.wait_batch() {
                let cancelled = || {
                    worker.stop.load(Ordering::Acquire)
                        || worker.generation.load(Ordering::Acquire) != request.generation
                };
                if cancelled() {
                    continue;
                }
                worker.progress.store(0, Ordering::Release);
                let mut progress = |count| {
                    worker.progress.store(count, Ordering::Release);
                    if count % 128 == 0 {
                        worker.ctx.request_repaint();
                    }
                };
                let result = catch_unwind(AssertUnwindSafe(|| {
                    scan(&request.target, &cancelled, &mut progress)
                }))
                .unwrap_or_else(|_| {
                    Err("Folder indexing failed; files are unchanged. Refresh to retry.".into())
                });
                if cancelled() {
                    continue;
                }
                if let Some(result) = result.transpose() {
                    if worker
                        .results
                        .send(
                            0,
                            FolderResult {
                                generation: request.generation,
                                result,
                            },
                        )
                        .is_err()
                    {
                        return;
                    }
                    worker.ctx.request_repaint();
                }
            }
        })
        .expect("folder indexer worker");
    let owner = Arc::new(Owner {
        shared: shared.clone(),
        join: Mutex::new(Some(join)),
    });
    (
        Requests(owner),
        shared.results.clone(),
        shared.generation.clone(),
        shared.progress.clone(),
    )
}

#[cfg(test)]
#[path = "folder_index_runtime_tests.rs"]
mod tests;
