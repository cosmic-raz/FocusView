use super::*;
use crate::preferences_runtime::Runtime;
use std::{fs, sync::mpsc};
struct Fixture(PathBuf);
static FIXTURE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "focusview-viewer-settings-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> PathBuf {
        self.0.join("app.ron")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "Preserved failed viewer settings fixture: {}",
                self.0.display()
            );
            return;
        }
        let p = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            p.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-viewer-settings-")
        );
        fs::remove_dir_all(p).unwrap();
    }
}
fn frame(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    native_close: bool,
    editor_present: bool,
    quit: bool,
) -> egui::FullOutput {
    let mut input = egui::RawInput::default();
    if native_close {
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
    }
    let mut out = ctx.run_ui(input, |ui| {
        viewer.poll_settings(ui.ctx());
        viewer.finish_close(ui.ctx(), editor_present, quit);
    });
    out.textures_delta.clear();
    out
}
fn has(out: &egui::FullOutput, command: egui::ViewportCommand) -> bool {
    out.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .contains(&command)
}
fn wait_loaded(viewer: &mut Viewer, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !viewer.settings_ready() {
        viewer.poll_settings(ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn put_image(viewer: &mut Viewer, ctx: &egui::Context, path: PathBuf) {
    let stamp = decoder::SourceStamp::read(&path).unwrap();
    let pixels = vec![255; 7 * 5 * 4];
    viewer.nav.replace_folder(vec![path.clone()], Some(0));
    viewer.panes[0].presented = Some(Presented {
        path: path.clone(),
        texture: ctx.load_texture(
            "orientation-fixture",
            ColorImage::from_rgba_unmultiplied([7, 5], &pixels),
            TextureOptions::LINEAR,
        ),
        preview_size: [7, 5],
        source_size: [7, 5],
        file_bytes: fs::metadata(&path).unwrap().len(),
        stamp,
        backend: decoder::DecodeBackend::Portable,
        description: "owned synthetic frame".into(),
        editor_safe: true,
        analysis_bitmap: Some(crate::analysis_ui::current::refined(
            &path,
            stamp,
            [7, 5],
            pixels,
        )),
    });
}
#[test]
fn actual_fast_ctrl_e_opens_editor_without_toggling_explorer_after_ctrl_release_in_the_same_frame()
{
    let f = Fixture::new();
    let path = f.0.join("source.png");
    image::RgbaImage::new(7, 5).save(&path).unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    put_image(&mut viewer, &ctx, path);
    let key = |pressed| egui::Event::Key {
        key: Key::E,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::CTRL,
    };
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(Modifiers::CTRL),
                key(true),
                key(false),
                egui::Event::ModifiersChanged(Modifiers::NONE),
            ],
            ..Default::default()
        },
        |ui| viewer.input(ui.ctx()),
    );
    out.textures_delta.clear();
    assert!(viewer.editor.is_some());
    assert!(!viewer.explorer);
    let deadline = Instant::now() + Duration::from_secs(10);
    while viewer.editor.as_ref().unwrap().model_input().is_none() {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            viewer.editor.as_mut().unwrap().ui(ui, [None, None]);
        });
        out.textures_delta.clear();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn orientation_presents_only_after_the_real_commit_keeps_raw_cache_geometry_and_targets_captured_path()
 {
    use focusview_edit::Orientation;
    let f = Fixture::new();
    let path = f.0.join("source.png");
    let other = f.0.join("other.png");
    fs::write(&path, b"owned source unchanged").unwrap();
    fs::write(&other, b"another owned source").unwrap();
    let before = fs::read(&path).unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered, observed) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    viewer.settings = Some(
        Runtime::observed(ctx.clone(), Ok(f.path()), move || {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        })
        .unwrap(),
    );
    wait_loaded(&mut viewer, &ctx);
    put_image(&mut viewer, &ctx, path.clone());
    viewer.panes[0].view.actual();
    viewer.change_orientation(crate::viewer::orientation::Change::Rotate);
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(viewer.orientation.pending() && !viewer.can_edit());
    assert_eq!(
        viewer.displayed_size(viewer.panes[0].presented.as_ref().unwrap()),
        [7, 5]
    );
    assert!(viewer.viewer_model_input(path.clone()).edits.is_none());
    let requested = viewer.preferences.viewer_transforms.get(&path);
    assert_eq!(requested, Orientation::from_parts(1, false));
    // A new selection cannot receive the captured action's orientation/fit.
    put_image(&mut viewer, &ctx, other.clone());
    viewer.panes[0].view.actual();
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while viewer.orientation.pending() {
        viewer.poll_settings(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(viewer.panes[0].view.zoom, crate::geometry::Zoom::Pixels(1.));
    assert!(viewer.viewer_model_input(other.clone()).edits.is_none());
    assert_eq!(viewer.orientation.confirmed.get(&path), requested);
    // The settings worker owns its lease; inspect only after its joined drop.
    viewer.settings.take();
    let (_, loaded) = crate::preferences_file::Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences.viewer_transforms.get(&path), requested);
    put_image(&mut viewer, &ctx, path.clone());
    assert_eq!(
        viewer.panes[0].presented.as_ref().unwrap().source_size,
        [7, 5]
    );
    assert_eq!(
        viewer.displayed_size(viewer.panes[0].presented.as_ref().unwrap()),
        [5, 7]
    );
    assert!(
        matches!(viewer.viewer_model_input(path.clone()).edits, Some(focusview_edit::InputEdits::ViewerOrientation(o)) if o == requested)
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let mut restarted = Viewer::new(&cc, None, crate::performance::Trace::default());
    restarted.settings = Some(Runtime::start(ctx.clone(), Ok(f.path())).unwrap());
    wait_loaded(&mut restarted, &ctx);
    put_image(&mut restarted, &ctx, path.clone());
    assert_eq!(restarted.orientation.confirmed.get(&path), requested);
    restarted.panes[0].view.actual();
    for (change, expected, zoom) in [
        (
            crate::viewer::orientation::Change::Flip,
            Orientation::from_parts(3, true),
            crate::geometry::Zoom::Pixels(1.),
        ),
        (
            crate::viewer::orientation::Change::Rotate,
            Orientation::from_parts(0, true),
            crate::geometry::Zoom::Fit,
        ),
    ] {
        restarted.change_orientation(change);
        let deadline = Instant::now() + Duration::from_secs(10);
        while restarted.orientation.pending() {
            restarted.poll_settings(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(restarted.orientation.confirmed.get(&path), expected);
        assert_eq!(restarted.panes[0].view.zoom, zoom);
    }
    let renamed = f.0.join("renamed.png");
    fs::rename(&path, &renamed).unwrap();
    restarted.relocate_preferences(&path, &renamed);
    assert!(restarted.orientation.confirmed.get(&path).is_identity());
    assert_eq!(
        restarted.orientation.confirmed.get(&renamed),
        Orientation::from_parts(0, true)
    );
    // A later complete close snapshot must coalesce the reference relocation
    // and removal; it must never resurrect the old source identity.
    restarted.remove_orientation(&renamed);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        restarted.poll_settings(&ctx);
        if restarted.guard_settings_close(true) == Some(true) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    restarted.settings.take();
    let (_, loaded) = crate::preferences_file::Disk::open(f.path()).unwrap();
    assert!(
        loaded
            .preferences
            .viewer_transforms
            .get(&path)
            .is_identity()
    );
    assert!(
        loaded
            .preferences
            .viewer_transforms
            .get(&renamed)
            .is_identity()
    );
    assert_eq!(fs::read(renamed).unwrap(), before);
}

#[test]
fn failed_orientation_with_queued_autosave_and_accepted_close_never_presents_or_resaves_rejected_state()
 {
    use crate::preferences::{KEY, SCHEMA};
    let f = Fixture::new();
    let path = f.0.join("source.png");
    fs::write(&path, b"owned bytes").unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered, observed) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    viewer.settings = Some(
        Runtime::observed(ctx.clone(), Ok(f.path()), move || {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        })
        .unwrap(),
    );
    wait_loaded(&mut viewer, &ctx);
    put_image(&mut viewer, &ctx, path.clone());
    viewer.panes[0].view.actual();
    viewer.change_orientation(crate::viewer::orientation::Change::Rotate);
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    let snapshot = viewer.settings_snapshot();
    viewer.settings.as_mut().unwrap().queue(snapshot).unwrap();
    let future = ron::to_string(&crate::preferences_file::Values::from([(
        KEY.into(),
        format!("(schema:{},unknown:Future(value:1))", SCHEMA + 1),
    )]))
    .unwrap();
    fs::write(f.path(), &future).unwrap();
    assert_eq!(viewer.guard_settings_close(true), Some(false));
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while viewer.orientation.pending() {
        viewer.poll_settings(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        viewer
            .preferences
            .viewer_transforms
            .get(&path)
            .is_identity()
    );
    assert!(viewer.orientation.confirmed.get(&path).is_identity());
    assert_eq!(viewer.panes[0].view.zoom, crate::geometry::Zoom::Pixels(1.));
    assert!(
        observed.recv_timeout(Duration::from_millis(50)).is_err(),
        "general poll cannot send the stale final close snapshot"
    );
    assert_eq!(viewer.guard_settings_close(true), Some(false));
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(()).unwrap();
    loop {
        viewer.poll_settings(&ctx);
        if viewer.guard_settings_close(true) == Some(true) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(viewer.settings.as_ref().unwrap().readonly);
    viewer.settings.take();
    assert_eq!(fs::read_to_string(f.path()).unwrap(), future);
    assert!(viewer.orientation.confirmed.get(&path).is_identity());
}
#[test]
fn actual_viewport_close_waits_for_settings_and_does_not_override_editor_or_file_owner() {
    let f = Fixture::new();
    let source = f.0.join("owned.png");
    fs::write(&source, b"owned source unchanged").unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (ready, observed) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    viewer.settings = Some(
        Runtime::observed(ctx.clone(), Ok(f.path()), move || {
            ready.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        })
        .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !viewer.settings_ready() {
        viewer.poll_settings(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let (file_ready, file_entered) = mpsc::channel();
    let (file_release, file_wait) = mpsc::channel();
    let file_cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let file_observed = file_cancelled.clone();
    viewer.file_worker =
        crate::file_actions::FileWorker::controlled(ctx.clone(), move |_, cancel| {
            file_ready.send(()).unwrap();
            file_wait.recv_timeout(Duration::from_secs(10)).unwrap();
            file_observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
            Err("controlled file cancellation".into())
        });
    viewer
        .file_worker
        .submit(crate::file_actions::Operation::CopyText(
            "controlled, never copied".into(),
        ))
        .unwrap();
    file_entered.recv_timeout(Duration::from_secs(4)).unwrap();
    let out = frame(&mut viewer, &ctx, true, true, false);
    assert!(!has(&out, egui::ViewportCommand::Close));
    assert!(
        observed.try_recv().is_err(),
        "editor barrier must not start settings teardown"
    );
    let out = frame(&mut viewer, &ctx, false, false, true);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    assert!(
        observed.try_recv().is_err(),
        "the file owner must finish before the final settings snapshot"
    );
    file_release.send(()).unwrap();
    loop {
        let out = frame(&mut viewer, &ctx, false, false, false);
        assert!(
            !has(&out, egui::ViewportCommand::Close),
            "active settings must retain the close barrier"
        );
        if observed.try_recv().is_ok() {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(file_cancelled.load(Ordering::Acquire));
    release.send(()).unwrap();
    loop {
        let out = frame(&mut viewer, &ctx, false, false, false);
        if has(&out, egui::ViewportCommand::Close) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(fs::read(&source).unwrap(), b"owned source unchanged");
}

#[test]
fn close_collects_a_committed_rename_before_the_final_settings_snapshot() {
    let f = Fixture::new();
    let source = f.0.join("before.png");
    let target = f.0.join("after.png");
    fs::write(&source, b"owned source unchanged").unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer.settings = Some(Runtime::start(ctx.clone(), Ok(f.path())).unwrap());
    wait_loaded(&mut viewer, &ctx);
    viewer
        .preferences
        .toggle_image_favorite(source.clone())
        .unwrap();
    let orientation = focusview_edit::Orientation::from_parts(1, true);
    viewer
        .preferences
        .viewer_transforms
        .set(&source, orientation)
        .unwrap();
    viewer.orientation.confirmed = viewer.preferences.viewer_transforms.clone();
    let (committed_tx, committed_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = cancelled.clone();
    // Hold the real operation's delivery after its no-replace rename commits.
    viewer.file_worker =
        crate::file_actions::FileWorker::after_execute(ctx.clone(), move |cancel| {
            committed_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        });
    viewer
        .file_worker
        .submit(crate::file_actions::Operation::Rename {
            source: source.clone(),
            name: "after.png".into(),
            expected: Some(decoder::SourceStamp::read(&source).unwrap()),
        })
        .unwrap();
    committed_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read(&target).unwrap(), b"owned source unchanged");
    let out = frame(&mut viewer, &ctx, true, false, false);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let out = frame(&mut viewer, &ctx, false, false, false);
        if has(&out, egui::ViewportCommand::Close) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(cancelled.load(Ordering::Acquire));
    viewer.settings.take();
    let (_, loaded) = crate::preferences_file::Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.favorite_images.contains(&target));
    assert!(!loaded.preferences.favorite_images.contains(&source));
    assert_eq!(
        loaded.preferences.viewer_transforms.get(&target),
        orientation
    );
    assert!(
        loaded
            .preferences
            .viewer_transforms
            .get(&source)
            .is_identity()
    );
    assert_eq!(fs::read(&target).unwrap(), b"owned source unchanged");
}

#[test]
fn fast_ctrl_shift_s_waits_for_immutable_source_then_requests_native_picker() {
    let f = Fixture::new();
    let path = f.0.join("source.png");
    image::RgbaImage::new(7, 5).save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    put_image(&mut viewer, &ctx, path.clone());
    let modifiers = Modifiers::CTRL | Modifiers::SHIFT;
    let key = |pressed| egui::Event::Key {
        key: Key::S,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                key(true),
                key(false),
                egui::Event::ModifiersChanged(Modifiers::NONE),
            ],
            ..Default::default()
        },
        |ui| viewer.input(ui.ctx()),
    );
    out.textures_delta.clear();
    assert!(viewer.viewer_export_pending());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut event = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            assert!(!viewer.show_editor(ui));
            event = viewer.editor.as_mut().unwrap().viewer_export_ui(ui.ctx());
        });
        out.textures_delta.clear();
        if let Some(event) = event {
            assert!(matches!(
                event,
                crate::edit_ui::EditorEvent::ChooseExportFile { resize: None }
            ));
            assert!(viewer.editor.as_ref().unwrap().model_input().is_some());
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    // The native picker was canceled. The export worker joins, and the viewer
    // retains its selection without opening an edit dock or creating a copy.
    while viewer.viewer_export_pending() {
        let event = viewer.editor.as_mut().unwrap().viewer_export_ui(&ctx);
        viewer.apply_editor_event(&ctx, event);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&path));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
}
