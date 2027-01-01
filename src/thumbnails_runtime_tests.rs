use super::*;
use std::sync::{atomic::AtomicUsize, mpsc};
use std::time::{Duration, Instant};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-thumbnail-lifetime-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        for index in 0..(MAX_RESULTS + 2) {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([index as u8, 90, 80, 255]))
                .save(root.join(format!("{index}.png")))
                .unwrap();
        }
        Self(root)
    }
    fn paths(&self) -> Vec<PathBuf> {
        (0..(MAX_RESULTS + 2))
            .map(|i| self.0.join(format!("{i}.png")))
            .collect()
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
                .starts_with("focusview-thumbnail-lifetime-")
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
fn pixels(path: &Path) -> Result<Option<ThumbPixels>, String> {
    Ok(Some(ThumbPixels {
        size: [2, 2],
        rgba: vec![90; 16],
        stamp: SourceStamp::read(path)?,
    }))
}
fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn result(worker: &Worker) -> Completion {
    let mut result = None;
    wait(|| {
        result = worker.take();
        result.is_some()
    });
    result.unwrap()
}

#[test]
fn active_thumbnail_stop_refuses_late_work_and_drop_joins_without_a_final_poll() {
    let fixture = Fixture::new();
    let path = fixture.paths().remove(0);
    let before = std::fs::read(&path).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker = Worker::start_with(egui::Context::default(), move |path, cancel| {
        entered_tx.send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        observed.store(cancel(), Ordering::Release);
        pixels(path)
    });
    assert!(worker.submit(1, vec![path.clone()], false));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let shared = Arc::downgrade(&worker.shared);
    worker.stop();
    assert!(!worker.stopped());
    assert!(!worker.submit(2, fixture.paths(), false));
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
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn a_full_eight_result_queue_stops_and_releases_without_a_gui_take() {
    let fixture = Fixture::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let worker = Worker::start_with(egui::Context::default(), move |path, _| {
        observed.fetch_add(1, Ordering::Relaxed);
        pixels(path)
    });
    worker.submit(1, fixture.paths(), false);
    wait(|| worker.shared.queue.lock().unwrap().results.len() == MAX_RESULTS);
    assert_eq!(calls.load(Ordering::Relaxed), MAX_RESULTS);
    let shared = Arc::downgrade(&worker.shared);
    drop(worker);
    assert_eq!(calls.load(Ordering::Relaxed), MAX_RESULTS);
    assert!(shared.upgrade().is_none());
}

#[test]
fn a_new_epoch_reloads_the_same_path_without_publishing_old_pixels() {
    let fixture = Fixture::new();
    let path = fixture.paths().remove(0);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    let calls = Arc::new(AtomicUsize::new(0));
    let observed_calls = calls.clone();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let worker = Worker::start_with(egui::Context::default(), move |path, cancel| {
        if observed_calls.fetch_add(1, Ordering::Relaxed) == 0 {
            entered_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(4))
                .unwrap();
            observed.store(cancel(), Ordering::Release);
        }
        pixels(path)
    });
    worker.submit(1, vec![path.clone()], false);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    worker.submit(2, vec![path.clone()], false);
    release_tx.send(()).unwrap();
    let completion = result(&worker);
    assert_eq!((completion.epoch, completion.path), (2, path));
    assert!(completion.pixels.is_ok());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(acknowledged.load(Ordering::Acquire));
    drop(worker);
}

#[test]
fn a_single_file_panic_reports_failure_and_the_next_thumbnail_still_decodes() {
    let fixture = Fixture::new();
    let paths = fixture.paths();
    let first = AtomicBool::new(true);
    let worker = Worker::start_with(egui::Context::default(), move |path, _| {
        if first.swap(false, Ordering::AcqRel) {
            panic!("controlled thumbnail panic");
        }
        pixels(path)
    });
    worker.submit(1, paths[..2].to_vec(), false);
    let failed = result(&worker);
    assert_eq!(failed.path, paths[0]);
    assert!(failed.pixels.err().unwrap().contains("can still be opened"));
    let next = result(&worker);
    assert_eq!(next.path, paths[1]);
    assert!(next.pixels.is_ok());
    drop(worker);
}

#[test]
fn accepted_close_prevents_a_late_lazy_thumbnail_start() {
    let ctx = egui::Context::default();
    let mut thumbs = Thumbnails::default();
    assert_eq!(thumbs.guard_close(false), None);
    assert_eq!(thumbs.guard_close(true), Some(true));
    thumbs.begin_frame(&ctx, true);
    assert!(thumbs.get(Path::new("late.png")).texture.is_none());
    thumbs.end_frame(&ctx, false);
    assert!(thumbs.worker.is_none() && thumbs.requested.is_empty());
}

#[test]
fn independent_epochs_reject_old_results_after_display_and_folder_resets() {
    let worker = Worker::start_with(egui::Context::default(), |_, _| unreachable!());
    let shared = worker.shared.clone();
    let mut thumbs = Thumbnails {
        worker: Some(worker),
        ..Default::default()
    };
    thumbs.reset();
    let first = thumbs.epoch;
    thumbs.reset();
    let second = thumbs.epoch;
    assert_ne!(first, second);
    thumbs.reset();
    assert_ne!(second, thumbs.epoch);
    let path = PathBuf::from("old-hdr.png");
    shared.queue.lock().unwrap().results.push_back(Completion {
        epoch: first,
        path: path.clone(),
        pixels: Err("stale old-display failure".into()),
    });
    thumbs.begin_frame(&egui::Context::default(), true);
    assert!(!thumbs.cache.contains_key(&path));
    assert!(shared.queue.lock().unwrap().results.is_empty());
}
