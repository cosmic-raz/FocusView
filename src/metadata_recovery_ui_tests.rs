use super::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
fn library() -> LibraryPanel {
    LibraryPanel::with_catalog(std::env::temp_dir().join(format!(
            "focusview-recovery-ui-{}-{}.ron",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )))
}
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn explicit_review_is_lazy_and_pending_close_cancels_before_file_work() {
    let ctx = egui::Context::default();
    let mut library = library();
    let mut panel = Panel::default();
    assert!(!panel.visible && !panel.busy());
    panel.open(&mut library);
    assert!(panel.busy() && panel.worker.is_none());
    assert_eq!(panel.guard_close(true, &ctx, &mut library), Some(true));
    assert!(!panel.busy() && panel.worker.is_none() && !panel.visible && !library.metadata_ready());
    panel.open(&mut library);
    assert!(!panel.visible && !panel.busy());
}
#[test]
fn active_recovery_close_joins_and_retains_the_completed_restore_effect() {
    let ctx = egui::Context::default();
    let mut library = library();
    library.reserve_metadata().unwrap();
    let (started, wait_started) = mpsc::sync_channel(1);
    let (release, wait_release) = mpsc::sync_channel(1);
    let changed = std::env::temp_dir().join("owned-restored-placeholder.png");
    let expected = changed.clone();
    let worker = Worker::start_with(ctx.clone(), move |cancel| {
        started.send(()).unwrap();
        wait_release.recv().unwrap();
        assert!(cancel.load(Ordering::Acquire));
        Report {
            changed: vec![changed],
            message: "Committed restore retained".into(),
            ..Default::default()
        }
    })
    .unwrap();
    let mut panel = Panel {
        worker: Some(worker),
        visible: true,
        ..Default::default()
    };
    wait_started.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(panel.guard_close(true, &ctx, &mut library), Some(false));
    assert!(panel.busy());
    release.send(()).unwrap();
    until(|| panel.guard_close(true, &ctx, &mut library) == Some(true));
    assert_eq!(panel.take_changed(), [expected]);
    assert_eq!(panel.report.message, "Committed restore retained");
    assert!(!library.metadata_ready());
    panel.open(&mut library);
    assert!(!panel.busy() && !panel.visible);
}
#[test]
fn recovery_modal_keeps_fixed_actions_visible_with_long_errors_at_three_scales() {
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        ctx.enable_accesskit();
        let mut library = library();
        let mut panel = Panel {
            visible: true,
            focus: true,
            ..Default::default()
        };
        panel.report.message = "A retained recovery record needs review. ".repeat(30);
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1050. / scale, 580. / scale),
                    )),
                    events,
                    ..Default::default()
                },
                |_| panel.show(&ctx, &mut library),
            );
            out.textures_delta.clear();
            out
        };
        frame(vec![]);
        frame(vec![]);
        let out = frame(vec![]);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Dialog
                    && node.label() == Some("METADATA RECOVERY")
                    && node.is_modal())
        );
        for label in ["REFRESH RECOVERY", "CLOSE"] {
            let (clip, bounds) = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                        Some((shape.clip_rect, text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label} at{scale}"));
            assert!(
                clip.expand(0.5).contains_rect(bounds)
                    && ctx.content_rect().expand(0.5).contains_rect(bounds),
                "{label} clipped at{scale}"
            );
        }
        frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(!panel.visible && !panel.busy());
    }
}
