//! One explicit operation, one bounded completion slot, one bounded progress
//! string. No idle worker or queue is created until `spawn` is called.
use crate::*;
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread::{self, JoinHandle};
#[derive(Clone)]
pub struct Progress(Arc<Mutex<String>>);
impl Progress {
    pub fn append(&self, text: &str) {
        let mut value = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if value.len().saturating_add(text.len()) <= focusview_cloud::RESPONSE_LIMIT {
            value.push_str(text);
        }
    }
    pub fn take(&self) -> String {
        std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}
pub struct Task<T: Send + 'static> {
    cancel: Cancellation,
    progress: Progress,
    receiver: Receiver<Result<T>>,
    thread: Option<JoinHandle<()>>,
    delivered: bool,
}
impl<T: Send + 'static> Task<T> {
    pub fn spawn(
        work: impl FnOnce(Cancellation, Progress) -> Result<T> + Send + 'static,
    ) -> Result<Self> {
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let progress = Progress(Arc::default());
        let updates = progress.clone();
        let (tx, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("focusview-agent-job".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(token, updates)))
                        .unwrap_or(Err(Error::InvalidResponse));
                let _ = tx.send(result);
            })
            .map_err(|_| Error::Transport)?;
        Ok(Self {
            cancel,
            progress,
            receiver,
            thread: Some(thread),
            delivered: false,
        })
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
    pub fn progress(&self) -> String {
        self.progress.take()
    }
    pub fn poll(&mut self) -> Option<Result<T>> {
        if self.delivered {
            return None;
        }
        match self.receiver.try_recv() {
            Ok(result) => {
                self.delivered = true;
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
                Some(result)
            }
            Err(TryRecvError::Disconnected) => {
                self.delivered = true;
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
                Some(Err(Error::Transport))
            }
            Err(TryRecvError::Empty) => None,
        }
    }
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}
impl<T: Send + 'static> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
