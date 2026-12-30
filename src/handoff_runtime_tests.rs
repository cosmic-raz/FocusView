use super::*;
use std::{
    fs,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[test]
fn view_handoff_all_destinations_receive_the_materialized_copy_through_a_fake_native_boundary() {
    let root = std::env::temp_dir().join(format!(
        "focusview-handoff-boundary-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("owned.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([13, 57, 93, 177]))
        .save(&path)
        .unwrap();
    let original = fs::read(&path).unwrap();
    for kind in Handoff::ALL {
        let input = ModelInput {
            path: path.clone(),
            edits: Some(focusview_edit::InputEdits::ViewerOrientation(
                focusview_edit::Orientation::from_parts(1, false),
            )),
        };
        let flag = AtomicBool::new(false);
        let report = prepare_with(
            Request {
                kind,
                input: Box::new(input),
                owner: Some(77),
            },
            &root.join("cache"),
            &flag,
            |received, paths, owner, cancel| {
                assert_eq!((received, owner), (kind, Some(77)));
                assert_eq!(paths.len(), 1);
                assert_ne!(paths[0], path);
                assert_eq!(image::image_dimensions(&paths[0]).unwrap(), (2, 3));
                assert_eq!(
                    paths[0].extension().unwrap(),
                    if kind.personalization() { "jpg" } else { "png" }
                );
                cancel.store(true, Ordering::Release);
                Ok(Output::Receipt(Receipt {
                    message: "fake accepted".into(),
                    failed: false,
                }))
            },
        );
        assert!(matches!(
            report.result,
            Ok(Output::Receipt(Receipt { failed: false, .. }))
        ));
        assert!(report.cancelled);
        assert_eq!(report.copies.len(), 1);
        assert!(report.copies[0].is_file());
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    let resolved = root.canonicalize().unwrap();
    assert_eq!(
        resolved.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-handoff-boundary-")
    );
    fs::remove_dir_all(resolved).unwrap();
}
#[test]
fn view_handoff_owned_close_is_nonblocking_retains_completion_and_fallback_drop_joins() {
    let (started, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let mut worker = Worker::start_with(egui::Context::default(), move |flag| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        assert!(flag.load(Ordering::Acquire));
        Report {
            result: Ok(Output::Receipt(Receipt {
                message: "accepted before cancellation".into(),
                failed: false,
            })),
            copies: Vec::new(),
            cancelled: true,
        }
    })
    .unwrap();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    worker.cancel();
    assert!(!worker.finished() && worker.take().is_none());
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !worker.finished() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    assert!(matches!(
        worker.take().unwrap().result,
        Ok(Output::Receipt(_))
    ));
    assert!(worker.take().is_none());
    let (done, finished) = mpsc::sync_channel(1);
    let worker = Worker::start_with(egui::Context::default(), move |flag| {
        while !flag.load(Ordering::Acquire) {
            thread::yield_now();
        }
        done.send(()).unwrap();
        unknown()
    })
    .unwrap();
    drop(worker);
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
}
