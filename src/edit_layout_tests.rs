//! Production-style layout regressions from the narrow native editor failures.
use super::*;

fn fixture(scale: f32) -> (egui::Context, EditorScreen, TextureHandle) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let _viewer = crate::viewer::Viewer::new(&cc, None, crate::performance::Trace::default());
    ctx.set_pixels_per_point(scale);
    let worker = EditWorker::controlled(ctx.clone(), |_, _| Err("No layout job expected".into()));
    let mut editor = EditorScreen::with_controlled_worker(&ctx, worker, true);
    // Install an actual texture without asynchronous image work. The initial
    // controlled worker reply is deliberately unrelated to this displayed frame.
    while Arc::strong_count(editor.source.as_ref().unwrap()) > 1 {
        std::thread::yield_now();
    }
    editor.request = 0;
    editor.rendering = false;
    editor.render_due = None;
    editor.output_size = [400, 600];
    editor.texture_size = [4, 6];
    let texture = ctx.load_texture(
        "owned-editor-layout-image",
        ColorImage::filled([4, 6], ACCENT),
        TextureOptions::LINEAR,
    );
    editor.texture = Some(texture.clone());
    editor.original = Some(texture.clone());
    (ctx, editor, texture)
}

fn frame(
    ctx: &egui::Context,
    editor: &mut EditorScreen,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    frame_with_event(ctx, editor, size, events).0
}

fn frame_with_event(
    ctx: &egui::Context,
    editor: &mut EditorScreen,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<EditorEvent>) {
    let mut event = None;
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ui| {
            event = editor.ui(ui, [None, None]);
        },
    );
    out.textures_delta.clear();
    (out, event)
}

fn settle(ctx: &egui::Context, editor: &mut EditorScreen, size: egui::Vec2) -> egui::FullOutput {
    for _ in 0..3 {
        frame(ctx, editor, size, vec![]);
    }
    frame(ctx, editor, size, vec![])
}

fn active_nodes(out: &egui::FullOutput) -> impl Iterator<Item = &egui::accesskit::Node> {
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    // The editor footer and guarded modal both expose CANCEL EXPORT. Pointer
    // acceptance must target the active dialog, never the occluded footer.
    let mut descendants = std::collections::HashSet::new();
    let modal = nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::Dialog);
    if let Some((id, _)) = modal {
        let mut pending = vec![*id];
        while let Some(id) = pending.pop() {
            if descendants.insert(id) {
                let node = &nodes.iter().find(|(key, _)| *key == id).unwrap().1;
                pending.extend_from_slice(node.children());
            }
        }
    }
    nodes
        .iter()
        .filter(move |(id, _)| modal.is_none() || descendants.contains(id))
        .map(|(_, n)| n)
}

fn button<'a>(out: &'a egui::FullOutput, label: &str) -> &'a egui::accesskit::Node {
    active_nodes(out)
        .find(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))
        .unwrap_or_else(|| panic!("Missing button {label}"))
}

#[test]
fn editor_background_work_never_moves_the_tool_body_or_save_targets() {
    for state in 0..4 {
        let (ctx, mut editor, _texture) = fixture(1.);
        let size = vec2(1139., 586.);
        let out = settle(&ctx, &mut editor, size);
        let labels = [
            "Crop aspect ratio",
            "Apply crop",
            "Straighten angle",
            "Save a copy",
            "Overwrite…",
        ];
        let bounds = |out: &egui::FullOutput, label: &str| {
            active_nodes(out)
                .find(|node| node.label() == Some(label))
                .unwrap()
                .bounds()
                .unwrap()
        };
        let before: Vec<_> = labels.iter().map(|label| bounds(&out, label)).collect();
        match state {
            0 => editor.rendering = true,
            1 => editor.loading = true,
            2 => editor.applying_gesture = true,
            _ => editor.saving = true,
        }
        let out = settle(&ctx, &mut editor, size);
        let filename = editor.source_path.file_name().unwrap().to_string_lossy();
        assert!(
            active_nodes(&out)
                .find(|node| node.value() == Some(filename.as_ref()))
                .unwrap()
                .is_busy()
        );
        for (label, expected) in labels.iter().zip(before) {
            assert_eq!(
                bounds(&out, label),
                expected,
                "Background state{state} moved{label}"
            );
        }
    }
}

#[test]
fn generated_pixels_keep_finishing_operations_and_undo_unsaved_tone() {
    let (_ctx, mut editor, _texture) = fixture(1.);
    editor.draft.brightness = 12.;
    let mut marked = editor.effective();
    marked.strokes.push(Markup {
        tool: MarkupTool::Pen,
        rgb: [255, 81, 20],
        width_percent: 1.,
        points: vec![[0.1, 0.1], [0.5, 0.5]],
        clip: None,
    });
    editor.commit(marked, "Markup");
    editor.draft.contrast = 9.;
    let previous = editor.effective();
    let original = editor.model_input().unwrap();
    let (path, edits) = super::generated::structural_snapshot(original.clone()).unwrap();
    let focusview_edit::InputEdits::Snapshot {
        recipe,
        source_sha256,
        ..
    } = edits
    else {
        panic!("Expected captured source");
    };
    assert_eq!(path, original.path);
    assert_eq!(source_sha256, [23; 32]);
    assert_eq!(recipe.geometry, previous.geometry);
    assert_eq!(recipe.adjustments, Adjustments::default());
    assert!(recipe.strokes.is_empty());

    editor
        .accept_generated_pixels(
            previous.clone(),
            [8, 12],
            vec![255; 8 * 12 * 4],
            "Local super resolution",
        )
        .unwrap();
    let generated = editor.effective();
    assert!(generated.replacement.is_some());
    assert_eq!(generated.adjustments, previous.adjustments);
    assert_eq!(generated.strokes, previous.strokes);
    assert!(generated.geometry.is_empty());
    editor.undo();
    assert_eq!(editor.effective(), previous);
    editor.redo();
    assert_eq!(editor.effective(), generated);
}

#[test]
fn overwrite_confirmation_defaults_to_cancel_and_escape_retains_the_recipe() {
    let (ctx, mut editor, _texture) = fixture(1.);
    let recipe = editor.effective();
    editor.request_overwrite();
    assert!(editor.confirm_overwrite && editor.tools_blocked());
    let out = settle(&ctx, &mut editor, vec2(1138., 586.));
    let update = out.platform_output.accesskit_update.as_ref().unwrap();
    let focused = update
        .nodes
        .iter()
        .find(|(id, _)| *id == update.focus)
        .unwrap();
    assert_eq!(focused.1.label(), Some("Cancel"));
    frame(
        &ctx,
        &mut editor,
        vec2(1138., 586.),
        vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!editor.confirm_overwrite && !editor.saving && editor.dirty());
    assert_eq!(editor.effective(), recipe);
    assert!(editor.completed.is_none());
}

#[test]
fn revert_leaves_the_editor_without_submitting_an_export() {
    let (_ctx, mut editor, _texture) = fixture(1.);
    assert!(editor.dirty());
    editor.revert_and_close();
    assert!(matches!(editor.completed, Some(EditorEvent::Exit)));
    assert!(!editor.saving && editor.save_dialog.is_none());
}

#[test]
fn responsive_editor_keeps_the_actual_image_visible_at_every_scale() {
    for width in [600., 1050.] {
        for step in 10..=20 {
            let scale = step as f32 / 10.;
            let (ctx, mut editor, image) = fixture(scale);
            let before = editor.effective();
            let size = vec2(width / scale, 580. / scale);
            let out = settle(&ctx, &mut editor, size);
            let visible = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == image.id() => {
                        Some(mesh.calc_bounds().intersect(shape.clip_rect))
                    }
                    _ => None,
                })
                .expect("The editor must paint its actual image");
            assert!(
                visible.width() >= 48. && visible.height() >= 64.,
                "No usable image preview at{width}/{scale}: {visible:?}"
            );
            assert!(ctx.content_rect().expand(0.5).contains_rect(visible));
            assert_eq!(editor.effective(), before);
        }
    }
}

#[test]
fn responsive_editor_guarded_dialog_actions_and_titles_fit_the_owner() {
    for width in [600., 1050.] {
        for scale in [1., 1.5, 2.] {
            for format in std::iter::once(None).chain(ExportFormat::ALL.into_iter().map(Some)) {
                let save = format.is_some();
                let (ctx, mut editor, _image) = fixture(scale);
                let before = editor.effective();
                let size = vec2(width / scale, 580. / scale);
                if save {
                    editor.open_save();
                    let dialog = editor.save_dialog.as_mut().unwrap();
                    dialog.format = format.unwrap();
                    dialog.path = PathBuf::from(&dialog.path)
                        .with_extension(dialog.format.extension())
                        .to_string_lossy()
                        .into_owned();
                    editor.error = "The chosen destination already exists. Choose a new filename; the original and current edits are retained.".repeat(4);
                } else {
                    editor.request_leave(EditorEvent::Quit);
                }
                let out = settle(&ctx, &mut editor, size);
                if save {
                    let error = active_nodes(&out)
                        .find(|n| n.value() == Some(editor.error.as_str()))
                        .expect("The save dialog must expose the complete failure message");
                    let b = error.bounds().unwrap();
                    let action = button(&out, "EXPORT COPY").bounds().unwrap();
                    assert!(
                        b.x0 >= 0.
                            && b.y0 >= 0.
                            && b.x1 <= f64::from(size.x) + 1.
                            && b.y1 <= action.y0,
                        "Save error is not immediately visible above actions at{width}/{scale}/{format:?}: {b:?}"
                    );
                    assert_eq!(error.live(), Some(egui::accesskit::Live::Polite));
                    let error_rect = Rect::from_min_max(
                        pos2(b.x0 as f32, b.y0 as f32),
                        pos2(b.x1 as f32, b.y1 as f32),
                    );
                    assert!(
                        out.shapes.iter().any(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == editor.error => {
                                let painted = t.visual_bounding_rect();
                                error_rect.expand(1.).contains_rect(painted)
                                    && s.clip_rect.expand(0.5).contains_rect(painted)
                            }
                            _ => false,
                        }),
                        "The active dialog failure message is clipped"
                    );
                    if matches!(format, Some(ExportFormat::Jpeg | ExportFormat::Bmp)) {
                        let matte = active_nodes(&out)
                            .find(|n| {
                                n.role() == egui::accesskit::Role::ColorWell
                                    && n.label() == Some("TRANSPARENCY MATTE")
                            })
                            .expect("The matte color well needs a purpose name");
                        assert_eq!(matte.value(), Some("#FFFFFF"));
                        assert!(
                            matte.is_read_only() && !matte.is_disabled(),
                            "The reported matte RGB value must be read-only while its picker stays enabled"
                        );
                    }
                }
                for (_, node) in &out.platform_output.accesskit_update.as_ref().unwrap().nodes {
                    if matches!(
                        node.role(),
                        egui::accesskit::Role::Button
                            | egui::accesskit::Role::TextInput
                            | egui::accesskit::Role::ComboBox
                            | egui::accesskit::Role::CheckBox
                            | egui::accesskit::Role::Slider
                    ) {
                        let b = node.bounds().unwrap();
                        assert!(
                            b.x0 >= -1. && b.x1 <= f64::from(size.x) + 1.,
                            "Dialog control {:?} clips horizontally at{width}/{scale}/{format:?}: {b:?}",
                            node.label()
                        );
                    }
                }
                let title = if save {
                    "SAVE A COPY · ORIGINAL PROTECTED"
                } else {
                    "UNSAVED EDITS"
                };
                let actions: &[&str] = if save {
                    &["EXPORT COPY", "CANCEL"]
                } else {
                    &["SAVE A COPY", "DISCARD", "CANCEL"]
                };
                for &label in actions {
                    let b = button(&out, label).bounds().unwrap();
                    assert!(
                        b.x0 >= 0.
                            && b.y0 >= 0.
                            && b.x1 <= f64::from(size.x) + 1.
                            && b.y1 <= f64::from(size.y) + 1.,
                        "Dialog {label} out of owner at{width}/{scale}/save{save}: {b:?}"
                    );
                }
                for label in actions.iter().copied().chain([title]) {
                    let (clip, text) = out
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == label => {
                                Some((s.clip_rect, t))
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("Missing dialog text {label}"));
                    let painted = text.visual_bounding_rect();
                    assert!(
                        clip.expand(0.5).contains_rect(painted)
                            && ctx.content_rect().expand(0.5).contains_rect(painted),
                        "Dialog {label} text clipped at{width}/{scale}/save{save}: {painted:?}"
                    );
                }
                if !save {
                    let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                    let focused = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
                    assert_eq!(focused.1.label(), Some("CANCEL"));
                    frame(
                        &ctx,
                        &mut editor,
                        size,
                        vec![egui::Event::Key {
                            key: Key::Enter,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        }],
                    );
                    assert!(!editor.confirm_leave && editor.leave.is_none());
                }
                assert_eq!(editor.effective(), before);
                assert!(editor.completed.is_none() && !editor.saving);
            }
        }
    }
}

fn click_button(
    ctx: &egui::Context,
    editor: &mut EditorScreen,
    size: egui::Vec2,
    out: &egui::FullOutput,
    label: &str,
) -> egui::FullOutput {
    click_button_with_event(ctx, editor, size, out, label).0
}

fn click_button_with_event(
    ctx: &egui::Context,
    editor: &mut EditorScreen,
    size: egui::Vec2,
    out: &egui::FullOutput,
    label: &str,
) -> (egui::FullOutput, Option<EditorEvent>) {
    let b = button(out, label).bounds().unwrap();
    let pos = pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
    let mut event = None;
    for pressed in [true, false] {
        let (_, fired) = frame_with_event(
            ctx,
            editor,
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
        event = fired.or(event);
    }
    (settle(ctx, editor, size), event)
}

#[test]
fn only_ctrl_s_opens_save_a_copy_in_editor() {
    let (ctx, mut editor, _image) = fixture(1.);
    let size = vec2(900., 600.);
    settle(&ctx, &mut editor, size);
    for modifiers in [
        egui::Modifiers::ALT,
        egui::Modifiers::SHIFT,
        egui::Modifiers::NONE,
        egui::Modifiers::CTRL,
    ] {
        let event = |pressed| egui::Event::Key {
            key: Key::S,
            physical_key: Some(Key::S),
            pressed,
            repeat: false,
            modifiers,
        };
        frame(&ctx, &mut editor, size, vec![event(true), event(false)]);
        assert_eq!(
            editor.save_dialog.is_some(),
            modifiers == egui::Modifiers::CTRL
        );
    }
    let destination = &editor.save_dialog.as_ref().unwrap().path;
    assert_ne!(std::path::Path::new(destination), editor.source_path);
}

#[test]
fn responsive_editor_compact_tools_open_all_tabs_and_escape_returns_to_the_image() {
    for scale in [1., 1.5, 2.] {
        let (ctx, mut editor, _image) = fixture(scale);
        let size = vec2(600. / scale, 580. / scale);
        let before = editor.effective();
        let out = settle(&ctx, &mut editor, size);
        let out = click_button(&ctx, &mut editor, size, &out, "MORE");
        let mut out = click_button(&ctx, &mut editor, size, &out, "EDIT TOOLS…");
        assert!(editor.compact_tools_open);
        for label in ["ADJUST", "FILTERS", "MARKUP", "HISTORY", "TRANSFORM"] {
            out = click_button(&ctx, &mut editor, size, &out, label);
            let bounds = ctx
                .memory(|m| m.area_rect(egui::Id::new("editor-compact-tools")))
                .unwrap();
            assert!(
                ctx.content_rect().expand(1.).contains_rect(bounds),
                "Tool window exceeds owner at{scale}/{label}: {bounds:?}"
            );
            for (_, node) in &out.platform_output.accesskit_update.as_ref().unwrap().nodes {
                if matches!(
                    node.role(),
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::SpinButton
                        | egui::accesskit::Role::Slider
                        | egui::accesskit::Role::CheckBox
                        | egui::accesskit::Role::ComboBox
                ) {
                    let b = node.bounds().unwrap();
                    assert!(
                        b.x0 >= -1. && b.x1 <= f64::from(size.x) + 1.,
                        "Tool {:?} exceeds owner at{scale}/{label}: {b:?}",
                        node.label()
                    );
                }
            }
        }
        assert_eq!(editor.effective(), before);
        if scale == 1. {
            click_button(&ctx, &mut editor, size, &out, "ROTATE RIGHT");
            assert_eq!(editor.effective().geometry.len(), before.geometry.len() + 1);
        }
        let retained = editor.effective();
        frame(
            &ctx,
            &mut editor,
            size,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(!editor.compact_tools_open && !editor.confirm_leave && editor.leave.is_none());
        assert_eq!(editor.effective(), retained);
    }
}

#[test]
fn responsive_editor_running_export_cancel_is_visible_and_retains_the_close_guard() {
    for scale in [1., 1.5, 2.] {
        let (ctx, mut editor, _image) = fixture(scale);
        let size = vec2(600. / scale, 580. / scale);
        let before = editor.effective();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (cancelled_tx, cancelled_rx) = std::sync::mpsc::channel();
        editor.worker = EditWorker::controlled(ctx.clone(), move |job, cancel| {
            assert!(matches!(job, Job::Export { .. }));
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(6)).unwrap();
            cancelled_tx.send(cancel()).unwrap();
            Err("Controlled export cancelled; edits retained".into())
        });
        editor.open_save();
        let out = settle(&ctx, &mut editor, size);
        click_button(&ctx, &mut editor, size, &out, "EXPORT COPY");
        entered_rx.recv_timeout(Duration::from_secs(6)).unwrap();
        assert!(editor.saving && editor.save_dialog.is_some());
        editor.request_leave(EditorEvent::Quit);
        let out = settle(&ctx, &mut editor, size);
        let b = button(&out, "CANCEL EXPORT").bounds().unwrap();
        // Release the deliberately stalled worker before any assertion can panic.
        let visible = b.x0 >= 0.
            && b.y0 >= 0.
            && b.x1 <= f64::from(size.x) + 1.
            && b.y1 <= f64::from(size.y) + 1.;
        click_button(&ctx, &mut editor, size, &out, "CANCEL EXPORT");
        release_tx.send(()).unwrap();
        assert!(
            cancelled_rx.recv_timeout(Duration::from_secs(6)).unwrap(),
            "Active export Cancel was not invoked at{scale}: bounds={b:?}, visible={visible}"
        );
        assert!(
            visible,
            "Active export Cancel exceeds owner at{scale}: {b:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(6);
        while editor.saving {
            assert!(Instant::now() < deadline);
            settle(&ctx, &mut editor, size);
            std::thread::yield_now();
        }
        assert!(editor.confirm_leave && editor.leave.is_some() && editor.completed.is_none());
        let out = settle(&ctx, &mut editor, size);
        let out = click_button(&ctx, &mut editor, size, &out, "CANCEL");
        click_button(&ctx, &mut editor, size, &out, "CANCEL");
        assert!(!editor.confirm_leave && editor.leave.is_none() && !editor.worker.stopping());
        assert_eq!(editor.effective(), before);
    }
}

#[test]
fn responsive_editor_markup_color_has_a_meaningful_accessible_name() {
    for scale in [1., 1.5, 2.] {
        let (ctx, mut editor, _image) = fixture(scale);
        let size = vec2(600. / scale, 580. / scale);
        let before = editor.effective();
        editor.compact_tools_open = true;
        editor.tab = Tab::Markup;
        let out = settle(&ctx, &mut editor, size);
        let color = active_nodes(&out)
            .find(|n| {
                n.role() == egui::accesskit::Role::ColorWell
                    && n.label() == Some("ANNOTATION COLOR")
            })
            .expect("The annotation color well needs a purpose name");
        assert_eq!(color.value(), Some("#FF3B30"));
        assert!(
            color.is_read_only() && !color.is_disabled(),
            "The reported annotation RGB value must be read-only while its picker stays enabled"
        );
        let color_id = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("ANNOTATION COLOR"))
            .unwrap()
            .0;
        frame(
            &ctx,
            &mut editor,
            size,
            vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_node: color_id,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    data: None,
                },
            )],
        );
        let out = settle(&ctx, &mut editor, size);
        let color = active_nodes(&out)
            .find(|n| n.label() == Some("ANNOTATION COLOR"))
            .unwrap();
        let b = color.bounds().unwrap();
        let pos = pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut editor,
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
        settle(&ctx, &mut editor, size);
        assert!(
            egui::Popup::is_any_open(&ctx),
            "Read-only value must retain the working color picker"
        );
        frame(
            &ctx,
            &mut editor,
            size,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        settle(&ctx, &mut editor, size);
        assert!(
            !egui::Popup::is_any_open(&ctx) && editor.compact_tools_open && !editor.confirm_leave
        );
        assert_eq!(editor.effective(), before);
    }
}

#[test]
fn responsive_editor_tab_reaches_scrolled_tools_with_focus_visible_and_recipe_retained() {
    for (width, scale) in [(1050., 1.), (600., 1.), (600., 1.5), (600., 2.)] {
        for (tab, label, target) in [
            (Tab::Geometry, "TRANSFORM", "APPLY RESIZE"),
            (Tab::Adjust, "ADJUST", "APPLY ADJUSTMENTS"),
            (Tab::Filters, "FILTERS", "APPLY FILTER"),
            (Tab::Markup, "MARKUP", "CLEAR MARKUP"),
        ] {
            let (ctx, mut editor, _image) = fixture(scale);
            let size = vec2(width / scale, 580. / scale);
            editor.compact_tools_open = true;
            editor.tab = tab;
            editor.crop_enabled = tab == Tab::Geometry;
            let (label, target) = if size.x >= 700. {
                match tab {
                    Tab::Geometry => ("Crop", "Apply straighten"),
                    Tab::Adjust => ("Adjust", "Reset adjustments"),
                    Tab::Filters => ("Filters", "Dramatic"),
                    Tab::Markup => ("Draw", "Clear"),
                    _ => unreachable!(),
                }
            } else {
                (label, target)
            };
            let before = editor.effective();
            let out = settle(&ctx, &mut editor, size);
            let id = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(label))
                .unwrap()
                .0;
            frame(
                &ctx,
                &mut editor,
                size,
                vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Focus,
                        target_node: id,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        data: None,
                    },
                )],
            );
            let mut reached = false;
            let mut visited = Vec::new();
            for _ in 0..64 {
                for pressed in [true, false] {
                    frame(
                        &ctx,
                        &mut editor,
                        size,
                        vec![egui::Event::Key {
                            key: Key::Tab,
                            physical_key: Some(Key::Tab),
                            pressed,
                            repeat: false,
                            modifiers: Default::default(),
                        }],
                    );
                }
                let out = settle(&ctx, &mut editor, size);
                let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                let Some((_, focused)) = tree.nodes.iter().find(|(id, _)| *id == tree.focus) else {
                    continue;
                };
                visited.push(focused.label().unwrap_or_default().to_owned());
                if matches!(
                    focused.role(),
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::ColorWell
                        | egui::accesskit::Role::Slider
                        | egui::accesskit::Role::SpinButton
                        | egui::accesskit::Role::TextInput
                        | egui::accesskit::Role::ComboBox
                        | egui::accesskit::Role::CheckBox
                ) {
                    let b = focused.bounds().unwrap();
                    assert!(
                        b.x0 >= -1.
                            && b.y0 >= -1.
                            && b.x1 <= f64::from(size.x) + 1.
                            && b.y1 <= f64::from(size.y) + 1.,
                        "Focused tool {:?} is outside owner at{width}/{scale}: {b:?}",
                        focused.label()
                    );
                }
                if focused.label() == Some(target) {
                    let b = focused.bounds().unwrap();
                    assert!(
                        b.y0 >= 0. && b.y1 <= f64::from(size.y) + 1.,
                        "Keyboard focus on {target} is offscreen at{width}/{scale}: {b:?}"
                    );
                    assert!(
                        out.shapes.iter().any(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.text() == target => s
                                .clip_rect
                                .expand(0.5)
                                .contains_rect(t.visual_bounding_rect()),
                            _ => false,
                        }),
                        "Focused {target} is clipped behind its tool scroll body at{width}/{scale}"
                    );
                    reached = true;
                    break;
                }
            }
            assert!(
                reached,
                "Tab never reached {target} at{width}/{scale}: {visited:?}"
            );
            assert_eq!(editor.effective(), before);
        }
    }
}

#[test]
fn legacy_editor_dock_keeps_five_tabs_safe_save_and_actual_pixels_inside_owner() {
    for size in [vec2(748., 586.), vec2(1050., 580.), vec2(748., 430.)] {
        let (ctx, mut editor, image) = fixture(1.);
        let before = editor.effective();
        let out = settle(&ctx, &mut editor, size);
        for label in [
            "Close editor",
            "Swap crop orientation",
            "Crop",
            "Adjust",
            "Filters",
            "Draw",
            "Erase",
            "Save a copy",
            "Save As…",
            "Overwrite…",
            "Revert",
        ] {
            let b = button(&out, label).bounds().unwrap();
            assert!(
                b.x0 >= f64::from(size.x - 320.) - 1. && b.x1 <= f64::from(size.x) + 1.,
                "Dock control {label} outside panel at{size:?}: {b:?}"
            );
            assert!(
                b.y0 >= 0. && b.y1 <= f64::from(size.y) + 1.,
                "Dock control {label} vertically clipped at{size:?}: {b:?}"
            );
        }
        for label in ["Undo edit", "Redo edit", "Rotate clockwise", "Close editor"] {
            let bounds = button(&out, label).bounds().unwrap();
            assert!(
                (bounds.width() - 32.).abs() <= 1. && (bounds.height() - 32.).abs() <= 1.,
                "Pinned ActionButton must stay32 by32 without intrinsic font growth: {label} {bounds:?}"
            );
        }
        let metrics: Vec<_> = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, n)| {
                matches!(
                    n.label().or(n.value()),
                    Some("EDIT" | "Close editor" | "Undo edit" | "Before" | "Crop")
                )
            })
            .map(|(_, n)| (n.label().or(n.value()).unwrap(), n.bounds()))
            .collect();
        let crop_tab = button(&out, "Crop").bounds().unwrap();
        assert!(
            (crop_tab.y0 - 96.).abs() <= 1. && (crop_tab.height() - 28.).abs() <= 1.,
            "14-pt top margin, 32-pt heading, 10-pt gap, 32-pt history, 8-pt gap must place the 28-pt icon+label tab strip at 96: {crop_tab:?}; {metrics:?}"
        );
        let painted = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if m.texture_id == image.id() => {
                    Some(m.calc_bounds().intersect(s.clip_rect))
                }
                _ => None,
            })
            .expect("the actual edited texture must remain visible");
        assert!(
            painted.right() <= size.x - 320. + 1.
                && painted.width() >= 64.
                && painted.height() >= 64.
        );
        assert_eq!(editor.effective(), before);
        assert!(
            editor.model_input().is_some(),
            "an untouched visible full-image crop is not a pending edit"
        );
        let footer = button(&out, "Revert").bounds().unwrap();
        assert!(
            (footer.y1 - f64::from(size.y - 12.)).abs() <= 1.,
            "Footer is not bottom-aligned: {footer:?}"
        );
        let (_, event) = click_button_with_event(&ctx, &mut editor, size, &out, "Save As…");
        assert!(matches!(
            event,
            Some(EditorEvent::ChooseExportFile { resize: None })
        ));
        assert!(editor.save_dialog.is_none() && !editor.saving);
        assert_eq!(editor.effective(), before);
    }
}

#[test]
fn resize_copy_review_chooses_a_size_without_editing_the_retained_recipe() {
    let size = vec2(1050., 586.);
    let (ctx, mut editor, _) = fixture(1.);
    let recipe = editor.effective();
    let expected = recipe
        .output_size(editor.source.as_ref().unwrap().size())
        .unwrap();
    editor.queue_native_export(ExportCommand::Resize);
    for _ in 0..3 {
        frame(&ctx, &mut editor, size, vec![]);
    }
    let out = frame(&ctx, &mut editor, size, vec![]);
    let (_, event) = click_button_with_event(&ctx, &mut editor, size, &out, "Choose destination");
    assert!(
        matches!(event, Some(EditorEvent::ChooseExportFile { resize: Some(actual) }) if actual == expected)
    );
    assert!(editor.resize_dialog.is_none() && !editor.saving);
    assert_eq!(editor.effective(), recipe);
}

#[test]
fn legacy_crop_orientation_swap_requires_apply_and_never_edits_source_pixels() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.history = History::default();
    editor.draft = Adjustments::default();
    let source = Arc::get_mut(editor.source.as_mut().unwrap()).unwrap();
    source.pixels = image::RgbaImage::from_pixel(400, 600, image::Rgba([25, 80, 150, 255]));
    let original = source.pixels.clone();
    editor.crop_aspect = 6;
    editor.fit_selected_crop();
    let size = vec2(748., 586.);
    let out = settle(&ctx, &mut editor, size);
    let pending_before = editor.effective();
    assert!(editor.crop_enabled && editor.model_input().is_none());
    let out = click_button(&ctx, &mut editor, size, &out, "Swap crop orientation");
    let [_, _, width, height] = editor.crop_pixels();
    assert!((width as f32 / height as f32 - 16. / 9.).abs() < 0.01);
    assert_eq!(
        editor.effective(),
        pending_before,
        "a crop preview is not a committed recipe"
    );
    let out = click_button(&ctx, &mut editor, size, &out, "Save a copy");
    assert!(
        editor.save_dialog.is_none() && !editor.saving,
        "a pending crop cannot be silently omitted from a saved copy"
    );
    assert!(editor.error.contains("pending crop"));
    click_button(&ctx, &mut editor, size, &out, "Apply crop");
    assert!(!editor.crop_enabled && editor.model_input().is_some());
    let output = editor.effective().output_size([400, 600]).unwrap();
    assert!((output[0] as f32 / output[1] as f32 - 16. / 9.).abs() < 0.01);
    assert_eq!(editor.source.as_ref().unwrap().pixels, original);
}

#[test]
fn pending_crop_only_close_requires_a_decision_and_escape_retains_the_rectangle() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.history = History::default();
    editor.draft = Adjustments::default();
    editor.crop_enabled = true;
    editor.crop = [0., 0., 0.5, 1.];
    let crop = editor.crop;
    let recipe = editor.effective();
    editor.request_leave(EditorEvent::Exit);
    assert!(editor.confirm_leave && editor.completed.is_none());
    let size = vec2(748., 586.);
    settle(&ctx, &mut editor, size);
    frame(
        &ctx,
        &mut editor,
        size,
        vec![egui::Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
    );
    assert!(!editor.confirm_leave && editor.completed.is_none() && editor.leave.is_none());
    assert!(editor.crop_enabled && editor.dirty());
    assert_eq!(editor.crop, crop);
    assert_eq!(editor.effective(), recipe);
}

#[test]
fn legacy_filter_grid_commits_one_undo_step_and_preserves_the_source() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.history = History::default();
    editor.draft = Adjustments::default();
    editor.tab = Tab::Filters;
    let source = editor.source.as_ref().unwrap().pixels.clone();
    let size = vec2(748., 586.);
    let out = settle(&ctx, &mut editor, size);
    let original = button(&out, "Original").bounds().unwrap();
    let clean = button(&out, "Clean").bounds().unwrap();
    let warm = button(&out, "Warm").bounds().unwrap();
    let cool = button(&out, "Cool").bounds().unwrap();
    assert!(
        (original.y0 - clean.y0).abs() < 1.
            && (clean.y0 - warm.y0).abs() < 1.
            && clean.x0 > original.x1
            && warm.x0 > clean.x1,
        "VSCO filter grid must place 3 columns on row 1: {original:?} {clean:?} {warm:?}"
    );
    assert!(
        cool.y0 > original.y1 && (cool.x0 - original.x0).abs() < 1.,
        "4th preset (Cool) must start row 2 col 1: {original:?} {cool:?}"
    );
    click_button(&ctx, &mut editor, size, &out, "Clean");
    assert_eq!(editor.effective().adjustments.filter, TonalFilter::Clean);
    assert!(editor.history.can_undo() && editor.dirty());
    editor.undo();
    assert_eq!(editor.effective().adjustments.filter, TonalFilter::None);
    assert!(!editor.history.can_undo());
    assert_eq!(editor.source.as_ref().unwrap().pixels, source);
}

#[test]
fn legacy_adjacent_navigation_requires_a_decision_and_only_reuses_the_tool() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.tab = Tab::Markup;
    let source = editor.source_path.clone();
    let next = source.with_file_name("owned-adjacent.png");
    editor.request_navigation(next.clone());
    assert!(editor.confirm_leave && editor.completed.is_none());
    assert!(matches!(&editor.leave, Some(EditorEvent::Navigate(path)) if path == &next));
    assert_eq!(editor.source_path, source);
    // A new file must get a fresh immutable snapshot/history, including if its
    // asynchronous load subsequently reports a missing-file error.
    let reopened = editor.reopen_for_navigation(&ctx, next.clone(), Default::default());
    assert!(reopened.tab == Tab::Markup && reopened.loading);
    assert_eq!(reopened.source_path, next);
    assert_eq!(reopened.effective(), Recipe::default());
    assert!(!reopened.dirty() && reopened.source.is_none());
}

#[test]
fn draw_dock_vector_icon_bar_and_color_swatches_select_all_tools_and_colors() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.tab = Tab::Markup;
    let size = vec2(900., 620.);
    let mut out = settle(&ctx, &mut editor, size);

    for (label, expected_tool, expected_eraser) in [
        ("Pencil", MarkupTool::Pencil, false),
        ("Highlighter", MarkupTool::Highlighter, false),
        ("Line", MarkupTool::Line, false),
        ("Arrow", MarkupTool::Arrow, false),
        ("Eraser", MarkupTool::Arrow, true),
        ("Pen", MarkupTool::Pen, false),
    ] {
        out = click_button(&ctx, &mut editor, size, &out, label);
        assert_eq!(editor.tool, expected_tool);
        assert_eq!(editor.eraser, expected_eraser);
        assert_eq!(
            button(&out, label).toggled(),
            Some(egui::accesskit::Toggled::True),
            "{label} icon button must expose toggled=True when active"
        );
    }

    for (name, rgb) in super::markup_dock::MARKUP_COLORS {
        let swatch_label = format!("{name} color");
        out = click_button(&ctx, &mut editor, size, &out, &swatch_label);
        assert_eq!(editor.color, rgb);
        assert_eq!(
            button(&out, &swatch_label).toggled(),
            Some(egui::accesskit::Toggled::True),
            "{swatch_label} swatch must expose toggled=True when selected"
        );
    }
}

#[test]
fn vsco_filter_thumbnails_strength_fade_and_grain_controls_round_trip_cleanly() {
    let (ctx, mut editor, _image) = fixture(1.);
    editor.history = History::default();
    editor.draft = Adjustments::default();
    let source = Arc::get_mut(editor.source.as_mut().unwrap()).unwrap();
    source.pixels = image::RgbaImage::from_fn(48, 32, |x, y| {
        image::Rgba([(x * 5) as u8, (y * 7) as u8, 140, 255])
    });
    editor.tab = Tab::Filters;
    let size = vec2(960., 680.);
    let out = settle(&ctx, &mut editor, size);

    // Wait briefly for the async worker thread to deliver all 16 108x80 filter thumbnails.
    let deadline = Instant::now() + Duration::from_secs(3);
    while editor.filter_thumbnail(15).is_none() {
        assert!(
            Instant::now() < deadline,
            "Background worker must generate all 16 filter thumbnails asynchronously"
        );
        editor.poll(&ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
    for idx in 0..TonalFilter::ALL.len() {
        let tex = editor.filter_thumbnail(idx).expect("cached filter thumb");
        assert_eq!(tex.size(), [108, 80]);
    }

    // Strength slider is hidden on Original and appears when a tonal preset is selected.
    assert!(
        !active_nodes(&out)
            .any(|n| n.role() == egui::accesskit::Role::Slider
                && n.label() == Some("Filter strength"))
    );
    let out = click_button(&ctx, &mut editor, size, &out, "Warm");
    assert_eq!(editor.draft.filter, TonalFilter::Warm);
    assert!(
        active_nodes(&out)
            .any(|n| n.role() == egui::accesskit::Role::Slider
                && n.label() == Some("Filter strength"))
    );

    // Switch to Adjust and verify Fade and Grain sliders exist under FINISH and reset cleanly.
    let out = click_button(&ctx, &mut editor, size, &out, "Adjust");
    for slider_name in [
        "Exposure",
        "Fade",
        "Grain",
        "Sharpness",
        "Clarity",
        "Vignette",
    ] {
        assert!(
            active_nodes(&out).any(
                |n| n.role() == egui::accesskit::Role::Slider && n.label() == Some(slider_name)
            ),
            "Missing Adjust hairline slider {slider_name}"
        );
    }
    editor.draft.fade = 35.0;
    editor.draft.grain = 40.0;
    editor.draft.filter_strength = 65.0;
    let out = settle(&ctx, &mut editor, size);
    click_button(&ctx, &mut editor, size, &out, "Reset adjustments");
    assert_eq!(editor.draft.fade, 0.0);
    assert_eq!(editor.draft.grain, 0.0);
    // Active filter and strength are preserved across Reset adjustments.
    assert_eq!(editor.draft.filter, TonalFilter::Warm);
    assert_eq!(editor.draft.filter_strength, 65.0);
}
