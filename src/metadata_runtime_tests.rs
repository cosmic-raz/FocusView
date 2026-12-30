use super::*;
use std::{
    sync::{atomic::AtomicUsize, mpsc},
    time::{Duration, Instant},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-info-owner-{}-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, b"owned controlled Info source").unwrap();
        Self(path)
    }
    fn capture(&self, generation: u64) -> Capture {
        Capture {
            pane: 0,
            generation,
            path: self.0.clone(),
            stamp: SourceStamp::read(&self.0).unwrap(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        assert!(
            self.0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-info-owner-")
        );
        assert_eq!(
            self.0.canonicalize().unwrap().parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn result(worker: &Worker) -> Completion {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(result) = worker.take() {
            return result;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn active_info_close_refuses_late_jobs_and_drop_joins_without_a_final_poll() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker = Worker::start_with(egui::Context::default(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        Err("controlled cancelled Info".into())
    })
    .unwrap();
    worker.submit(fixture.capture(1)).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(worker.guard_close(false), None);
    assert_eq!(worker.guard_close(true), Some(false));
    assert!(worker.submit(fixture.capture(2)).is_err());
    let shared = Arc::downgrade(&worker.shared);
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
}

#[test]
fn a_thousand_info_targets_coalesce_and_only_the_current_capture_is_published() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let worker = Worker::start_with(egui::Context::default(), move |_, cancel| {
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        }
        Err("controlled Info outcome".into())
    })
    .unwrap();
    worker.submit(fixture.capture(1)).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    for generation in 2..=1001 {
        worker.submit(fixture.capture(generation)).unwrap();
    }
    release_tx.send(()).unwrap();
    let completed = result(&worker);
    assert_eq!(completed.capture, fixture.capture(1001));
    assert!(completed.info.is_err());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(acknowledged.load(Ordering::Acquire));
}

#[test]
fn info_failure_is_isolated_and_cancelled_pending_work_cannot_reappear() {
    let fixture = Fixture::new();
    let mut first = true;
    let worker = Worker::start_with(egui::Context::default(), move |_, _| {
        if first {
            first = false;
            panic!("controlled Info panic");
        }
        Err("next source reached".into())
    })
    .unwrap();
    worker.submit(fixture.capture(1)).unwrap();
    assert!(
        result(&worker)
            .info
            .err()
            .unwrap()
            .contains("can still be viewed")
    );
    worker.cancel();
    worker.submit(fixture.capture(2)).unwrap();
    assert_eq!(result(&worker).info.err().unwrap(), "next source reached");
}
