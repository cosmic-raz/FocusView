//! One settings worker. Bounded requests/results, final flush and owned join.
use crate::{
    preferences::Preferences,
    preferences_file::{Disk, Loaded, Placement, Snapshot, migrate_legacy_appdata_if_needed},
};
use eframe::egui;
use focusview_storage::{DocumentSource, SaveRecord};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
enum Command {
    Save {
        id: SaveId,
        snapshot: Snapshot,
        finish: bool,
    },
}
/// Monotonic within one worker lifetime; never reused after coalescing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SaveId(u64);
pub struct Receipt {
    pub preferences: Preferences,
    pub record: SaveRecord,
}
pub enum Event {
    Loaded(Box<Loaded>),
    Saved {
        id: SaveId,
        result: Result<Box<Receipt>, String>,
        readonly: bool,
    },
}
pub struct Runtime {
    send: Option<mpsc::SyncSender<Command>>,
    receive: mpsc::Receiver<Event>,
    join: Option<JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
    busy: bool,
    pending: Option<(SaveId, Snapshot)>,
    next_id: u64,
    pub closing: bool,
    sent_close: bool,
    next_save: Instant,
    last_autosaved: Option<(Preferences, Option<Placement>)>,
    pub loaded: bool,
    pub readonly: bool,
    pub diagnostic: Option<String>,
}
impl Runtime {
    pub fn start(ctx: egui::Context, path: Result<PathBuf, String>) -> Result<Self, String> {
        Self::start_worker(ctx, path, || {})
    }
    #[cfg(test)]
    pub(crate) fn observed(
        ctx: egui::Context,
        path: Result<PathBuf, String>,
        before_save: impl FnMut() + Send + 'static,
    ) -> Result<Self, String> {
        Self::start_worker(ctx, path, before_save)
    }
    fn start_worker(
        ctx: egui::Context,
        path: Result<PathBuf, String>,
        mut before_save: impl FnMut() + Send + 'static,
    ) -> Result<Self, String> {
        let (send, commands) = mpsc::sync_channel(1);
        // Exactly one Load and one in-flight Save can be outstanding. Drop can
        // therefore join even if no final GUI poll consumes these two events.
        let (results, receive) = mpsc::sync_channel(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&cancel);
        let join = thread::Builder::new()
            .name("focusview-settings".into())
            .spawn(move || {
                if let Ok(ref target_path) = path {
                    migrate_legacy_appdata_if_needed(target_path);
                }
                let target_clone = path.as_ref().ok().cloned();
                let opened = path.and_then(Disk::open);
                let (mut disk, loaded) = match opened {
                    Ok((file, loaded)) => (Some(file), loaded),
                    Err(error) => {
                        let loaded = if error.contains("is in use by another window/process")
                            && let Some(ref p) = target_clone
                        {
                            Disk::read_locked_readonly(p, &error)
                        } else {
                            Loaded {
                                preferences: Preferences::default(),
                                window: None,
                                readonly: true,
                                diagnostic: Some(format!(
                                    "Settings unavailable; existing files preserved: {error}"
                                )),
                                source: DocumentSource::Defaults,
                            }
                        };
                        (None, loaded)
                    }
                };
                let _ = results.send(Event::Loaded(Box::new(loaded)));
                ctx.request_repaint();
                while let Ok(Command::Save {
                    id,
                    snapshot,
                    finish,
                }) = commands.recv()
                {
                    before_save();
                    let result = if cancelled.load(Ordering::Acquire) {
                        Err("Settings save cancelled".into())
                    } else {
                        disk.as_mut()
                            .ok_or_else(|| {
                                "Settings are read-only; no file was overwritten.".to_owned()
                            })
                            .and_then(|d| {
                                let record = d.save(snapshot, &cancelled)?;
                                Ok(Box::new(Receipt {
                                    preferences: d.committed().clone(),
                                    record,
                                }))
                            })
                    };
                    let readonly = disk.as_ref().is_none_or(|d| !d.writable());
                    let _ = results.send(Event::Saved {
                        id,
                        result,
                        readonly,
                    });
                    ctx.request_repaint();
                    if finish {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            send: Some(send),
            receive,
            join: Some(join),
            cancel,
            busy: false,
            pending: None,
            next_id: 0,
            closing: false,
            sent_close: false,
            next_save: Instant::now() + Duration::from_secs(20),
            last_autosaved: None,
            loaded: false,
            readonly: false,
            diagnostic: None,
        })
    }
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = vec![];
        while let Ok(event) = self.receive.try_recv() {
            match &event {
                Event::Loaded(loaded) => {
                    self.loaded = true;
                    self.readonly = loaded.readonly;
                    self.diagnostic = loaded.diagnostic.clone();
                    self.last_autosaved = Some((loaded.preferences.clone(), loaded.window.clone()));
                }
                Event::Saved {
                    result, readonly, ..
                } => {
                    self.readonly |= *readonly;
                    self.busy = false;
                    match result {
                        Ok(receipt) => {
                            if let SaveRecord::Saved { diagnostic } = &receipt.record {
                                self.diagnostic = diagnostic.clone();
                            }
                        }
                        Err(error) => {
                            self.last_autosaved = None;
                            self.diagnostic = Some(format!("Settings were not saved: {error}"));
                        }
                    }
                }
            }
            events.push(event);
        }
        // The caller must apply receipts/failures before dispatching a queued
        // snapshot. Otherwise a failed transactional UI action could be saved
        // again by an already queued autosave before the caller restores it.
        events
    }
    pub fn due(&self) -> bool {
        self.loaded && !self.readonly && !self.closing && Instant::now() >= self.next_save
    }
    /// Queues a periodic autosave ONLY if the snapshot actually differs from the last
    /// saved/loaded state, avoiding redundant RON serialization and worker wakeups when idle.
    pub fn queue_if_changed(&mut self, snapshot: Snapshot) -> Option<SaveId> {
        if self.readonly || self.closing || self.send.is_none() {
            return None;
        }
        if !snapshot.merge_with_loaded
            && self
                .last_autosaved
                .as_ref()
                .is_some_and(|(p, w)| p == &snapshot.preferences && w == &snapshot.window)
        {
            self.next_save = Instant::now() + Duration::from_secs(20);
            return None;
        }
        self.queue(snapshot)
    }
    pub fn queue(&mut self, snapshot: Snapshot) -> Option<SaveId> {
        if self.closing || self.send.is_none() {
            return None;
        }
        self.next_save = Instant::now() + Duration::from_secs(20);
        if !snapshot.merge_with_loaded {
            self.last_autosaved = Some((snapshot.preferences.clone(), snapshot.window.clone()));
        }
        let id = self.stage(snapshot)?;
        self.dispatch();
        Some(id)
    }
    fn stage(&mut self, snapshot: Snapshot) -> Option<SaveId> {
        let Some(next) = self.next_id.checked_add(1) else {
            self.diagnostic = Some("Settings save sequence exhausted; restart to save.".into());
            return None;
        };
        self.next_id = next;
        let id = SaveId(next);
        self.pending = Some((id, snapshot));
        Some(id)
    }
    /// Call after consuming all returned events and restoring failed intents.
    pub fn dispatch(&mut self) {
        // The close owner refreshes its final snapshot before dispatch. A
        // general poll must never send an older captured close snapshot.
        if !self.closing {
            self.dispatch_queued();
        }
    }
    fn dispatch_queued(&mut self) {
        if self.busy || self.sent_close {
            return;
        }
        let Some((id, snapshot)) = self.pending.take() else {
            return;
        };
        let Some(send) = &self.send else {
            return;
        };
        match send.try_send(Command::Save {
            id,
            snapshot,
            finish: self.closing,
        }) {
            Ok(()) => {
                self.busy = true;
                self.sent_close = self.closing;
            }
            Err(mpsc::TrySendError::Full(Command::Save { id, snapshot, .. })) => {
                self.pending = Some((id, snapshot))
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.send = None;
                self.diagnostic =
                    Some("Settings worker stopped; no successful save was confirmed.".into());
            }
        }
    }
    pub fn guard_close(&mut self, requested: bool, snapshot: Snapshot) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        if !self.sent_close {
            // A save failure may have restored an intent since close began.
            // Refresh the final snapshot until it is actually dispatched.
            if self.stage(snapshot).is_none() {
                self.send.take();
            }
        }
        self.dispatch_queued();
        if self.join.as_ref().is_none_or(JoinHandle::is_finished) {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            Some(true)
        } else {
            Some(false)
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.send.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
