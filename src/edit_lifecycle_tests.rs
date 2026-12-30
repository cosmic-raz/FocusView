use super::*;
use std::sync::mpsc;

fn close_input() -> egui::RawInput {
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    input
}

#[test]
fn legacy_copy_opens_its_committed_output_only_after_owned_work_joins() {
    let ctx = egui::Context::default();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let target = PathBuf::from("controlled-committed-copy.png");
    let destination = target.clone();
    let worker = EditWorker::controlled(ctx.clone(), move |job, _| match job {
        Job::Preview { .. } => Err("Initial controlled preview".into()),
        Job::SaveCopy { source, recipe } => {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            Ok(Outcome::Exported {
                size: recipe.output_size(source.size()).unwrap(),
                path: destination.clone(),
                recipe,
            })
        }
        _ => panic!("Only an automatic copy may be submitted"),
    });
    let mut editor = EditorScreen::with_controlled_worker(&ctx, worker, true);
    editor.save_legacy_copy();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    assert!(editor.saving && editor.save_dialog.is_none() && editor.completed.is_none());
    assert!(editor.maintain(&ctx).is_none());
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let event = loop {
        if let Some(event) = editor.maintain(&ctx) {
            break event;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(matches!(event, EditorEvent::Saved { path, overwrite: false } if path == target));
    assert!(editor.worker.stopped() && !editor.saving && !editor.dirty());
}

#[test]
fn accepted_navigation_retains_the_source_and_event_until_active_work_joins() {
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let ctx = egui::Context::default();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = EditWorker::controlled(ctx.clone(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        Err("controlled cancellation".into())
    });
    let mut editor = EditorScreen::with_controlled_worker(&ctx, worker, false);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let target = PathBuf::from("captured-next.png");
    editor.request_open(target.clone());
    assert!(editor.maintain(&ctx).is_none());
    assert!(editor.source.is_some() && editor.tools_blocked() && editor.model_input().is_none());
    assert!(editor.worker.stopping() && !editor.worker.stopped());
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let event = loop {
        if let Some(event) = editor.maintain(&ctx) {
            break event;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(matches!(event, EditorEvent::Open(path) if path==target));
    assert!(editor.worker.stopped());
    assert!(
        editor.maintain(&ctx).is_none(),
        "leave event is delivered once"
    );
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn native_unsaved_close_then_escape_keeps_edits_and_the_worker_accepts_another_preview() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut first = true;
    let worker = EditWorker::controlled(ctx.clone(), move |job, cancel| {
        if first {
            first = false;
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        }
        match job {
            Job::Preview { source, recipe } => crate::edit_pixels::render(
                &source.pixels,
                &recipe,
                Some(crate::edit_worker::EDIT_PREVIEW_EDGE),
                cancel,
            )
            .map(|pixels| Outcome::Preview { pixels }),
            _ => panic!("preview fixture only"),
        }
    });
    let mut editor = EditorScreen::with_controlled_worker(&ctx, worker, true);
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let recipe = editor.effective();
    let _out = ctx.run_logic(&close_input(), |ctx| {
        assert!(editor.maintain(ctx).is_none());
    });
    assert!(editor.confirm_leave && !editor.quit_accepted() && !editor.worker.stopping());
    let mut out = ctx.run_ui(Default::default(), |ui| {
        editor.ui(ui, [None, None]);
    });
    out.textures_delta.clear();
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            editor.ui(ui, [None, None]);
        },
    );
    out.textures_delta.clear();
    assert!(!editor.confirm_leave && !editor.worker.stopping() && editor.dirty());
    assert_eq!(editor.effective(), recipe);
    assert!(editor.model_input().is_some());
    editor.request = editor
        .worker
        .submit(Job::Preview {
            source: editor.source.as_ref().unwrap().clone(),
            recipe,
        })
        .unwrap();
    editor.rendering = true;
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while editor.rendering {
        editor.poll(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(editor.texture_size, [4, 6]);
    assert!(editor.notice.contains("Preview ready"));
}
