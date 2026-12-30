use super::super::FramePixels;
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
            "focusview-animation-lifetime-{}-{}-{}.gif",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let file = std::fs::File::create_new(&path).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for color in [[90, 80, 70, 255], [20, 40, 60, 255]] {
            encoder
                .encode_frame(image::Frame::from_parts(
                    image::RgbaImage::from_pixel(2, 1, image::Rgba(color)),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(50, 1),
                ))
                .unwrap();
        }
        drop(encoder);
        Self(path)
    }
    fn request(&self, worker: &Worker, generation: u64) {
        worker
            .request(
                generation,
                self.0.clone(),
                crate::decoder::SourceStamp::read(&self.0).unwrap(),
            )
            .unwrap();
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
                .starts_with("focusview-animation-lifetime-")
        );
        assert_eq!(
            self.0.canonicalize().unwrap().parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn pixels() -> Sequence {
    Sequence {
        description: "controlled full animation".into(),
        width: 2,
        height: 1,
        plays: Some(2),
        frames: vec![FramePixels {
            width: 2,
            height: 1,
            rgba: vec![90; 8],
            delay: Duration::from_millis(50),
        }],
    }
}
fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn result(worker: &Worker) -> ResultMessage {
    let mut result = None;
    wait(|| {
        result = worker.take();
        result.is_some()
    });
    result.unwrap()
}

#[test]
fn thirty_two_real_gif_worker_lifetimes_release_their_mailboxes_and_source_handles() {
    let fixture = Fixture::new();
    let before = std::fs::read(&fixture.0).unwrap();
    for generation in 1..=32 {
        let mut worker = Worker::start(eframe::egui::Context::default());
        assert_eq!(worker.guard_close(false), None);
        fixture.request(&worker, generation);
        let output = result(&worker);
        assert_eq!(output.generation, generation);
        let sequence = output.sequence.unwrap().unwrap();
        assert_eq!((sequence.width, sequence.height), (2, 1));
        assert_eq!(sequence.frames.len(), 2);
        assert_eq!(sequence.frames[0].rgba, [90, 80, 70, 255, 90, 80, 70, 255]);
        let shared = Arc::downgrade(&worker.shared);
        drop(worker);
        assert!(shared.upgrade().is_none());
    }
    assert_eq!(std::fs::read(&fixture.0).unwrap(), before);
}

#[test]
fn five_thousand_navigation_requests_coalesce_on_one_reusable_worker_and_reject_stale_frames() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed_calls = calls.clone();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let worker = Worker::start_with(eframe::egui::Context::default(), move |_, cancel| {
        if observed_calls.fetch_add(1, Ordering::Relaxed) == 0 {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            observed.store(cancel(), Ordering::Release);
        }
        Ok(Some(pixels()))
    });
    let thread_id = worker.join.as_ref().unwrap().thread().id();
    fixture.request(&worker, 1);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    for generation in 2..=5_001 {
        fixture.request(&worker, generation);
    }
    release_tx.send(()).unwrap();
    let output = result(&worker);
    assert_eq!(output.generation, 5_001);
    assert!(output.sequence.is_ok());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(acknowledged.load(Ordering::Acquire));
    worker.cancel();
    fixture.request(&worker, 5_002);
    assert_eq!(result(&worker).generation, 5_002);
    assert_eq!(worker.join.as_ref().unwrap().thread().id(), thread_id);
}

#[test]
fn active_animation_close_refuses_new_requests_and_drop_joins_without_a_gui_take() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(AtomicBool::new(false));
    let observed = acknowledged.clone();
    let mut worker = Worker::start_with(eframe::egui::Context::default(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel(), Ordering::Release);
        Ok(Some(pixels()))
    });
    fixture.request(&worker, 1);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(worker.guard_close(true), Some(false));
    assert!(
        worker
            .request(
                2,
                fixture.0.clone(),
                crate::decoder::SourceStamp::read(&fixture.0).unwrap()
            )
            .is_err()
    );
    let shared = Arc::downgrade(&worker.shared);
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
}

#[test]
fn an_animation_panic_retains_the_preview_then_a_queued_recovery_sequence_is_released_on_drop() {
    let fixture = Fixture::new();
    let mut first = true;
    let worker = Worker::start_with(eframe::egui::Context::default(), move |_, _| {
        if first {
            first = false;
            panic!("controlled animation panic");
        }
        Ok(Some(pixels()))
    });
    fixture.request(&worker, 1);
    assert!(
        result(&worker)
            .sequence
            .err()
            .unwrap()
            .contains("still preview retained")
    );
    fixture.request(&worker, 2);
    wait(|| worker.shared.completed.lock().unwrap().is_some());
    assert!(
        worker
            .shared
            .completed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .sequence
            .is_ok()
    );
    let shared = Arc::downgrade(&worker.shared);
    drop(worker);
    assert!(shared.upgrade().is_none());
}
