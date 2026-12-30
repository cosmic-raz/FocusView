//! Acknowledge native callback destruction before the owning worker exits.
//! notify's Windows Drop only queues Stop; it does not join its server.
use notify::{Event, EventHandler, RecommendedWatcher, RecursiveMode, Watcher};
use std::{path::Path, sync::mpsc};

struct Handler<F> {
    callback: Option<F>,
    drained: mpsc::SyncSender<()>,
}
impl<F: EventHandler> EventHandler for Handler<F> {
    fn handle_event(&mut self, event: notify::Result<Event>) {
        if let Some(callback) = &mut self.callback {
            callback.handle_event(event);
        }
    }
}
impl<F> Drop for Handler<F> {
    fn drop(&mut self) {
        // Release captured state and GUI context before acknowledging teardown.
        self.callback.take();
        let _ = self.drained.try_send(());
    }
}
pub(super) struct Subscription {
    watcher: Option<RecommendedWatcher>,
    drained: mpsc::Receiver<()>,
}
impl Subscription {
    pub(super) fn start(callback: impl EventHandler) -> notify::Result<Self> {
        let (done, drained) = mpsc::sync_channel(1);
        let watcher = notify::recommended_watcher(Handler {
            callback: Some(callback),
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
            .expect("live folder subscription")
            .watch(root, RecursiveMode::NonRecursive)
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        drop(self.watcher.take());
        // Only the folder worker waits here. Normal GUI close polls that worker.
        let _ = self.drained.recv();
    }
}
