//! Drain the vendor callback owner before acknowledging subscription teardown.
//! notify's Windows Drop requests Stop asynchronously; callback destruction is
//! the acknowledgement that its outstanding directory requests are released.
use super::{State, absorb};
use notify::{Event, EventHandler, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};
struct Handler {
    state: Option<Arc<Mutex<State>>>,
    stop: Arc<AtomicBool>,
    epoch: u64,
    drained: mpsc::SyncSender<()>,
}
impl EventHandler for Handler {
    fn handle_event(&mut self, event: notify::Result<Event>) {
        if !self.stop.load(Ordering::Acquire)
            && let Some(state) = &self.state
        {
            absorb(
                &mut state.lock().unwrap_or_else(|p| p.into_inner()),
                self.epoch,
                event,
                Instant::now(),
            );
        }
    }
}
impl Drop for Handler {
    fn drop(&mut self) {
        // Release catalog-hint state before notifying the waiting owner.
        self.state.take();
        let _ = self.drained.try_send(());
    }
}
pub(super) struct Subscription {
    watcher: Option<RecommendedWatcher>,
    drained: mpsc::Receiver<()>,
}
impl Subscription {
    pub(super) fn start(
        state: Arc<Mutex<State>>,
        stop: Arc<AtomicBool>,
        epoch: u64,
    ) -> notify::Result<Self> {
        let (done, drained) = mpsc::sync_channel(1);
        let watcher = notify::recommended_watcher(Handler {
            state: Some(state),
            stop,
            epoch,
            drained: done,
        })?;
        Ok(Self {
            watcher: Some(watcher),
            drained,
        })
    }
    pub(super) fn watch(&mut self, root: &Path) -> notify::Result<()> {
        self.watcher
            .as_mut()
            .expect("live subscription")
            .watch(root, RecursiveMode::Recursive)
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        drop(self.watcher.take());
        // Runs only on the subscription worker. Normal UI close polls that
        // worker; it cannot report readiness while vendor callbacks still own it.
        let _ = self.drained.recv();
    }
}
