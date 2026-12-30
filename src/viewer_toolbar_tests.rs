use super::*;

fn key(viewer: &mut Viewer, ctx: &egui::Context, scale: f32, key: Key) {
    for pressed in [true, false] {
        frame(
            viewer,
            ctx,
            vec2(600., 580.),
            scale,
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}

fn menu_key_at(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    physical: egui::Vec2,
    scale: f32,
    key: Key,
    modifiers: Modifiers,
) {
    for pressed in [true, false] {
        frame(
            viewer,
            ctx,
            physical,
            scale,
            vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            }],
        );
    }
    for _ in 0..3 {
        frame(viewer, ctx, physical, scale, vec![]);
    }
}

fn focused_name(ctx: &egui::Context, out: &egui::FullOutput) -> Option<String> {
    let id = ctx.memory(|m| m.focused())?;
    out.platform_output
        .accesskit_update
        .as_ref()?
        .nodes
        .iter()
        .find(|(node_id, _)| node_id.0 == id.value())?
        .1
        .label()
        .map(str::to_owned)
}

fn open_view_at(viewer: &mut Viewer, ctx: &egui::Context, physical: egui::Vec2, scale: f32) {
    open_submenu_at(
        viewer,
        ctx,
        physical,
        scale,
        "Viewer preferences",
        "View commands",
    );
}

fn open_submenu_at(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    physical: egui::Vec2,
    scale: f32,
    caption: &str,
    menu_name: &str,
) {
    for _ in 0..3 {
        frame(viewer, ctx, physical, scale, vec![]);
    }
    let out = frame(viewer, ctx, physical, scale, vec![]);
    pointer(viewer, ctx, physical, scale, bounds(&out, "MORE").center());
    for _ in 0..3 {
        frame(viewer, ctx, physical, scale, vec![]);
    }
    // Keyboard traversal should not hover-open another submenu when its
    // scrolled parent moves under the stationary More-button pointer.
    frame(viewer, ctx, physical, scale, vec![egui::Event::PointerGone]);
    menu_key_at(viewer, ctx, physical, scale, Key::Tab, Modifiers::NONE);
    let mut reached = false;
    for _ in 0..40 {
        let out = frame(viewer, ctx, physical, scale, vec![]);
        if focused_name(ctx, &out).is_some_and(|s| s == caption || s == format!("{caption} ⏵")) {
            reached = true;
            break;
        }
        menu_key_at(viewer, ctx, physical, scale, Key::Tab, Modifiers::SHIFT);
    }
    assert!(reached, "Reverse Tab never reached {caption}");
    menu_key_at(viewer, ctx, physical, scale, Key::Enter, Modifiers::NONE);
    let out = frame(viewer, ctx, physical, scale, vec![]);
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some(menu_name)),
        "Missing {menu_name} after {caption} Enter at {physical:?}/{scale}; focus={:?}",
        focused_name(ctx, &out)
    );
}

#[test]
fn viewer_submenu_first_tab_reaches_named_command_without_container_stop() {
    for physical in [vec2(600., 400.), vec2(1050., 580.)] {
        for scale in [1., 1.5, 2.] {
            let (mut viewer, ctx) = fixture(false);
            let selected = viewer.nav.selected;
            let generations = viewer.nav.generations;
            open_view_at(&mut viewer, &ctx, physical, scale);
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            let access = out.platform_output.accesskit_update.as_ref().unwrap();
            for (label, shortcut) in [("Fit to window", "Ctrl+0"), ("Actual size", "Ctrl+1")] {
                let node = access
                    .nodes
                    .iter()
                    .find_map(|(_, node)| (node.label() == Some(label)).then_some(node))
                    .unwrap_or_else(|| panic!("Missing submenu command {label}"));
                assert_eq!(node.role(), egui::accesskit::Role::MenuItem);
                assert_eq!(node.keyboard_shortcut(), Some(shortcut));
                assert!(node.is_disabled(), "{label} requires a presented image");
                let bounds = bounds(&out, label);
                assert!(ctx.content_rect().expand(0.5).contains_rect(bounds));
                assert!(bounds.width() >= 31.9 && bounds.height() >= 27.9);
            }
            menu_key_at(
                &mut viewer,
                &ctx,
                physical,
                scale,
                Key::Tab,
                Modifiers::NONE,
            );
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            assert_eq!(
                focused_name(&ctx, &out).as_deref(),
                Some("Mouse wheel browses images"),
                "Unnamed or skipped first submenu command at {physical:?}/{scale}"
            );
            visible(
                &out,
                &ctx,
                "Mouse wheel browses images",
                "Mouse wheel browses images",
            );
            menu_key_at(
                &mut viewer,
                &ctx,
                physical,
                scale,
                Key::Tab,
                Modifiers::SHIFT,
            );
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            assert_eq!(
                focused_name(&ctx, &out).as_deref(),
                Some("Refresh current folder · F5"),
                "Reverse Tab entered the popup background at {physical:?}/{scale}"
            );
            visible(
                &out,
                &ctx,
                "Refresh current folder · F5",
                "Refresh current folder · F5",
            );
            assert_eq!(viewer.nav.selected, selected);
            assert_eq!(viewer.nav.generations, generations);
            assert!(!viewer.slideshow.active());
        }
    }
}

#[test]
fn wide_preferences_match_legacy_rows_and_keep_additional_options_reachable() {
    for physical in [vec2(1536., 816.), vec2(1139., 586.)] {
        check_wide_preferences(physical);
    }
}

fn check_wide_preferences(physical: egui::Vec2) {
    let (mut viewer, ctx) = fixture(false);
    open_view_at(&mut viewer, &ctx, physical, 1.);
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let wheel = nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Mouse wheel browses images"))
        .unwrap();
    assert_eq!(wheel.1.role(), egui::accesskit::Role::MenuItemCheckBox);
    let fit = bounds(&out, "Fit to window");
    let wheel = bounds(&out, "Mouse wheel browses images");
    assert!((wheel.top() - fit.top() - 56.).abs() < 1.);
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Cloud providers…"))
    );

    menu_key_at(
        &mut viewer,
        &ctx,
        physical,
        1.,
        Key::Escape,
        Modifiers::NONE,
    );
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    pointer(
        &mut viewer,
        &ctx,
        physical,
        1.,
        bounds(&out, "MORE").center(),
    );
    let mut visited = Vec::new();
    for _ in 0..45 {
        menu_key_at(&mut viewer, &ctx, physical, 1., Key::Tab, Modifiers::NONE);
        let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
        let name = focused_name(&ctx, &out);
        visited.push(name.clone());
        if name.as_deref() == Some("Additional viewer preferences") {
            break;
        }
    }
    assert_eq!(
        visited.last().and_then(|name| name.as_deref()),
        Some("Additional viewer preferences"),
        "Tab could not reach the additional settings: {visited:?}"
    );
    menu_key_at(&mut viewer, &ctx, physical, 1., Key::Enter, Modifiers::NONE);
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    for label in [
        "Cloud providers…",
        "File types…",
        "Thumbnail size",
        "Refresh current folder · F5",
    ] {
        assert!(
            nodes.iter().any(|(_, node)| node.label() == Some(label)),
            "Missing {label}"
        );
    }
}

#[test]
fn viewer_submenu_file_and_canvas_focus_use_enabled_endpoints_without_actions() {
    for physical in [vec2(600., 400.), vec2(1050., 580.)] {
        for scale in [1., 1.5, 2.] {
            for (caption, menu, selected, first, last) in [
                ("File", "File commands", true, "Copy file", "New folder"),
                (
                    "File",
                    "File commands",
                    false,
                    "Paste into this folder",
                    "New folder",
                ),
                (
                    "Viewer background",
                    "Viewer background",
                    true,
                    "Black",
                    "Custom color…",
                ),
            ] {
                let (mut viewer, ctx) = fixture(false);
                if !selected {
                    viewer.nav.selected[0] = None;
                }
                let before = (viewer.nav.selected, viewer.nav.generations);
                open_submenu_at(&mut viewer, &ctx, physical, scale, caption, menu);
                menu_key_at(
                    &mut viewer,
                    &ctx,
                    physical,
                    scale,
                    Key::Tab,
                    Modifiers::NONE,
                );
                let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
                assert_eq!(focused_name(&ctx, &out).as_deref(), Some(first));
                visible(&out, &ctx, first, first);
                menu_key_at(
                    &mut viewer,
                    &ctx,
                    physical,
                    scale,
                    Key::Tab,
                    Modifiers::SHIFT,
                );
                let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
                assert_eq!(focused_name(&ctx, &out).as_deref(), Some(last));
                visible(&out, &ctx, last, last);
                assert_eq!((viewer.nav.selected, viewer.nav.generations), before);
                assert!(!viewer.file_worker.busy);
                assert!(!viewer.canvas.picker_open());
            }
        }
    }
}

#[test]
fn viewer_submenu_keeps_existing_focus_visible_when_open_menu_scale_changes() {
    for physical in [vec2(600., 400.), vec2(600., 580.)] {
        let (mut viewer, ctx) = fixture(false);
        let selected = viewer.nav.selected;
        let generations = viewer.nav.generations;
        open_view_at(&mut viewer, &ctx, physical, 1.);
        let mut reached = false;
        for _ in 0..20 {
            menu_key_at(&mut viewer, &ctx, physical, 1., Key::Tab, Modifiers::NONE);
            let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
            if focused_name(&ctx, &out).as_deref() == Some("Date created") {
                reached = true;
                break;
            }
        }
        assert!(reached, "Actual View submenu never reached Date created");
        let focused = ctx.memory(|m| m.focused());
        for step in 10..=20 {
            let scale = step as f32 / 10.;
            for _ in 0..8 {
                frame(&mut viewer, &ctx, physical, scale, vec![]);
            }
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            assert_eq!(ctx.memory(|m| m.focused()), focused);
            visible(&out, &ctx, "Date created", "Date created");
            assert!(egui::Popup::is_any_open(&ctx));
            assert_eq!(viewer.nav.selected, selected);
            assert_eq!(viewer.nav.generations, generations);
        }
    }
}

#[test]
fn wide_viewer_more_popup_centers_above_the_trigger() {
    let physical = vec2(1536., 816.);
    let (mut viewer, ctx) = fixture(false);
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let trigger = bounds(&out, "MORE");
    pointer(&mut viewer, &ctx, physical, 1., trigger.center());
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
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
    // SAFETY: round-trip the ID from the actual AccessKit button.
    let trigger_id = unsafe { egui::Id::from_high_entropy_bits(id.0) };
    let response = ctx.read_response(trigger_id).unwrap();
    let popup_id = egui::Popup::default_response_id(&response);
    assert!(egui::Popup::is_id_open(&ctx, popup_id));
    let popup = ctx.memory(|memory| memory.area_rect(popup_id)).unwrap();
    assert!(
        (popup.center().x - trigger.center().x).abs() <= 1.,
        "{popup:?}"
    );
    assert!(popup.bottom() <= trigger.top() + 0.5, "{popup:?}");
    assert!(popup.height() >= 520., "{popup:?}");
    assert!(ctx.content_rect().contains_rect(popup), "{popup:?}");
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let settings_id = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Settings…"))
        .unwrap()
        .0;
    // SAFETY: round-trip the ID from the actual AccessKit menu row.
    let settings_id = unsafe { egui::Id::from_high_entropy_bits(settings_id.0) };
    let settings = ctx.read_response(settings_id).unwrap();
    assert_eq!(settings.interact_rect, settings.rect, "{settings:?}");
    assert!(
        !out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Black"))
    );
}

fn open_more(viewer: &mut Viewer, ctx: &egui::Context, scale: f32) {
    for _ in 0..3 {
        frame(viewer, ctx, vec2(600., 580.), scale, vec![]);
    }
    let out = frame(viewer, ctx, vec2(600., 580.), scale, vec![]);
    pointer(
        viewer,
        ctx,
        vec2(600., 580.),
        scale,
        bounds(&out, "MORE").center(),
    );
    for _ in 0..3 {
        frame(viewer, ctx, vec2(600., 580.), scale, vec![]);
    }
}

#[test]
fn stationary_pointer_does_not_open_a_sibling_during_wide_menu_keyboard_scroll() {
    let physical = vec2(1430., 780.);
    let (mut viewer, ctx) = fixture(false);
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    pointer(
        &mut viewer,
        &ctx,
        physical,
        1.,
        bounds(&out, "MORE").center(),
    );
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let top = bounds(&out, "Save as / convert…").top();
    let preferences = bounds(&out, "Viewer preferences");
    let print = bounds(&out, "Print…");
    let parked = pos2(
        preferences.center().x,
        (preferences.bottom() + print.top()) / 2.,
    );
    frame(
        &mut viewer,
        &ctx,
        physical,
        1.,
        vec![egui::Event::PointerMoved(parked)],
    );

    let mut reached = false;
    for _ in 0..32 {
        menu_key_at(&mut viewer, &ctx, physical, 1., Key::Tab, Modifiers::NONE);
        let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
        assert!(
            !out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| { node.label() == Some("Set as desktop background") })
        );
        if focused_name(&ctx, &out).as_deref() == Some("Viewer background") {
            assert!(
                (bounds(&out, "Save as / convert…").top() - top).abs() < 1.,
                "Tab moved the visible menu commands"
            );
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab could not reach Viewer background");
    menu_key_at(&mut viewer, &ctx, physical, 1., Key::Enter, Modifiers::NONE);
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    assert!(bounds(&out, "Black").is_positive());
}

fn tab_to(viewer: &mut Viewer, ctx: &egui::Context, scale: f32, name: &str) -> egui::Id {
    for _ in 0..80 {
        key(viewer, ctx, scale, Key::Tab);
        for _ in 0..2 {
            frame(viewer, ctx, vec2(600., 580.), scale, vec![]);
        }
        let out = frame(viewer, ctx, vec2(600., 580.), scale, vec![]);
        if let Some(id) = ctx.memory(|m| m.focused())
            && out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(node_id, node)| node_id.0 == id.value() && node.label() == Some(name))
        {
            assert!(
                ctx.content_rect()
                    .expand(0.5)
                    .contains_rect(bounds(&out, name))
            );
            return id;
        }
    }
    panic!("Tab did not reach {name} at {scale}");
}

#[test]
fn viewer_menu_initial_focus_is_named_and_does_not_scroll_past_first_command() {
    for scale in [1., 1.5, 2.] {
        let (mut viewer, ctx) = fixture(false);
        open_more(&mut viewer, &ctx, scale);
        let out = frame(&mut viewer, &ctx, vec2(600., 580.), scale, vec![]);
        let first_before = bounds(&out, "Add image to favorites");
        key(&mut viewer, &ctx, scale, Key::Tab);
        for _ in 0..3 {
            frame(&mut viewer, &ctx, vec2(600., 580.), scale, vec![]);
        }
        let out = frame(&mut viewer, &ctx, vec2(600., 580.), scale, vec![]);
        let id = ctx
            .memory(|m| m.focused())
            .expect("Opening More lost initial focus");
        let node = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(node_id, _)| node_id.0 == id.value())
            .map(|(_, node)| node)
            .unwrap();
        assert!(
            node.label().is_some_and(|name| !name.is_empty()),
            "Unnamed initial menu focus {id:?}/{:?} at {scale}",
            node.role()
        );
        let first_after = bounds(&out, "Add image to favorites");
        assert!(
            (first_before.min - first_after.min).length() < 0.5,
            "Initial menu focus scrolled past the first command at {scale}: {first_before:?} -> {first_after:?}"
        );
        assert!(egui::Popup::is_any_open(&ctx));
    }
}

#[test]
fn viewer_menu_keyboard_and_accessibility_commands_activate_once_and_dismiss() {
    for scale in [1., 1.5, 2.] {
        for name in ["Info", "Filmstrip"] {
            for activation in 0..3 {
                let (mut viewer, ctx) = fixture(false);
                let selected = viewer.nav.selected;
                let generations = viewer.nav.generations;
                let before = (viewer.info, viewer.filmstrip);
                open_more(&mut viewer, &ctx, scale);
                let id = tab_to(&mut viewer, &ctx, scale, name);
                if activation == 2 {
                    frame(
                        &mut viewer,
                        &ctx,
                        vec2(600., 580.),
                        scale,
                        vec![egui::Event::AccessKitActionRequest(
                            egui::accesskit::ActionRequest {
                                action: egui::accesskit::Action::Click,
                                target_tree: egui::accesskit::TreeId::ROOT,
                                target_node: egui::accesskit::NodeId(id.value()),
                                data: None,
                            },
                        )],
                    );
                } else {
                    key(
                        &mut viewer,
                        &ctx,
                        scale,
                        if activation == 0 {
                            Key::Enter
                        } else {
                            Key::Space
                        },
                    );
                }
                let expected = if name == "Info" {
                    (!before.0, before.1)
                } else {
                    (before.0, !before.1)
                };
                for _ in 0..8 {
                    frame(&mut viewer, &ctx, vec2(600., 580.), scale, vec![]);
                    assert_eq!(
                        (viewer.info, viewer.filmstrip),
                        expected,
                        "{name}/{activation}/{scale} must toggle once"
                    );
                    assert!(
                        !egui::Popup::is_any_open(&ctx),
                        "{name}/{activation}/{scale} leaves the command popup open"
                    );
                    assert_eq!(viewer.nav.selected, selected);
                    assert_eq!(viewer.nav.generations, generations);
                }
            }
        }
    }
}

#[test]
fn viewer_menu_wipe_adjustment_keeps_menu_open_and_does_not_navigate() {
    for scale in [1., 1.5, 2.] {
        let (mut viewer, ctx) = fixture(true);
        let selected = viewer.nav.selected;
        let generations = viewer.nav.generations;
        open_more(&mut viewer, &ctx, scale);
        tab_to(&mut viewer, &ctx, scale, "Comparison wipe position");
        let before = viewer.nav.wipe_fraction;
        key(&mut viewer, &ctx, scale, Key::ArrowRight);
        for _ in 0..3 {
            frame(&mut viewer, &ctx, vec2(600., 580.), scale, vec![]);
        }
        assert!(viewer.nav.wipe_fraction > before);
        assert!(
            egui::Popup::is_any_open(&ctx),
            "A continuous wipe adjustment dismissed More"
        );
        assert_eq!(viewer.nav.selected, selected);
        assert_eq!(viewer.nav.generations, generations);
    }
}

#[test]
fn physical_viewer_more_menu_focus_excludes_underlying_controls_and_reaches_scrolled_end() {
    for scale in [1., 1.5, 2.] {
        let physical = vec2(600., 580.);
        let (mut viewer, ctx) = fixture(true);
        let selected = viewer.nav.selected;
        let generations = viewer.nav.generations;
        for _ in 0..3 {
            frame(&mut viewer, &ctx, physical, scale, vec![]);
        }
        let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
        pointer(
            &mut viewer,
            &ctx,
            physical,
            scale,
            bounds(&out, "MORE").center(),
        );
        for _ in 0..3 {
            frame(&mut viewer, &ctx, physical, scale, vec![]);
        }
        let mut seen = std::collections::BTreeSet::new();
        for (modifiers, count) in [(Modifiers::NONE, 100), (Modifiers::SHIFT, 8)] {
            for _ in 0..count {
                for pressed in [true, false] {
                    frame(
                        &mut viewer,
                        &ctx,
                        physical,
                        scale,
                        vec![egui::Event::Key {
                            key: Key::Tab,
                            physical_key: Some(Key::Tab),
                            pressed,
                            repeat: false,
                            modifiers,
                        }],
                    );
                }
                for _ in 0..2 {
                    frame(&mut viewer, &ctx, physical, scale, vec![]);
                }
                let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
                let Some(id) = ctx.memory(|m| m.focused()) else {
                    continue;
                };
                let Some(node) = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|(node_id, _)| node_id.0 == id.value())
                    .map(|(_, node)| node)
                else {
                    continue;
                };
                if !matches!(
                    node.role(),
                    egui::accesskit::Role::Button | egui::accesskit::Role::Slider
                ) {
                    continue;
                }
                let name = node
                    .label()
                    .expect("A focused visible menu control needs a purpose");
                assert!(
                    ![
                        "OPEN IMAGE",
                        "OPEN FOLDER",
                        "Previous image",
                        "Next image",
                        "Edit image",
                        "MORE",
                        "Minimize",
                        "Maximize",
                        "Close"
                    ]
                    .contains(&name),
                    "Open More gives focus to occluded underlying {name} at{scale}"
                );
                let b = bounds(&out, name);
                assert!(
                    ctx.content_rect().expand(0.5).contains_rect(b),
                    "Focused menu command {name} outside owner at{scale}: {b:?}"
                );
                seen.insert(name.to_owned());
                assert!(egui::Popup::is_any_open(&ctx));
            }
        }
        for name in [
            "Filmstrip",
            "Info",
            "Link",
            "Wipe",
            "Comparison wipe position",
            "Full screen",
        ] {
            assert!(
                seen.contains(name),
                "Menu keyboard navigation failed to reach {name} at{scale}: {seen:?}"
            );
        }
        for pressed in [true, false] {
            frame(
                &mut viewer,
                &ctx,
                physical,
                scale,
                vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert!(!egui::Popup::is_any_open(&ctx));
        for _ in 0..2 {
            frame(&mut viewer, &ctx, physical, scale, vec![]);
        }
        let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
        pointer(
            &mut viewer,
            &ctx,
            physical,
            scale,
            bounds(&out, "MORE").center(),
        );
        for _ in 0..2 {
            frame(&mut viewer, &ctx, physical, scale, vec![]);
        }
        pointer(&mut viewer, &ctx, physical, scale, pos2(5., 100.));
        assert!(
            !egui::Popup::is_any_open(&ctx),
            "Clicking outside no longer dismisses More"
        );
        assert_eq!(viewer.nav.selected, selected);
        assert_eq!(viewer.nav.generations, generations);
    }
}

fn fixture(comparison: bool) -> (Viewer, egui::Context) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut viewer = Viewer::new(&cc, None, crate::performance::Trace::default());
    let root = std::env::temp_dir().join("focusview-toolbar-no-files-opened");
    viewer.nav.replace_folder(
        vec![root.join("first.png"), root.join("second.png")],
        Some(0),
    );
    viewer.browser.commit(root, vec![], &viewer.nav.files);
    viewer.nav.compare = comparison;
    if comparison {
        viewer.nav.selected[1] = Some(1);
        viewer.nav.wipe = true;
    }
    (viewer, ctx)
}

fn vector_icon_in(out: &egui::FullOutput, target: Rect) -> Option<(Color32, Rect, Rect)> {
    fn visit(
        shape: &egui::Shape,
        clip: Rect,
        target: Rect,
        color: &mut Option<Color32>,
        bounds: &mut Rect,
        icon_clip: &mut Option<Rect>,
    ) {
        let mut record = |c: Color32, r: Rect| {
            if c != Color32::TRANSPARENT
                && target.expand(1.5).intersects(r)
                && target.contains(r.center())
            {
                color.get_or_insert(c);
                *bounds = bounds.union(r);
                *icon_clip = Some(icon_clip.map_or(clip, |prev| prev.intersect(clip)));
            }
        };
        match shape {
            egui::Shape::LineSegment { points, stroke } => {
                record(stroke.color, Rect::from_two_pos(points[0], points[1]));
            }
            egui::Shape::Path(path) if !path.points.is_empty() => {
                let stroke_color = match path.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => c,
                    egui::epaint::ColorMode::UV(_) => Color32::TRANSPARENT,
                };
                let c = if stroke_color != Color32::TRANSPARENT {
                    stroke_color
                } else {
                    path.fill
                };
                record(c, Rect::from_points(&path.points));
            }
            egui::Shape::Circle(circle) => {
                let c = if circle.fill != Color32::TRANSPARENT {
                    circle.fill
                } else {
                    circle.stroke.color
                };
                record(
                    c,
                    Rect::from_center_size(
                        circle.center,
                        vec2(circle.radius * 2., circle.radius * 2.),
                    ),
                );
            }
            egui::Shape::Mesh(mesh)
                if mesh.texture_id == egui::TextureId::Managed(0) && !mesh.vertices.is_empty() =>
            {
                let pts: Vec<Pos2> = mesh.vertices.iter().map(|v| v.pos).collect();
                record(mesh.vertices[0].color, Rect::from_points(&pts));
            }
            egui::Shape::Vec(list) => {
                for inner in list {
                    visit(inner, clip, target, color, bounds, icon_clip);
                }
            }
            _ => {}
        }
    }
    let mut color = None;
    let mut painted = Rect::NOTHING;
    let mut clip = None;
    for clipped in &out.shapes {
        visit(
            &clipped.shape,
            clipped.clip_rect,
            target,
            &mut color,
            &mut painted,
            &mut clip,
        );
    }
    Some((color?, painted, clip?))
}

#[test]
fn open_panel_buttons_keep_legacy_glyph_tint_and_expose_their_state() {
    let (mut viewer, ctx) = fixture(false);
    let physical = vec2(1139., 586.);
    for open in [false, true] {
        viewer.agent.visible = open;
        viewer.explorer = open;
        viewer.filmstrip = open;
        viewer.info = open;
        for _ in 0..3 {
            frame(&mut viewer, &ctx, physical, 1., vec![]);
        }
        let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
        let access = out.platform_output.accesskit_update.as_ref().unwrap();
        for name in [
            "Toggle AI assistant",
            "Toggle Explorer",
            "Filmstrip",
            "Info",
        ] {
            let node = access
                .nodes
                .iter()
                .find_map(|(_, node)| (node.label() == Some(name)).then_some(node))
                .unwrap_or_else(|| panic!("Missing toolbar control {name}"));
            assert_eq!(node.toggled(), Some(open.into()), "{name}");
            let b = bounds(&out, name);
            let (color, _, _) = vector_icon_in(&out, b)
                .unwrap_or_else(|| panic!("Missing toolbar vector icon for {name}"));
            assert_eq!(color, crate::ui_chrome::DIMMED, "{name} open={open}");
        }
    }
}

#[test]
fn more_button_tint_and_accessible_state_follow_repeated_activation() {
    for physical in [vec2(590., 600.), vec2(1139., 670.)] {
        let (mut viewer, ctx) = fixture(false);
        for _ in 0..3 {
            frame(&mut viewer, &ctx, physical, 1., vec![]);
        }
        for expected in [true, false, true] {
            let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
            pointer(
                &mut viewer,
                &ctx,
                physical,
                1.,
                bounds(&out, "MORE").center(),
            );
            let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
            let more = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find_map(|(_, node)| (node.label() == Some("MORE")).then_some(node))
                .expect("More toolbar control");
            let (color, _, _) =
                vector_icon_in(&out, bounds(&out, "MORE")).expect("More toolbar vector icon");
            assert_eq!(more.is_expanded(), Some(expected), "{physical:?}");
            assert_eq!(more.toggled(), Some(expected.into()), "{physical:?}");
            assert_eq!(color == ACCENT, expected, "{physical:?}");
            assert_eq!(egui::Popup::is_any_open(&ctx), expected, "{physical:?}");
        }
    }
}

#[test]
fn image_context_menu_matches_reference_geometry_and_backs_out_one_level() {
    let (mut viewer, ctx) = fixture(true);
    viewer.nav.wipe = false;
    let screen = vec2(1139., 586.);
    for pane in [Pane::Primary, Pane::Compare] {
        let index = pane.index();
        viewer.panes[index].presented = Some(Presented {
            path: viewer.nav.files[index].clone(),
            texture: ctx.load_texture(
                format!("context-test-{index}"),
                ColorImage::filled([8, 6], ACCENT),
                TextureOptions::LINEAR,
            ),
            preview_size: [8, 6],
            source_size: [8, 6],
            file_bytes: 1,
            stamp: decoder::SourceStamp::read(&std::env::current_exe().unwrap()).unwrap(),
            backend: decoder::DecodeBackend::Portable,
            description: "Authored test image".into(),
            editor_safe: true,
            analysis_bitmap: None,
        });
    }
    for _ in 0..3 {
        frame(&mut viewer, &ctx, screen, 1., vec![]);
    }
    let position = pos2(775., 220.);
    for pressed in [true, false] {
        frame(
            &mut viewer,
            &ctx,
            screen,
            1.,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    let out = frame(&mut viewer, &ctx, screen, 1., vec![]);
    let labels = [
        "Copy Image",
        "Copy File",
        "Copy File Path",
        "Open with",
        "Toggle Color Picker",
        "Rotate 90°",
        "Rename File...",
        "Delete File",
        "Open File Location",
    ];
    let rows = labels.map(|label| bounds(&out, label));
    assert!(
        rows.windows(2)
            .all(|pair| pair[0].bottom() <= pair[1].top())
    );
    assert_eq!(viewer.nav.active, Pane::Compare);
    assert_eq!(viewer.nav.selected, [Some(0), Some(1)]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    assert!(
        !nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Cut file"))
    );
    let pane = Viewer::image_pane_id(Pane::Compare);
    let pane_response = ctx.read_response(pane).unwrap();
    let popup = egui::Popup::default_response_id(&pane_response);
    let plate = ctx.memory(|memory| memory.area_rect(popup)).unwrap();
    assert!((plate.width() - 180.).abs() < 0.75, "{plate:?}");
    assert!((plate.height() - 271.6).abs() < 1., "{plate:?}");
    for (pair, step) in rows
        .windows(2)
        .zip([28., 28., 28., 31.2, 28., 31.2, 28., 31.2])
    {
        let distance = pair[1].center().y - pair[0].center().y;
        assert!(
            (distance - step).abs() < 1.,
            "row distance {distance} expected {step}"
        );
    }

    let hover = bounds(&out, "Open with").center();
    frame(
        &mut viewer,
        &ctx,
        screen,
        1.,
        vec![egui::Event::PointerMoved(hover)],
    );
    let menu_node = |output: &egui::FullOutput, name: &str| {
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(name))
    };
    let child = "Choose another app...";
    let nested = frame(&mut viewer, &ctx, screen, 1., vec![]);
    assert!(menu_node(&nested, child));
    let child_popup =
        egui::containers::menu::MenuState::from_id(&ctx, popup, |menu| menu.open_item.unwrap());
    let child_plate = ctx.memory(|memory| memory.area_rect(child_popup)).unwrap();
    assert!(
        (179.25..=200.).contains(&child_plate.width()),
        "{child_plate:?}"
    );
    let command_step =
        bounds(&nested, "Manage external apps...").center().y - bounds(&nested, child).center().y;
    assert!((command_step - 28.).abs() < 1., "{command_step}");

    let escape = |pressed| egui::Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    frame(&mut viewer, &ctx, screen, 1., vec![escape(true)]);
    // The second key-down simulates OS auto-repeat while the same key is held.
    frame(&mut viewer, &ctx, screen, 1., vec![escape(true)]);
    frame(&mut viewer, &ctx, screen, 1., vec![escape(false)]);
    let back = frame(&mut viewer, &ctx, screen, 1., vec![]);
    assert!(egui::Popup::is_id_open(&ctx, popup));
    assert!(menu_node(&back, "Copy Image"));
    assert!(
        !menu_node(&back, child),
        "the stationary pointer reopened the submenu"
    );
    assert_eq!(focused_name(&ctx, &back).as_deref(), Some("Open with"));

    menu_key_at(&mut viewer, &ctx, screen, 1., Key::Enter, Modifiers::NONE);
    let reopened = frame(&mut viewer, &ctx, screen, 1., vec![]);
    assert!(
        menu_node(&reopened, child),
        "the focused trigger should reopen its child"
    );
    menu_key_at(&mut viewer, &ctx, screen, 1., Key::Escape, Modifiers::NONE);
    assert!(egui::Popup::is_id_open(&ctx, popup));
    menu_key_at(&mut viewer, &ctx, screen, 1., Key::Escape, Modifiers::NONE);
    assert!(!egui::Popup::is_id_open(&ctx, popup));
    assert!(ctx.memory(|memory| memory.has_focus(pane)));

    for pressed in [true, false] {
        frame(
            &mut viewer,
            &ctx,
            screen,
            1.,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    let out = frame(&mut viewer, &ctx, screen, 1., vec![]);
    pointer(
        &mut viewer,
        &ctx,
        screen,
        1.,
        bounds(&out, "Toggle Color Picker").center(),
    );
    assert!(viewer.preferences.color_picker);
    assert!(!egui::Popup::is_any_open(&ctx));
}

#[test]
fn more_submenus_follow_hover_and_toggle_closed_without_reopening() {
    let physical = vec2(1536., 816.);
    let (mut viewer, ctx) = fixture(false);
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    pointer(
        &mut viewer,
        &ctx,
        physical,
        1.,
        bounds(&out, "MORE").center(),
    );

    let settle = |viewer: &mut Viewer, event: Option<egui::Event>| {
        frame(viewer, &ctx, physical, 1., event.into_iter().collect());
        frame(viewer, &ctx, physical, 1., vec![]);
        frame(viewer, &ctx, physical, 1., vec![])
    };
    let out = settle(&mut viewer, None);
    let preferences = bounds(&out, "Viewer preferences").center();
    let external = bounds(&out, "Open externally").center();
    let expanded = |out: &egui::FullOutput, label: &str| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some(label) && node.is_expanded() == Some(true))
    };

    let out = settle(&mut viewer, Some(egui::Event::PointerMoved(preferences)));
    assert!(expanded(&out, "Viewer preferences"));
    let out = settle(&mut viewer, Some(egui::Event::PointerMoved(external)));
    assert!(expanded(&out, "Open externally"));
    assert!(!expanded(&out, "Viewer preferences"));

    pointer(&mut viewer, &ctx, physical, 1., external);
    let out = settle(&mut viewer, None);
    assert!(!expanded(&out, "Open externally"));
    assert!(egui::Popup::is_any_open(&ctx));

    let out = settle(&mut viewer, Some(egui::Event::PointerMoved(preferences)));
    assert!(expanded(&out, "Viewer preferences"));
    let out = settle(&mut viewer, Some(egui::Event::PointerMoved(pos2(8., 100.))));
    assert!(!expanded(&out, "Viewer preferences"));
}

#[test]
fn wide_more_pointer_reaches_the_command_row_without_activating_the_stage() {
    let physical = vec2(1139., 586.);
    let (mut viewer, ctx) = fixture(false);
    viewer.components = crate::components_ui::Panel::new(&std::collections::BTreeMap::from([(
        focusview_components::catalog::LIBRARY.to_owned(),
        true,
    )]));
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    pointer(
        &mut viewer,
        &ctx,
        physical,
        1.,
        bounds(&out, "MORE").center(),
    );
    for _ in 0..3 {
        frame(&mut viewer, &ctx, physical, 1., vec![]);
    }
    let out = frame(&mut viewer, &ctx, physical, 1., vec![]);
    let selected = viewer.nav.selected;
    pointer(
        &mut viewer,
        &ctx,
        physical,
        1.,
        bounds(&out, "Local library…").center(),
    );
    assert!(viewer.library.visible);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(viewer.nav.selected, selected);
}

fn frame(
    viewer: &mut Viewer,
    ctx: &egui::Context,
    physical: egui::Vec2,
    scale: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.set_pixels_per_point(scale);
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, physical / scale)),
            events,
            ..Default::default()
        },
        |ui| {
            viewer.input(ui.ctx());
            viewer.top_bar(ui);
            viewer.stage(ui);
            crate::ui_chrome::reveal_toolbar(ui.ctx());
            viewer.bottom_bar(ui);
        },
    );
    out.textures_delta.clear();
    out
}

fn bounds(out: &egui::FullOutput, name: &str) -> Rect {
    let node = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|(_, node)| node)
        .find(|node| node.label() == Some(name))
        .unwrap_or_else(|| panic!("Missing viewer command {name}"));
    let b = node.bounds().unwrap();
    Rect::from_min_max(
        pos2(b.x0 as f32, b.y0 as f32),
        pos2(b.x1 as f32, b.y1 as f32),
    )
}

fn pointer(viewer: &mut Viewer, ctx: &egui::Context, physical: egui::Vec2, scale: f32, pos: Pos2) {
    for pressed in [true, false] {
        frame(
            viewer,
            ctx,
            physical,
            scale,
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

fn visible(out: &egui::FullOutput, ctx: &egui::Context, name: &str, caption: &str) {
    let focused_id = ctx.memory(|m| m.focused());
    let b = focused_id
        .and_then(|fid| {
            out.platform_output
                .accesskit_update
                .as_ref()?
                .nodes
                .iter()
                .find(|(id, node)| id.0 == fid.value() && node.label() == Some(name))
                .and_then(|(_, node)| node.bounds())
                .map(|b| {
                    Rect::from_min_max(
                        pos2(b.x0 as f32, b.y0 as f32),
                        pos2(b.x1 as f32, b.y1 as f32),
                    )
                })
        })
        .unwrap_or_else(|| bounds(out, name));
    assert!(
        ctx.content_rect().expand(0.5).contains_rect(b),
        "Viewer {name} outside owner: {b:?}; viewport={:?}",
        ctx.content_rect()
    );
    assert!(
        b.width() >= 31.9 && b.height() >= 31.9,
        "Viewer {name} target too small: {b:?}"
    );
    if let Some((clip, text)) = out.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text)
            if text.galley.text() == caption
                && b.expand(2.).contains(text.visual_bounding_rect().center()) =>
        {
            Some((shape.clip_rect, text))
        }
        _ => None,
    }) {
        assert_eq!(text.galley.rows.len(), 1, "Viewer caption {caption} wraps");
        assert!(!text.galley.elided, "Viewer caption {caption} is elided");
        let painted = text.visual_bounding_rect();
        assert!(
            clip.expand(0.5).contains_rect(painted)
                && ctx.content_rect().expand(0.5).contains_rect(painted),
            "Viewer caption {caption} clipped: {painted:?}"
        );
        return;
    }
    if crate::ui_chrome::Icon::from_glyph(caption).is_some() {
        let (_, painted, clip) = vector_icon_in(out, b)
            .unwrap_or_else(|| panic!("Viewer vector icon for {name} ({caption}) is not painted"));
        assert!(
            clip.expand(0.5).contains_rect(painted)
                && ctx.content_rect().expand(0.5).contains_rect(painted),
            "Viewer vector icon {name} clipped: {painted:?} vs {clip:?}"
        );
        return;
    }
    panic!("Viewer caption {caption} is not painted");
}

#[test]
fn narrow_layout_viewer_primary_captions_fit_actual_physical_owners_at_every_ten_percent() {
    for physical in [vec2(600., 580.), vec2(1050., 580.)] {
        for step in 10..=20 {
            let scale = step as f32 / 10.;
            for comparison in [false, true] {
                let (mut viewer, ctx) = fixture(comparison);
                for _ in 0..3 {
                    frame(&mut viewer, &ctx, physical, scale, vec![]);
                }
                let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
                assert!((ctx.content_rect().size() - physical / scale).length() < 0.5);
                for (name, caption) in [("Edit image", "\u{e70f}"), ("MORE", "\u{e712}")] {
                    visible(&out, &ctx, name, caption);
                }
                let stage = viewer.last_stage.unwrap();
                assert!(
                    stage.height() >= 100. && stage.width() >= 250.,
                    "Viewer commands consume stage at{physical:?}/{scale}/{comparison}: {stage:?}"
                );
            }
        }
    }
}

#[test]
fn narrow_layout_viewer_more_keeps_secondary_actions_and_comparison_keyboard_reachable() {
    for scale in [1., 1.5, 2.] {
        for comparison in [false, true] {
            let physical = vec2(600., 580.);
            let (mut viewer, ctx) = fixture(comparison);
            let selected = viewer.nav.selected;
            for _ in 0..3 {
                frame(&mut viewer, &ctx, physical, scale, vec![]);
            }
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            visible(&out, &ctx, "MORE", "\u{e712}");
            pointer(
                &mut viewer,
                &ctx,
                physical,
                scale,
                bounds(&out, "MORE").center(),
            );
            for _ in 0..3 {
                frame(&mut viewer, &ctx, physical, scale, vec![]);
            }
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            for (name, caption) in [
                ("Add image to favorites", "☆"),
                ("Fit image to window", "Fit"),
                ("Filmstrip", "Filmstrip"),
                ("Info", "Info"),
            ] {
                visible(&out, &ctx, name, caption);
            }
            if comparison {
                for name in ["Link", "Wipe", "Comparison wipe position"] {
                    let b = bounds(&out, name);
                    assert!(
                        b.left() >= 0. && b.right() <= physical.x / scale + 0.5,
                        "Comparison control outside scrollable popup: {name} {b:?}"
                    );
                }
            }
            pointer(
                &mut viewer,
                &ctx,
                physical,
                scale,
                bounds(&out, "Info").center(),
            );
            assert!(viewer.info, "The actual secondary Info action did not run");
            assert_eq!(viewer.nav.selected, selected);
            frame(
                &mut viewer,
                &ctx,
                physical,
                scale,
                vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            frame(
                &mut viewer,
                &ctx,
                physical,
                scale,
                vec![egui::Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed: false,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            assert!(!egui::Popup::is_any_open(&ctx));
            if comparison {
                ctx.memory_mut(|memory| {
                    memory.request_focus(crate::ui_accessibility::wipe_divider_id())
                });
                let before = viewer.nav.wipe_fraction;
                let generations = viewer.nav.generations;
                frame(
                    &mut viewer,
                    &ctx,
                    physical,
                    scale,
                    vec![egui::Event::Key {
                        key: Key::ArrowRight,
                        physical_key: Some(Key::ArrowRight),
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::SHIFT,
                    }],
                );
                assert!(
                    viewer.nav.wipe_fraction > before,
                    "Compact comparison lost keyboard wipe"
                );
                assert_eq!(viewer.nav.generations, generations);
            }
        }
    }
}

#[test]
fn compact_viewer_more_scrolls_keyboard_focus_to_secondary_comparison_controls() {
    for scale in [1., 1.5, 2.] {
        let physical = vec2(600., 580.);
        let (mut viewer, ctx) = fixture(true);
        for _ in 0..3 {
            frame(&mut viewer, &ctx, physical, scale, vec![]);
        }
        let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
        pointer(
            &mut viewer,
            &ctx,
            physical,
            scale,
            bounds(&out, "MORE").center(),
        );
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..70 {
            for pressed in [true, false] {
                frame(
                    &mut viewer,
                    &ctx,
                    physical,
                    scale,
                    vec![egui::Event::Key {
                        key: Key::Tab,
                        physical_key: Some(Key::Tab),
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
            for _ in 0..2 {
                frame(&mut viewer, &ctx, physical, scale, vec![]);
            }
            let out = frame(&mut viewer, &ctx, physical, scale, vec![]);
            let Some(id) = ctx.memory(|m| m.focused()) else {
                continue;
            };
            let focused = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(node_id, _)| node_id.0 == id.value())
                .map(|(_, node)| node);
            let Some(name) = focused.and_then(|node| node.label()) else {
                continue;
            };
            if ![
                "Filmstrip",
                "Info",
                "Link",
                "Wipe",
                "Comparison wipe position",
            ]
            .contains(&name)
            {
                continue;
            }
            let b = bounds(&out, name);
            assert!(
                ctx.content_rect().expand(0.5).contains_rect(b),
                "Focused {name} outside owner at{scale}: {b:?}"
            );
            let caption = if name == "Comparison wipe position" {
                "Wipe"
            } else {
                name
            };
            let painted = out.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => shape
                    .clip_rect
                    .expand(0.5)
                    .contains_rect(text.visual_bounding_rect()),
                _ => false,
            });
            assert!(
                painted,
                "Focused secondary {name} is clipped or unpainted at{scale}"
            );
            seen.insert(name.to_owned());
            if seen.len() == 5 {
                break;
            }
        }
        assert_eq!(
            seen.len(),
            5,
            "Tab did not reach all secondary comparison controls at{scale}: {seen:?}"
        );
        assert!(viewer.nav.compare && viewer.nav.wipe);
        assert_eq!(viewer.nav.selected, [Some(0), Some(1)]);
    }
}

#[test]
fn tab_from_a_focused_image_reveals_a_toolbar_fitted_to_the_actions() {
    let (mut viewer, ctx) = fixture(false);
    let mut draw = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(748., 586.))),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.input(ui.ctx());
                viewer.top_bar(ui);
                viewer.stage(ui);
                viewer.bottom_bar(ui);
            },
        );
        out.textures_delta.clear();
        out
    };
    for _ in 0..3 {
        draw(vec![]);
    }
    let initial = draw(vec![]);
    let tree = &initial
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    assert!(!tree.iter().any(|(_, node)| node.label() == Some("MORE")));
    let pane = tree
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|name| name.starts_with("LEFT image pane"))
        })
        .unwrap()
        .0;
    // SAFETY: round-trip the actual high-entropy egui ID published to AccessKit.
    let pane_id = unsafe { egui::Id::from_high_entropy_bits(pane.0) };
    ctx.memory_mut(|memory| memory.request_focus(pane_id));
    assert!(ctx.egui_wants_keyboard_input());
    let mut out = draw(vec![egui::Event::Key {
        key: Key::Tab,
        physical_key: Some(Key::Tab),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("MORE"))
    );
    // A person can pause between Tab presses; the hover-only 160 ms timeout
    // must not hide keyboard-discovered commands before they can be reached.
    for _ in 0..24 {
        out = draw(vec![]);
    }
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("MORE"))
    );
    let bar = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.corner_radius == egui::CornerRadius::same(10)
                    && rect.fill == PANEL
                    && rect.stroke.color == DIVIDER =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("actual floating toolbar frame");
    let first = bounds(&out, "Add image to favorites");
    let last = bounds(&out, "Info");
    assert!(
        (first.left() - bar.left() - 7.).abs() < 1.,
        "{first:?}, {bar:?}"
    );
    assert!(
        (bar.right() - last.right() - 7.).abs() < 1.,
        "{last:?}, {bar:?}"
    );
    for (_, node) in &out.platform_output.accesskit_update.as_ref().unwrap().nodes {
        if matches!(node.label(), Some("Previous image" | "Next image"))
            && let Some(b) = node.bounds()
        {
            assert!(!bar.contains(pos2(
                ((b.x0 + b.x1) * 0.5) as f32,
                ((b.y0 + b.y1) * 0.5) as f32
            )));
        }
    }
    assert!((bar.height() - 42.).abs() < 0.1, "toolbar height {bar:?}");
}

#[test]
fn compare_active_frame_draws_single_pane_or_unified_linked_hairline_and_skips_wipe() {
    let (mut viewer, ctx) = fixture(true);
    let screen = vec2(1000., 600.);
    let accent_rects = |out: &egui::FullOutput| -> Vec<Rect> {
        out.shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r)
                    if r.fill == Color32::TRANSPARENT
                        && r.stroke.color == crate::ui_chrome::ACCENT
                        && (r.stroke.width - 1.).abs() < 0.01 =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect()
    };

    // 1. Wipe mode never draws the side-by-side active-pane rectangle.
    viewer.nav.wipe = true;
    viewer.preferences.compare_active_frame = true;
    let out = frame(&mut viewer, &ctx, screen, 1., vec![]);
    assert!(
        accent_rects(&out).is_empty(),
        "Wipe mode must stay untouched"
    );

    // 2. Side-by-side unlinked: 1 px industrial accent frame around active pane only.
    viewer.nav.wipe = false;
    viewer.nav.linked = false;
    viewer.nav.active = Pane::Primary;
    let out_left = frame(&mut viewer, &ctx, screen, 1., vec![]);
    let left_rects = accent_rects(&out_left);
    assert_eq!(left_rects.len(), 1);
    assert!(left_rects[0].right() <= 502., "{left_rects:?}");

    viewer.nav.active = Pane::Compare;
    let out_right = frame(&mut viewer, &ctx, screen, 1., vec![]);
    let right_rects = accent_rects(&out_right);
    assert_eq!(right_rects.len(), 1);
    assert!(right_rects[0].left() >= 498., "{right_rects:?}");

    // 3. Side-by-side linked: single unified 1 px accent frame spanning left + right stage.
    viewer.nav.linked = true;
    let out_linked = frame(&mut viewer, &ctx, screen, 1., vec![]);
    let linked_rects = accent_rects(&out_linked);
    assert_eq!(linked_rects.len(), 1);
    assert_eq!(
        linked_rects[0],
        left_rects[0].union(right_rects[0]),
        "Linked Compare should draw one unified frame around both panes"
    );

    // 4. Setting disabled in General preferences removes the frame.
    viewer.preferences.compare_active_frame = false;
    let out_off = frame(&mut viewer, &ctx, screen, 1., vec![]);
    assert!(accent_rects(&out_off).is_empty());
}
