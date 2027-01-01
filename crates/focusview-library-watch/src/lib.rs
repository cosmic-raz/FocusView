//! GUI-free OS subscription adapter. Callbacks retain bounded settled path hints;
//! the catalog service owns reconciliation. No scans or registration on the UI.
use focusview_library::path_key;
use notify::{Event, EventKind};
mod subscription;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(600);
const MAX_SETTLE: Duration = Duration::from_secs(3);
const MAX_HINT_UNITS: usize = 512 * 1024;
#[derive(Clone, Debug)]
pub struct Change {
    pub root: PathBuf,
    /// None requests full recovery; at most 256 paths for ordinary notifications.
    pub paths: Option<Vec<PathBuf>>,
    epoch: u64,
    attempt: u8,
}
struct Pending {
    change: Change,
    first: Instant,
    last: Instant,
    retry_after: Option<Instant>,
}
#[derive(Default)]
struct State {
    epoch: u64,
    roots: Vec<PathBuf>,
    pending: BTreeMap<String, Pending>,
    target: Option<(u64, Vec<PathBuf>)>,
    status: String,
    on_wake: Option<Arc<dyn Fn() + Send + Sync>>,
}
fn within(path: &Path, root: &Path) -> bool {
    let p = path_key(path);
    let r = path_key(root);
    let sep = if cfg!(windows) { '\\' } else { '/' };
    p == r || p.strip_prefix(&r).is_some_and(|s| s.starts_with(sep))
}
fn queue(state: &mut State, root: PathBuf, now: Instant) {
    queue_paths(state, root, None, now);
}
fn merge_paths(current: &mut Option<Vec<PathBuf>>, incoming: Option<Vec<PathBuf>>) {
    let (Some(paths), Some(incoming)) = (current.as_mut(), incoming) else {
        *current = None;
        return;
    };
    let mut merged: BTreeMap<String, PathBuf> = paths
        .iter()
        .chain(incoming.iter())
        .map(|path| (path_key(path), path.clone()))
        .collect();
    if merged.len() > 256
        || merged.values().map(|p| p.as_os_str().len()).sum::<usize>() > MAX_HINT_UNITS
    {
        *current = None;
    } else {
        *paths = std::mem::take(&mut merged).into_values().collect();
    }
}
fn queue_paths(state: &mut State, root: PathBuf, paths: Option<Vec<PathBuf>>, now: Instant) {
    let paths = paths.filter(|paths| {
        paths.len() <= 256
            && paths.iter().map(|p| p.as_os_str().len()).sum::<usize>() <= MAX_HINT_UNITS
    });
    let epoch = state.epoch;
    state
        .pending
        .entry(path_key(&root))
        .and_modify(|p| {
            p.last = now;
            p.change.attempt = 0;
            p.retry_after = None;
            merge_paths(&mut p.change.paths, paths.clone());
        })
        .or_insert(Pending {
            change: Change {
                root,
                paths,
                epoch,
                attempt: 0,
            },
            first: now,
            last: now,
            retry_after: None,
        });
    if let Some(wake) = &state.on_wake {
        wake();
    }
}
fn absorb(state: &mut State, ticket: u64, event: notify::Result<Event>, now: Instant) {
    if state.epoch != ticket {
        return;
    }
    if event
        .as_ref()
        .is_ok_and(|e| matches!(e.kind, EventKind::Access(_)))
    {
        return;
    }
    let all = event.as_ref().map_or(true, |e| {
        e.need_rescan() || e.paths.is_empty() || e.paths.len() > 256
    });
    if event.is_err() {
        state.status =
            "Folder notifications lost changes; scheduling bounded reconciliation.".into();
    }
    let roots = state.roots.clone();
    for root in roots {
        if all {
            queue(state, root, now);
        } else if let Ok(event) = &event {
            let paths: Vec<_> = event
                .paths
                .iter()
                .filter(|p| {
                    let key = path_key(p);
                    let root_key = path_key(&root);
                    within(p, &root)
                        && !key
                            .strip_prefix(&root_key)
                            .unwrap_or("")
                            .split(if cfg!(windows) { '\\' } else { '/' })
                            .any(|c| c.starts_with(".focusview-"))
                })
                .cloned()
                .collect();
            if !paths.is_empty() {
                let full = paths.iter().any(|p| path_key(p) == path_key(&root));
                queue_paths(state, root, (!full).then_some(paths), now);
            }
        }
    }
}
pub struct Monitor {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    wake: mpsc::SyncSender<()>,
    handle: Option<JoinHandle<()>>,
}
impl Monitor {
    pub fn start() -> Result<Self, String> {
        Self::start_with_wake(|| {})
    }
    pub fn start_with_wake(on_wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let state = Arc::new(Mutex::new(State {
            on_wake: Some(Arc::new(on_wake)),
            ..State::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, rx) = mpsc::sync_channel(1);
        let (shared, stopping) = (state.clone(), stop.clone());
        let handle = std::thread::Builder::new().name("focusview-library-watch".into()).spawn(move || {
            let mut watcher = None;
            while !stopping.load(Ordering::Acquire) {
                let _ = rx.recv_timeout(Duration::from_millis(200));
                if stopping.load(Ordering::Acquire) {break;}
                let target = shared.lock().unwrap_or_else(|p| p.into_inner()).target.take();
                let Some((epoch, roots)) = target else {continue};
                drop(watcher.take());
                if roots.is_empty() {continue;}
                let result = subscription::Subscription::start(shared.clone(), stopping.clone(), epoch);
        let mut status = "Watching folders recursively; settled paths refresh incrementally.".to_owned();
                match result {
                    Ok(mut active) => {
                        for root in &roots {
                            if active.watch(root).is_err() {
                                status = "Some folders could not be watched. Refresh manually or toggle Watch folders to retry.".into();
                            }
                        }
                        watcher = Some(active);
                    }
                    Err(_) => status = "Folder watching unavailable. Refresh manually or toggle Watch folders to retry.".into(),
                }
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                if s.epoch == epoch {
                    s.status = status;
                    // Register first, then reconcile saved/offline state; events during
                    // reconciliation remain pending for the following pass.
                    for root in roots {queue(&mut s,root,Instant::now());}
                }
            }
            drop(watcher);
        }).map_err(|e| e.to_string())?;
        Ok(Self {
            state,
            stop,
            wake,
            handle: Some(handle),
        })
    }
    pub fn set_roots(&self, mut roots: Vec<PathBuf>) -> Result<(), String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Folder watcher is stopping.".into());
        }
        if roots.len() > 64 || roots.iter().any(|p| !p.is_absolute()) {
            return Err("Invalid watched root set.".into());
        }
        roots.sort_by_key(|p| path_key(p));
        roots.dedup_by(|a, b| path_key(a) == path_key(b));
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if roots
            .iter()
            .map(|p| path_key(p))
            .eq(s.roots.iter().map(|p| path_key(p)))
        {
            return Ok(());
        }
        s.epoch = s.epoch.checked_add(1).ok_or("Watch generation exhausted")?;
        s.pending.clear();
        s.roots = roots.clone();
        s.target = Some((s.epoch, roots));
        s.status = "Updating folder subscriptions…".into();
        let _ = self.wake.try_send(());
        Ok(())
    }
    pub fn take_due(&self) -> Option<Change> {
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let now = Instant::now();
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let key = s
            .pending
            .iter()
            .filter(|(_, p)| {
                p.retry_after.map_or_else(
                    || {
                        now.duration_since(p.last) >= QUIET
                            || now.duration_since(p.first) >= MAX_SETTLE
                    },
                    |at| now >= at,
                )
            })
            .min_by_key(|(_, p)| p.first)
            .map(|(k, _)| k.clone())?;
        s.pending.remove(&key).map(|p| p.change)
    }
    /// Returns `None` when no watched-folder notifications are waiting to settle (0% idle CPU),
    /// or `Some(delay)` until the next debounced notification or retry becomes due.
    pub fn next_due_in(&self) -> Option<Duration> {
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let now = Instant::now();
        let s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.pending
            .values()
            .map(|p| {
                let due_at = p
                    .retry_after
                    .unwrap_or_else(|| (p.last + QUIET).min(p.first + MAX_SETTLE));
                due_at.saturating_duration_since(now)
            })
            .min()
    }
    pub fn retry(&self, change: Change) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if change.epoch != s.epoch
            || !s
                .roots
                .iter()
                .any(|r| path_key(r) == path_key(&change.root))
        {
            return;
        }
        if change.attempt >= 3 {
            s.status="Folder reconciliation paused after retries. Refresh manually or toggle Watch folders.".into();
            return;
        }
        let now = Instant::now();
        let retry_after = now + Duration::from_secs(1 << change.attempt);
        // A failed path pass may overlap newer pending events. A full-root retry
        // retains both sets instead of dropping the failed paths during coalescing.
        s.pending
            .entry(path_key(&change.root))
            .and_modify(|p| p.change.paths = None)
            .or_insert(Pending {
                change: Change {
                    attempt: change.attempt + 1,
                    paths: None,
                    ..change
                },
                first: now,
                last: now,
                retry_after: Some(retry_after),
            });
        if let Some(wake) = &s.on_wake {
            wake();
        }
    }
    pub fn status(&self) -> String {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .status
            .clone()
    }
    pub fn begin_shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
    }
    pub fn finish(&mut self) -> bool {
        if self.handle.as_ref().is_some_and(|h| !h.is_finished()) {
            return false;
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        true
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.begin_shutdown();
        // Normal UI shutdown polls finish without blocking. Exceptional ownership
        // loss must still release the OS subscription before returning, rather
        // than detach a live registration/callback with its JoinHandle.
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests;
