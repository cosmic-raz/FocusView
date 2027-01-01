use super::*;
fn viewer() -> (Viewer, egui::Context) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    (
        Viewer::new(&cc, None, crate::performance::Trace::default()),
        ctx,
    )
}
fn frame(viewer: &mut Viewer, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
    frame_at(viewer, ctx, events, 2600., 1.)
}
fn frame_at(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    width: f32,
    scale: f32,
) -> egui::FullOutput {
    frame_in(viewer, ctx, events, vec2(width, 800.), scale)
}

#[test]
fn failed_video_pane_names_the_file_and_decoder_error() {
    let (mut viewer, ctx) = viewer();
    viewer
        .nav
        .replace_folder(vec!["corrupt.mp4".into()], Some(0));
    viewer.panes[0].message = "VIDEO ERROR: Windows video decoder failed · F5 TO RETRY".into();
    let out = frame(&mut viewer, &ctx, vec![]);
    let name = nodes(&out)
        .find_map(|node| {
            node.label()
                .filter(|label| label.starts_with("LEFT image pane"))
        })
        .expect("accessible viewer pane");
    assert!(name.contains("corrupt.mp4") && name.contains("Windows video decoder failed"));
}
fn frame_in(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    size: egui::Vec2,
    scale: f32,
) -> egui::FullOutput {
    ctx.set_pixels_per_point(scale);
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            viewer.input(ui.ctx());
            viewer.top_bar(ui);
            viewer.filmstrip_panel(ui);
            viewer.stage(ui);
            crate::ui_chrome::reveal_toolbar(ui.ctx());
            viewer.bottom_bar(ui);
        },
    );
    output.textures_delta.clear();
    output
}
fn click_more(viewer: &mut Viewer, ctx: &egui::Context) -> egui::FullOutput {
    for _ in 0..3 {
        frame(viewer, ctx, vec![]);
    }
    let out = frame(viewer, ctx, vec![]);
    let b = nodes(&out)
        .find(|n| n.label() == Some("MORE"))
        .unwrap()
        .bounds()
        .unwrap();
    let pos = pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
    for pressed in [true, false] {
        frame(
            viewer,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    for _ in 0..3 {
        frame(viewer, ctx, vec![]);
    }
    frame(viewer, ctx, vec![])
}
fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        },
    ]
}
fn nodes(output: &egui::FullOutput) -> impl Iterator<Item = &egui::accesskit::Node> {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|(_, n)| n)
}
fn compare(viewer: &mut Viewer) {
    let root = std::env::temp_dir().join("focusview-accessibility-no-files-opened");
    viewer.nav.replace_folder(
        vec![root.join("first.png"), root.join("second.png")],
        Some(0),
    );
    viewer.browser.commit(root, vec![], &viewer.nav.files);
    viewer.nav.compare = true;
    viewer.nav.selected[1] = Some(1);
}
fn file_frame(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 580.))),
            ..Default::default()
        },
        |ui| {
            viewer.input(ui.ctx());
            if viewer.file_dialog.is_some() {
                ui.disable();
            }
            viewer.top_bar(ui);
            viewer.file_dialog_ui(ui.ctx());
        },
    );
    out.textures_delta.clear();
    out
}
fn focused_label(out: &egui::FullOutput, ctx: &egui::Context) -> Option<String> {
    let focused = ctx.memory(|m| m.focused())?;
    out.platform_output
        .accesskit_update
        .as_ref()?
        .nodes
        .iter()
        .find(|(id, _)| id.0 == focused.value())
        .and_then(|(_, n)| n.label())
        .map(str::to_owned)
}
#[test]
fn file_rename_modal_honors_native_set_value_and_keeps_captured_target_and_focus() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    let source = viewer.nav.files[0].clone();
    viewer.file_dialog = Some(file_ui::Dialog::Rename {
        source: source.clone(),
        name: "first.png".into(),
        expected: None,
        focus: true,
    });
    file_frame(&mut viewer, &ctx, vec![]);
    let out = file_frame(&mut viewer, &ctx, vec![]);
    let dialog = nodes(&out)
        .find(|n| n.role() == egui::accesskit::Role::Dialog)
        .unwrap();
    assert_eq!(dialog.label(), Some("RENAME"));
    assert!(dialog.is_modal());
    assert_eq!(focused_label(&out, &ctx).as_deref(), Some("NEW FILENAME"));
    assert!(
        nodes(&out)
            .find(|n| n.label() == Some("Close"))
            .unwrap()
            .is_disabled()
    );
    let value = "renamed বাংলা & [r1].png";
    let out = file_frame(
        &mut viewer,
        &ctx,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_node: egui::accesskit::NodeId(egui::Id::new("file-new-name").value()),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: Some(egui::accesskit::ActionData::Value(value.into())),
            },
        )],
    );
    assert_eq!(
        nodes(&out)
            .find(|n| n.label() == Some("NEW FILENAME"))
            .unwrap()
            .value(),
        Some(value)
    );
    viewer.nav.selected[0] = Some(1);
    match viewer.file_dialog.as_ref().unwrap() {
        file_ui::Dialog::Rename {
            source: captured,
            name,
            ..
        } => {
            assert_eq!(captured, &source);
            assert_eq!(name, value);
        }
        _ => panic!("rename lost"),
    }
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        for _ in 0..12 {
            let out = file_frame(&mut viewer, &ctx, key(Key::Tab, modifiers, true));
            assert!(
                ["NEW FILENAME", "Cancel", "Confirm"]
                    .contains(&focused_label(&out, &ctx).as_deref().unwrap_or("MISSING"))
            );
            file_frame(&mut viewer, &ctx, key(Key::Tab, modifiers, false));
        }
    }
    file_frame(&mut viewer, &ctx, key(Key::Escape, Modifiers::NONE, true));
    assert!(viewer.file_dialog.is_none());
    assert!(!viewer.file_worker.busy);
    assert_eq!(viewer.nav.selected[0], Some(1));
}
#[test]
fn file_confirmation_cancel_default_and_invalid_name_never_submit_a_file_operation() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.file_dialog = Some(file_ui::Dialog::Recycle {
        source: viewer.nav.files[0].clone(),
        expected: None,
    });
    file_frame(&mut viewer, &ctx, vec![]);
    let out = file_frame(&mut viewer, &ctx, vec![]);
    assert_eq!(focused_label(&out, &ctx).as_deref(), Some("Cancel"));
    file_frame(&mut viewer, &ctx, key(Key::Enter, Modifiers::NONE, true));
    assert!(viewer.file_dialog.is_none());
    assert!(!viewer.file_worker.busy);
    file_frame(&mut viewer, &ctx, key(Key::Enter, Modifiers::NONE, false));
    viewer.file_dialog = Some(file_ui::Dialog::NewFolder {
        directory: viewer.browser.directory.clone().unwrap(),
        name: "../invalid".into(),
        focus: true,
    });
    file_frame(&mut viewer, &ctx, vec![]);
    let out = file_frame(&mut viewer, &ctx, vec![]);
    assert!(
        nodes(&out)
            .find(|n| n.label() == Some("Confirm"))
            .unwrap()
            .is_disabled()
    );
    for _ in 0..8 {
        let out = file_frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::NONE, true));
        assert!(
            ["FOLDER NAME", "Cancel"]
                .contains(&focused_label(&out, &ctx).as_deref().unwrap_or("MISSING"))
        );
        file_frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::NONE, false));
    }
    file_frame(&mut viewer, &ctx, key(Key::Escape, Modifiers::NONE, true));
    assert!(viewer.file_dialog.is_none());
    assert!(!viewer.file_worker.busy);
}
#[test]
fn actual_toolbar_exposes_meaningful_names_shortcuts_disabled_states_and_polite_status() {
    let (mut viewer, ctx) = viewer();
    viewer.global_message = "A meaningful completion status.".into();
    let out = frame(&mut viewer, &ctx, vec![]);
    for hidden in ["Zoom out", "Zoom in", "Actual image size", "Fit to window"] {
        assert!(
            !nodes(&out).any(|n| n.label() == Some(hidden)),
            "closed menu must not expose hidden commands: {hidden}"
        );
    }
    let out = click_more(&mut viewer, &ctx);
    for name in ["Zoom out", "Zoom in", "Actual image size"] {
        let node = nodes(&out)
            .find(|n| n.label() == Some(name))
            .unwrap_or_else(|| panic!("Missing named control: {name}"));
        assert_eq!(node.role(), egui::accesskit::Role::Button);
        assert!(node.is_disabled(), "{name} cannot act without an image");
        assert!(node.keyboard_shortcut().is_some());
        let bounds = node.bounds().unwrap();
        assert!(
            bounds.x1 - bounds.x0 >= 32. && bounds.y1 - bounds.y0 >= 32.,
            "{name}: {bounds:?}"
        );
    }
    assert!(nodes(&out).any(|node| {
        node.label()
            .is_some_and(|label| label.starts_with("Viewer preferences"))
    }));
    assert!(!nodes(&out).any(|node| node.label() == Some("Fit image to window")));
    assert!(!nodes(&out).any(|n| {
        n.role() == egui::accesskit::Role::Button
            && n.label()
                .is_some_and(|s| ["◀", "▶", "−", "+", "1:1"].contains(&s))
    }));
    let status = nodes(&out)
        .find(|n| {
            n.role() == egui::accesskit::Role::Label
                && n.value() == Some("A meaningful completion status.")
        })
        .unwrap();
    assert_eq!(status.live(), Some(egui::accesskit::Live::Polite));
}
#[test]
fn unfocused_wipe_leaves_stage_panning_and_home_end_alone() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.wipe = true;
    let before = viewer.nav.wipe_fraction;
    for button in [Key::ArrowRight, Key::Home, Key::End] {
        frame(&mut viewer, &ctx, key(button, Modifiers::SHIFT, true));
        assert_eq!(viewer.nav.wipe_fraction, before);
        frame(&mut viewer, &ctx, key(button, Modifiers::SHIFT, false));
    }
}
#[test]
fn stage_wipe_divider_captures_pointer_and_plain_arrows() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.toggle_wipe();
    let generations = viewer.nav.generations;
    for _ in 0..3 {
        frame(&mut viewer, &ctx, vec![]);
    }
    let out = frame(&mut viewer, &ctx, vec![]);
    let divider = nodes(&out)
        .find(|node| node.label() == Some("Compare wipe position"))
        .unwrap();
    assert_eq!(divider.role(), egui::accesskit::Role::Slider);
    let rect = divider.bounds().unwrap();
    assert_eq!(rect.x1 - rect.x0, 32.);
    let start = pos2(
        ((rect.x0 + rect.x1) / 2.) as f32,
        ((rect.y0 + rect.y1) / 2.) as f32,
    );
    let stage = viewer.last_stage.unwrap();
    let moved = pos2(stage.left() + stage.width() * 0.35, start.y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut viewer,
        &ctx,
        vec![egui::Event::PointerMoved(start), button(start, true)],
    );
    frame(&mut viewer, &ctx, vec![egui::Event::PointerMoved(moved)]);
    frame(&mut viewer, &ctx, vec![button(moved, false)]);
    assert!((viewer.nav.wipe_fraction - 0.35).abs() < 0.001);
    assert!(ctx.memory(|memory| memory.has_focus(crate::ui_accessibility::wipe_divider_id())));
    frame(
        &mut viewer,
        &ctx,
        key(Key::ArrowRight, Modifiers::NONE, true),
    );
    assert!((viewer.nav.wipe_fraction - 0.37).abs() < 0.001);
    let start = pos2(stage.left() + stage.width() * 0.37, start.y);
    let destination = pos2(stage.left() + stage.width() * 0.62, start.y);
    frame(
        &mut viewer,
        &ctx,
        vec![
            egui::Event::PointerMoved(start),
            button(start, true),
            egui::Event::PointerMoved(destination),
            button(destination, false),
        ],
    );
    assert!((viewer.nav.wipe_fraction - 0.62).abs() < 0.001);
    assert_eq!(viewer.nav.generations, generations);
}

#[test]
fn focused_wipe_slider_owns_plain_arrows_without_requesting_another_image() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.wipe = true;
    let out = click_more(&mut viewer, &ctx);
    let slider = nodes(&out)
        .find(|n| n.label() == Some("Comparison wipe position"))
        .unwrap();
    let bounds = slider.bounds().unwrap();
    let pos = pos2(
        ((bounds.x0 + bounds.x1) / 2.) as f32,
        ((bounds.y0 + bounds.y1) / 2.) as f32,
    );
    for pressed in [true, false] {
        frame(
            &mut viewer,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    let before = viewer.nav.wipe_fraction;
    let generations = viewer.nav.generations;
    frame(
        &mut viewer,
        &ctx,
        key(Key::ArrowRight, Modifiers::NONE, true),
    );
    assert!(
        viewer.nav.wipe_fraction > before,
        "focused slider must respond to Right; before={before}, after={}, focus={:?}, bounds={bounds:?}",
        viewer.nav.wipe_fraction,
        ctx.memory(|m| m.focused())
    );
    assert_eq!(
        viewer.nav.generations, generations,
        "Right must not also navigate the image"
    );
    frame(
        &mut viewer,
        &ctx,
        key(Key::ArrowRight, Modifiers::NONE, false),
    );
    let position = viewer.nav.wipe_fraction;
    frame(&mut viewer, &ctx, key(Key::Home, Modifiers::NONE, true));
    assert_eq!(viewer.nav.wipe_fraction, position);
    assert_eq!(viewer.nav.generations, generations);
}
#[test]
fn pane_tab_focus_activates_identity_and_ctrl_tab_keeps_the_announced_state_consistent() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    frame(&mut viewer, &ctx, vec![]);
    let mut seen = [false; 2];
    for _ in 0..100 {
        let out = frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::NONE, true));
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        if let Some((_, node)) = tree.nodes.iter().find(|(id, _)| *id == tree.focus)
            && let Some(name) = node.label()
        {
            for (index, pane) in [Pane::Primary, Pane::Compare].into_iter().enumerate() {
                if name.starts_with(&format!("{} image pane", pane.name())) {
                    assert_eq!(viewer.nav.active, pane);
                    assert!(name.contains(", active,"));
                    seen[index] = true;
                }
            }
        }
        frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::NONE, false));
        if seen == [true, true] {
            break;
        }
    }
    assert_eq!(
        seen,
        [true, true],
        "Tab must reach both visible comparison panes"
    );
    let before = viewer.nav.active;
    let out = frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::CTRL, true));
    assert_eq!(viewer.nav.active, before.other());
    assert!(nodes(&out).any(|n| n.label().is_some_and(|s| {
        s.starts_with(&format!("{} image pane, active,", before.other().name()))
    })));
    frame(&mut viewer, &ctx, key(Key::Tab, Modifiers::CTRL, false));
    assert_eq!(
        viewer.nav.active,
        before.other(),
        "a retained old pane focus must not undo Ctrl+Tab"
    );
}
#[test]
fn rendered_legacy_filmstrip_exposes_name_position_selection_and_favorite_semantics() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.filmstrip = true;
    viewer
        .preferences
        .favorite_images
        .toggle(viewer.nav.files[1].clone())
        .unwrap();
    let out = frame(&mut viewer, &ctx, vec![]);
    let first = nodes(&out)
        .find(|n| n.label().is_some_and(|s| s.starts_with("first.png, media")))
        .unwrap();
    let second = nodes(&out)
        .find(|n| {
            n.label()
                .is_some_and(|s| s.starts_with("second.png, media"))
        })
        .unwrap();
    assert_eq!(first.toggled(), Some(egui::accesskit::Toggled::True));
    assert!(
        first
            .label()
            .unwrap()
            .contains("media 1 of 2, selected, not a favorite")
    );
    assert_eq!(second.toggled(), Some(egui::accesskit::Toggled::False));
    assert!(
        second
            .label()
            .unwrap()
            .contains("media 2 of 2, not selected, favorite")
    );
    let tile = second.bounds().unwrap();
    assert!(out.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.text() == "\u{e735}"
            && (tile.x0..tile.x1).contains(&f64::from(text.pos.x))
            && (tile.y0..tile.y1).contains(&f64::from(text.pos.y))
    )));

    let toggle = nodes(&out)
        .find(|node| node.label() == Some("Starred images only"))
        .unwrap()
        .bounds()
        .unwrap();
    let pos = pos2(
        (0.5 * (toggle.x0 + toggle.x1)) as f32,
        (0.5 * (toggle.y0 + toggle.y1)) as f32,
    );
    let corner_star = |out: &egui::FullOutput, glyph: &str| {
        out.shapes.iter().any(|shape| {
            matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == glyph
                    && (toggle.x0..toggle.x1).contains(&f64::from(text.pos.x))
                    && (toggle.y0..toggle.y1).contains(&f64::from(text.pos.y))
            )
        })
    };
    assert!(toggle.x0 > tile.x1 && toggle.y0 <= tile.y0 + 8.);
    assert!(corner_star(&out, "\u{e734}"));
    let original = viewer.nav.selected;
    for pressed in [true, false] {
        frame(
            &mut viewer,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    let out = frame(&mut viewer, &ctx, vec![]);
    assert!(viewer.browser.filmstrip_starred_only);
    assert!(corner_star(&out, "\u{e735}"));
    assert_eq!(viewer.nav.selected, original);
    assert!(
        nodes(&out)
            .any(|node| node.label() == Some("second.png, media 1 of 1, not selected, favorite"))
    );
    assert!(!nodes(&out).any(|node| {
        node.label()
            .is_some_and(|label| label.starts_with("first.png, media"))
    }));
}
#[test]
fn actual_selected_control_text_has_aa_contrast_against_its_rendered_background() {
    let (_, ctx) = viewer();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        let _ = ui.selectable_label(true, "Selected control contrast");
    });
    out.textures_delta.clear();
    assert!(
        !out.shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::epaint::Shape::Rect(r) if r.fill == ACCENT)),
        "Selected controls must never use a full-saturation solid orange fill"
    );
    let background = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::epaint::Shape::Rect(r) if r.fill == crate::ui_chrome::ACCENT_SURFACE => {
                Some(r.fill)
            }
            _ => None,
        })
        .unwrap();
    let foreground = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "Selected control contrast" => {
                Some(t.override_text_color.unwrap_or(t.fallback_color))
            }
            _ => None,
        })
        .unwrap();
    let luminance = |color: Color32| {
        let c = color.to_normalized_gamma_f32();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    };
    let (a, b) = (luminance(background), luminance(foreground));
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    assert!(
        ratio >= 4.5,
        "selected text contrast {ratio:.3}: foreground{foreground:?}, background{background:?}"
    );
}
#[test]
fn native_strong_headings_and_pressed_controls_keep_aa_contrast_with_both_system_themes() {
    let (_, ctx) = viewer();
    let luminance = |color: Color32| {
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let c = color.to_normalized_gamma_f32();
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    };
    let contrast = |a: Color32, b: Color32| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    for system_theme in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
        let mut out = ctx.run_ui(
            egui::RawInput {
                system_theme: Some(system_theme),
                ..Default::default()
            },
            |ui| {
                egui::Frame::NONE.fill(PANEL).show(ui, |ui| {
                    ui.strong("ROTATE / FLIP");
                });
            },
        );
        out.textures_delta.clear();
        let text = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "ROTATE / FLIP" => Some(t),
                _ => None,
            })
            .unwrap();
        let section = text.galley.job.sections[0].format.color;
        let foreground = text
            .override_text_color
            .unwrap_or(if section == Color32::PLACEHOLDER {
                text.fallback_color
            } else {
                section
            });
        assert!(
            contrast(foreground, PANEL) >= 4.5,
            "Actual strong text on dark panel failed: theme{system_theme:?},fg{foreground:?},ratio{}",
            contrast(foreground, PANEL)
        );
        let style = ctx.style_of(ctx.theme());
        let active = &style.visuals.widgets.active;
        assert!(
            contrast(active.fg_stroke.color, active.bg_fill) >= 4.5,
            "Pressed control contrast failed for {system_theme:?}"
        );
    }
}

#[test]
fn external_manager_selected_row_text_has_aa_contrast_in_the_real_viewer_theme() {
    let (_, ctx) = viewer();
    let mut panel = crate::external_ui::Panel::new(
        focusview_external_apps::Config {
            apps: vec![focusview_external_apps::App {
                display_name: "Owned selected row contrast".into(),
                executable: r"C:\owned\editor.exe".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        None,
    );
    panel.open_manager(&ctx);
    let mut out = egui::FullOutput::default();
    for _ in 0..4 {
        out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1050., 580.),
                )),
                ..Default::default()
            },
            |ui| {
                let _ = panel.show(ui.ctx(), true);
            },
        );
        out.textures_delta.clear();
    }
    let selected_bg = crate::ui_chrome::ACCENT_SURFACE;
    let text = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t)
                if t.galley.text() == "Owned selected row contrast"
                    && out.shapes.iter().any(|shape| {
                        matches!(
                            &shape.shape,
                            egui::Shape::Rect(r)
                                if r.fill == selected_bg
                                    && r.rect.contains(t.visual_bounding_rect().center())
                        )
                    }) =>
            {
                Some(t)
            }
            _ => None,
        })
        .expect("Actual selected row must render on the elevated industrial selection surface");
    let section = text.galley.job.sections[0].format.color;
    let foreground = text
        .override_text_color
        .unwrap_or(if section == Color32::PLACEHOLDER {
            text.fallback_color
        } else {
            section
        });
    let luminance = |color: Color32| {
        let c = color.to_normalized_gamma_f32();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    };
    let (a, b) = (luminance(foreground), luminance(selected_bg));
    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
    assert!(
        ratio >= 4.5,
        "Actual external selected row text contrast{ratio}: {foreground:?}"
    );
}

#[test]
fn external_source_first_and_scrolled_last_buttons_fit_at_three_scales_in_real_viewer_theme() {
    crate::external_ui::tests::source_buttons_fit(|| {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Viewer::set_theme(&ctx);
        ctx
    });
}
#[test]
fn native_semantic_clipboard_events_stay_with_the_focused_text_field_and_cannot_replay_after_focus_changes()
 {
    let (mut viewer, ctx) = viewer();
    let id = egui::Id::new("native-clipboard-text-owner");
    let mut text = "Synthetic note".to_string();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        ui.add(egui::TextEdit::singleline(&mut text).id(id))
            .request_focus();
    });
    out.textures_delta.clear();
    viewer.global_message = "Text input owns clipboard shortcuts".into();
    for event in [
        egui::Event::Copy,
        egui::Event::Cut,
        egui::Event::Paste("owned pasted text".into()),
    ] {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::ModifiersChanged(Modifiers::CTRL), event],
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                ui.add(egui::TextEdit::singleline(&mut text).id(id));
            },
        );
        out.textures_delta.clear();
        assert_eq!(viewer.global_message, "Text input owns clipboard shortcuts");
        assert!(!viewer.file_worker.busy);
    }
    assert!(
        text.contains("owned pasted text"),
        "the semantic paste must reach the text field"
    );
    ctx.memory_mut(|m| m.surrender_focus(id));
    let mut out = ctx.run_ui(
        egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(Modifiers::NONE),
                egui::Event::Key {
                    key: Key::V,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ui| viewer.input(ui.ctx()),
    );
    out.textures_delta.clear();
    assert_eq!(viewer.global_message, "Text input owns clipboard shortcuts");
    assert!(!viewer.file_worker.busy);
}

#[test]
fn read_only_settings_indicator_keeps_window_actions_visible_at_narrow_scaled_widths() {
    for scale in [1., 1.5, 2.] {
        let (mut viewer, ctx) = viewer();
        compare(&mut viewer);
        viewer.settings_error =
            Some("A settings-worker failure preserved the existing profile.".into());
        frame_in(&mut viewer, &ctx, vec![], vec2(600., 400.), scale);
        let out = frame_in(&mut viewer, &ctx, vec![], vec2(600., 400.), scale);
        for name in ["Minimize", "Maximize", "Close"] {
            let node = nodes(&out).find(|n| n.label() == Some(name)).unwrap();
            let bounds = node.bounds().unwrap();
            assert!(
                bounds.x0 >= 0. && bounds.x1 <= 600.5 && bounds.y0 >= 0. && bounds.y1 <= 40.5,
                "{name} clipped atscale{scale}: {bounds:?}"
            );
        }
        assert!(nodes(&out).any(|n| n.value() == Some("SETTINGS READ-ONLY")));
    }
}

#[test]
fn common_and_comparison_controls_fit_narrow_wide_and_all_three_scales() {
    for [width, height] in [[600., 400.], [600., 800.], [1050., 580.], [1050., 800.]] {
        for scale in [1., 1.5, 2.] {
            for comparison in [false, true] {
                let (mut viewer, ctx) = viewer();
                if comparison {
                    compare(&mut viewer);
                    viewer.nav.wipe = true;
                }
                frame_in(&mut viewer, &ctx, vec![], vec2(width, height), scale);
                let mut out = frame_in(&mut viewer, &ctx, vec![], vec2(width, height), scale);
                assert_eq!(out.pixels_per_point, scale);
                // These fixtures use logical viewport sizes. toolbar::tests
                // additionally checks actual physical owners divided by scale.
                for name in ["Edit image", "MORE"] {
                    let node = nodes(&out)
                        .find(|n| n.label() == Some(name))
                        .unwrap_or_else(|| panic!("missing {name}"));
                    let b = node.bounds().unwrap();
                    assert!(
                        b.x0 >= 0.
                            && b.x1 <= f64::from(width) + 0.5
                            && b.y1 <= f64::from(height) + 0.5,
                        "{name} clipped at width{width}/scale{scale}: {b:?}"
                    );
                    assert!(
                        (b.x1 - b.x0) >= 31.9 && (b.y1 - b.y0) >= 31.9,
                        "small target {name}: {b:?}"
                    );
                }
                // The narrow toolbar keeps Fit at the top of More. The wide
                // toolbar puts it in the Viewer preferences submenu.
                {
                    let b = nodes(&out)
                        .find(|n| n.label() == Some("MORE"))
                        .unwrap()
                        .bounds()
                        .unwrap();
                    let pos = pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
                    for pressed in [true, false] {
                        frame_in(
                            &mut viewer,
                            &ctx,
                            vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: Modifiers::NONE,
                                },
                            ],
                            vec2(width, height),
                            scale,
                        );
                    }
                    for _ in 0..3 {
                        out = frame_in(&mut viewer, &ctx, vec![], vec2(width, height), scale);
                    }
                }
                let fit = if width == 600. {
                    "Fit image to window"
                } else {
                    "Viewer preferences"
                };
                for name in [fit, "Filmstrip", "Info"] {
                    let b = nodes(&out)
                        .find(|node| {
                            node.label().is_some_and(|label| {
                                label == name || label.strip_suffix(" ⏵") == Some(name)
                            })
                        })
                        .unwrap_or_else(|| panic!("missing secondary {name}"))
                        .bounds()
                        .unwrap();
                    assert!(
                        b.x0 >= 0.
                            && b.x1 <= f64::from(width) + 0.5
                            && b.y1 <= f64::from(height) + 0.5,
                        "Secondary {name} clipped at width{width}/scale{scale}: {b:?}"
                    );
                    let minimum_height = if name == "Viewer preferences" {
                        27.9
                    } else {
                        31.9
                    };
                    assert!(
                        (b.x1 - b.x0) >= 31.9 && (b.y1 - b.y0) >= minimum_height,
                        "small secondary target {name}: {b:?}"
                    );
                }
                if comparison {
                    let b = nodes(&out)
                        .find(|n| n.label() == Some("Comparison wipe position"))
                        .unwrap()
                        .bounds()
                        .unwrap();
                    assert!(b.x1 <= f64::from(width) + 0.5, "wipe clipped: {b:?}");
                }
            }
        }
    }
}
#[test]
fn native_short_height_explorer_keeps_media_visible_at_application_100_150_200_percent() {
    for physical in [vec2(1050., 580.), vec2(1536., 786.)] {
        for scale in [1., 1.5, 2.] {
            let (mut viewer, ctx) = viewer();
            compare(&mut viewer);
            viewer.nav.compare = false;
            viewer.explorer = true;
            ctx.set_pixels_per_point(scale);
            let logical = physical / scale;
            let mut draw = || {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, logical)),
                        ..Default::default()
                    },
                    |ui| {
                        viewer.top_bar(ui);
                        crate::ui_chrome::reveal_toolbar(ui.ctx());
                        viewer.bottom_bar(ui);
                        viewer.explorer_panel(ui);
                        viewer.stage(ui);
                    },
                );
                out.textures_delta.clear();
                out
            };
            draw();
            let out = draw();
            let media = nodes(&out)
                .find(|n| n.label().is_some_and(|s| s.starts_with("first.png, media")))
                .unwrap_or_else(|| {
                    panic!("Explorer lost visible media at{physical:?}/scale{scale}")
                });
            let b = media.bounds().unwrap();
            let stage = viewer.last_stage.expect("the viewer must expose a stage");
            assert!(
                b.y1 - b.y0 >= 35.9
                    && b.y0 >= f64::from(stage.top())
                    && b.y1 <= f64::from(stage.bottom()) + 0.5,
                "Media clipped at{physical:?}/scale{scale}: {b:?}"
            );
        }
    }
}
fn short_explorer_frame(viewer: &mut Viewer, ctx: &egui::Context) -> egui::FullOutput {
    short_explorer_input(viewer, ctx, vec![])
}
#[test]
fn explorer_compact_mode_and_favorite_keep_the_current_viewer_selection() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    let second = viewer.nav.files[1].clone();
    let draw = |viewer: &mut Viewer, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1139., 586.))),
                ..Default::default()
            },
            |ui| {
                viewer.top_bar(ui);
                viewer.explorer_panel(ui);
                viewer.stage(ui);
            },
        );
        out.textures_delta.clear();
        out
    };
    let click = |viewer: &mut Viewer, out: &egui::FullOutput, name| {
        let bounds = nodes(out)
            .find(|node| node.label() == Some(name))
            .unwrap_or_else(|| panic!("Missing Explorer control {name}"))
            .bounds()
            .unwrap();
        let pos = pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        for pressed in [true, false] {
            draw(
                viewer,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        draw(viewer, vec![])
    };
    draw(&mut viewer, vec![]);
    let details = draw(&mut viewer, vec![]);
    let compact = click(&mut viewer, &details, "Compact view");
    assert!(viewer.preferences.compact_explorer);
    assert!(!viewer.preferences.tiles);
    assert_eq!(viewer.nav.selected[0], Some(0));
    click(&mut viewer, &compact, "Add second.png to favorites");
    assert!(viewer.preferences.favorite_images.contains(&second));
    assert_eq!(viewer.nav.selected[0], Some(0));
}

#[test]
fn explorer_escape_cancels_the_address_after_the_platform_surrenders_focus() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    let original_path = viewer.browser.path_text.clone();
    let mut draw = |events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1139., 586.))),
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                viewer.top_bar(ui);
                viewer.explorer_panel(ui);
                viewer.stage(ui);
            },
        );
        output.textures_delta.clear();
        output
    };
    draw(vec![]);
    ctx.memory_mut(|m| m.request_focus(browser_ui::filter_id()));
    draw(key(Key::L, Modifiers::CTRL, true));
    let draft = "Owned unsaved path";
    let edited = draw(vec![egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::SetValue,
            target_node: egui::accesskit::NodeId(browser_ui::address_id().value()),
            target_tree: egui::accesskit::TreeId::ROOT,
            data: Some(egui::accesskit::ActionData::Value(draft.into())),
        },
    )]);
    assert!(
        nodes(&edited)
            .any(|node| node.label() == Some("Folder path") && node.value() == Some(draft))
    );
    let canceled = draw(key(Key::Escape, Modifiers::NONE, true));
    assert!(nodes(&canceled).any(|node| node.label() == Some("Parent folders")));
    assert!(!nodes(&canceled).any(|node| node.label() == Some("Folder path")));
    assert_eq!(viewer.browser.path_text, original_path);
    assert_eq!(viewer.nav.selected[0], Some(0));
}

#[test]
fn explorer_filter_owns_plain_keys_and_allows_application_shortcuts() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    let draw = |viewer: &mut Viewer, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1139., 586.))),
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                viewer.explorer_panel(ui);
                viewer.shortcut_reference.show(ui.ctx());
            },
        );
        output.textures_delta.clear(); // This headless test does not render textures.
        output
    };
    draw(&mut viewer, vec![]);
    draw(&mut viewer, key(Key::F, Modifiers::CTRL, true));
    assert!(!ctx.memory(|m| m.has_focus(browser_ui::filter_id())));
    draw(&mut viewer, key(Key::F, Modifiers::CTRL, false));
    ctx.memory_mut(|m| m.request_focus(browser_ui::explorer_resize_id()));
    draw(&mut viewer, key(Key::F, Modifiers::CTRL, true));
    assert!(ctx.memory(|m| m.has_focus(browser_ui::filter_id())));
    let mut plain = key(Key::I, Modifiers::NONE, true);
    plain.push(egui::Event::Text("i".into()));
    draw(&mut viewer, plain);
    draw(&mut viewer, key(Key::I, Modifiers::NONE, false));
    assert!(!viewer.info, "Plain I should stay in the filter");
    assert_eq!(viewer.browser.query, "i");
    let mut shortcut = key(Key::I, Modifiers::ALT, true);
    shortcut.push(egui::Event::Text("i".into()));
    draw(&mut viewer, shortcut.clone());
    assert_eq!(viewer.browser.query, "i");
    shortcut.push(egui::Event::Text("x".into()));
    draw(&mut viewer, shortcut);
    assert!(viewer.info, "A repeated Alt+I should leave Info open");
    assert_eq!(
        viewer.browser.query, "ix",
        "Unrelated text stays in the filter"
    );
    draw(&mut viewer, key(Key::I, Modifiers::ALT, false));
    assert!(viewer.info, "Alt+I should open Info from the filter");
    let help = draw(&mut viewer, key(Key::F1, Modifiers::NONE, true));
    assert!(viewer.shortcut_reference.visible);
    assert!(!viewer.settings_window.visible);
    assert!(nodes(&help).any(|node| {
        node.role() == egui::accesskit::Role::Dialog
            && node.label() == Some("Keyboard Shortcuts")
            && node.is_modal()
    }));
    draw(&mut viewer, key(Key::I, Modifiers::ALT, true));
    assert!(viewer.info, "The shortcut reference owns keyboard input");
    draw(&mut viewer, key(Key::Escape, Modifiers::NONE, true));
    assert!(!viewer.shortcut_reference.visible);
    assert!(ctx.memory(|m| m.has_focus(browser_ui::filter_id())));
    assert_eq!(viewer.nav.selected[0], Some(0));
}

fn short_explorer_input(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(525., 290.))),
            ..Default::default()
        },
        |ui| {
            viewer.top_bar(ui);
            crate::ui_chrome::reveal_toolbar(ui.ctx());
            viewer.bottom_bar(ui);
            viewer.explorer_panel(ui);
            viewer.stage(ui);
        },
    );
    out.textures_delta.clear();
    out
}
#[test]
fn explorer_arrows_resize_the_named_grip_and_escape_focuses_the_active_image() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.active = Pane::Compare;
    viewer.explorer = true;
    let draw = |viewer: &mut Viewer, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1139., 586.))),
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                viewer.explorer_panel(ui);
                viewer.stage(ui);
            },
        );
        out.textures_delta.clear();
        out
    };
    let out = draw(&mut viewer, vec![]);
    let grip = nodes(&out)
        .find(|node| node.label() == Some("Resize Explorer panel"))
        .unwrap();
    assert_eq!(grip.role(), egui::accesskit::Role::Splitter);
    let selected = viewer.nav.selected;
    let before = viewer.last_stage.unwrap().left();
    ctx.memory_mut(|memory| memory.request_focus(browser_ui::explorer_resize_id()));
    draw(&mut viewer, vec![]);
    for (arrow, delta) in [(Key::ArrowRight, 16.), (Key::ArrowLeft, 0.)] {
        draw(&mut viewer, key(arrow, Modifiers::NONE, true));
        draw(&mut viewer, key(arrow, Modifiers::NONE, false));
        assert_eq!(viewer.last_stage.unwrap().left(), before + delta);
        assert_eq!(viewer.nav.selected, selected);
    }

    let out = draw(&mut viewer, key(Key::Escape, Modifiers::NONE, true));
    assert!(ctx.memory(|memory| memory.has_focus(Viewer::image_pane_id(Pane::Compare))));
    if let Some(label) = focused_label(&out, &ctx) {
        assert!(label.starts_with("RIGHT image pane, active"));
    }
    assert_eq!(viewer.nav.active, Pane::Compare);
    assert_eq!(viewer.nav.selected, selected);
}

#[test]
fn explorer_backspace_belongs_to_the_list_and_filter_text_keeps_editing() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    let directory = viewer.browser.directory.clone().unwrap();
    let previous = directory.join("previous");
    viewer.browser.history = crate::browser::History::default();
    viewer.browser.history.commit(&previous, None);
    viewer.browser.history.commit(&directory, None);
    viewer.browser.query = "first".into();
    let draw = |viewer: &mut Viewer, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1139., 720.))),
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                viewer.explorer_panel(ui);
                viewer.stage(ui);
            },
        );
        out.textures_delta.clear();
        out
    };
    draw(&mut viewer, vec![]);
    ctx.memory_mut(|memory| memory.request_focus(browser_ui::filter_id()));
    draw(&mut viewer, vec![]);
    draw(&mut viewer, key(Key::Backspace, Modifiers::NONE, true));
    draw(&mut viewer, key(Key::Backspace, Modifiers::NONE, false));
    assert_eq!(viewer.browser.query, "firs");
    assert!(!viewer.folder_loading);

    let out = draw(&mut viewer, key(Key::Escape, Modifiers::NONE, true));
    assert!(!ctx.memory(|memory| memory.has_focus(Viewer::image_pane_id(Pane::Primary))));
    let tree = out.platform_output.accesskit_update.as_ref().unwrap();
    let (id, _) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("first.png, media"))
        })
        .unwrap();
    let row = *id;
    draw(&mut viewer, key(Key::Escape, Modifiers::NONE, false));
    draw(
        &mut viewer,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_node: row,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )],
    );
    draw(&mut viewer, key(Key::Backspace, Modifiers::NONE, true));
    assert_eq!(viewer.browser.history_intent, Some(0));
    assert!(viewer.folder_loading);
}

#[test]
fn native_short_explorer_scrolls_keyboard_focused_header_buttons_into_view() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    ctx.set_pixels_per_point(2.);
    short_explorer_frame(&mut viewer, &ctx);
    short_explorer_frame(&mut viewer, &ctx);
    viewer.browser.focus_path = true;
    short_explorer_frame(&mut viewer, &ctx);
    short_explorer_frame(&mut viewer, &ctx);
    let mut seen = std::collections::HashSet::new();
    for direction in [
        Modifiers::NONE,
        Modifiers::SHIFT,
        Modifiers::SHIFT,
        Modifiers::SHIFT,
        Modifiers::SHIFT,
    ] {
        short_explorer_input(&mut viewer, &ctx, key(Key::Tab, direction, true));
        short_explorer_input(&mut viewer, &ctx, key(Key::Tab, direction, false));
        let out = short_explorer_frame(&mut viewer, &ctx);
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        let (_, focused) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        let label = focused.label().unwrap_or_default();
        if !matches!(label, "Copy folder path" | "Favorites" | "Choose folder") {
            continue;
        }
        let fb = focused.bounds().unwrap();
        let target = Rect::from_min_max(
            pos2(fb.x0 as f32, fb.y0 as f32),
            pos2(fb.x1 as f32, fb.y1 as f32),
        );
        let (painted_rect, clip) = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::LineSegment { points, .. } => {
                    let r = Rect::from_two_pos(points[0], points[1]);
                    target
                        .expand(1.)
                        .contains(r.center())
                        .then_some((r, shape.clip_rect))
                }
                egui::Shape::Path(path) if !path.points.is_empty() => {
                    let r = Rect::from_points(&path.points);
                    target
                        .expand(1.)
                        .contains(r.center())
                        .then_some((r, shape.clip_rect))
                }
                egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty() => {
                    let pts: Vec<Pos2> = mesh.vertices.iter().map(|v| v.pos).collect();
                    let r = Rect::from_points(&pts);
                    target
                        .expand(1.)
                        .contains(r.center())
                        .then_some((r, shape.clip_rect))
                }
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "Focused {label} vector icon not painted at {:?}",
                    focused.bounds()
                )
            });
        assert!(
            painted_rect.top() >= clip.top() - 0.5 && painted_rect.bottom() <= clip.bottom() + 0.5,
            "Focused {label} clipped: rect{painted_rect:?}, clip{clip:?}"
        );
        seen.insert(label.to_owned());
    }
    assert!(
        seen.contains("Copy folder path")
            && seen.contains("Favorites")
            && seen.contains("Choose folder"),
        "Header focus skipped controls: {seen:?}"
    );
}

#[test]
fn explorer_renders_subfolders_inline_above_media_without_separate_folders_block() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    let root = viewer.browser.directory.clone().unwrap();
    let subfolder = root.join("Processed_Images");
    viewer
        .browser
        .commit(root, vec![subfolder.clone()], &viewer.nav.files);
    for (mode, tiles, compact) in [
        ("List", false, false),
        ("Icons", true, false),
        ("Compact", false, true),
    ] {
        viewer.preferences.tiles = tiles;
        viewer.preferences.compact_explorer = compact;
        let mut out = egui::FullOutput::default();
        for _ in 0..3 {
            out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960., 640.))),
                    ..Default::default()
                },
                |ui| {
                    viewer.explorer_panel(ui);
                },
            );
            out.textures_delta.clear();
        }
        assert!(
            !out.shapes.iter().any(|s| matches!(
                &s.shape,
                egui::Shape::Text(t) if t.galley.text().starts_with("FOLDERS (") || t.galley.text().contains('□')
            )),
            "Separate FOLDERS block or tofu glyph present in {mode:?}"
        );
        let folder_node = nodes(&out)
            .find(|n| n.label() == Some("Processed_Images, folder 1 of 1"))
            .unwrap_or_else(|| panic!("Missing inline folder node in {mode:?}"));
        let media_node = nodes(&out)
            .find(|n| n.label().is_some_and(|l| l.starts_with("first.png, media")))
            .unwrap_or_else(|| panic!("Missing media node in {mode:?}"));
        let fb = folder_node.bounds().unwrap();
        let mb = media_node.bounds().unwrap();
        assert!(
            fb.y0 <= mb.y0 + 0.5,
            "Subfolder should appear inline before media in {mode:?}: {fb:?} vs {mb:?}"
        );
    }
}

#[test]
fn native_short_explorer_fully_reveals_the_next_selected_row() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    ctx.set_pixels_per_point(2.);
    short_explorer_frame(&mut viewer, &ctx);
    short_explorer_frame(&mut viewer, &ctx);
    viewer.nav.selected[0] = Some(1);
    viewer.browser.reveal();
    short_explorer_frame(&mut viewer, &ctx);
    let out = short_explorer_frame(&mut viewer, &ctx);
    let row = nodes(&out)
        .find(|n| {
            n.label()
                .is_some_and(|s| s.starts_with("second.png, media"))
        })
        .expect("Selected media must remain exposed");
    let b = row.bounds().unwrap();
    let stage = viewer.last_stage.unwrap();
    assert!(
        b.y1 - b.y0 >= 35.9 && b.y1 <= f64::from(stage.bottom()) + 0.5,
        "Next selected row clipped: {b:?}, stage{stage:?}"
    );
}
#[test]
fn native_short_explorer_scrolls_the_focused_address_text_into_view() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.compare = false;
    viewer.explorer = true;
    ctx.set_pixels_per_point(2.);
    short_explorer_frame(&mut viewer, &ctx);
    short_explorer_frame(&mut viewer, &ctx);
    viewer.browser.focus_path = true;
    short_explorer_frame(&mut viewer, &ctx);
    let out = short_explorer_frame(&mut viewer, &ctx);
    assert!(ctx.memory(|m| m.has_focus(browser_ui::address_id())));
    let (text, clip) = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == viewer.browser.path_text => Some((
                text.galley.rect.translate(text.pos.to_vec2()),
                shape.clip_rect,
            )),
            _ => None,
        })
        .expect("Address text must be painted");
    assert!(
        text.top() >= clip.top() - 0.5 && text.bottom() <= clip.bottom() + 0.5,
        "Focused address clipped: text{text:?}, clip{clip:?}"
    );
}
#[test]
fn more_menu_owns_keyboard_and_escape_restores_the_common_surface() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    let selected = viewer.nav.selected;
    let generations = viewer.nav.generations;
    click_more(&mut viewer, &ctx);
    assert!(egui::Popup::is_any_open(&ctx));
    for k in [Key::ArrowRight, Key::C, Key::E] {
        frame(&mut viewer, &ctx, key(k, Modifiers::NONE, true));
        assert_eq!(viewer.nav.selected, selected);
        assert_eq!(viewer.nav.generations, generations);
        assert!(viewer.nav.compare, "C belongs to the menu while open");
        frame(&mut viewer, &ctx, key(k, Modifiers::NONE, false));
    }
    frame(&mut viewer, &ctx, key(Key::Escape, Modifiers::NONE, true));
    let out = frame(&mut viewer, &ctx, key(Key::Escape, Modifiers::NONE, false));
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(!nodes(&out).any(|n| n.label() == Some("Zoom in")));
    assert_eq!(viewer.nav.selected, selected);
}
#[test]
fn text_edit_and_optional_surfaces_do_not_leak_shortcuts_into_viewer() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    let mut text = String::from("editable text");
    {
        let mut field_frame = |viewer: &mut Viewer, events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    viewer.input(ui.ctx());
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .id(egui::Id::new("a11y-actual-text-field")),
                    );
                    response.request_focus();
                },
            );
            out.textures_delta.clear();
        };
        field_frame(&mut viewer, vec![]);
        field_frame(&mut viewer, vec![]);
        let generations = viewer.nav.generations;
        field_frame(&mut viewer, key(Key::C, Modifiers::NONE, true));
        assert!(
            viewer.nav.compare,
            "ordinary C in text must not exit comparison"
        );
        field_frame(&mut viewer, key(Key::C, Modifiers::NONE, false));
        field_frame(&mut viewer, key(Key::ArrowRight, Modifiers::NONE, true));
        assert_eq!(viewer.nav.generations, generations);
    }
    ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("a11y-actual-text-field")));
    // Exercise the same production entry guard used by viewer, editor shortcut,
    // animation and video input; no optional backend needs to start.
    for surface in 0..12 {
        match surface {
            0 => viewer.settings_window.visible = true,
            1 => viewer.associations.visible = true,
            2 => viewer.agent.visible = true,
            3 => viewer.agent.settings_visible = true,
            4 => viewer.library.visible = true,
            5 => viewer.background.visible = true,
            6 => viewer.upscale.visible = true,
            7 => viewer.erase.visible = true,
            8 => viewer.analysis.visible = true,
            9 => viewer.models.visible = true,
            10 => viewer.semantic.visible = true,
            _ => {
                viewer.file_dialog = Some(file_ui::Dialog::Recycle {
                    source: viewer.nav.files[0].clone(),
                    expected: None,
                })
            }
        }
        frame(&mut viewer, &ctx, key(Key::C, Modifiers::NONE, true));
        assert!(viewer.nav.compare, "surface {surface} leaked C");
        assert!(viewer.viewer_keyboard_blocked(&ctx));
        viewer.settings_window.visible = false;
        viewer.associations.visible = false;
        viewer.agent.visible = false;
        viewer.agent.settings_visible = false;
        viewer.library.visible = false;
        viewer.background.visible = false;
        viewer.upscale.visible = false;
        viewer.erase.visible = false;
        viewer.analysis.visible = false;
        viewer.models.visible = false;
        viewer.semantic.visible = false;
        viewer.file_dialog = None;
        frame(&mut viewer, &ctx, key(Key::C, Modifiers::NONE, false));
    }
}

#[test]
fn focused_popup_wipe_endpoint_cannot_bypass_an_optional_surface_input_guard() {
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.nav.wipe = true;
    let out = click_more(&mut viewer, &ctx);
    let b = nodes(&out)
        .find(|n| n.label() == Some("Comparison wipe position"))
        .unwrap()
        .bounds()
        .unwrap();
    let pos = pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
    for pressed in [true, false] {
        frame(
            &mut viewer,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    let before = viewer.nav.wipe_fraction;
    let generations = viewer.nav.generations;
    viewer.agent.visible = true;
    frame(&mut viewer, &ctx, key(Key::Home, Modifiers::NONE, true));
    assert_eq!(viewer.nav.wipe_fraction, before);
    assert_eq!(viewer.nav.generations, generations);
    assert!(viewer.agent.visible);
}

#[test]
fn recycle_confirmation_renders_focusview_orange_button_with_aa_contrast_and_cancel_default_focus()
{
    let (mut viewer, ctx) = viewer();
    compare(&mut viewer);
    viewer.file_dialog = Some(file_ui::Dialog::Recycle {
        source: viewer.nav.files[0].clone(),
        expected: None,
    });
    file_frame(&mut viewer, &ctx, vec![]);
    let out = file_frame(&mut viewer, &ctx, vec![]);
    assert_eq!(focused_label(&out, &ctx).as_deref(), Some("Cancel"));

    let recycle_bounds = nodes(&out)
        .find(|n| n.label() == Some("Move to Recycle Bin"))
        .expect("Move to Recycle Bin button node")
        .bounds()
        .expect("button bounds");
    let center = pos2(
        ((recycle_bounds.x0 + recycle_bounds.x1) * 0.5) as f32,
        ((recycle_bounds.y0 + recycle_bounds.y1) * 0.5) as f32,
    );

    let has_button_fill = |output: &egui::FullOutput, expected: Color32| {
        output.shapes.iter().any(|s| match &s.shape {
            egui::epaint::Shape::Rect(r) => r.fill == expected && r.rect.contains(center),
            _ => false,
        })
    };
    assert!(
        has_button_fill(&out, crate::ui_chrome::ACCENT),
        "Move to Recycle Bin should use FocusView orange ACCENT fill when idle"
    );

    let text_color = out
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "Move to Recycle Bin" => {
                let section = t.galley.job.sections[0].format.color;
                Some(
                    t.override_text_color
                        .unwrap_or(if section == Color32::PLACEHOLDER {
                            t.fallback_color
                        } else {
                            section
                        }),
                )
            }
            _ => None,
        })
        .expect("Move to Recycle Bin label shape");

    let luminance = |color: Color32| {
        let c = color.to_normalized_gamma_f32();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    };
    let contrast = |a: Color32, b: Color32| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    assert!(
        contrast(text_color, crate::ui_chrome::ACCENT) >= 4.5,
        "Move to Recycle Bin text must keep WCAG AA contrast against ACCENT"
    );
    assert!(
        contrast(text_color, crate::ui_chrome::ACCENT_HOVER) >= 4.5,
        "Move to Recycle Bin text must keep WCAG AA contrast against ACCENT_HOVER"
    );

    let hovered = file_frame(&mut viewer, &ctx, vec![egui::Event::PointerMoved(center)]);
    assert!(
        has_button_fill(&hovered, crate::ui_chrome::ACCENT_HOVER),
        "Move to Recycle Bin should lighten to ACCENT_HOVER when hovered"
    );
}
