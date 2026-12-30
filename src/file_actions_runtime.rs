//! One explicit file operation at a time, with an owned, joined thread.
use super::{Effect, Operation, execute};
use eframe::egui;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

struct Exit {
    stopping: Arc<AtomicBool>,
    ctx: egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.ctx.request_repaint();
    }
}
pub struct FileWorker {
    sender: Option<SyncSender<Operation>>,
    receiver: Receiver<Result<Effect, String>>,
    cancel: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    pub busy: bool,
}
impl FileWorker {
    pub fn new(ctx: egui::Context) -> Self {
        Self::start_with(ctx, execute)
    }
    fn start_with(
        ctx: egui::Context,
        mut run: impl FnMut(Operation, &AtomicBool) -> Result<Effect, String> + Send + 'static,
    ) -> Self {
        let (sender, incoming) = mpsc::sync_channel::<Operation>(1);
        let (outgoing, receiver) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancellation = cancel.clone();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let join = thread::Builder::new().name("focusview-file-actions".into()).spawn(move || {
            let _exit = Exit { stopping: stop.clone(), ctx: ctx.clone() };
            while let Ok(operation) = incoming.recv() {
                if stop.load(Ordering::Acquire) { break; }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(operation, &cancellation)))
                    .unwrap_or_else(|_| Err("File operation failed unexpectedly. Refresh and check its destination before retrying.".into()));
                // Admission permits one outstanding operation. Preserve its actual
                // effect even if cancellation races a successful filesystem commit.
                // Completion never waits for a final GUI poll during shutdown.
                if outgoing.try_send(result).is_err() { break; }
                ctx.request_repaint();
            }
        }).expect("file-action worker");
        Self {
            sender: Some(sender),
            receiver,
            cancel,
            stopping,
            join: Some(join),
            busy: false,
        }
    }
    #[cfg(test)]
    pub(crate) fn controlled(
        ctx: egui::Context,
        run: impl FnMut(Operation, &AtomicBool) -> Result<Effect, String> + Send + 'static,
    ) -> Self {
        Self::start_with(ctx, run)
    }
    #[cfg(test)]
    pub(crate) fn after_execute(
        ctx: egui::Context,
        mut observe: impl FnMut(&AtomicBool) + Send + 'static,
    ) -> Self {
        Self::start_with(ctx, move |operation, cancel| {
            let result = execute(operation, cancel);
            observe(cancel);
            result
        })
    }
    pub fn submit(&mut self, operation: Operation) -> Result<(), String> {
        if self.stopping.load(Ordering::Acquire)
            || self.join.as_ref().is_none_or(JoinHandle::is_finished)
        {
            return Err("File operation worker is stopping or unavailable".into());
        }
        if self.busy {
            return Err("Another file operation is running".into());
        }
        self.cancel.store(false, Ordering::Release);
        self.sender
            .as_ref()
            .ok_or("File operation queue unavailable")?
            .try_send(operation)
            .map_err(|_| "File operation queue unavailable")?;
        self.busy = true;
        Ok(())
    }
    pub fn take(&mut self) -> Option<Result<Effect, String>> {
        match self.receiver.try_recv() {
            Ok(result) => {
                self.busy = false;
                Some(result)
            }
            Err(mpsc::TryRecvError::Disconnected) if self.busy => {
                self.busy = false;
                Some(Err(
                    "File operation stopped. Refresh and check its destination before retrying."
                        .into(),
                ))
            }
            _ => None,
        }
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    fn stop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.cancel();
        self.sender.take();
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
impl Drop for FileWorker {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
#[path = "file_actions_runtime_tests.rs"]
mod tests;
