use super::*;
fn frame(
    canvas: &mut Canvas,
    ctx: &egui::Context,
    scale: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.set_pixels_per_point(scale);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1050. / scale, 580. / scale),
            )),
            events,
            ..Default::default()
        },
        |_| canvas.show_picker(ctx),
    );
    out.textures_delta.clear();
    out
}
#[test]
fn inspection_cycle_visits_white_checkerboard_and_black_and_rejoins_from_menu_colors() {
    let ctx = egui::Context::default();
    let mut canvas = Canvas::default();
    for expected in [Mode::White, Mode::Checkerboard, Mode::Black] {
        canvas.cycle(&ctx);
        assert_eq!(canvas.mode, expected);
        assert_eq!(canvas.checker.is_some(), expected == Mode::Checkerboard);
    }
    for other in [Mode::Gray, Mode::Custom([13, 80, 52])] {
        canvas.set(&ctx, other);
        canvas.cycle(&ctx);
        assert_eq!(canvas.mode, Mode::Black);
    }
}

#[test]
fn checker_is_lazy_reuses_one_tiny_texture_across_resizes_and_releases_when_solid() {
    let ctx = egui::Context::default();
    let mut canvas = Canvas::default();
    assert!(canvas.checker.is_none() && !canvas.picker_open());
    canvas.set(&ctx, Mode::Checkerboard);
    let id = canvas.checker.as_ref().unwrap().id();
    let mut out = ctx.run_ui(Default::default(), |_| {});
    let delta = &out.textures_delta.set[&id][0];
    assert_eq!(delta.options, egui::TextureOptions::NEAREST_REPEAT);
    let egui::ImageData::Color(image) = &delta.image;
    assert_eq!(image.size, [32, 32]);
    assert_eq!(image.pixels.len() * 4, 4096);
    assert_eq!(image.pixels[0], Color32::from_gray(62));
    assert_eq!(image.pixels[16], Color32::from_gray(42));
    assert_eq!(image.pixels[16 * 32], Color32::from_gray(42));
    assert_eq!(image.pixels[16 * 32 + 16], Color32::from_gray(62));
    assert!(image.pixels.iter().all(|pixel| pixel.a() == 255));
    out.textures_delta.clear();
    for size in [
        egui::vec2(1., 1.),
        egui::vec2(130., 81.),
        egui::vec2(4096., 2176.),
    ] {
        canvas.set(&ctx, Mode::Checkerboard);
        assert_eq!(canvas.checker.as_ref().unwrap().id(), id);
        let stage = Rect::from_min_size(egui::pos2(27., 45.), size);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            canvas.paint(ui.painter(), stage, true)
        });
        assert!(!out.textures_delta.set.contains_key(&id));
        let meshes = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == id => Some(mesh),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].vertices.len(), 4);
        assert_eq!(meshes[0].indices.len(), 6);
        assert!(
            meshes[0]
                .vertices
                .iter()
                .all(|vertex| vertex.uv.x <= 64. && vertex.uv.y <= 64.)
        );
        out.textures_delta.clear();
    }
    canvas.set(&ctx, Mode::Gray);
    assert!(canvas.checker.is_none());
    let mut out = ctx.run_ui(Default::default(), |_| {});
    assert!(out.textures_delta.free.contains(&id));
    out.textures_delta.clear();
}
#[test]
fn opaque_custom_picker_cancel_apply_focus_and_fixed_actions_work_at_three_scales() {
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::default();
        canvas.set(&ctx, Mode::White);
        canvas.draft = Some([11, 22, 33]);
        canvas.focus = true;
        frame(&mut canvas, &ctx, scale, vec![]);
        let out = frame(&mut canvas, &ctx, scale, vec![]);
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Dialog
                    && node.label() == Some("VIEWER BACKGROUND")
                    && node.is_modal())
        );
        for label in ["Apply", "Cancel"] {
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
        frame(
            &mut canvas,
            &ctx,
            scale,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!canvas.picker_open());
        assert_eq!(canvas.mode, Mode::White);
        canvas.draft = Some([11, 22, 33]);
        canvas.focus = true;
        frame(&mut canvas, &ctx, scale, vec![]);
        frame(
            &mut canvas,
            &ctx,
            scale,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(canvas.mode, Mode::Custom([11, 22, 33]));
        assert_eq!(canvas.color().a(), 255);
        assert_eq!(canvas.foreground(), crate::ui_chrome::TEXT_PRIMARY);
        canvas.set(&ctx, Mode::White);
        assert_eq!(canvas.foreground(), Color32::BLACK);
        assert_eq!(
            Canvas::default().mode,
            Mode::Black,
            "Canvas choices are session-only in the original"
        );
    }
}
