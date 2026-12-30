//! Non-recursive OS folder notifications. No scans or filesystem calls on the UI
//! thread. The callback stores bounded change hints; the existing indexer owns
//! reconciliation. Old directory events cannot refresh a newly opened folder.
use notify::{
    Event, EventKind,
    event::{ModifyKind, RenameMode},
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

pub const QUIET_PERIOD: Duration = Duration::from_millis(350);
pub const MAX_SETTLE: Duration = Duration::from_secs(2);
const MAX_HINTS: usize = 256;

/// Lexical Windows identity only; never performs UI-thread path I/O.
pub fn path_key(path: &Path) -> Vec<u16> {
    #[cfg(windows)]
    let mut units = {
        use std::os::windows::ffi::OsStrExt;
        focusview_ordering::windows_path_key(&path.as_os_str().encode_wide().collect::<Vec<_>>())
    };
    #[cfg(not(windows))]
    let mut units = {
        let text = path.to_string_lossy().replace('/', "\\");
        let text = if let Some(tail) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{tail}")
        } else {
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
        };
        text.encode_utf16().collect::<Vec<_>>()
    };
    while units.last() == Some(&u16::from(b'\\')) {
        units.pop();
    }
    units
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

#[cfg(all(test, windows))]
#[path = "live_folder_identity_tests.rs"]
mod identity_tests;

#[derive(Debug, Clone)]
pub struct ChangeSet {
    pub epoch: u64,
    pub directory: PathBuf,
    pub changed: BTreeSet<PathBuf>,
    pub renames: Vec<(PathBuf, PathBuf)>,
    pub full: bool,
    pub attachment_scan: bool,
}
impl ChangeSet {
    pub fn full(directory: PathBuf) -> Self {
        Self {
            epoch: 0,
            directory,
            changed: BTreeSet::new(),
            renames: vec![],
            full: true,
            attachment_scan: false,
        }
    }
    pub fn mapped(&self, original: &Path) -> PathBuf {
        let mut path = original.to_path_buf();
        for (from, to) in &self.renames {
            if same_path(&path, from) {
                path = to.clone();
            }
        }
        path
    }
    pub fn affects(&self, path: &Path) -> bool {
        self.attachment_scan || self.requires_reload(path)
    }
    pub(crate) fn requires_reload(&self, path: &Path) -> bool {
        self.full || self.changed.iter().any(|p| same_path(p, path))
    }
    fn absorb(&mut self, event: Event) {
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if matches!(
            event.kind,
            EventKind::Modify(ModifyKind::Name(RenameMode::Both))
        ) && event.paths.len() == 2
            && self.renames.len() < MAX_HINTS
        {
            self.renames
                .push((event.paths[0].clone(), event.paths[1].clone()));
        }
        if event.need_rescan() || event.paths.is_empty() {
            self.full = true;
        }
        for path in event.paths {
            if self.changed.len() >= MAX_HINTS {
                self.full = true;
                break;
            }
            self.changed.insert(path);
        }
    }
}
struct Pending {
    changes: ChangeSet,
    first: Instant,
    last: Instant,
    // notify's Windows backend emits ordered From/To callbacks, not Both.
    // Pair only consecutive same-directory halves within the debounce window.
    rename_from: Option<(PathBuf, Instant)>,
}
impl Pending {
    fn absorb(&mut self, event: Event) {
        match event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) if event.paths.len() == 1 => {
                self.rename_from = Some((event.paths[0].clone(), Instant::now()));
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) if event.paths.len() == 1 => {
                if let Some((from, at)) = self.rename_from.take()
                    && at.elapsed() <= QUIET_PERIOD
                    && from
                        .parent()
                        .zip(event.paths[0].parent())
                        .is_some_and(|(a, b)| same_path(a, b))
                    && self.changes.renames.len() < MAX_HINTS
                {
                    self.changes.renames.push((from, event.paths[0].clone()));
                }
            }
            EventKind::Access(_) => return,
            _ => self.rename_from = None,
        }
        self.changes.absorb(event);
    }
    fn ready(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) >= QUIET_PERIOD
            || now.saturating_duration_since(self.first) >= MAX_SETTLE
    }
}
#[path = "live_folder_runtime.rs"]
mod runtime;
pub use runtime::FolderMonitor;

/// Keep selection by path or a watcher-provided rename, falling back to the
/// closest surviving row only if the selected file really disappeared.
pub fn reconciled_index(
    old: &[PathBuf],
    selected: Option<usize>,
    new: &[PathBuf],
    changes: &ChangeSet,
) -> Option<usize> {
    if new.is_empty() {
        return None;
    }
    if let Some(path) = selected.and_then(|i| old.get(i)) {
        let mapped = changes.mapped(path);
        if let Some(index) = new.iter().position(|p| same_path(p, &mapped)) {
            return Some(index);
        }
    }
    Some(selected.unwrap_or(0).min(new.len() - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }
    #[test]
    fn insertion_and_reverse_independent_selection_preserve_identity() {
        let old = paths(&["b.png", "d.png"]);
        let new = paths(&["a.png", "b.png", "c.png", "d.png"]);
        let c = ChangeSet::full("folder".into());
        assert_eq!(reconciled_index(&old, Some(0), &new, &c), Some(1));
        assert_eq!(reconciled_index(&old, Some(1), &new, &c), Some(3));
    }
    #[test]
    fn rename_chain_and_deleted_last_item_choose_correct_path() {
        let old = paths(&["a.png", "b.png", "c.png"]);
        let mut c = ChangeSet::full("folder".into());
        c.renames = vec![
            ("b.png".into(), "d.png".into()),
            ("d.png".into(), "e.png".into()),
        ];
        let new = paths(&["a.png", "e.png"]);
        assert_eq!(reconciled_index(&old, Some(1), &new, &c), Some(1));
        assert_eq!(reconciled_index(&old, Some(2), &new, &c), Some(1));
        assert_eq!(reconciled_index(&old, Some(2), &[], &c), None);
    }
    #[test]
    fn changes_debounce_but_continuous_writes_cannot_starve_refresh() {
        let now = Instant::now();
        let mut p = Pending {
            changes: ChangeSet::full("f".into()),
            first: now,
            last: now,
            rename_from: None,
        };
        assert!(!p.ready(now + Duration::from_millis(100)));
        assert!(p.ready(now + QUIET_PERIOD));
        p.last = now + Duration::from_millis(1900);
        assert!(p.ready(now + MAX_SETTLE));
    }
    #[test]
    fn many_notifications_bound_hints_and_force_rescan() {
        let mut c = ChangeSet::full("f".into());
        c.full = false;
        for i in 0..1000 {
            c.absorb(Event::new(EventKind::Any).add_path(format!("image{i}.png").into()));
        }
        assert_eq!(c.changed.len(), MAX_HINTS);
        assert!(c.full);
    }
    #[test]
    fn windows_split_rename_pairs_but_unrelated_events_never_guess() {
        let now = Instant::now();
        let mut p = Pending {
            changes: ChangeSet::full("folder".into()),
            first: now,
            last: now,
            rename_from: None,
        };
        p.absorb(
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
                .add_path("folder/a.png".into()),
        );
        p.absorb(
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::To)))
                .add_path("folder/b.png".into()),
        );
        assert_eq!(
            p.changes.mapped(Path::new("folder/a.png")),
            PathBuf::from("folder/b.png")
        );
        p.absorb(
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
                .add_path("folder/c.png".into()),
        );
        p.absorb(Event::new(EventKind::Any).add_path("folder/unrelated.png".into()));
        p.absorb(
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::To)))
                .add_path("folder/d.png".into()),
        );
        assert_eq!(
            p.changes.mapped(Path::new("folder/c.png")),
            PathBuf::from("folder/c.png")
        );
    }

    #[test]
    fn native_watcher_preserves_selected_identity_on_external_rename() {
        let root = std::env::temp_dir().join(format!(
            "fv-rename-watch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let old = root.join("image1.png");
        let renamed = root.join("renamed1.png");
        std::fs::write(&old, b"fixture").unwrap();
        let mut monitor = FolderMonitor::new(eframe::egui::Context::default());
        monitor.set_directory(Some(root.clone()));
        let end = Instant::now() + Duration::from_secs(8);
        let mut initialized = false;
        while Instant::now() < end {
            if monitor.take_ready().is_some() {
                initialized = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(initialized, "native watcher initialization");
        std::fs::rename(&old, &renamed).unwrap();
        let end = Instant::now() + Duration::from_secs(8);
        let mut changes = None;
        while Instant::now() < end {
            if let Some(c) = monitor.take_ready() {
                changes = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        monitor.set_directory(None);
        drop(monitor);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::remove_dir_all(&root).unwrap();
        let changes = changes.expect("external rename event");
        assert!(
            same_path(&changes.mapped(&old), &renamed),
            "native change set: {changes:?}"
        );
    }

    #[test]
    fn native_watcher_observes_external_change_without_ui_polling_files() {
        let root = std::env::temp_dir().join(format!(
            "fv-watch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut monitor = FolderMonitor::new(eframe::egui::Context::default());
        monitor.set_directory(Some(root.canonicalize().unwrap()));
        let end = Instant::now() + Duration::from_secs(8);
        while monitor.take_ready().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(25));
        }
        std::fs::write(root.join("new.png"), b"disposable").unwrap();
        let end = Instant::now() + Duration::from_secs(8);
        let mut observed = None;
        while Instant::now() < end {
            if let Some(c) = monitor.take_ready() {
                observed = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            observed.is_some_and(|c| c.full || c.changed.iter().any(|p| p.ends_with("new.png")))
        );
        monitor.set_directory(None);
        drop(monitor);
        std::thread::sleep(Duration::from_millis(100));
        std::fs::remove_dir_all(root).unwrap();
    }
}
