use super::*;

#[test]
fn legacy_title_area_keeps_filename_and_window_actions_bounded_at_every_scale() {
    for width in [600., 1050.] {
        for step in 10..=20 {
            let scale = step as f32 / 10.;
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
            viewer
                .nav
                .replace_folder(vec![PathBuf::from("Owned image.png")], Some(0));
            ctx.set_pixels_per_point(scale);
            let size = vec2(width / scale, 580. / scale);
            let mut below = 0.;
            let mut draw = || {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ui| {
                        viewer.top_bar(ui);
                        below = ui.available_rect_before_wrap().top();
                    },
                );
                out.textures_delta.clear();
                out
            };
            for _ in 0..3 {
                draw();
            }
            let out = draw();
            let expected_title = if size.x >= 1024. { 40. } else { 32. };
            assert!(
                (below - expected_title).abs() < 0.1,
                "title extent {below} vs {expected_title} at {width}/{scale}"
            );
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            for name in ["Minimize", "Maximize", "Close"] {
                let node = nodes
                    .iter()
                    .map(|(_, n)| n)
                    .find(|n| n.label() == Some(name))
                    .unwrap();
                let b = node.bounds().unwrap();
                assert!(
                    b.x0 >= 0. && b.x1 <= f64::from(size.x) + 0.5 && b.y0 >= 0. && b.y1 <= 40.5,
                    "{name} clipped at {width}/{scale}: {b:?}"
                );
                assert!(b.x1 - b.x0 >= 45.9 && b.y1 - b.y0 >= 31.9);
            }
            assert!(
                nodes
                    .iter()
                    .any(|(_, n)| n.value() == Some("Owned image.png"))
            );
            assert!(
                !nodes
                    .iter()
                    .any(|(_, n)| matches!(n.label(), Some("OPEN IMAGE" | "OPEN FOLDER")))
            );
            let expected_window_label = crate::ui_chrome::window_label();
            let identity = out.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "FocusView"
                        || text.galley.text() == expected_window_label =>
                {
                    Some((
                        text.galley.text(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    ))
                }
                _ => None,
            });
            let title = nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.value() == Some("Owned image.png")).then(|| node.bounds().unwrap())
                })
                .unwrap();
            let (identity, identity_rect) = identity.expect("visible FocusView identity");
            assert!(
                f64::from(identity_rect.right()) <= title.x0 + 0.5,
                "identity {identity_rect:?} overlaps filename {title:?} at {width}/{scale}"
            );
            if identity == "FocusView" {
                assert!(
                    size.x < 360. && title.x1 - title.x0 >= 36.,
                    "compact filename is too narrow at {width}/{scale}: {title:?}"
                );
            }
        }
    }
}

#[test]
fn legacy_title_keeps_real_settings_failure_visible() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer.settings_error = Some("Owned settings failure".into());
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 400.))),
            ..Default::default()
        },
        |ui| viewer.top_bar(ui),
    );
    out.textures_delta.clear();
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some("SETTINGS READ-ONLY"))
    );
}

#[test]
fn passive_filename_and_image_stage_do_not_cover_window_drag_and_resize_targets() {
    for (from, to, resizing) in [
        (pos2(250., 15.), pos2(330., 15.), false),
        (pos2(1., 300.), pos2(21., 300.), true),
    ] {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
        viewer
            .nav
            .replace_folder(vec![PathBuf::from("Owned image.png")], Some(0));
        let selection = viewer.nav.selected;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(748., 586.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    viewer.top_bar(ui);
                    viewer.stage(ui);
                    viewer.window_resize_edges(ui);
                },
            );
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone()
        };
        frame(vec![]);
        frame(vec![]);
        let mut commands = frame(vec![
            egui::Event::PointerMoved(from),
            egui::Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        commands.extend(frame(vec![egui::Event::PointerMoved(to)]));
        assert!(
            commands.iter().any(|c| if resizing {
                *c == egui::ViewportCommand::BeginResize(egui::ResizeDirection::West)
            } else {
                *c == egui::ViewportCommand::StartDrag
            }),
            "window gesture was covered: {commands:?}"
        );
        assert_eq!(viewer.nav.selected, selection);
    }
}

#[test]
fn fullscreen_image_hides_top_title_bar_and_expands_stage_edge_to_edge() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer
        .nav
        .replace_folder(vec![PathBuf::from("delivery_0022.jpg")], Some(0));

    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1920., 1080.));
    let mut frame = eframe::Frame::_new_kittest();

    // Windowed: 40 pt custom title bar is shown at top.
    let mut windowed_out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| eframe::App::ui(&mut viewer, ui, &mut frame),
    );
    windowed_out.textures_delta.clear();
    let windowed_stage = viewer.last_stage.expect("windowed stage");
    assert!(
        (windowed_stage.top() - 40.).abs() < 0.1,
        "windowed image stage should start below 40 pt title bar, got {windowed_stage:?}"
    );

    // Fullscreen: title bar and window caption controls are hidden; image stage fills 100% edge-to-edge.
    viewer.fullscreen = true;
    let mut fullscreen_out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| eframe::App::ui(&mut viewer, ui, &mut frame),
    );
    fullscreen_out.textures_delta.clear();
    assert_eq!(
        viewer.last_stage,
        Some(screen),
        "fullscreen image stage must fill 100% edge-to-edge of screen_rect"
    );
    let nodes = &fullscreen_out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    for caption_btn in ["Minimize", "Maximize", "Restore"] {
        assert!(
            !nodes.iter().any(|(_, n)| n.label() == Some(caption_btn)),
            "fullscreen must omit window caption button {caption_btn}"
        );
    }
}
