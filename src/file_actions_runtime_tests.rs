use super::*;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-file-lifetime-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn create(&self, name: &str) -> Operation {
        Operation::NewFolder {
            directory: self.0.clone(),
            name: name.into(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-file-lifetime-")
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
}
fn result(worker: &mut FileWorker) -> Result<Effect, String> {
    let mut result = None;
    wait(|| {
        result = worker.take();
        result.is_some()
    });
    result.unwrap()
}

#[test]
fn active_file_stop_is_nonblocking_and_drop_joins_without_a_gui_poll_or_side_effect() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker = FileWorker::controlled(egui::Context::default(), move |op, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        execute(op, cancel)
    });
    worker.submit(fixture.create("cancelled")).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let shared = Arc::downgrade(&worker.cancel);
    assert_eq!(worker.guard_close(true), Some(false));
    assert!(worker.submit(fixture.create("late")).is_err());
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(worker);
        done_tx.send(()).unwrap();
    });
    dropping_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let detached = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release_tx.send(()).unwrap();
    if !detached {
        done_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    owner.join().unwrap();
    assert!(!detached && acknowledged.load(Ordering::Acquire));
    assert!(shared.upgrade().is_none());
    assert_eq!(std::fs::read_dir(&fixture.0).unwrap().count(), 0);
}

#[test]
fn close_joins_with_a_pending_completion_and_preserves_its_real_directory_effect() {
    let fixture = Fixture::new();
    let (committed_tx, committed_rx) = mpsc::channel();
    let mut worker = FileWorker::controlled(egui::Context::default(), move |op, cancel| {
        let effect = execute(op, cancel);
        committed_tx.send(()).unwrap();
        effect
    });
    assert_eq!(worker.guard_close(false), None);
    worker.submit(fixture.create("committed")).unwrap();
    committed_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    wait(|| worker.guard_close(true) == Some(true));
    // No take was needed to finish the thread; the real result remains available.
    let effect = worker.take().unwrap().unwrap();
    assert_eq!(
        effect.changed,
        vec![fixture.0.join("committed").canonicalize().unwrap()]
    );
    assert!(fixture.0.join("committed").is_dir());
    assert!(!worker.busy);
    assert!(worker.take().is_none());
}

#[test]
fn cancellation_after_a_real_commit_cannot_turn_success_into_failure() {
    let fixture = Fixture::new();
    let (committed_tx, committed_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker = FileWorker::controlled(egui::Context::default(), move |op, cancel| {
        let effect = execute(op, cancel);
        committed_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        effect
    });
    worker.submit(fixture.create("committed")).unwrap();
    committed_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(worker.guard_close(true), Some(false));
    release_tx.send(()).unwrap();
    wait(|| worker.guard_close(true) == Some(true));
    let effect = worker.take().unwrap().unwrap();
    assert!(!effect.failed && effect.message == "Folder created");
    assert!(acknowledged.load(Ordering::Acquire));
    assert!(fixture.0.join("committed").is_dir());
}

#[test]
fn a_file_operation_panic_has_an_explicit_check_destination_error_and_allows_a_new_operation() {
    let fixture = Fixture::new();
    let mut first = true;
    let mut worker = FileWorker::controlled(egui::Context::default(), move |op, cancel| {
        if first {
            first = false;
            panic!("controlled file-operation panic");
        }
        execute(op, cancel)
    });
    worker.submit(fixture.create("never-created")).unwrap();
    assert!(
        result(&mut worker)
            .err()
            .unwrap()
            .contains("check its destination")
    );
    worker.submit(fixture.create("recovered")).unwrap();
    assert!(result(&mut worker).is_ok());
    assert!(!fixture.0.join("never-created").exists());
    assert!(fixture.0.join("recovered").is_dir());
    drop(worker);
}
