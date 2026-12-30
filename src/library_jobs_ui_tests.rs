use super::*;
use std::{
    fs,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-library-job-ui-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("copies")).unwrap();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([11, 22, 33, 173]))
            .save(root.join("owned.png"))
            .unwrap();
        Self(root)
    }
    fn captured(&self) -> Captured {
        Captured::capture(self.0.join("owned.png")).unwrap()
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
                .starts_with("focusview-library-job-ui-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
fn frame(
    panel: &mut Panel,
    ctx: &egui::Context,
    scale: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    frame_at_width(panel, ctx, scale, 1050., events)
}
fn frame_at_width(
    panel: &mut Panel,
    ctx: &egui::Context,
    scale: f32,
    width: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.set_pixels_per_point(scale);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width / scale, 580. / scale),
            )),
            events,
            ..Default::default()
        },
        |_| panel.show(ctx),
    );
    out.textures_delta.clear();
    out
}
fn key(key: egui::Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]
}
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn synced_review_has_visible_cancel_first_actions_and_add_requires_an_explicit_action() {
    use focusview_external_windows::synced_sources::{Discovery, Provider, Source};
    let path = std::env::temp_dir()
        .join("owned-synced-review-নাম")
        .join("Photos");
    for scale in [1., 1.5, 2.] {
        for width in [600., 1050.] {
            for populated in [false, true] {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let sources = if populated {
                    vec![Source {
                        provider: Provider::OneDrive,
                        name: "Owned OneDrive Photos".into(),
                        path: path.clone(),
                    }]
                } else {
                    Vec::new()
                };
                let mut panel = Panel {
                    sources: Some(synced::Review::new(Discovery {
                        sources,
                        limited: true,
                    })),
                    ..Default::default()
                };
                frame_at_width(&mut panel, &ctx, scale, width, vec![]);
                // DPI applies before the next pass; the centered modal then needs
                // its measured width for the following pass, as in other dialogs.
                frame_at_width(&mut panel, &ctx, scale, width, vec![]);
                let out = frame_at_width(&mut panel, &ctx, scale, width, vec![]);
                for label in ["ADD SELECTED", "CHOOSE FOLDER…", "CANCEL"] {
                    let (clip, bounds) = out
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => {
                                Some((s.clip_rect, text.visual_bounding_rect()))
                            }
                            _ => None,
                        })
                        .unwrap();
                    assert!(
                        clip.expand(0.5).contains_rect(bounds)
                            && ctx.content_rect().expand(0.5).contains_rect(bounds),
                        "{label} clipped at{scale}; populated={populated}; clip={clip:?}; bounds={bounds:?}; screen={:?}",
                        ctx.content_rect()
                    );
                }
                frame_at_width(&mut panel, &ctx, scale, width, key(egui::Key::Enter));
                assert!(!panel.modal() && panel.take_source().is_none() && panel.worker.is_none());
            }
        }
    }
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel {
        sources: Some(synced::Review::new(Discovery {
            sources: vec![Source {
                provider: Provider::ICloud,
                name: "iCloud Photos".into(),
                path: path.clone(),
            }],
            limited: false,
        })),
        ..Default::default()
    };
    frame(&mut panel, &ctx, 1., vec![]);
    let out = frame(&mut panel, &ctx, 1., vec![]);
    let add = out
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, n)| n.label() == Some("ADD SELECTED"))
        .unwrap()
        .0;
    frame(
        &mut panel,
        &ctx,
        1.,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: add,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )],
    );
    assert!(!panel.modal() && panel.worker.is_none());
    assert_eq!(panel.take_source(), Some(path));
    assert!(panel.take_source().is_none());
}
#[test]
fn capture_review_keeps_named_fields_and_actions_visible_and_cancel_never_starts_work() {
    let f = Fixture::new();
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut panel = Panel::default();
        panel.open(vec![f.captured()], Kind::Move);
        panel.import();
        assert!(!panel.draft.as_ref().unwrap().import);
        panel.draft.as_mut().unwrap().error = "Retained review error. ".repeat(40);
        frame(&mut panel, &ctx, scale, vec![]);
        frame(&mut panel, &ctx, scale, vec![]);
        let out = frame(&mut panel, &ctx, scale, vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Dialog
                    && node.label() == Some(Kind::Move.label())
                    && node.is_modal())
        );
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.label() == Some("DESTINATION FOLDER"))
        );
        for label in ["RUN JOB", "CANCEL"] {
            let (clip, bounds) = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some((shape.clip_rect, text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .unwrap();
            assert!(
                clip.expand(0.5).contains_rect(bounds)
                    && ctx.content_rect().expand(0.5).contains_rect(bounds),
                "{label} clipped at{scale}"
            );
        }
        frame(&mut panel, &ctx, scale, key(egui::Key::Enter));
        assert!(!panel.modal() && panel.worker.is_none());
        assert!(f.0.join("owned.png").is_file());
        assert_eq!(fs::read_dir(f.0.join("copies")).unwrap().count(), 0);
    }
}
#[test]
fn accessible_destination_then_actual_run_copies_the_captured_source_through_the_joined_worker() {
    let f = Fixture::new();
    let original = fs::read(f.0.join("owned.png")).unwrap();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::default();
    panel.open(vec![f.captured()], Kind::Copy);
    frame(&mut panel, &ctx, 1., vec![]);
    let id = egui::Id::new(("library-files", "DESTINATION FOLDER"));
    let out = frame(
        &mut panel,
        &ctx,
        1.,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_node: egui::accesskit::NodeId(id.value()),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: Some(egui::accesskit::ActionData::Value(
                    f.0.join("copies").to_string_lossy().into_owned().into(),
                )),
            },
        )],
    );
    let run = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("RUN JOB"))
        .unwrap()
        .0;
    frame(
        &mut panel,
        &ctx,
        1.,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_node: run,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )],
    );
    assert!(panel.worker.is_some());
    until(|| {
        panel.poll(&ctx);
        panel.worker.is_none()
    });
    let report = panel.take().unwrap();
    assert_eq!(
        (report.completed, report.failed),
        (1, 0),
        "{}",
        report.effect.message
    );
    assert_eq!(fs::read(f.0.join("copies/owned.png")).unwrap(), original);
    assert_eq!(fs::read(f.0.join("owned.png")).unwrap(), original);
}
#[test]
fn active_close_is_nonblocking_and_retains_committed_effect_before_late_admission_is_refused() {
    let ctx = egui::Context::default();
    let (started, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let worker = Worker::start_with(ctx.clone(), move |cancel, _| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        assert!(cancel.load(Ordering::Acquire));
        Report {
            completed: 1,
            effect: crate::file_actions::Effect {
                message: "Committed move retained".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
    .unwrap();
    let mut panel = Panel {
        worker: Some(worker),
        ..Default::default()
    };
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(panel.guard_close(true, &ctx), Some(false));
    release.send(()).unwrap();
    until(|| panel.guard_close(true, &ctx) == Some(true));
    assert_eq!(panel.take().unwrap().completed, 1);
    panel.import();
    assert!(!panel.modal());
}
#[test]
fn closing_discovery_joins_and_discards_late_suggestions_without_indexing() {
    let ctx = egui::Context::default();
    let (started, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let worker = Worker::start_with(ctx.clone(), move |cancel, _| {
        started.send(()).unwrap();
        wait.recv().unwrap();
        assert!(cancel.load(Ordering::Acquire));
        Report {
            sources: Some(focusview_external_windows::synced_sources::Discovery::default()),
            ..Default::default()
        }
    })
    .unwrap();
    let mut panel = Panel {
        worker: Some(worker),
        discovering: true,
        ..Default::default()
    };
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(panel.guard_close(true, &ctx), Some(false));
    release.send(()).unwrap();
    until(|| panel.guard_close(true, &ctx) == Some(true));
    assert!(panel.sources.is_none() && panel.take_source().is_none());
    assert!(panel.take().unwrap().effect.changed.is_empty());
    assert!(panel.discover(&ctx).is_err());
}
