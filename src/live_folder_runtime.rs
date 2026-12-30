//! Owned native watcher lifetime; event coalescing/identity stay in live_folder.
use super::*;
use std::thread::JoinHandle;
#[path = "live_folder_subscription.rs"]
mod subscription;
use subscription::Subscription;

#[derive(Default)]
struct State {
    pending: Option<Pending>,
    status: String,
}
struct Target {
    epoch: u64,
    directory: Option<PathBuf>,
}
struct Exit {
    stop: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    state: Arc<Mutex<State>>,
    ctx: eframe::egui::Context,
}
impl Drop for Exit {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if !self.stop.swap(true, Ordering::AcqRel) {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.pending = None;
            state.status = "WATCH UNAVAILABLE · monitoring stopped; reopen the app to retry".into();
        }
        self.ctx.request_repaint();
    }
}

pub struct FolderMonitor {
    epoch: Arc<AtomicU64>,
    target: Arc<Mutex<Option<Target>>>,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    wake: mpsc::SyncSender<()>,
    directory: Option<PathBuf>,
    join: Option<JoinHandle<()>>,
}
impl FolderMonitor {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        Self::start_with(ctx, |_, _| {})
    }
    fn start_with(
        ctx: eframe::egui::Context,
        mut before_attach: impl FnMut(&Path, &AtomicBool) + Send + 'static,
    ) -> Self {
        let epoch = Arc::new(AtomicU64::new(0));
        let target = Arc::new(Mutex::new(None::<Target>));
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, receiver) = mpsc::sync_channel(1);
        let (e, t, s, stopping) = (epoch.clone(), target.clone(), state.clone(), stop.clone());
        let join = std::thread::Builder::new()
            .name("focusview-folder-watch".into())
            .spawn(move || {
                let _exit = Exit {
                    stop: stopping.clone(),
                    epoch: e.clone(),
                    state: s.clone(),
                    ctx: ctx.clone(),
                };
                let mut watcher: Option<Subscription> = None;
                while !stopping.load(Ordering::Acquire) {
                    let _ = receiver.recv_timeout(Duration::from_millis(500));
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let next = t.lock().unwrap_or_else(|p| p.into_inner()).take();
                    let Some(next) = next else { continue };
                    // Drop OS handle/subscription before changing folders.
                    drop(watcher.take());
                    if next.epoch != e.load(Ordering::Acquire) {
                        continue;
                    }
                    let Some(root) = next.directory else { continue };
                    before_attach(&root, &stopping);
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let callback_root = root.clone();
                    let (cs, ce, cc) = (s.clone(), e.clone(), ctx.clone());
                    let ticket = next.epoch;
                    let create = Subscription::start(move |result: notify::Result<Event>| {
                        if ce.load(Ordering::Acquire) != ticket {
                            return;
                        }
                        if let Ok(event) = &result
                            && matches!(event.kind, EventKind::Access(_))
                        {
                            return;
                        }
                        let mut state = cs.lock().unwrap_or_else(|p| p.into_inner());
                        if ce.load(Ordering::Acquire) != ticket {
                            return;
                        }
                        let now = Instant::now();
                        let pending = state.pending.get_or_insert_with(|| Pending {
                            changes: ChangeSet {
                                epoch: ticket,
                                directory: callback_root.clone(),
                                changed: BTreeSet::new(),
                                renames: vec![],
                                full: false,
                                attachment_scan: false,
                            },
                            first: now,
                            last: now,
                            rename_from: None,
                        });
                        pending.last = now;
                        match result {
                            Ok(event) => pending.absorb(event),
                            Err(error) => {
                                pending.changes.full = true;
                                state.status = format!("WATCH WARNING · {error} · F5 to refresh");
                            }
                        }
                        drop(state);
                        cc.request_repaint_after(QUIET_PERIOD);
                    });
                    match create {
                        Ok(mut w) => match w.watch(&root) {
                            Ok(()) => {
                                watcher = Some(w);
                                let mut state = s.lock().unwrap_or_else(|p| p.into_inner());
                                if e.load(Ordering::Acquire) == ticket {
                                    state.status = "LIVE FOLDER".into();
                                    // Close the gap between initial scan and watcher attachment.
                                    let now = Instant::now();
                                    let pending = state.pending.get_or_insert_with(|| Pending {
                                        changes: ChangeSet {
                                            epoch: ticket,
                                            directory: root,
                                            changed: BTreeSet::new(),
                                            renames: vec![],
                                            full: false,
                                            attachment_scan: true,
                                        },
                                        first: now,
                                        last: now,
                                        rename_from: None,
                                    });
                                    // Keep any native event delivered during attachment.
                                    pending.changes.attachment_scan = true;
                                }
                            }
                            Err(error) => {
                                s.lock().unwrap_or_else(|p| p.into_inner()).status =
                                    format!("WATCH UNAVAILABLE · {error} · F5 to refresh")
                            }
                        },
                        Err(error) => {
                            s.lock().unwrap_or_else(|p| p.into_inner()).status =
                                format!("WATCH UNAVAILABLE · {error} · F5 to refresh")
                        }
                    }
                    ctx.request_repaint_after(QUIET_PERIOD);
                }
                drop(watcher);
            })
            .expect("folder monitor thread");
        Self {
            epoch,
            target,
            state,
            stop,
            wake,
            directory: None,
            join: Some(join),
        }
    }
    pub fn set_directory(&mut self, directory: Option<PathBuf>) {
        let mut target = self.target.lock().unwrap_or_else(|p| p.into_inner());
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        if self.directory == directory {
            return;
        }
        self.directory = directory.clone();
        let epoch = self.epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = State::default();
        *target = Some(Target { epoch, directory });
        drop(target);
        let _ = self.wake.try_send(());
    }
    pub fn take_ready(&self) -> Option<ChangeSet> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state
            .pending
            .as_ref()
            .is_some_and(|p| p.ready(Instant::now()))
        {
            let pending = state.pending.take()?;
            (pending.changes.epoch == self.epoch.load(Ordering::Acquire)).then_some(pending.changes)
        } else {
            None
        }
    }
    pub fn has_pending(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pending
            .is_some()
    }
    pub fn status(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .status
            .clone()
    }
    fn stop(&mut self) {
        let mut target = self.target.lock().unwrap_or_else(|p| p.into_inner());
        self.stop.store(true, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        target.take();
        drop(target);
        self.directory = None;
        self.state.lock().unwrap_or_else(|p| p.into_inner()).pending = None;
        let _ = self.wake.try_send(());
    }
    fn stopped(&mut self) -> bool {
        if self.join.as_ref().is_some_and(JoinHandle::is_finished)
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
        self.join.is_none()
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.stop();
        Some(self.stopped())
    }
}
impl Drop for FolderMonitor {
    fn drop(&mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
#[path = "live_folder_runtime_tests.rs"]
mod tests;
