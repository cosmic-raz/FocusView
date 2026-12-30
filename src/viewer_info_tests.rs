use super::*;
use std::{
    fs,
    sync::atomic::AtomicU64,
    time::{SystemTime, UNIX_EPOCH},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    paths: [PathBuf; 2],
    before: [Vec<u8>; 2],
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-info-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let paths = [root.join("left.png"), root.join("right.png")];
        for (i, path) in paths.iter().enumerate() {
            image::RgbaImage::from_raw(64, 48, pixels(i))
                .unwrap()
                .save(path)
                .unwrap();
        }
        let before = paths.each_ref().map(|p| fs::read(p).unwrap());
        Self {
            root,
            paths,
            before,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved Info fixture: {}", self.root.display());
            return;
        }
        let root = fs::canonicalize(&self.root).unwrap();
        assert_eq!(
            root.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-info-")
        );
        for (path, bytes) in self.paths.iter().zip(&self.before) {
            assert_eq!(&fs::read(path).unwrap(), bytes);
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
fn pixels(pane: usize) -> Vec<u8> {
    (0..64 * 48)
        .flat_map(|i| {
            [
                ((i * 17 + pane * 61) % 256) as u8,
                ((i * 41 + pane * 31) % 256) as u8,
                ((i * 73 + pane * 101) % 256) as u8,
                ((i * 19 + pane * 127) % 256) as u8,
            ]
        })
        .collect()
}

fn complete_viewer(f: &Fixture) -> (Viewer, egui::Context) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer.nav.replace_folder(f.paths.to_vec(), Some(0));
    viewer.nav.selected[1] = Some(1);
    viewer
        .browser
        .commit(f.root.clone(), vec![], &viewer.nav.files);
    for (pane, path) in f.paths.iter().enumerate() {
        viewer.panes[pane].presented = Some(Presented {
            path: path.clone(),
            texture: ctx.load_texture(
                format!("combined-panels-{pane}"),
                ColorImage::from_rgba_unmultiplied([64, 48], &pixels(pane)),
                TextureOptions::LINEAR,
            ),
            preview_size: [64, 48],
            source_size: [64, 48],
            file_bytes: fs::metadata(path).unwrap().len(),
            stamp: decoder::SourceStamp::read(path).unwrap(),
            backend: decoder::DecodeBackend::Portable,
            description: "Authored combined panel layout".into(),
            editor_safe: true,
            analysis_bitmap: None,
        });
    }
    (viewer, ctx)
}

fn complete_frame(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    physical: egui::Vec2,
    scale: f32,
) -> egui::FullOutput {
    complete_input_frame(viewer, ctx, physical, scale, vec![])
}

fn complete_input_frame(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    physical: egui::Vec2,
    scale: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.set_pixels_per_point(scale);
    let mut frame = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, physical / scale)),
            events,
            ..Default::default()
        },
        |ui| {
            crate::ui_chrome::reveal_toolbar(ui.ctx());
            eframe::App::ui(viewer, ui, &mut frame)
        },
    );
    out.textures_delta.clear();
    out
}

#[test]
fn complete_viewer_short_comparison_menu_keeps_active_pane_and_exit_keyboard_commands() {
    let f = Fixture::new();
    for width in [600., 1050.] {
        let (mut viewer, ctx) = complete_viewer(&f);
        let physical = vec2(width, 400.);
        viewer.nav.compare = true;
        viewer.filmstrip = true;
        let selected = viewer.nav.selected;
        let generations = viewer.nav.generations;
        let key = |viewer: &mut Viewer, key: Key| {
            for pressed in [true, false] {
                complete_input_frame(
                    viewer,
                    &ctx,
                    physical,
                    2.,
                    vec![egui::Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
            complete_frame(viewer, &ctx, physical, 2.);
        };
        for command in ["Left active", "Exit compare"] {
            for _ in 0..3 {
                complete_frame(&mut viewer, &ctx, physical, 2.);
            }
            let out = complete_frame(&mut viewer, &ctx, physical, 2.);
            let id = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("MORE"))
                .unwrap()
                .0;
            complete_input_frame(
                &mut viewer,
                &ctx,
                physical,
                2.,
                vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Click,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: id,
                        data: None,
                    },
                )],
            );
            for _ in 0..2 {
                complete_frame(&mut viewer, &ctx, physical, 2.);
            }
            let mut reached = false;
            for _ in 0..40 {
                key(&mut viewer, Key::Tab);
                let out = complete_frame(&mut viewer, &ctx, physical, 2.);
                let focused = ctx.memory(|m| m.focused());
                reached = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(id, node)| {
                        focused.is_some_and(|focused| id.0 == focused.value())
                            && node.label() == Some(command)
                    });
                assert_eq!(
                    viewer.nav.selected, selected,
                    "Tab must not select another source"
                );
                assert_eq!(
                    viewer.nav.generations, generations,
                    "Tab must not start another decode"
                );
                if reached {
                    break;
                }
            }
            assert!(
                reached,
                "Short comparison menu must reach {command} by keyboard"
            );
            let out = complete_frame(&mut viewer, &ctx, physical, 2.);
            let focused = ctx
                .memory(|m| m.focused())
                .expect("Short comparison menu must own keyboard focus");
            let node = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(id, _)| id.0 == focused.value())
                .map(|(_, node)| node)
                .unwrap();
            assert_eq!(node.label(), Some(command));
            let b = node.bounds().unwrap();
            assert!(
                b.x0 >= 0. && b.y0 >= 0. && b.x1 <= f64::from(width / 2.) + 0.5 && b.y1 <= 200.5,
                "Short comparison command is clipped: {command} {b:?}"
            );
            key(
                &mut viewer,
                if command == "Left active" {
                    Key::Space
                } else {
                    Key::Enter
                },
            );
            assert!(!egui::Popup::is_any_open(&ctx));
            if command == "Left active" {
                assert_eq!(viewer.nav.active, Pane::Compare);
                assert_eq!(viewer.nav.selected, selected);
                assert_eq!(viewer.nav.generations, generations);
            } else {
                assert!(!viewer.nav.compare);
                assert_eq!(viewer.nav.selected[0], selected[0]);
            }
        }
    }
}

#[test]
fn complete_viewer_filmstrip_keeps_half_the_stage_and_a_usable_selected_target() {
    let f = Fixture::new();
    for physical in [
        vec2(600., 580.),
        vec2(1050., 580.),
        vec2(600., 400.),
        vec2(1050., 800.),
    ] {
        for scale in [2., 1.5, 1.] {
            for info in [false, true] {
                for compare in [false, true] {
                    for preferred in [146., 108., 220.] {
                        let (mut viewer, ctx) = complete_viewer(&f);
                        viewer.info = info;
                        viewer.nav.compare = compare;
                        viewer.preferences.filmstrip_height = preferred;
                        for _ in 0..3 {
                            complete_frame(&mut viewer, &ctx, physical, scale);
                        }
                        let baseline = viewer.last_stage.unwrap();
                        viewer.filmstrip = true;
                        for _ in 0..3 {
                            complete_frame(&mut viewer, &ctx, physical, scale);
                        }
                        let out = complete_frame(&mut viewer, &ctx, physical, scale);
                        let stage = viewer.last_stage.unwrap();
                        let case = format!(
                            "{physical:?}/{scale}/Info{info}/Compare{compare}/preferred{preferred}"
                        );
                        assert!(
                            stage.height() >= baseline.height() * 0.5 - 1.,
                            "Filmstrip consumes most of the image stage at {case}: {baseline:?} -> {stage:?}"
                        );
                        assert!(
                            (viewer.preferences.filmstrip_height - preferred).abs() < 1.,
                            "Automatic panel constraint replaced the wide preference at {case}: {}",
                            viewer.preferences.filmstrip_height
                        );
                        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                        let node = tree
                            .nodes
                            .iter()
                            .map(|(_, node)| node)
                            .find(|node| {
                                node.label().is_some_and(|label| {
                                    label.starts_with("left.png, media 1 of 2, selected")
                                })
                            })
                            .unwrap_or_else(|| {
                                let labels: Vec<_> = tree
                                    .nodes
                                    .iter()
                                    .filter_map(|(_, node)| node.label())
                                    .filter(|label| {
                                        label.contains("Filmstrip") || label.contains(".png")
                                    })
                                    .collect();
                                panic!(
                                    "Selected Filmstrip item is missing at {case}. \
                                     Selection: {:?}, active: {:?}, loading: {}, labels: {labels:?}",
                                    viewer.nav.selected, viewer.nav.active, viewer.folder_loading
                                );
                            });
                        let b = node.bounds().unwrap();
                        assert!(
                            b.y1 - b.y0 >= 35.9 && b.x1 - b.x0 >= 35.9,
                            "Selected thumbnail target too small at {case}: {b:?}"
                        );
                        assert!(
                            b.y0 >= f64::from(stage.bottom()) - 0.5
                                && b.y1 <= f64::from(physical.y / scale) + 0.5,
                            "Filmstrip item overlaps the image or command bar at {case}: {b:?}"
                        );
                        for pane in viewer.panes.iter().take(if compare { 2 } else { 1 }) {
                            let id = pane.presented.as_ref().unwrap().texture.id();
                            let image = out
                                .shapes
                                .iter()
                                .find_map(|s| match &s.shape {
                                    egui::Shape::Mesh(mesh) if mesh.texture_id == id => {
                                        Some(mesh.calc_bounds().intersect(s.clip_rect))
                                    }
                                    _ => None,
                                })
                                .expect(
                                    "Actual source texture is missing from the complete App UI",
                                );
                            assert!(
                                image.height() * scale >= 47. && image.width() * scale >= 63.,
                                "Filmstrip leaves unusable actual source pixels at {case}: {image:?}"
                            );
                        }
                        if compare {
                            for (pane, path) in
                                [(Pane::Primary, "left.png"), (Pane::Compare, "right.png")]
                            {
                                let active = if viewer.nav.active == pane {
                                    "active"
                                } else {
                                    "inactive"
                                };
                                let label = format!("{} image pane, {active}, {path}", pane.name());
                                assert!(
                                    tree.nodes.iter().any(|(_, node)| {
                                        node.label().is_some_and(|text| text.starts_with(&label))
                                    }),
                                    "Comparison pane identity is missing at {case}: {label}"
                                );
                            }
                            assert!(
                                !out.shapes.iter().any(|shape| {
                                    stage.expand(0.5).contains_rect(shape.clip_rect)
                                        && matches!(&shape.shape, egui::Shape::Text(text)
                                            if matches!(text.galley.text(), "LEFT" | "RIGHT")
                                                || text.galley.text().starts_with("● "))
                                }),
                                "Comparison adds captions to the image stage at {case}"
                            );
                        }
                        assert_eq!(viewer.nav.selected, [Some(0), Some(1)]);
                    }
                }
            }
        }
    }
}

#[test]
fn complete_viewer_circular_filmstrip_centers_the_selected_canonical_item() {
    let f = Fixture::new();
    let size = vec2(600., 400.);
    for (selected, expected) in [(0, [11, 0, 1]), (11, [10, 11, 0])] {
        let (mut viewer, ctx) = complete_viewer(&f);
        let mut files = vec![f.paths[0].clone()];
        files.extend((1..11).map(|index| f.root.join(format!("synthetic-{index:02}.png"))));
        files.push(f.paths[1].clone());
        viewer.nav.replace_folder(files, Some(selected));
        viewer
            .browser
            .commit(f.root.clone(), vec![], &viewer.nav.files);
        viewer.filmstrip = true;

        let output = complete_frame(&mut viewer, &ctx, size, 1.);
        let tree = output
            .platform_output
            .accesskit_update
            .expect("complete viewer publishes an accessibility tree");
        let mut thumbnails: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| {
                let label = node.label()?;
                let (_, suffix) = label.split_once(", media ")?;
                let (position, _) = suffix.split_once(" of 12")?;
                Some((position.parse::<usize>().ok()? - 1, node.bounds()?, label))
            })
            .collect();
        thumbnails.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));
        let center = thumbnails
            .iter()
            .position(|(_, _, label)| label.contains(", selected,"))
            .expect("visible selected Filmstrip thumbnail");
        assert!(
            center > 0 && center + 1 < thumbnails.len(),
            "{thumbnails:?}"
        );
        assert_eq!(
            [
                thumbnails[center - 1].0,
                thumbnails[center].0,
                thumbnails[center + 1].0
            ],
            expected
        );
        let bounds = thumbnails[center].1;
        assert!(((bounds.x0 + bounds.x1) * 0.5 - f64::from(size.x / 2.)).abs() <= 2.);
        assert_eq!(
            thumbnails
                .iter()
                .filter(|(_, _, label)| label.contains(", selected,"))
                .count(),
            1
        );
    }
}

#[test]
fn circular_filmstrip_tab_reaches_the_first_visible_thumbnail() {
    let f = Fixture::new();
    let (mut viewer, ctx) = complete_viewer(&f);
    let size = vec2(1139., 586.);
    let mut files = vec![f.paths[0].clone()];
    files.extend((1..10_000).map(|index| f.root.join(format!("synthetic-{index:05}.png"))));
    viewer.nav.replace_folder(files, Some(0));
    viewer
        .browser
        .commit(f.root.clone(), vec![], &viewer.nav.files);
    viewer.filmstrip = true;
    for _ in 0..3 {
        complete_frame(&mut viewer, &ctx, size, 1.);
    }
    for label in [
        "synthetic-09996.png, media 9997 of 10000, not selected, not a favorite",
        "synthetic-09997.png, media 9998 of 10000, not selected, not a favorite",
    ] {
        for pressed in [true, false] {
            complete_input_frame(
                &mut viewer,
                &ctx,
                size,
                1.,
                vec![egui::Event::Key {
                    key: Key::Tab,
                    physical_key: Some(Key::Tab),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        let tree = complete_frame(&mut viewer, &ctx, size, 1.)
            .platform_output
            .accesskit_update
            .unwrap();
        let focused = tree
            .nodes
            .iter()
            .find_map(|(id, node)| (*id == tree.focus).then_some(node))
            .expect("Filmstrip thumbnail took focus");
        assert_eq!(focused.role(), egui::accesskit::Role::Button);
        assert_eq!(
            focused.label(),
            Some(label),
            "Focused bounds: {:?}",
            focused.bounds()
        );
        let visible = focused.bounds().unwrap();
        assert!(visible.x1 > visible.x0 && visible.y1 > visible.y0);
        assert_eq!(viewer.nav.selected[0], Some(0));
    }
}

#[test]
fn filmstrip_reports_folder_indexing_before_thumbnails_exist() {
    for loading in [false, true] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let creation = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = Viewer::new(&creation, None, crate::performance::Trace::default());
        viewer.filmstrip = true;
        viewer.folder_loading = loading;

        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                ..Default::default()
            },
            |ui| viewer.filmstrip_panel(ui),
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        let indicator = tree.nodes.iter().find_map(|(_, node)| {
            (node.label() == Some("Filmstrip loading progress")).then_some(node)
        });
        assert_eq!(indicator.is_some(), loading);
        if let Some(node) = indicator {
            assert_eq!(node.role(), egui::accesskit::Role::ProgressIndicator);
            assert_eq!(node.numeric_value(), Some(0.));
            assert_eq!(node.max_numeric_value(), Some(1.));
        }
    }
}

#[test]
fn complete_viewer_filmstrip_restores_legacy_height_after_zoom_and_window_constraints() {
    let f = Fixture::new();
    for preferred in [108., 146., 220.] {
        let (mut viewer, ctx) = complete_viewer(&f);
        viewer.filmstrip = true;
        viewer.preferences.filmstrip_height = preferred;
        for (physical, scale) in [
            (vec2(1050., 800.), 1.),
            (vec2(600., 580.), 2.),
            (vec2(600., 400.), 2.),
            (vec2(1050., 800.), 1.),
        ] {
            for _ in 0..4 {
                complete_frame(&mut viewer, &ctx, physical, scale);
            }
            assert!(
                (viewer.preferences.filmstrip_height - preferred).abs() < 1.,
                "Short layout overwrote the preferred Filmstrip height: {} vs {preferred} at {physical:?}/{scale}",
                viewer.preferences.filmstrip_height
            );
        }
        viewer.filmstrip = false;
        for _ in 0..4 {
            complete_frame(&mut viewer, &ctx, vec2(1050., 800.), 1.);
        }
        let without = viewer.last_stage.unwrap().height();
        viewer.filmstrip = true;
        for _ in 0..4 {
            complete_frame(&mut viewer, &ctx, vec2(1050., 800.), 1.);
        }
        let restored = without - viewer.last_stage.unwrap().height();
        assert!(
            (restored - 116.).abs() < 1.5,
            "Legacy Filmstrip height was not restored: {restored} vs 116"
        );
    }
}

fn frame(viewer: &mut Viewer, ctx: &egui::Context) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 580.))),
            ..Default::default()
        },
        |ui| {
            viewer.info_panel(ui);
            viewer.stage(ui);
        },
    )
}
fn wait_graph(viewer: &mut Viewer, ctx: &egui::Context) -> Vec<Color32> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut out = frame(viewer, ctx);
        let result = out.textures_delta.set.values().flatten().find_map(|delta| {
            let egui::ImageData::Color(image) = &delta.image;
            (image.size == [256, 100]).then(|| image.pixels.clone())
        });
        out.textures_delta.clear();
        if let Some(result) = result {
            return result;
        }
        assert!(Instant::now() < deadline, "Info histogram did not publish");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn named_info_resize_grip_uses_arrows_without_navigating_images() {
    let fixture = Fixture::new();
    let (mut viewer, ctx) = complete_viewer(&fixture);
    viewer.info = true;
    let physical = vec2(1139., 586.);
    let initial = complete_frame(&mut viewer, &ctx, physical, 1.);
    let grip = initial
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Resize image information panel"))
        .unwrap();
    assert_eq!(grip.1.role(), egui::accesskit::Role::Splitter);
    let selected = viewer.nav.selected;
    ctx.memory_mut(|memory| memory.request_focus(resize_grip_id()));
    complete_frame(&mut viewer, &ctx, physical, 1.);
    for (key, width) in [(Key::ArrowLeft, 276.), (Key::ArrowRight, 260.)] {
        for pressed in [true, false] {
            complete_input_frame(
                &mut viewer,
                &ctx,
                physical,
                1.,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert_eq!(viewer.preferences.info_width, width);
        assert_eq!(viewer.nav.selected, selected);
    }
}

#[test]
fn info_resize_applies_the_release_frame_at_both_wide_limits() {
    let fixture = Fixture::new();
    let (mut viewer, ctx) = complete_viewer(&fixture);
    viewer.info = true;
    let physical = vec2(1139., 586.);
    complete_frame(&mut viewer, &ctx, physical, 1.);
    let selected = viewer.nav.selected;
    for (destination, expected_width) in [(400., 520.), (1120., 220.)] {
        let stage = viewer.last_stage.unwrap();
        let start = pos2(stage.right() + 5., stage.center().y);
        let end = pos2(destination, start.y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        complete_input_frame(
            &mut viewer,
            &ctx,
            physical,
            1.,
            vec![
                egui::Event::PointerMoved(start),
                button(start, true),
                egui::Event::PointerMoved(end),
                button(end, false),
            ],
        );
        assert_eq!(viewer.preferences.info_width, expected_width);
        complete_frame(&mut viewer, &ctx, physical, 1.);
        assert!((viewer.last_stage.unwrap().right() - (physical.x - expected_width)).abs() < 1.);
        assert_eq!(viewer.nav.selected, selected);
    }
}

#[test]
fn physical_viewer_info_preserves_image_space_and_restores_the_wide_width() {
    let fixture = Fixture::new();
    for physical in [vec2(600., 580.), vec2(1050., 580.)] {
        for scale in [1., 1.5, 2.] {
            for preferred in [220., 260., 380., 520.] {
                for comparison in [false, true] {
                    let ctx = egui::Context::default();
                    ctx.enable_accesskit();
                    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
                    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
                    viewer.info = true;
                    viewer.preferences.info_width = preferred;
                    viewer.nav.replace_folder(fixture.paths.to_vec(), Some(0));
                    viewer.nav.compare = comparison;
                    viewer.nav.selected[1] = Some(1);
                    for (pane, path) in fixture.paths.iter().enumerate() {
                        viewer.panes[pane].presented = Some(Presented {
                            path: path.clone(),
                            texture: ctx.load_texture(
                                format!("info-layout-{pane}"),
                                ColorImage::from_rgba_unmultiplied([64, 48], &pixels(pane)),
                                TextureOptions::LINEAR,
                            ),
                            preview_size: [64, 48],
                            source_size: [64, 48],
                            file_bytes: fs::metadata(path).unwrap().len(),
                            stamp: decoder::SourceStamp::read(path).unwrap(),
                            backend: decoder::DecodeBackend::Portable,
                            description: "Authored Info layout pixels".into(),
                            editor_safe: true,
                            analysis_bitmap: None,
                        });
                    }
                    let mut paint = |physical: egui::Vec2, scale: f32| {
                        ctx.set_pixels_per_point(scale);
                        let mut out = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    Pos2::ZERO,
                                    physical / scale,
                                )),
                                ..Default::default()
                            },
                            |ui| {
                                viewer.top_bar(ui);
                                crate::ui_chrome::reveal_toolbar(ui.ctx());
                                viewer.bottom_bar(ui);
                                viewer.info_panel(ui);
                                viewer.stage(ui);
                            },
                        );
                        out.textures_delta.clear();
                        out
                    };
                    for _ in 0..3 {
                        paint(physical, scale);
                    }
                    let mut out = paint(physical, scale);
                    #[cfg(windows)]
                    {
                        let deadline = Instant::now() + Duration::from_secs(5);
                        while !out
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .unwrap()
                            .nodes
                            .iter()
                            .any(|(_, node)| {
                                node.label()
                                    .is_some_and(|name| name.starts_with("Edit Title"))
                            })
                        {
                            assert!(
                                Instant::now() < deadline,
                                "Actual metadata fields did not arrive"
                            );
                            std::thread::sleep(Duration::from_millis(2));
                            out = paint(physical, scale);
                        }
                    }
                    let stage = viewer.last_stage.unwrap();
                    assert!(
                        stage.width() >= physical.x / scale * 0.5,
                        "Info consumes image width at{physical:?}/{scale}/preferred{preferred}/compare{comparison}: {stage:?}"
                    );
                    assert!(stage.height() >= 100.);
                    assert!(
                        (viewer.preferences.info_width - preferred).abs() < 1.,
                        "Automatic constraint overwrote preferred width"
                    );
                    for (_, node) in &out.platform_output.accesskit_update.as_ref().unwrap().nodes {
                        if node.label().is_some_and(|name| {
                            [
                                "Edit Title",
                                "Edit Keywords",
                                "Edit Camera maker",
                                "Edit Camera model",
                                "Edit Date taken",
                                "RGB HISTOGRAM",
                            ]
                            .iter()
                            .any(|prefix| name.starts_with(prefix))
                        }) {
                            let b = node.bounds().unwrap();
                            assert!(
                                b.x0 >= f64::from(stage.right()) - 0.5
                                    && b.x1 <= f64::from(physical.x / scale) + 0.5,
                                "Actual Info action overflows its constrained panel: {:?} {b:?}",
                                node.label()
                            );
                        }
                    }
                    for pane in viewer.panes.iter().take(if comparison { 2 } else { 1 }) {
                        let id = pane.presented.as_ref().unwrap().texture.id();
                        let image = out.shapes.iter().find_map(|s| match &s.shape {
                            egui::Shape::Mesh(mesh) if mesh.texture_id == id => Some(mesh.calc_bounds().intersect(s.clip_rect)), _ => None,
                        }).expect("Info must retain the actual source image, not just a named empty stage");
                        assert!(
                            image.width() * scale >= 60. && image.height() * scale >= 44.,
                            "Info leaves an unusable image: {image:?}"
                        );
                    }
                    // Return to a wide physical owner after a constrained frame.
                    ctx.set_pixels_per_point(1.);
                    for _ in 0..3 {
                        let mut out = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    Pos2::ZERO,
                                    vec2(1050., 580.),
                                )),
                                ..Default::default()
                            },
                            |ui| {
                                viewer.info_panel(ui);
                                viewer.stage(ui);
                            },
                        );
                        out.textures_delta.clear();
                    }
                    assert!(
                        (viewer.preferences.info_width - preferred).abs() < 1.,
                        "Wide Info preference did not restore"
                    );
                    assert!(
                        (1050. - viewer.last_stage.unwrap().width() - preferred).abs() < 1.,
                        "Wide Info actual width did not restore"
                    );
                }
            }
        }
    }
}
#[test]
fn info_histogram_follows_active_pane_orientation_loading_and_owned_hide_lifetime() {
    let f = Fixture::new();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    viewer.info = true;
    viewer.preferences.histogram = true;
    viewer.nav.replace_folder(f.paths.to_vec(), Some(0));
    viewer.nav.compare = true;
    viewer.nav.selected[1] = Some(1);
    for (pane, path) in f.paths.iter().enumerate() {
        let rgba = pixels(pane);
        let stamp = decoder::SourceStamp::read(path).unwrap();
        viewer.panes[pane].presented = Some(Presented {
            path: path.clone(),
            texture: ctx.load_texture(
                format!("owned-pane-{pane}"),
                ColorImage::from_rgba_unmultiplied([64, 48], &rgba),
                TextureOptions::LINEAR,
            ),
            preview_size: [64, 48],
            source_size: [64, 48],
            file_bytes: fs::metadata(path).unwrap().len(),
            stamp,
            backend: decoder::DecodeBackend::Portable,
            description: "owned authored PNG".into(),
            editor_safe: true,
            analysis_bitmap: Some(crate::analysis_ui::current::refined(
                path,
                stamp,
                [64, 48],
                rgba,
            )),
        });
    }
    let orientations = [
        focusview_edit::Orientation::from_parts(1, true),
        focusview_edit::Orientation::from_parts(3, false),
    ];
    let mut transforms = crate::preferences_transforms::Transforms::default();
    for (path, orientation) in f.paths.iter().zip(orientations) {
        transforms.set(path, orientation).unwrap();
    }
    viewer.set_confirmed_orientation(transforms);
    for (pane, orientation) in orientations.into_iter().enumerate() {
        viewer.nav.active = if pane == 0 {
            Pane::Primary
        } else {
            Pane::Compare
        };
        let actual = wait_graph(&mut viewer, &ctx);
        let expected = crate::telemetry_pixels::Pixels::new(&pixels(pane), [64, 48])
            .unwrap()
            .histogram(orientation, || false)
            .unwrap()
            .rgba();
        assert_eq!(
            actual,
            ColorImage::from_rgba_unmultiplied([256, 100], &expected).pixels,
            "Histogram belongs to requested pane{pane}"
        );
    }
    viewer.panes[1].loading = true;
    let mut out = frame(&mut viewer, &ctx);
    let tree = out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some("right.png")),
        "A loading pane must not advertise the previous Info file"
    );
    out.textures_delta.clear();
    let weak = Arc::downgrade(
        viewer.panes[1]
            .presented
            .as_ref()
            .unwrap()
            .analysis_bitmap
            .as_ref()
            .unwrap(),
    );
    viewer.info = false;
    let mut out = frame(&mut viewer, &ctx);
    out.textures_delta.clear();
    viewer.panes[1].presented.as_mut().unwrap().analysis_bitmap = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while viewer.telemetry.guard_close(true) == Some(false) {
        viewer.telemetry.poll(&ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        weak.upgrade().is_none(),
        "Hidden Info must not retain the prior bitmap"
    );
}
