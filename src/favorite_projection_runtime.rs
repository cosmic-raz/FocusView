//! Bounded joined favorite projection worker. No file availability or image I/O.
use crate::favorite_paths::Paths;
use eframe::egui;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
#[derive(Clone)]
pub struct Capture {
    pub folders: Paths,
    pub images: Paths,
}
impl Capture {
    pub fn same(&self, other: &Self) -> bool {
        self.folders.same_snapshot(&other.folders) && self.images.same_snapshot(&other.images)
    }
}
#[derive(Default)]
pub struct Projected {
    pub rows: Vec<focusview_collation::Item>,
}
struct Job {
    id: u64,
    capture: Capture,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Projected, String>,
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
fn run(job: &Job, latest: &AtomicU64) -> Result<Projected, String> {
    let cancelled = || latest.load(Ordering::Acquire) != job.id;
    if cancelled() {
        return Err("Favorite ordering cancelled".into());
    }
    if job.capture.folders.is_empty() && job.capture.images.is_empty() {
        return Ok(Projected::default());
    }
    let locale = focusview_collation::user_locale()?;
    let collator = focusview_collation::Collator::new(&locale)?;
    let mut rows = Vec::new();
    for (paths, offset) in [
        (&job.capture.folders, 0),
        (&job.capture.images, job.capture.folders.len()),
    ] {
        if cancelled() {
            return Err("Favorite ordering cancelled".into());
        }
        let entries: Vec<_> = paths
            .iter()
            .map(|path| {
                let full = path.to_str().ok_or("Favorite path is not Unicode")?;
                Ok(focusview_collation::Entry {
                    name: crate::favorite_labels::display_name(path),
                    path: full,
                })
            })
            .collect::<Result<_, String>>()?;
        let mut ordered =
            focusview_collation::project(&entries, |name| collator.key(name), cancelled)?;
        for row in &mut ordered {
            row.source = row
                .source
                .checked_add(offset)
                .ok_or("Favorite index overflow")?;
        }
        rows.extend(ordered);
    }
    if cancelled() {
        return Err("Favorite ordering cancelled".into());
    }
    Ok(Projected { rows })
}
impl Runtime {
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        Self::start_with(ctx, run)
    }
    fn start_with(
        ctx: egui::Context,
        mut run: impl FnMut(&Job, &AtomicU64) -> Result<Projected, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (send, commands) = mpsc::sync_channel::<Job>(1);
        let (results, receive) = mpsc::sync_channel(1);
        let latest = Arc::new(AtomicU64::new(0));
        let worker_latest = latest.clone();
        let join = thread::Builder::new()
            .name("focusview-favorite-ordering".into())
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
            .ok_or("Favorite ordering sequence exhausted")?;
        if self.send.is_none() {
            return Err("Favorite ordering worker is stopping".into());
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
            let send = self
                .send
                .as_ref()
                .ok_or("Favorite ordering worker is stopping")?;
            match send.try_send(job) {
                Ok(()) => self.busy = true,
                Err(mpsc::TrySendError::Full(job)) => self.pending = Some(job),
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err("Favorite ordering worker disconnected".into());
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
                        return Err("Favorite ordering worker stopped unexpectedly".into());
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
#[cfg(test)]
#[path = "favorite_projection_runtime_tests.rs"]
mod tests;
