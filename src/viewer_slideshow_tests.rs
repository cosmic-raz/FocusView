//! Actual worker/decoder/coordinator regressions; no installed state or media.
use super::*;
use std::sync::atomic::AtomicUsize;

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-playlist-host-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn image(&self, name: &str, color: u8) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(12, 8, image::Rgba([color, 32, 64, 255]))
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-playlist-host-")
        );
        // An unexpected retained file lock preserves the fixture for diagnosis.
        if let Err(error) = std::fs::remove_dir_all(&root) {
            eprintln!("Preserved owned playlist fixture {root:?}: {error}");
        }
    }
}
fn viewer() -> (Viewer, egui::Context) {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    (
        Viewer::new(&cc, None, crate::performance::Trace::default()),
        ctx,
    )
}
fn until(viewer: &mut Viewer, ctx: &egui::Context, now: Instant, ready: impl Fn(&Viewer) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        viewer.poll_slideshow_preparation(ctx);
        viewer.poll_folder_index();
        viewer.poll_decoder(ctx);
        viewer.poll_slideshow(ctx, now);
        if ready(viewer) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "playlist did not settle: {} / {}",
            viewer.global_message,
            viewer.panes[0].message
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn showing(viewer: &Viewer, path: &Path) -> bool {
    viewer
        .slideshow
        .playlist
        .as_ref()
        .is_some_and(|p| !p.pending && !p.starting)
        && viewer.panes[0]
            .presented
            .as_ref()
            .is_some_and(|p| same_path(&p.path, path))
}
#[test]
fn selected_cross_folder_decode_order_paused_navigation_and_last_directory_preservation() {
    let f = Fixture::new();
    let paths = [
        f.image("second/c.png", 200),
        f.image("first/a.png", 50),
        f.image("second/b.png", 100),
    ];
    let bytes: Vec<_> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let (mut viewer, ctx) = viewer();
    let saved = f.0.join("saved-owner-independent-folder");
    viewer.preferences.last_directory = Some(saved.clone());
    let now = Instant::now();
    viewer.start_selected_slideshow(paths.to_vec(), &ctx);
    assert!(viewer.slideshow.active());
    assert!(
        !viewer.slideshow.clock.active(),
        "no timer before a successful first presentation"
    );
    until(&mut viewer, &ctx, now, |v| showing(v, &paths[0]));
    assert_eq!(
        viewer.slideshow.playlist.as_ref().unwrap().items.paths(),
        paths
    );
    assert_eq!(
        viewer.slideshow.repaint_after(now),
        Some(Duration::from_secs(3))
    );
    viewer.slideshow.pause_or_resume(now);
    for path in [&paths[1], &paths[2], &paths[0]] {
        viewer.slideshow_step(Direction::Forward);
        let generation = viewer.nav.generations[0];
        viewer.slideshow_step(Direction::Forward);
        assert_eq!(
            viewer.nav.generations[0], generation,
            "pending navigation must not queue a second request"
        );
        until(&mut viewer, &ctx, now, |v| showing(v, path));
        assert!(viewer.slideshow.paused());
        assert_eq!(viewer.preferences.last_directory.as_ref(), Some(&saved));
    }
    viewer.slideshow_step(Direction::Backward);
    until(&mut viewer, &ctx, now, |v| showing(v, &paths[2]));
    assert!(viewer.slideshow.paused());
    viewer.open_target(&paths[1]);
    assert!(!viewer.slideshow.active());
    until(&mut viewer, &ctx, now, |v| {
        !v.folder_loading && !v.panes[0].loading
    });
    assert!(same_path(
        viewer.preferences.last_directory.as_ref().unwrap(),
        paths[1].parent().unwrap()
    ));
    for (path, expected) in paths.iter().zip(bytes) {
        assert_eq!(std::fs::read(path).unwrap(), expected);
    }
}
#[test]
fn cancelled_queued_preparation_cannot_commit_and_native_close_waits_for_join() {
    let f = Fixture::new();
    let paths = vec![f.image("a.png", 1), f.image("b.png", 2)];
    let (mut viewer, ctx) = viewer();
    let (prepared_tx, prepared_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let task = focusview_slideshow_io::Task::start(paths, move || {
        prepared_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    })
    .unwrap();
    viewer.slideshow.preparation = Some((viewer.slideshow.epoch, task));
    prepared_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let epoch = viewer.slideshow.epoch;
    assert_eq!(viewer.slideshow.guard_close(false), None);
    assert_eq!(
        viewer.slideshow.epoch, epoch,
        "an unaccepted close cannot cancel work"
    );
    let mut out = ctx.run_ui(Default::default(), |ui| {
        viewer.finish_close(ui.ctx(), false, true)
    });
    out.textures_delta.clear();
    assert!(
        out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert!(!viewer.slideshow.active());
    assert!(
        viewer.slideshow.preparation.is_some(),
        "cancel retains the worker until it joins"
    );
    let folder_generation = viewer.folder_generation;
    release_tx.send(()).unwrap();
    until(&mut viewer, &ctx, Instant::now(), |v| {
        v.slideshow.preparation.is_none()
    });
    assert_eq!(
        viewer.folder_generation, folder_generation,
        "a completed stale result must not open an image"
    );
    assert!(viewer.slideshow.playlist.is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            viewer.finish_close(ui.ctx(), false, false)
        });
        out.textures_delta.clear();
        if out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "all owned workers must join before close"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(viewer.folder_generation, folder_generation);
    assert!(viewer.slideshow.playlist.is_none());
}
#[test]
fn unavailable_selected_item_is_skipped_and_nonlooped_endpoint_finishes() {
    let f = Fixture::new();
    let paths = [
        f.image("a.png", 1),
        f.image("b.png", 2),
        f.image("c.png", 3),
    ];
    let (mut viewer, ctx) = viewer();
    let now = Instant::now();
    viewer.start_selected_slideshow(paths.to_vec(), &ctx);
    until(&mut viewer, &ctx, now, |v| showing(v, &paths[0]));
    viewer.slideshow.pause_or_resume(now);
    std::fs::remove_file(&paths[1]).unwrap();
    viewer.slideshow_step(Direction::Forward);
    until(&mut viewer, &ctx, now, |v| showing(v, &paths[2]));
    assert_eq!(viewer.slideshow_position(), (Some(2), 3));
    viewer.slideshow.set_looping(false);
    viewer.slideshow_step(Direction::Forward);
    assert!(!viewer.slideshow.active());
    assert_eq!(viewer.global_message, "Slideshow finished.");
    assert_eq!(viewer.slideshow.repaint_after(now), None);
}
#[test]
fn deleted_current_image_cannot_be_accepted_from_stale_pixels_and_all_failures_stop() {
    let f = Fixture::new();
    let paths = [f.image("a.png", 1), f.image("b.png", 2)];
    let (mut viewer, ctx) = viewer();
    let now = Instant::now();
    viewer.start_selected_slideshow(paths.to_vec(), &ctx);
    until(&mut viewer, &ctx, now, |v| showing(v, &paths[0]));
    viewer.slideshow.pause_or_resume(now);
    for path in &paths {
        std::fs::remove_file(path).unwrap();
    }
    viewer.slideshow_step(Direction::Forward);
    until(&mut viewer, &ctx, now, |v| !v.slideshow.active());
    assert_eq!(
        viewer.global_message,
        "The remaining selected slideshow items are unavailable."
    );
    assert_eq!(viewer.slideshow.repaint_after(now), None);
}
#[test]
fn first_decode_failure_and_insufficient_availability_never_start_timer() {
    let f = Fixture::new();
    let good = f.image("good.png", 1);
    let corrupt = f.0.join("corrupt.png");
    std::fs::write(&corrupt, b"deliberately not an image").unwrap();
    let (mut viewer, ctx) = viewer();
    let now = Instant::now();
    viewer.start_selected_slideshow(vec![corrupt.clone(), good.clone()], &ctx);
    until(&mut viewer, &ctx, now, |v| !v.slideshow.active());
    assert_eq!(
        viewer.global_message,
        "The selected slideshow could not be opened."
    );
    assert_eq!(viewer.slideshow.repaint_after(now), None);
    viewer.start_selected_slideshow(vec![good, f.0.join("missing.png")], &ctx);
    until(&mut viewer, &ctx, now, |v| !v.slideshow.active());
    assert_eq!(
        viewer.global_message,
        "Select at least two available media items for a slideshow."
    );
    assert_eq!(
        std::fs::read(corrupt).unwrap(),
        b"deliberately not an image"
    );
}
#[test]
fn automatic_and_manual_endpoints_render_terminal_status_without_a_live_deadline() {
    for automatic in [true, false] {
        let (mut viewer, ctx) = super::tests::viewer();
        viewer.nav.selected[0] = Some(2);
        let now = Instant::now();
        viewer.slideshow.set_looping(false);
        viewer.start_slideshow(now);
        assert!(viewer.global_message.contains("Slideshow started"));
        if automatic {
            viewer.poll_slideshow(&ctx, now + Duration::from_secs(3));
        } else {
            viewer.slideshow_step(Direction::Forward);
        }
        let mut output = ctx.run_ui(Default::default(), |ui| viewer.stage(ui));
        output.textures_delta.clear();
        let rendered: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(rendered.contains(&"Slideshow finished."), "{rendered:?}");
        assert!(
            !rendered
                .iter()
                .any(|text| text.contains("Slideshow started"))
        );
        assert!(!viewer.slideshow.active());
        assert_eq!(viewer.slideshow.repaint_after(now), None);
    }
}

#[test]
fn minimized_slideshow_advances_and_settles_without_a_ui_pass() {
    let f = Fixture::new();
    let paths = [
        f.image("slide1.png", 20),
        f.image("slide2.png", 60),
        f.image("slide3.png", 100),
    ];
    let (mut viewer, ctx) = viewer();
    viewer.nav.replace_folder(paths.to_vec(), Some(0));
    viewer
        .browser
        .commit(f.0.clone(), vec![], &viewer.nav.files);
    viewer.start_slideshow(Instant::now() - Duration::from_secs(3));

    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(true);
    let mut frame = eframe::Frame::_new_kittest();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let _ = ctx.run_logic(&input, |ctx| {
            eframe::App::logic(&mut viewer, ctx, &mut frame)
        });
        ctx.tex_manager().write().take_delta().clear();
        if viewer.panes[0]
            .presented
            .as_ref()
            .is_some_and(|shown| shown.path == paths[1])
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "hidden navigation did not settle"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(viewer.nav.selected[0], Some(1));
    assert!(viewer.slideshow.active());
    assert!(!viewer.panes[0].loading);
}
