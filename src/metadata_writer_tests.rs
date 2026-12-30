use super::*;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-metadata-writer-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([19, 27, 81, 93]))
            .save(path.join("owned.png"))
            .unwrap();
        Self(path)
    }
    fn info(&self) -> Arc<Info> {
        Arc::new(
            focusview_metadata_windows::info::read(
                &self.0.join("owned.png"),
                &AtomicBool::new(false),
                ".",
            )
            .unwrap(),
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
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
                .to_str()
                .unwrap()
                .starts_with("focusview-metadata-writer-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn actual_lazy_writer_and_library_reservation_complete_then_close_refuses_late_admission() {
    let f = Fixture::new();
    let ctx = egui::Context::default();
    let mut library = LibraryPanel::with_catalog(f.0.join("catalog.ron"));
    let mut controller = Controller::default();
    assert!(!controller.busy() && controller.worker.is_none());
    controller
        .begin(
            f.info(),
            WriteValue::Title("Owned writer".into()),
            &mut library,
        )
        .unwrap();
    assert!(controller.busy() && library.metadata_ready());
    assert!(
        controller
            .begin(f.info(), WriteValue::Title("wrong".into()), &mut library)
            .is_err()
    );
    until(|| {
        controller.poll(&ctx, &mut library);
        !controller.busy()
    });
    let outcome = controller.take().unwrap();
    assert!(outcome.published, "{}", outcome.message);
    assert!(outcome.journal.as_ref().unwrap().exists());
    assert_eq!(f.info().title.as_deref(), Ok("Owned writer"));
    assert!(!library.metadata_ready());
    assert_eq!(controller.guard_close(true, &ctx, &mut library), Some(true));
    assert!(
        controller
            .begin(f.info(), WriteValue::Title("late".into()), &mut library)
            .is_err()
    );
}
#[test]
fn cancel_before_worker_start_releases_reservation_without_creating_recovery_or_changing_source() {
    let f = Fixture::new();
    let before = f.info();
    let ctx = egui::Context::default();
    let mut library = LibraryPanel::with_catalog(f.0.join("catalog.ron"));
    let mut controller = Controller::default();
    controller
        .begin(
            before.clone(),
            WriteValue::Title("never".into()),
            &mut library,
        )
        .unwrap();
    controller.cancel();
    controller.poll(&ctx, &mut library);
    assert!(!controller.busy() && controller.worker.is_none());
    assert!(!controller.take().unwrap().published);
    assert!(
        before
            .source
            .still_matches(&AtomicBool::new(false))
            .unwrap()
    );
    assert!(!f.0.join("metadata-recovery").exists());
    assert!(library.can_select_photos());
}
#[test]
fn active_close_is_nonblocking_joins_and_retains_committed_completion_after_cancel() {
    let ctx = egui::Context::default();
    let mut library = LibraryPanel::default();
    let (entered, started) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let path = PathBuf::from(r"C:\owned\already-published.png");
    let target = path.clone();
    let worker = Worker::start_with(ctx.clone(), path.clone(), move |cancel| {
        entered.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(cancel.load(Ordering::Acquire));
        Outcome {
            path: target,
            published: true,
            message: "Committed before cancellation".into(),
            journal: None,
        }
    })
    .unwrap();
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut controller = Controller {
        worker: Some(worker),
        ..Default::default()
    };
    assert_eq!(
        controller.guard_close(true, &ctx, &mut library),
        Some(false)
    );
    release.send(()).unwrap();
    until(|| controller.guard_close(true, &ctx, &mut library) == Some(true));
    let outcome = controller.take().unwrap();
    assert!(outcome.published);
    assert_eq!(outcome.path, path);
}
#[test]
fn fallback_drop_waits_for_active_cancellation_without_a_gui_poll() {
    let (entered, started) = mpsc::sync_channel(1);
    let drained = Arc::new(AtomicBool::new(false));
    let observed = drained.clone();
    let worker = Worker::start_with(
        egui::Context::default(),
        PathBuf::from(r"C:\owned\not-written.png"),
        move |cancel| {
            entered.send(()).unwrap();
            until(|| cancel.load(Ordering::Acquire));
            observed.store(true, Ordering::Release);
            Outcome {
                path: PathBuf::new(),
                published: false,
                message: "cancelled".into(),
                journal: None,
            }
        },
    )
    .unwrap();
    started.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(worker);
    assert!(drained.load(Ordering::Acquire));
}

#[test]
fn local_date_validation_and_save_run_through_the_joined_writer_with_unchanged_source_on_error() {
    let fixture = Fixture::new();
    let ctx = egui::Context::default();
    let mut library = LibraryPanel::with_catalog(fixture.0.join("catalog.ron"));
    let mut controller = Controller::default();
    let before = fixture.info();
    controller
        .begin_date(before.clone(), "invalid date".into(), &mut library)
        .unwrap();
    until(|| {
        controller.poll(&ctx, &mut library);
        !controller.busy()
    });
    let refused = controller.take().unwrap();
    assert!(!refused.published && refused.journal.is_none());
    assert!(
        before
            .source
            .still_matches(&AtomicBool::new(false))
            .unwrap()
    );
    assert!(!fixture.0.join("metadata-recovery").exists());
    controller
        .begin_date(before, "2026-08-27T18:45:00+02:00".into(), &mut library)
        .unwrap();
    until(|| {
        controller.poll(&ctx, &mut library);
        !controller.busy()
    });
    let saved = controller.take().unwrap();
    assert!(saved.published, "{}", saved.message);
    // Exact unchanged-original explicit-offset oracle, independent of current
    // culture and the local calendar used for ordinary editor-date text.
    assert_eq!(fixture.info().date_taken_ticks, 134_323_227_000_000_000);
}
