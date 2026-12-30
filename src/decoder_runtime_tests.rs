use super::*;
use std::sync::{atomic::AtomicU64, mpsc};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "focusview-decoder-owner-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir(&path).unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 80, 140, 255]))
                .save(path.join(name))
                .unwrap();
        }
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved decoder owner fixture {}", self.0.display());
            return;
        }
        let path = self.0.canonicalize().unwrap();
        assert_eq!(
            path.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-decoder-owner-")
        );
        std::fs::remove_dir_all(path).unwrap();
    }
}
fn frame(stamp: SourceStamp) -> DecodedFrame {
    DecodedFrame {
        width: 2,
        height: 2,
        rgba: vec![140; 16],
        original_width: 2,
        original_height: 2,
        file_bytes: stamp.len,
        stamp,
        backend: DecodeBackend::Portable,
        description: "controlled owner fixture".into(),
        editor_safe: false,
    }
}
fn send(requests: &Requests, latest: &[AtomicU64; 2], pane: Pane, generation: u64, path: PathBuf) {
    latest[pane.index()].store(generation, Ordering::Release);
    requests
        .send(DecodeRequest {
            pane,
            generation,
            path,
        })
        .unwrap();
}

#[test]
fn last_external_owner_releases_both_threads_mailbox_and_cache_across_32_lifetimes() {
    for _ in 0..32 {
        let (requests, results, latest, control) = start_worker(eframe::egui::Context::default());
        let shared = Arc::downgrade(&control.0.shared);
        let cache = Arc::downgrade(&control.0.shared.cache);
        let mailbox = Arc::downgrade(&control.0.shared.mailbox);
        drop(control);
        assert!(
            shared.upgrade().is_some(),
            "request handle still owns usable work"
        );
        drop(requests);
        assert!(shared.upgrade().is_none());
        assert!(cache.upgrade().is_none() && mailbox.upgrade().is_none());
        drop(results);
        drop(latest);
    }
}

#[cfg(windows)]
#[test]
fn jpeg_preview_is_replaced_by_fit_and_only_fit_is_reused() {
    let fixture = Fixture::new();
    let source = fixture.path("large.jpg");
    std::fs::write(&source, b"controlled decoder source").unwrap();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let reader: Arc<Reader> = Arc::new(move |_, stamp, target, _| {
        observed.fetch_add(1, Ordering::Relaxed);
        if target == PreviewSize(1200, 480) {
            release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
        }
        let (width, height) = target.fit(6000, 3000);
        Ok(Some(DecodedFrame {
            width: width as usize,
            height: height as usize,
            original_width: 6000,
            original_height: 3000,
            ..frame(stamp)
        }))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    control.set_fit_edge(1200);
    let send_fitted = |generation| {
        latest[0].store(generation, Ordering::Release);
        requests
            .send_with_fit(
                DecodeRequest {
                    pane: Pane::Primary,
                    generation,
                    path: source.clone(),
                },
                Some(PreviewSize(1200, 480)),
            )
            .unwrap();
    };
    send_fitted(1);
    let quick = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(quick.provisional && !quick.cache_hit);
    let quick = quick.frame.unwrap();
    assert_eq!((quick.width, quick.height), (528, 264));
    release_tx.send(()).unwrap();
    let fit = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!fit.provisional && !fit.cache_hit);
    let fit = fit.frame.unwrap();
    assert_eq!((fit.width, fit.height), (960, 480));
    send_fitted(2);
    let cached = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(cached.generation, 2);
    assert!(!cached.provisional && cached.cache_hit);
    assert!(Arc::ptr_eq(&cached.frame.unwrap(), &fit));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn selected_image_joins_matching_decode_already_running_in_prefetch() {
    let fixture = Fixture::new();
    let source = fixture.path("a.png");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let reader: Arc<Reader> = Arc::new(move |_, stamp, _, cancelled| {
        assert_eq!(
            thread::current().name(),
            Some("focusview-neighbor-prefetch")
        );
        entered_tx.send(()).unwrap();
        release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(!cancelled(), "the selected image keeps its prefetch alive");
        Ok(Some(frame(stamp)))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    control.schedule(vec![source.clone()]);
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    send(&requests, &latest, Pane::Primary, 1, source);
    release_tx.send(()).unwrap();
    let display = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(display.generation, 1);
    assert!(display.cache_hit);
    assert_eq!(display.frame.unwrap().rgba, vec![140; 16]);
}

#[test]
fn replacing_the_selected_file_prevents_in_flight_prefetch_reuse() {
    let fixture = Fixture::new();
    let source = fixture.path("a.png");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (cancelled_tx, cancelled_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let reader: Arc<Reader> = Arc::new(move |_, stamp, _, cancelled| {
        if thread::current().name() == Some("focusview-neighbor-prefetch") {
            entered_tx.send(()).unwrap();
            release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            cancelled_tx.send(cancelled()).unwrap();
        }
        Ok(Some(frame(stamp)))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    control.schedule(vec![source.clone()]);
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    std::fs::write(&source, b"replacement source with a different length").unwrap();
    let stamp = SourceStamp::read(&source).unwrap();
    send(&requests, &latest, Pane::Primary, 1, source);
    let display = results.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!display.cache_hit);
    assert_eq!(display.frame.unwrap().stamp, stamp);
    release_tx.send(()).unwrap();
    assert!(cancelled_rx.recv_timeout(Duration::from_secs(5)).unwrap());
}

#[test]
fn active_stop_is_nonblocking_discards_queued_panes_and_drop_joins_without_a_gui_poll() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let fixture = Fixture::new();
    let source = fixture.path("a.png");
    let bytes = std::fs::read(&source).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let reader: Arc<Reader> = Arc::new(move |_, _, _, cancel| {
        observed.fetch_add(1, Ordering::Relaxed);
        entered_tx.send(()).unwrap();
        release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        Ok(None)
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    let cache = Arc::downgrade(&control.0.shared.cache);
    send(&requests, &latest, Pane::Primary, 1, source.clone());
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    for generation in 2..5_002 {
        send(
            &requests,
            &latest,
            if generation % 2 == 0 {
                Pane::Primary
            } else {
                Pane::Compare
            },
            generation,
            source.clone(),
        );
    }
    assert_eq!(control.guard_close(true), Some(false));
    assert!(
        requests
            .send(DecodeRequest {
                pane: Pane::Primary,
                generation: 9_999,
                path: source.clone()
            })
            .is_err()
    );
    drop(requests);
    let (dropping_tx, dropping_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let owner = thread::spawn(move || {
        dropping_tx.send(()).unwrap();
        drop(control);
        done_tx.send(()).unwrap();
    });
    dropping_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let detached = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release_tx.send(()).unwrap();
    if !detached {
        done_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    owner.join().unwrap();
    assert!(
        !detached,
        "owner returned before active codec work finished"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(cache.upgrade().is_none());
    assert!(results.try_recv().is_err());
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_superseded_active_pane_result_cannot_replace_the_current_request() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let reader: Arc<Reader> = Arc::new(move |path, stamp, _, cancel| {
        if path.file_name().unwrap() == "a.png" {
            entered_tx.send(()).unwrap();
            release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(4))
                .unwrap();
            cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
            return Ok(None);
        }
        Ok(Some(frame(stamp)))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    send(&requests, &latest, Pane::Primary, 1, fixture.path("a.png"));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    send(&requests, &latest, Pane::Primary, 2, fixture.path("b.png"));
    release_tx.send(()).unwrap();
    let result = results.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(result.generation, 2);
    assert_eq!(result.path, fixture.path("b.png"));
    assert!(result.frame.is_ok());
    assert!(results.try_recv().is_err());
    drop(requests);
    drop(control);
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn a_panicked_decode_is_isolated_and_another_source_still_completes() {
    let fixture = Fixture::new();
    let reader: Arc<Reader> = Arc::new(|path, stamp, _, _| {
        if path.file_name().unwrap() == "a.png" {
            panic!("controlled decode panic")
        };
        Ok(Some(frame(stamp)))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    assert_eq!(control.guard_close(false), None);
    send(&requests, &latest, Pane::Primary, 1, fixture.path("a.png"));
    assert!(
        results
            .recv_timeout(Duration::from_secs(4))
            .unwrap()
            .frame
            .err()
            .unwrap()
            .contains("decoder failed")
    );
    assert_eq!(
        control
            .0
            .shared
            .mailbox
            .foreground_busy
            .load(Ordering::Acquire),
        0
    );
    assert!(!control.failed());
    send(&requests, &latest, Pane::Compare, 1, fixture.path("b.png"));
    assert!(
        results
            .recv_timeout(Duration::from_secs(4))
            .unwrap()
            .frame
            .is_ok()
    );
    drop(requests);
    drop(control);
}

#[test]
fn a_full_result_buffer_never_blocks_the_worker_or_joined_drop() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let reader: Arc<Reader> = Arc::new(move |path, stamp, _, _| {
        entered_tx.send(path.to_path_buf()).unwrap();
        if path.file_name().unwrap() == "c.png" {
            release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(4))
                .unwrap();
        }
        Ok(Some(frame(stamp)))
    });
    let (requests, results, latest, control) = start_with(eframe::egui::Context::default(), reader);
    send(&requests, &latest, Pane::Primary, 1, fixture.path("a.png"));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    send(&requests, &latest, Pane::Compare, 1, fixture.path("b.png"));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    // The foreground thread must have published both completed panes before
    // reaching this third source. Nothing has consumed either result.
    send(&requests, &latest, Pane::Primary, 2, fixture.path("c.png"));
    assert_eq!(
        entered_rx.recv_timeout(Duration::from_secs(4)).unwrap(),
        fixture.path("c.png")
    );
    release_tx.send(()).unwrap();
    drop(requests);
    drop(control);
    assert!(results.try_recv().is_err());
}

#[test]
fn an_active_prefetch_is_cancelled_and_joined_when_its_last_external_owner_drops() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Mutex::new(release_rx);
    let reader: Arc<Reader> = Arc::new(move |_, _, _, cancel| {
        entered_tx.send(()).unwrap();
        release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        Ok(None)
    });
    let (requests, results, _latest, control) =
        start_with(eframe::egui::Context::default(), reader);
    let mailbox = Arc::downgrade(&control.0.shared.mailbox);
    let cache = Arc::downgrade(&control.0.shared.cache);
    control.schedule(vec![fixture.path("a.png")]);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(control.guard_close(true), Some(false));
    drop(requests);
    release_tx.send(()).unwrap();
    drop(control);
    assert!(mailbox.upgrade().is_none() && cache.upgrade().is_none());
    assert!(results.try_recv().is_err());
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}
