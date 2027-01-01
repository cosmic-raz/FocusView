use super::*;
use std::sync::mpsc;

#[test]
fn narrow_layout_keeps_editor_primary_commands_and_secondary_menu_reachable() {
    fn paint(
        viewer: &mut Viewer,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| eframe::App::ui(viewer, ui, &mut frame),
        );
        out.textures_delta.clear();
        out
    }
    for width in [600.] {
        for scale_step in 10..=20 {
            let scale = scale_step as f32 / 10.;
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
            ctx.set_pixels_per_point(scale);
            let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
                Err("No layout-test task expected".into())
            });
            viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
                &ctx, worker, true,
            ));
            let before = viewer.editor.as_ref().unwrap().model_input().unwrap();
            let size = egui::vec2(width / scale, 580. / scale);
            for _ in 0..3 {
                paint(&mut viewer, &ctx, size, vec![]);
            }
            let out = paint(&mut viewer, &ctx, size, vec![]);
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let mut more = egui::Pos2::ZERO;
            for label in ["SAVE A COPY", "DONE", "MORE"] {
                let node = nodes
                    .iter()
                    .map(|(_, node)| node)
                    .find(|node| {
                        node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
                    })
                    .unwrap_or_else(|| panic!("Missing primary editor command {label}"));
                let b = node.bounds().unwrap();
                assert!(
                    b.x0 >= 0.
                        && b.x1 <= f64::from(size.x) + 1.
                        && b.y0 >= 0.
                        && b.y1 <= f64::from(size.y) + 1.,
                    "Editor {label} clipped width={width} scale={scale}: {b:?}"
                );
                let (clip, text) = out
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some((shape.clip_rect, text))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Primary editor caption {label} is not painted"));
                assert_eq!(
                    text.galley.rows.len(),
                    1,
                    "Editor {label} wraps width={width} scale={scale}"
                );
                let painted = text.visual_bounding_rect();
                assert!(
                    clip.expand(0.5).contains_rect(painted)
                        && ctx.content_rect().expand(0.5).contains_rect(painted),
                    "Editor {label} text clipped width={width} scale={scale}: {painted:?}"
                );
                if label == "MORE" {
                    more = egui::pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
                }
            }
            if size.x < 1000. {
                for pressed in [true, false] {
                    paint(
                        &mut viewer,
                        &ctx,
                        size,
                        vec![
                            egui::Event::PointerMoved(more),
                            egui::Event::PointerButton {
                                pos: more,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
                let out = paint(&mut viewer, &ctx, size, vec![]);
                let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
                for label in [
                    "UNDO", "REDO", "RESET", "BEFORE", "UPSCALE", "ERASE", "AGENT", "Print…",
                ] {
                    let node = nodes
                        .iter()
                        .map(|(_, node)| node)
                        .find(|node| {
                            node.role() == egui::accesskit::Role::Button
                                && node.label() == Some(label)
                        })
                        .unwrap_or_else(|| {
                            panic!("Secondary editor command {label} is unreachable")
                        });
                    let b = node.bounds().unwrap();
                    assert!(
                        b.x0 >= 0. && b.x1 <= f64::from(size.x) + 1.,
                        "Secondary {label} exceeds menu bounds: {b:?}"
                    );
                }
            }
            assert_eq!(viewer.editor.as_ref().unwrap().model_input(), Some(before));
            assert!(!viewer.close_intent.requested());
        }
    }
}

fn hidden_logic(viewer: &mut Viewer, ctx: &egui::Context, close: bool) -> egui::LogicOutput {
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.minimized = Some(true);
    if close {
        viewport.events.push(egui::ViewportEvent::Close);
    }
    let mut frame = eframe::Frame::_new_kittest();
    ctx.run_logic(&input, |ctx| eframe::App::logic(viewer, ctx, &mut frame))
}
fn has(out: &egui::LogicOutput, command: egui::ViewportCommand) -> bool {
    out.viewport_commands
        .values()
        .any(|commands| commands.contains(&command))
}

#[test]
fn view_handoff_receipts_remain_announced_and_bounded_in_the_retained_dirty_editor() {
    for width in [600., 1050.] {
        for scale in [1., 1.5, 2.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            ctx.set_pixels_per_point(scale);
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
            // egui applies a requested zoom on the next pass and substitutes
            // the previous viewport rect for that pass. Settle it before
            // asserting bounds in the explicitly supplied native-size fixture.
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width / scale, 580. / scale),
                        )),
                        ..Default::default()
                    },
                    |_| {},
                );
                output.textures_delta.clear();
            }
            let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
                Ok(crate::edit_worker::Outcome::Preview {
                    pixels: image::RgbaImage::new(4, 6),
                })
            });
            viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
                &ctx, worker, true,
            ));
            let before = viewer.editor.as_ref().unwrap().model_input().unwrap();
            for failed in [true, false] {
                let message = if failed {
                    "Owned বাংলা media could not be prepared for Windows Share; edits and originals are retained."
                } else {
                    "FocusView supplied the captured media to Windows Share."
                };
                viewer.accept_handoff_receipt(crate::handoff_runtime::Receipt {
                    message: message.into(),
                    failed,
                });
                let expected = viewer.global_message.clone();
                let mut frame = eframe::Frame::_new_kittest();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width / scale, 580. / scale),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        eframe::App::ui(&mut viewer, ui, &mut frame);
                    },
                );
                output.textures_delta.clear();
                let viewport_delta =
                    ctx.content_rect().size() - egui::vec2(width / scale, 580. / scale);
                // The fixture is specified in physical pixels; allow egui's
                // pixel-grid rounding while rejecting a stale/default viewport.
                let half_pixel = 0.5 / scale;
                assert!(
                    viewport_delta.x.abs() <= half_pixel && viewport_delta.y.abs() <= half_pixel,
                    "width={width} scale={scale} viewport delta=({:.9},{:.9})",
                    viewport_delta.x,
                    viewport_delta.y
                );
                let nodes = &output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes;
                let node = nodes
                    .iter()
                    .map(|(_, node)| node)
                    .find(|node| {
                        node.value() == Some(expected.as_str())
                            && node.role() == egui::accesskit::Role::Label
                    })
                    .expect("handoff result disappeared behind the editor");
                assert_eq!(node.live(), Some(egui::accesskit::Live::Polite));
                let bounds = node.bounds().unwrap();
                assert!(
                    bounds.x0 >= 0. && bounds.x1 <= f64::from(width / scale) + 1.,
                    "width={width} scale={scale} failed={failed} status bounds={bounds:?}"
                );
                assert!(
                    bounds.y0 >= 0. && bounds.y1 <= f64::from(580. / scale) + 1.,
                    "width={width} scale={scale} failed={failed} status bounds={bounds:?}"
                );
                if !failed {
                    assert!(!nodes.iter().any(|(_, node)| {
                        node.value()
                            .is_some_and(|value| value.starts_with("WINDOWS HANDOFF FAILED"))
                    }));
                }
                assert_eq!(
                    viewer.editor.as_ref().unwrap().model_input(),
                    Some(before.clone())
                );
                assert!(!viewer.close_intent.requested() && !viewer.handoffs.modal());
            }
        }
    }
}

#[test]
fn accepted_library_close_drains_the_service_using_only_hidden_viewer_logic() {
    let root = std::env::temp_dir().join(format!(
        "focusview-viewer-library-close-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer.library =
        crate::library_ui::LibraryPanel::with_active_service_for_test(root.join("catalog.ron"));
    let before = std::fs::read(root.join("catalog.ron")).ok();
    let mut out = hidden_logic(&mut viewer, &ctx, true);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !has(&out, egui::ViewportCommand::Close) {
        assert!(
            Instant::now() < deadline,
            "accepted close never joined the active library without a UI pass"
        );
        std::thread::sleep(Duration::from_millis(2));
        out = hidden_logic(&mut viewer, &ctx, false);
    }
    assert_eq!(viewer.library.guard_close(true), Some(true));
    assert_eq!(std::fs::read(root.join("catalog.ron")).ok(), before);
    drop(viewer);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_minimized_close_waits_for_the_actual_info_reader_without_a_paint_or_completion_poll() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let capture = crate::metadata_runtime::Capture {
        pane: 0,
        generation: 1,
        stamp: decoder::SourceStamp::read(&path).unwrap(),
        path,
    };
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let acknowledged = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = acknowledged.clone();
    let worker = crate::metadata_runtime::Worker::controlled(ctx.clone(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
        Err("controlled Info cancellation".into())
    })
    .unwrap();
    worker.submit(capture).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    viewer.metadata = crate::metadata_ui::Panel::with_worker(worker);
    let out = hidden_logic(&mut viewer, &ctx, true);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let out = hidden_logic(&mut viewer, &ctx, false);
        if has(&out, egui::ViewportCommand::Close) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(acknowledged.load(Ordering::Acquire));
}

#[test]
fn a_fresh_minimized_viewer_close_waits_for_an_active_indexer_without_an_editor_or_ui_pass() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (sender, receiver, generation, progress) =
        crate::folder_index::controlled(ctx.clone(), move |_, cancel, _| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            cancellation.store(cancel(), Ordering::Release);
            Ok(None)
        });
    viewer.folder_tx = sender;
    viewer.folder_rx = receiver;
    viewer.folder_ticket = generation;
    viewer.folder_progress = progress;
    viewer.folder_ticket.store(1, Ordering::Release);
    viewer
        .folder_tx
        .send(crate::folder_index::FolderRequest {
            generation: 1,
            target: PathBuf::from("owned-controlled-close-target"),
        })
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let out = hidden_logic(&mut viewer, &ctx, true);
    let guarded =
        has(&out, egui::ViewportCommand::CancelClose) && !has(&out, egui::ViewportCommand::Close);
    release_tx.send(()).unwrap();
    assert!(
        guarded,
        "a fresh minimized close bypassed the active indexer without an editor"
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let out = hidden_logic(&mut viewer, &ctx, false);
        if has(&out, egui::ViewportCommand::Close) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(saw_cancel.load(Ordering::Acquire));
}

#[test]
fn accepted_close_announces_progress_and_ignores_dropped_files_without_rendering_action_controls() {
    #[derive(Debug)]
    struct DropProbe {
        path: PathBuf,
        inspections: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl egui::DroppedFile for DropProbe {
        fn path(&self) -> &Path {
            self.inspections.fetch_add(1, Ordering::Relaxed);
            &self.path
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            panic!("closing must not read dropped files")
        }
    }
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (sender, receiver, generation, progress) =
        crate::folder_index::controlled(ctx.clone(), move |_, _, _| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
            Ok(None)
        });
    viewer.folder_tx = sender;
    viewer.folder_rx = receiver;
    viewer.folder_ticket = generation;
    viewer.folder_progress = progress;
    viewer.folder_ticket.store(1, Ordering::Release);
    viewer
        .folder_tx
        .send(crate::folder_index::FolderRequest {
            generation: 1,
            target: PathBuf::from("controlled-closing-ui"),
        })
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    hidden_logic(&mut viewer, &ctx, true);
    let before = viewer.nav.generations;
    let inspections = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut frame = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(
        egui::RawInput {
            dropped_files: vec![std::sync::Arc::new(DropProbe {
                path: std::env::temp_dir().join("unopened-after-close.png"),
                inspections: inspections.clone(),
            })],
            events: vec![egui::Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            eframe::App::ui(&mut viewer, ui, &mut frame);
            viewer.input(ui.ctx());
        },
    );
    out.textures_delta.clear();
    release_tx.send(()).unwrap();
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let status = nodes
        .iter()
        .find(|(_, node)| node.value() == Some("Finishing work before closing…"))
        .unwrap();
    assert_eq!(status.1.role(), egui::accesskit::Role::Label);
    assert_eq!(status.1.live(), Some(egui::accesskit::Live::Polite));
    assert!(!nodes.iter().any(|(_, node)| matches!(
        node.label(),
        Some("OPEN IMAGE" | "OPEN FOLDER" | "EDIT" | "MORE")
    )));
    assert_eq!(inspections.load(Ordering::Relaxed), 0);
    assert_eq!(viewer.nav.generations, before);
}

#[test]
fn minimized_close_retains_active_editor_then_joins_and_respects_the_file_owner_without_a_ui_pass()
{
    let saw_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancellation = saw_cancel.clone();
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (file_entered_tx, file_entered_rx) = mpsc::channel();
    let (file_release_tx, file_release_rx) = mpsc::channel();
    let file_cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let file_observed = file_cancelled.clone();
    viewer.file_worker =
        crate::file_actions::FileWorker::controlled(ctx.clone(), move |_, cancel| {
            file_entered_tx.send(()).unwrap();
            file_release_rx
                .recv_timeout(Duration::from_secs(4))
                .unwrap();
            file_observed.store(cancel.load(Ordering::Acquire), Ordering::Release);
            Err("controlled file cancellation".into())
        });
    viewer
        .file_worker
        .submit(crate::file_actions::Operation::CopyText(
            "controlled, never copied".into(),
        ))
        .unwrap();
    file_entered_rx
        .recv_timeout(Duration::from_secs(4))
        .unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        cancellation.store(cancel(), std::sync::atomic::Ordering::Release);
        Err("controlled cancellation".into())
    });
    viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
        &ctx, worker, false,
    ));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let out = hidden_logic(&mut viewer, &ctx, true);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    assert!(viewer.editor.is_some() && viewer.close_intent.requested());
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while viewer.editor.is_some() {
        let out = hidden_logic(&mut viewer, &ctx, false);
        assert!(!has(&out, egui::ViewportCommand::Close));
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let out = hidden_logic(&mut viewer, &ctx, false);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    file_release_tx.send(()).unwrap();
    loop {
        let out = hidden_logic(&mut viewer, &ctx, false);
        if has(&out, egui::ViewportCommand::Close) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(file_cancelled.load(Ordering::Acquire));
    assert!(
        saw_cancel.load(std::sync::atomic::Ordering::Acquire),
        "worker must acknowledge cancellation to the test owner"
    );
}

#[test]
fn hidden_unsaved_close_does_not_begin_other_service_teardown() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (returned_tx, returned_rx) = mpsc::channel();
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(
            !cancel(),
            "an unresolved unsaved decision cannot stop the editor"
        );
        returned_tx.send(()).unwrap();
        Err("controlled retained editor".into())
    });
    viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
        &ctx, worker, true,
    ));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    let out = hidden_logic(&mut viewer, &ctx, true);
    assert!(has(&out, egui::ViewportCommand::CancelClose));
    assert!(!has(&out, egui::ViewportCommand::Close));
    assert!(viewer.editor.is_some() && !viewer.close_intent.requested());
    assert!(viewer.editor.as_ref().unwrap().tools_blocked());
    release_tx.send(()).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(4)).unwrap();
}

#[test]
fn client_caption_close_keeps_dirty_editor_and_other_owners_until_the_existing_guard_accepts() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (returned_tx, returned_rx) = mpsc::channel();
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), move |_, cancel| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(
            !cancel(),
            "client caption cannot bypass the unsaved decision"
        );
        returned_tx.send(()).unwrap();
        Err("retained client-caption editor".into())
    });
    viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
        &ctx, worker, true,
    ));
    entered_rx.recv_timeout(Duration::from_secs(4)).unwrap();
    viewer.request_window_close(&ctx);
    let out = hidden_logic(&mut viewer, &ctx, false);
    assert!(!has(&out, egui::ViewportCommand::Close));
    assert!(viewer.editor.is_some() && !viewer.close_intent.requested());
    assert!(viewer.editor.as_ref().unwrap().tools_blocked());
    release_tx.send(()).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(4)).unwrap();
}

#[cfg(windows)]
#[test]
fn m9_accepted_audio_navigation_exits_photo_editor_instead_of_reopening_it() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
        Err("No audio image decode expected".into())
    });
    let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, true);
    let original = editor.source_path.clone();
    let next = original.with_file_name("owned-audio.mp3");
    viewer.nav.files = vec![original, next.clone()];
    viewer.nav.selected[0] = Some(0);
    viewer.editor = Some(editor);
    // The accepted event is produced only after the editor's leave decision.
    viewer.apply_editor_event(
        &ctx,
        Some(crate::edit_ui::EditorEvent::Navigate(next.clone())),
    );
    assert!(viewer.editor.is_none());
    assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&next));
    assert!(viewer.videos[0].is_some());
    assert!(!viewer.can_edit());
}

#[test]
fn accepted_video_or_animated_navigation_exits_editor_and_saved_copy_clears_stale_orientation() {
    for non_native in ["owned-clip.mp4", "owned-motion.gif"] {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
            Err("No non-native editor decode expected".into())
        });
        let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, true);
        let original = editor.source_path.clone();
        let next = original.with_file_name(non_native);
        viewer.nav.files = vec![original, next.clone()];
        viewer.nav.selected[0] = Some(0);
        viewer.editor = Some(editor);
        viewer.apply_editor_event(
            &ctx,
            Some(crate::edit_ui::EditorEvent::Navigate(next.clone())),
        );
        assert!(
            viewer.editor.is_none(),
            "Navigating onto {non_native} must exit EditorScreen cleanly"
        );
        assert_eq!(viewer.nav.selected_path(Pane::Primary), Some(&next));
    }

    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
        Err("No save decode expected".into())
    });
    let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, false);
    let exported = std::env::temp_dir().join("reused-export.jpg");
    viewer
        .orientation
        .confirmed
        .set(&exported, focusview_edit::Orientation::from_parts(1, false))
        .unwrap();
    assert_ne!(
        viewer.orientation.confirmed.get(&exported),
        Default::default()
    );
    viewer.editor = Some(editor);
    viewer.apply_editor_event(
        &ctx,
        Some(crate::edit_ui::EditorEvent::Saved {
            path: exported.clone(),
            overwrite: false,
        }),
    );
    assert_eq!(
        viewer.orientation.confirmed.get(&exported),
        Default::default(),
        "Saved copy must clear stale viewer_transforms entry at exported path"
    );
}

#[test]
fn editor_filmstrip_and_open_intents_retain_dirty_draft_before_navigation() {
    for folder_open in [false, true] {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
            Err("No navigation-triggered pixel task expected".into())
        });
        let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, true);
        let original = editor.source_path.clone();
        let next = original.with_file_name("owned-next.png");
        viewer.nav.files = vec![original.clone(), next.clone()];
        viewer.nav.selected[Pane::Primary.index()] = Some(0);
        viewer.editor = Some(editor);
        if folder_open {
            viewer.open_target(&next);
        } else {
            viewer.request(Pane::Primary, 1);
        }
        let retained = viewer
            .editor
            .as_ref()
            .expect("navigation must retain the dirty owner");
        assert_eq!(retained.source_path, original);
        assert!(
            retained.tools_blocked(),
            "unsaved decision must own further commands"
        );
        assert_eq!(viewer.nav.selected[Pane::Primary.index()], Some(0));
        assert!(!viewer.close_intent.requested());
    }
}

#[test]
fn editor_toolbar_workspace_intents_retain_dirty_draft_and_selection() {
    for workspace in [
        workspace::Workspace::Compare,
        workspace::Workspace::Library,
        workspace::Workspace::Analysis,
        workspace::Workspace::Models,
        workspace::Workspace::Background,
        workspace::Workspace::Slideshow,
    ] {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
            Err("No workspace-triggered pixel task expected".into())
        });
        let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, true);
        let path = editor.source_path.clone();
        viewer.nav.files = vec![path.clone(), path.with_file_name("owned-next.png")];
        viewer.nav.selected[0] = Some(0);
        viewer.editor = Some(editor);
        viewer.request_workspace(&ctx, workspace);
        assert!(viewer.editor.as_ref().unwrap().tools_blocked());
        assert_eq!(viewer.editor.as_ref().unwrap().source_path, path);
        assert_eq!(viewer.nav.selected[0], Some(0));
        assert!(!viewer.nav.compare && !viewer.slideshow.active());
        assert!(!viewer.library.visible && !viewer.analysis.visible && !viewer.models.visible);
        assert!(!viewer.background.visible);
    }
}

#[test]
fn docked_editor_has_shared_toolbar_and_distinct_guarded_side_panels() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
        Err("No layout-triggered pixel task expected".into())
    });
    viewer.editor = Some(crate::edit_ui::EditorScreen::with_controlled_worker(
        &ctx, worker, false,
    ));
    viewer.info = true;
    viewer.explorer = true;
    let mut frame = eframe::Frame::_new_kittest();
    let mut last = None;
    for _ in 0..4 {
        crate::ui_chrome::reveal_toolbar(&ctx);
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600., 900.))),
                ..Default::default()
            },
            |ui| eframe::App::ui(&mut viewer, ui, &mut frame),
        );
        out.textures_delta.clear();
        last = Some(out);
    }
    let out = last.unwrap();
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    for label in [
        "Rotate clockwise",
        "Flip horizontally",
        "Edit image",
        "Toggle full screen",
        "Toggle AI assistant",
        "Toggle Explorer",
        "Sort images",
        "Filmstrip",
        "Info",
    ] {
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Button
                    && node.label() == Some(label)),
            "Missing shared editor toolbar command {label}"
        );
    }
    let bounds = viewer.editor.as_ref().unwrap().canvas_bounds().unwrap();
    assert!(
        bounds.width() > 200. && bounds.right() < 1250.,
        "Panels must reserve separate space: {bounds:?}"
    );
    assert!(
        bounds.left() > 100.,
        "Explorer must reserve the left side: {bounds:?}"
    );
    assert!(viewer.editor.is_some());
}

#[test]
fn toolbar_orientation_changes_editor_recipe_without_persisting_viewer_transform() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let worker = crate::edit_worker::EditWorker::controlled(ctx.clone(), |_, _| {
        Err("No orientation-triggered pixel task expected".into())
    });
    let editor = crate::edit_ui::EditorScreen::with_controlled_worker(&ctx, worker, false);
    let path = editor.source_path.clone();
    viewer.editor = Some(editor);
    assert!(viewer.can_orient());
    viewer.change_orientation(orientation::Change::Rotate);
    let input = viewer.editor.as_ref().unwrap().model_input().unwrap();
    let Some(focusview_edit::InputEdits::Snapshot { recipe, .. }) = input.edits else {
        panic!("Editor snapshot required");
    };
    assert_eq!(recipe.output_size([6, 4]).unwrap(), [4, 6]);
    assert_eq!(viewer.orientation.confirmed.get(&path), Default::default());
    assert!(!viewer.orientation.pending());
    viewer.change_orientation(orientation::Change::Flip);
    let input = viewer.editor.as_ref().unwrap().model_input().unwrap();
    let Some(focusview_edit::InputEdits::Snapshot { recipe, .. }) = input.edits else {
        panic!("Editor snapshot required");
    };
    assert_eq!(recipe.geometry.len(), 2);
    viewer
        .editor
        .as_mut()
        .unwrap()
        .request_workspace(workspace::Workspace::Compare);
    assert!(!viewer.can_orient());
}
