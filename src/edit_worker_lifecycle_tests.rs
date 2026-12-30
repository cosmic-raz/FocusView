//! Controlled active work, not timing an idle thread, proves lifetime ownership.
use super::*;
use std::path::PathBuf;
use std::{sync::mpsc, time::Duration};

fn job() -> Job {
    Job::Load {
        path: PathBuf::from("controlled-editor-load.png"),
        orientation: Default::default(),
    }
}

#[test]
fn drop_joins_active_work_without_a_final_gui_poll() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (exited_tx, exited_rx) = mpsc::channel();
    let worker = EditWorker::start_with(eframe::egui::Context::default(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        exited_tx.send(()).unwrap();
        Err("controlled cancellation".into())
    });
    worker.submit(job()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (dropped_tx, dropped_rx) = mpsc::channel();
    let owner = std::thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(worker);
        dropped_tx.send(()).unwrap();
    });
    dropping_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let detached = dropped_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release_tx.send(()).unwrap();
    exited_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    if !detached {
        dropped_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    owner.join().unwrap();
    assert!(
        !detached,
        "Drop returned while owned editor work was still active"
    );
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

fn joined(worker: &mut EditWorker) {
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    while !worker.stopped() {
        assert!(
            std::time::Instant::now() < deadline,
            "editor failed to join"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn stop_is_nonblocking_discards_pending_and_refuses_new_work() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = calls.clone();
    let mut worker = EditWorker::start_with(eframe::egui::Context::default(), move |_, cancel| {
        observed.fetch_add(1, Ordering::Relaxed);
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        Err("controlled cancellation".into())
    });
    worker.submit(job()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    worker.submit(job()).unwrap();
    worker.stop();
    assert!(
        !worker.stopped(),
        "active work remains owned while unwinding"
    );
    assert!(worker.submit(job()).is_err());
    release_tx.send(()).unwrap();
    joined(&mut worker);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(worker.take().is_none());
    assert!(worker.submit(job()).is_err());
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_real_committed_copy_is_reported_success_when_stop_races_result_delivery() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    use crate::edit_worker::{EditSource, ExportFormat, ExportOptions, fingerprint};
    let root = std::env::temp_dir().join(format!(
        "focusview-joined-copy-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("original.png");
    let pixels = image::RgbaImage::from_pixel(6, 4, image::Rgba([90, 170, 35, 128]));
    pixels.save(&path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let source = Arc::new(EditSource {
        sha256: fingerprint(&path, &|| false).unwrap(),
        path: path.clone(),
        pixels: pixels.clone(),
        orientation: Default::default(),
    });
    let target = root.join("copy.png");
    let (committed_tx, committed_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut worker =
        EditWorker::start_with(eframe::egui::Context::default(), move |job, cancel| {
            let result = execute(job, &|| false);
            assert!(matches!(result, Ok(Outcome::Exported { .. })));
            committed_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
            result
        });
    let id = worker
        .submit(Job::Export {
            source,
            recipe: Default::default(),
            options: ExportOptions {
                path: target.clone(),
                format: ExportFormat::Png,
                quality: 95,
                matte: [255; 3],
                allow_changed_source: false,
            },
        })
        .unwrap();
    committed_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(image::open(&target).unwrap().to_rgba8(), pixels);
    worker.stop();
    assert!(!worker.stopped());
    release_tx.send(()).unwrap();
    joined(&mut worker);
    let (actual_id, outcome) = worker.take().expect("committed result retained");
    assert_eq!(actual_id, id);
    assert!(matches!(outcome, Ok(Outcome::Exported { path: p, size: [6, 4], .. }) if p==target));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), time);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    drop(worker);
    std::fs::remove_dir_all(root).unwrap();
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_panicked_worker_reports_failure_and_is_joined_without_another_job_or_gui_poll() {
    let mut worker = EditWorker::start_with(eframe::egui::Context::default(), |_, _| {
        panic!("controlled editor panic")
    });
    let id = worker.submit(job()).unwrap();
    joined(&mut worker);
    let (actual_id, outcome) = worker.take().unwrap();
    assert_eq!(actual_id, id);
    assert!(outcome.err().unwrap().contains("stopped unexpectedly"));
    assert!(worker.submit(job()).is_err());
}
