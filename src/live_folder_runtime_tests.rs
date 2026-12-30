use super::*;
use std::sync::{atomic::AtomicUsize, mpsc};

#[test]
fn active_attachment_is_cancelled_and_joined_without_a_final_gui_poll() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut monitor =
        FolderMonitor::start_with(eframe::egui::Context::default(), move |_, stop| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            cancellation.store(
                stop.load(Ordering::Acquire),
                std::sync::atomic::Ordering::Release,
            );
        });
    let state = Arc::downgrade(&monitor.state);
    let target = Arc::downgrade(&monitor.target);
    monitor.set_directory(Some(PathBuf::from("controlled-before-native-attachment")));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(monitor.guard_close(true), Some(false));
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = std::thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(monitor);
        done_tx.send(()).unwrap();
    });
    dropping_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let detached = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release_tx.send(()).unwrap();
    if !detached {
        done_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    owner.join().unwrap();
    assert!(!detached);
    assert!(state.upgrade().is_none() && target.upgrade().is_none());
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_stopped_monitor_never_attaches_a_new_target() {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let mut monitor = FolderMonitor::start_with(eframe::egui::Context::default(), move |_, _| {
        observed.fetch_add(1, Ordering::Relaxed);
    });
    monitor.guard_close(true);
    monitor.set_directory(Some(PathBuf::from("refused-unobserved-target")));
    drop(monitor);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}

#[test]
fn a_panicked_attachment_reports_unavailability_and_can_be_joined() {
    let mut monitor = FolderMonitor::start_with(eframe::egui::Context::default(), |_, _| {
        panic!("controlled watcher attachment panic")
    });
    monitor.set_directory(Some(PathBuf::from("controlled-panicked-attachment")));
    let deadline = Instant::now() + Duration::from_secs(4);
    while !monitor.stopped() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(monitor.status().contains("WATCH UNAVAILABLE"));
    assert!(monitor.take_ready().is_none());
}

#[test]
fn an_attached_native_watcher_releases_its_callback_state_before_drop_returns() {
    let root = std::env::temp_dir().join(format!(
        "fv-owner-watch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let mut monitor = FolderMonitor::new(eframe::egui::Context::default());
    let state = Arc::downgrade(&monitor.state);
    let target = Arc::downgrade(&monitor.target);
    monitor.set_directory(Some(root.canonicalize().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(8);
    while monitor.take_ready().is_none() {
        assert!(
            Instant::now() < deadline,
            "native watcher did not attach: {}",
            monitor.status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(monitor.status(), "LIVE FOLDER");
    drop(monitor);
    assert!(
        state.upgrade().is_none(),
        "native callback still owns watcher state after Drop"
    );
    assert!(target.upgrade().is_none());
    let path = root.canonicalize().unwrap();
    assert_eq!(
        path.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        path.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("fv-owner-watch-")
    );
    std::fs::remove_dir(path).unwrap();
}
