use super::tests::fixture;
use super::*;
use std::sync::{atomic::AtomicUsize, mpsc};

fn result(worker: &DetailWorker) -> DetailResult {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(result) = worker.take() {
            return result;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn pixels() -> DetailPixels {
    DetailPixels {
        width: 2,
        height: 2,
        rgba: vec![90; 16],
    }
}

#[test]
fn active_refinement_stops_without_blocking_and_drop_joins_before_releasing_its_source() {
    let (path, request) = fixture();
    let before = std::fs::read(&path).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker =
        DetailWorker::start_with(eframe::egui::Context::default(), move |_, cancel| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            observed.store(cancel(), Ordering::Release);
            Err("controlled cancelled refinement".into())
        });
    worker.schedule(request.clone()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let shared = Arc::downgrade(&worker.shared);
    assert_eq!(worker.guard_close(true), Some(false));
    assert!(worker.schedule(request).is_err());
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = std::thread::spawn(move || {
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
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_thousand_pending_refinements_coalesce_and_never_publish_the_cancelled_source_version() {
    let (path, request) = fixture();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let worker = DetailWorker::start_with(eframe::egui::Context::default(), move |_, cancel| {
        if count.fetch_add(1, Ordering::Relaxed) == 0 {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            observed.store(cancel(), Ordering::Release);
        }
        Ok(pixels())
    });
    worker.schedule(request.clone()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let mut last = 0;
    for generation in 9..1_009 {
        let mut next = request.clone();
        next.generation = generation;
        last = worker.schedule(next).unwrap();
    }
    release_tx.send(()).unwrap();
    let outcome = result(&worker);
    assert_eq!(outcome.ticket, last);
    assert_eq!(outcome.request.generation, 1_008);
    assert!(outcome.pixels.is_ok());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(acknowledged.load(Ordering::Acquire));
    drop(worker);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_queued_refined_frame_is_released_on_join_without_a_final_take() {
    let (path, request) = fixture();
    let mut worker =
        DetailWorker::start_with(eframe::egui::Context::default(), |_, _| Ok(pixels()));
    assert_eq!(worker.guard_close(false), None);
    worker.schedule(request).unwrap();
    let shared = Arc::downgrade(&worker.shared);
    let deadline = Instant::now() + Duration::from_secs(4);
    while worker.shared.slots.lock().unwrap().result.is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(worker);
    assert!(shared.upgrade().is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_refinement_panic_retains_preview_failure_semantics_and_accepts_a_new_request() {
    let (path, request) = fixture();
    let mut first = true;
    let worker = DetailWorker::start_with(eframe::egui::Context::default(), move |_, _| {
        if first {
            first = false;
            panic!("controlled refinement panic");
        }
        Ok(pixels())
    });
    worker.schedule(request.clone()).unwrap();
    assert!(
        result(&worker)
            .pixels
            .err()
            .unwrap()
            .contains("preview retained")
    );
    worker.schedule(request).unwrap();
    assert!(result(&worker).pixels.is_ok());
    drop(worker);
    std::fs::remove_file(path).unwrap();
}
