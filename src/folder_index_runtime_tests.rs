use super::*;
use std::{sync::mpsc, time::Duration};
fn snapshot(path: &Path) -> FolderSnapshot {
    FolderSnapshot {
        directory: path.to_path_buf(),
        directories: vec![],
        files: vec![],
        facts: vec![],
        drive_space: None,
        selected: None,
        explicit_file: false,
    }
}
fn send(sender: &Requests, generation: &AtomicU64, id: u64) {
    generation.store(id, Ordering::Release);
    sender
        .send(FolderRequest {
            generation: id,
            target: PathBuf::from(format!("captured-{id}")),
        })
        .unwrap();
}

#[test]
fn active_index_stop_discards_ten_thousand_pending_targets_and_joins_without_a_poll() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let (sender, receiver, generation, _) =
        start_with(eframe::egui::Context::default(), move |_, cancel, _| {
            observed.fetch_add(1, Ordering::Relaxed);
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
            Ok(None)
        });
    send(&sender, &generation, 1);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    for id in 2..10_002 {
        send(&sender, &generation, id);
    }
    assert_eq!(sender.guard_close(true), Some(false));
    assert!(
        sender
            .send(FolderRequest {
                generation: 20_000,
                target: PathBuf::from("refused")
            })
            .is_err()
    );
    let shared = Arc::downgrade(&sender.0.shared);
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(sender);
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
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(shared.upgrade().is_none());
    assert!(receiver.try_recv().is_err());
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_stale_active_scan_cannot_publish_over_the_captured_new_target() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut first = true;
    let (sender, receiver, generation, _) = start_with(
        eframe::egui::Context::default(),
        move |path, cancel, progress| {
            if first {
                first = false;
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
                cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
            }
            progress(128);
            Ok(Some(snapshot(path)))
        },
    );
    send(&sender, &generation, 1);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    send(&sender, &generation, 2);
    release_tx.send(()).unwrap();
    let result = receiver.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(result.generation, 2);
    assert_eq!(
        result.result.unwrap().directory,
        PathBuf::from("captured-2")
    );
    assert!(receiver.try_recv().is_err());
    drop(sender);
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_full_result_slot_does_not_hold_up_another_scan_or_last_sender_drop() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut calls = 0;
    let (sender, receiver, generation, _) =
        start_with(eframe::egui::Context::default(), move |path, _, _| {
            calls += 1;
            entered_tx.send(calls).unwrap();
            if calls == 2 {
                release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            }
            Ok(Some(snapshot(path)))
        });
    send(&sender, &generation, 1);
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(4)).unwrap(), 1);
    send(&sender, &generation, 2);
    assert_eq!(entered_rx.recv_timeout(Duration::from_secs(4)).unwrap(), 2);
    release_tx.send(()).unwrap();
    drop(sender);
    assert!(receiver.try_recv().is_err());
}

#[test]
fn a_scan_panic_reports_failure_and_refresh_remains_usable() {
    let mut first = true;
    let (sender, receiver, generation, _) =
        start_with(eframe::egui::Context::default(), move |path, _, _| {
            if first {
                first = false;
                panic!("controlled indexing panic");
            }
            Ok(Some(snapshot(path)))
        });
    assert_eq!(sender.guard_close(false), None);
    send(&sender, &generation, 1);
    assert!(
        receiver
            .recv_timeout(Duration::from_secs(4))
            .unwrap()
            .result
            .err()
            .unwrap()
            .contains("indexing failed")
    );
    let clone = sender.clone();
    drop(sender);
    send(&clone, &generation, 2);
    assert!(
        receiver
            .recv_timeout(Duration::from_secs(4))
            .unwrap()
            .result
            .is_ok()
    );
    drop(clone);
}
