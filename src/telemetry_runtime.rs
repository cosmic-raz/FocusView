//! Lazy joined histogram worker. The host captures pane/path/generation and borrows loaded pixels.
//! Capture borrows loaded pixels. Native/file validation stays on the worker.
use crate::telemetry_pixels::Pixels;
use eframe::egui;
use focusview_analysis::{Bitmap, Identity};
use focusview_edit::Orientation;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
#[cfg(test)]
#[path = "telemetry_runtime_tests.rs"]
mod tests;

#[derive(Clone)]
pub struct Capture {
    pub pane: usize,
    pub generation: u64,
    pub path: PathBuf,
    pub bitmap: Arc<dyn Bitmap>,
    pub orientation: Orientation,
}
impl Capture {
    pub fn same(&self, other: &Self) -> bool {
        self.pane == other.pane
            && self.generation == other.generation
            && self.path == other.path
            && self.orientation == other.orientation
            && Arc::ptr_eq(&self.bitmap, &other.bitmap)
    }
}
struct Job {
    id: u64,
    capture: Capture,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Vec<u8>, String>,
}
pub struct Runtime {
    send: Option<mpsc::SyncSender<Job>>,
    receive: mpsc::Receiver<Event>,
    join: Option<JoinHandle<()>>,
    latest: Arc<AtomicU64>,
    pending: Option<Job>,
    busy: bool,
    next_id: u64,
}
fn run(job: &Job, latest: &AtomicU64) -> Result<Vec<u8>, String> {
    let cancelled = || latest.load(Ordering::Acquire) != job.id;
    if cancelled() {
        return Err("Histogram cancelled".into());
    }
    let source = Identity::capture(&job.capture.path)?;
    if !job.capture.bitmap.is_current(&source) {
        return Err("Loaded image changed; reload to refresh the histogram.".into());
    }
    let pixels = Pixels::new(job.capture.bitmap.rgba(), job.capture.bitmap.dimensions())?;
    let result = pixels.histogram(job.capture.orientation, cancelled)?.rgba();
    if cancelled() || !source.current() || !job.capture.bitmap.is_current(&source) {
        return Err("Image changed during histogram calculation; result discarded.".into());
    }
    Ok(result)
}
impl Runtime {
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        let (send, commands) = mpsc::sync_channel::<Job>(1);
        let (results, receive) = mpsc::sync_channel(1);
        let latest = Arc::new(AtomicU64::new(0));
        let worker_latest = latest.clone();
        let join = thread::Builder::new()
            .name("focusview-histogram".into())
            .spawn(move || {
                while let Ok(job) = commands.recv() {
                    let result = run(&job, &worker_latest);
                    if results.try_send(Event { id: job.id, result }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            send: Some(send),
            receive,
            join: Some(join),
            latest,
            pending: None,
            busy: false,
            next_id: 0,
        })
    }
    pub fn request(&mut self, capture: Capture) -> Result<u64, String> {
        let id = self
            .next_id
            .checked_add(1)
            .ok_or("Histogram sequence exhausted")?;
        if self.send.is_none() {
            return Err("Histogram worker is stopping".into());
        }
        self.next_id = id;
        self.latest.store(id, Ordering::Release);
        self.pending = Some(Job { id, capture });
        self.dispatch()?;
        Ok(id)
    }
    fn dispatch(&mut self) -> Result<(), String> {
        if self.busy {
            return Ok(());
        }
        if let Some(job) = self.pending.take() {
            let send = self.send.as_ref().ok_or("Histogram worker is stopping")?;
            match send.try_send(job) {
                Ok(()) => self.busy = true,
                Err(mpsc::TrySendError::Full(job)) => self.pending = Some(job),
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err("Histogram worker disconnected".into());
                }
            }
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        loop {
            match self.receive.try_recv() {
                Ok(event) => {
                    self.busy = false;
                    events.push(event);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.send.is_some() {
                        return Err("Histogram worker stopped unexpectedly".into());
                    }
                    break;
                }
            }
        }
        self.dispatch()?;
        Ok(events)
    }
    pub fn stopping(&self) -> bool {
        self.send.is_none()
    }
    pub fn stop(&mut self) {
        self.latest.store(0, Ordering::Release);
        self.pending = None;
        self.send = None;
    }
    pub fn stopped(&mut self) -> bool {
        if self.join.as_ref().is_some_and(|j| j.is_finished())
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
