use super::*;

#[test]
fn narrow_layout_root_choices_show_complete_paths_and_select_duplicate_leaf_roots() {
    fn paint(
        panel: &mut LibraryPanel,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |_| {
                // The actual root selector, at the top of the same bounded
                // Library window as when its scrolling body reaches this row.
                egui::Window::new("LOCAL LIBRARY")
                    .fixed_pos(egui::pos2(8., 8.))
                    .fixed_size(egui::vec2((size.x - 40.).min(780.), 70.))
                    .show(ctx, |ui| {
                        panel.root_filter(ui);
                    });
            },
        );
        out.textures_delta.clear();
        out
    }
    fn bounds(out: &egui::FullOutput, label: &str) -> egui::Rect {
        let node = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.label() == Some(label))
            .unwrap_or_else(|| panic!("Missing root choice {label}"));
        let b = node.bounds().unwrap();
        egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32),
            egui::pos2(b.x1 as f32, b.y1 as f32),
        )
    }
    fn click(panel: &mut LibraryPanel, ctx: &egui::Context, size: egui::Vec2, pos: egui::Pos2) {
        for pressed in [true, false] {
            paint(
                panel,
                ctx,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    for width in [600., 1050.] {
        for scale in [1., 1.5, 2.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let _viewer =
                crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
            ctx.set_pixels_per_point(scale);
            let size = egui::vec2(width / scale, 580. / scale);
            let roots = [
                PathBuf::from(
                    "C:/owned-root-selector/Shared long folder বাংলা/Family archive Alpha/Photo Roots",
                ),
                PathBuf::from(
                    "C:/owned-root-selector/Shared long folder বাংলা/Family archive Beta/Photo Roots",
                ),
            ];
            let mut panel = LibraryPanel {
                query: Query::default(),
                view: Some(View {
                    generation: 1,
                    total: 0,
                    matches: 0,
                    roots: roots.to_vec(),
                    albums: vec![],
                    entries: vec![],
                    offset: 0,
                    duplicates_only: false,
                    duplicates: None,
                    duplicate_labels: Default::default(),
                    places: None,
                }),
                ..Default::default()
            };
            for _ in 0..3 {
                paint(&mut panel, &ctx, size, vec![]);
            }
            let out = paint(&mut panel, &ctx, size, vec![]);
            let combo = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|(_, node)| node)
                .find(|node| node.role() == egui::accesskit::Role::ComboBox)
                .unwrap()
                .bounds()
                .unwrap();
            click(
                &mut panel,
                &ctx,
                size,
                egui::pos2(
                    ((combo.x0 + combo.x1) / 2.) as f32,
                    ((combo.y0 + combo.y1) / 2.) as f32,
                ),
            );
            for _ in 0..3 {
                paint(&mut panel, &ctx, size, vec![]);
            }
            let out = paint(&mut panel, &ctx, size, vec![]);
            for root in &roots {
                let full = root.to_string_lossy();
                let b = bounds(&out, &full);
                assert!(
                    ctx.content_rect().expand(0.5).contains_rect(b),
                    "Root choice extends outside owner at{width}/{scale}: {b:?}"
                );
                let leaf = root.file_name().unwrap().to_string_lossy();
                let parent = root.parent().unwrap().to_string_lossy();
                let (clip, shape) = out
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.text().contains(leaf.as_ref())
                                && text.galley.text().contains(parent.as_ref()) =>
                        {
                            Some((shape.clip_rect, text))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Root path is not painted: {full}"));
                assert!(!shape.galley.elided, "Root path elided: {full}");
                let painted = shape.visual_bounding_rect();
                assert!(
                    clip.expand(0.5).contains_rect(painted)
                        && ctx.content_rect().expand(0.5).contains_rect(painted),
                    "Distinguishing root path clipped at{width}/{scale}: {painted:?}"
                );
            }
            click(
                &mut panel,
                &ctx,
                size,
                bounds(&out, &roots[1].to_string_lossy()).center(),
            );
            assert_eq!(panel.query.root.as_ref(), Some(&roots[1]));
            let out = paint(&mut panel, &ctx, size, vec![]);
            assert!(
                !egui::Popup::is_any_open(&ctx),
                "Selecting a root leaves the popup open"
            );
            assert!(
                out.platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, node)| node.role() == egui::accesskit::Role::ComboBox
                        && node.label() == Some("Library folder filter")
                        && node.value() == Some(roots[1].to_string_lossy().as_ref())),
                "Selected full path is not accessible"
            );
        }
    }
}

#[test]
fn narrow_layout_keeps_library_controls_inside_the_owner_at_all_three_scales() {
    use egui::accesskit::Role;
    for width in [600., 1050.] {
        for scale in [1., 1.5, 2.] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let _viewer =
                crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
            ctx.set_pixels_per_point(scale);
            let root = PathBuf::from("C:/owned-layout-fixture/Local Photos বাংলা");
            let path = root.join("Owned photo বাংলা.png");
            let album = "Owned album বাংলা".to_owned();
            let mut panel = LibraryPanel {
                visible: true,
                enabled: true,
                folder: root.to_string_lossy().into_owned(),
                selected: Some(path.clone()),
                target_album: Some(7),
                query: Query {
                    root: Some(root.clone()),
                    album: Some(7),
                    ..Default::default()
                },
                view: Some(View {
                    generation: 1,
                    total: 1,
                    matches: 1,
                    roots: vec![root.clone()],
                    albums: vec![(7, album, 1)],
                    entries: vec![focusview_library::Entry {
                        path,
                        root,
                        bytes: 123,
                        modified_ms: 1,
                        modified_subsec_ns: 0,
                        created_ms: 1,
                        metadata: Default::default(),
                        identity: None,
                        rating: 4,
                        tags: vec!["Owned".into()],
                        kind: focusview_library::MediaKind::Photo,
                    }],
                    offset: 0,
                    duplicates_only: false,
                    duplicates: None,
                    duplicate_labels: Default::default(),
                    places: None,
                }),
                ..Default::default()
            };
            let mut output = None;
            for _ in 0..4 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width / scale, 580. / scale),
                        )),
                        ..Default::default()
                    },
                    |_| {
                        panel.show(&ctx, ctx.content_rect().bottom());
                    },
                );
                out.textures_delta.clear();
                output = Some(out);
            }
            let output = output.unwrap();
            let expected = egui::vec2(width / scale, 580. / scale);
            let delta = ctx.content_rect().size() - expected;
            assert!(
                delta.x.abs() <= 0.5 / scale && delta.y.abs() <= 0.5 / scale,
                "Unexpected viewport size: expected={expected:?} actual={:?}",
                ctx.content_rect()
            );
            let nodes = &output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes;
            let mut overflow = Vec::new();
            let mut controls = 0;
            for (_, node) in nodes {
                if matches!(
                    node.role(),
                    Role::Button
                        | Role::TextInput
                        | Role::ComboBox
                        | Role::CheckBox
                        | Role::SpinButton
                ) {
                    controls += 1;
                    let b = node.bounds().unwrap();
                    // Vertical scrolling is intentional. Horizontal overflow
                    // hides controls with no way to reach their painted target.
                    if b.x0 < -1. || b.x1 > f64::from(width / scale) + 1. {
                        overflow.push((node.role(), node.label(), b));
                    }
                }
            }
            assert!(controls > 25, "Library control fixture was not rendered");
            assert!(
                overflow.is_empty(),
                "Library controls clipped width={width} scale={scale}; viewport={:?}; window={:?}: {overflow:?}",
                ctx.content_rect(),
                ctx.memory(|memory| memory.area_rect(egui::Id::new("focusview-local-library")))
            );
        }
    }
}
