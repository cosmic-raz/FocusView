use super::*;

fn menu_context() -> egui::Context {
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&egui::FontFamily::Proportional].clone();
    fonts.families.insert(
        egui::FontFamily::Name(crate::ui_chrome::ICON_FONT.into()),
        fallback,
    );
    ctx.set_fonts(fonts);
    ctx
}

fn frame(
    menu: &mut Menu,
    ctx: &egui::Context,
    paths: &Paths,
    events: Vec<egui::Event>,
    size: egui::Vec2,
) -> (egui::FullOutput, Option<Action>) {
    let mut chosen = None;
    let mut out = ctx.run_ui(
        egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            chosen = menu.content(ui, &Paths::default(), paths);
        },
    );
    menu.was_open = true;
    out.textures_delta.clear();
    (out, chosen)
}
fn key(key: Key, pressed: bool) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]
}
fn ready(
    menu: &mut Menu,
    ctx: &egui::Context,
    paths: &Paths,
    size: egui::Vec2,
) -> egui::FullOutput {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let (_, chosen) = frame(menu, ctx, paths, vec![], size);
        assert!(chosen.is_none());
        assert!(
            menu.order.error().is_none(),
            "{}",
            menu.order.error().unwrap_or_default()
        );
        if menu.order.data().is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "favorite projection did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    frame(menu, ctx, paths, vec![], size).0
}
fn wait_popup(run: &mut impl FnMut(Vec<egui::Event>) -> egui::FullOutput, count: usize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let out = run(vec![]);
        let expected = format!("{count} favorites");
        if out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| {
                node.role() == egui::accesskit::Role::Label
                    && node.value() == Some(expected.as_str())
            })
        {
            run(vec![]);
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "popup order did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[test]
fn virtualized_picker_can_reach_and_open_last_result_with_keyboard_without_path_io() {
    let root = std::env::temp_dir().join("favorite-picker-nonexistent");
    let paths: Paths = (0..250_000)
        .map(|i| root.join(format!("{i:06}-中文-ফটো.png")))
        .collect();
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut menu = Menu::default();
        let size = egui::vec2(1050. / scale, 580. / scale);
        ready(&mut menu, &ctx, &paths, size);
        assert!(ctx.memory(|m| m.has_focus(search_id())));
        frame(&mut menu, &ctx, &paths, key(Key::ArrowDown, true), size);
        frame(&mut menu, &ctx, &paths, key(Key::ArrowDown, false), size);
        assert_eq!(menu.selected, 1);
        let (out, _) = frame(&mut menu, &ctx, &paths, key(Key::End, true), size);
        frame(&mut menu, &ctx, &paths, key(Key::End, false), size);
        assert_eq!(menu.selected, paths.len() - 1);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let rendered: Vec<_> = nodes
            .iter()
            .map(|(_, node)| node)
            .filter(|n| {
                n.role() == egui::accesskit::Role::Button
                    && n.label().is_some_and(|l| l.starts_with("IMAGE / "))
            })
            .collect();
        assert!(!rendered.is_empty());
        assert!(
            rendered.len() < 20,
            "virtualized buttons: {}",
            rendered.len()
        );
        let last = rendered
            .iter()
            .find(|n| n.label().unwrap().contains("249999-"))
            .expect("last row rendered");
        let rect = last.bounds().unwrap();
        assert!(
            rect.y0 >= 0. && rect.y1 <= f64::from(size.y),
            "last row on screen: {rect:?}"
        );
        wait_availability(&mut menu, &ctx, &paths, size);
        let (_, chosen) = frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
        assert!(chosen.is_none());
        assert_eq!(menu.removal.as_ref().unwrap().path, paths[249_999]);
        frame(&mut menu, &ctx, &paths, key(Key::Enter, false), size);
        let (_, removed) = frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
        assert_eq!(
            removed,
            Some(Action::Remove {
                path: paths[249_999].clone(),
                folder: false
            })
        );
    }
}
#[test]
fn incremental_search_is_bounded_resets_stale_matches_and_reuses_immutable_snapshots() {
    let root = std::env::temp_dir().join("favorite-filter-nonexistent");
    let paths: Paths = (0..30_000)
        .map(|i| {
            root.join(format!(
                "{i:05}-{}.png",
                if i % 2 == 0 {
                    "বাংলা"
                } else {
                    "other"
                }
            ))
        })
        .collect();
    let empty = Paths::default();
    let mut menu = Menu {
        query: "বাংলা".into(),
        ..Default::default()
    };
    menu.refresh(&empty, &paths);
    let ctx = egui::Context::default();
    menu.order.sync(
        &ctx,
        crate::favorite_projection_runtime::Capture {
            folders: empty.clone(),
            images: paths.clone(),
        },
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while menu.order.data().is_none() {
        menu.order.poll(&ctx);
        assert!(menu.order.error().is_none());
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    menu.filter_batch();
    assert!(menu.scanned > 0 && menu.scanned <= 1024);
    assert!(menu.scanned < paths.len());
    let scanned = menu.scanned;
    menu.refresh(&empty, &paths);
    assert_eq!(menu.scanned, scanned);
    assert!(menu.images.same_snapshot(&paths));
    menu.query = "29999".into();
    menu.refresh(&empty, &paths);
    assert_eq!(menu.scanned, 0);
    assert!(menu.matches.is_empty());
    while menu.scanned < menu.total() {
        let before = menu.scanned;
        menu.filter_batch();
        assert!(menu.scanned - before <= 1024);
    }
    assert_eq!(menu.matches, vec![29_999]);
    menu.query.clear();
    menu.refresh(&empty, &paths);
    menu.filter_batch();
    assert_eq!(menu.count(), paths.len());
    assert!(menu.matches.is_empty());
    let mut changed = paths.clone();
    changed.toggle(root.join("new.png")).unwrap();
    menu.refresh(&empty, &changed);
    assert_eq!(menu.scanned, 0);
    assert_eq!(menu.total(), 30_001);
}
#[test]
fn actual_popup_initial_search_focus_escape_and_snapshot_release() {
    let root = std::env::temp_dir().join("favorite-popup-no-io");
    let paths: Paths = (0..1000).map(|i| root.join(format!("{i}.png"))).collect();
    let ctx = menu_context();
    ctx.enable_accesskit();
    let mut menu = Menu::default();
    let mut run = |events: Vec<egui::Event>| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1050., 580.),
                )),
                ..Default::default()
            },
            |ui| {
                assert!(menu.button(ui, &Paths::default(), &paths, None).is_none());
            },
        );
        out.textures_delta.clear();
        out
    };
    let out = run(vec![]);
    let rect = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.label() == Some("Favorites"))
        .unwrap()
        .bounds()
        .unwrap();
    let pos = egui::pos2(
        ((rect.x0 + rect.x1) / 2.) as f32,
        ((rect.y0 + rect.y1) / 2.) as f32,
    );
    for pressed in [true, false] {
        run(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    wait_popup(&mut run, 1000);
    assert!(egui::Popup::is_any_open(&ctx));
    assert!(ctx.memory(|m| m.has_focus(search_id())));
    run(key(Key::Escape, true));
    run(key(Key::Escape, false));
    run(vec![]);
    assert!(!egui::Popup::is_any_open(&ctx));
    drop(run);
    assert!(menu.images.is_empty());
    assert!(menu.matches.is_empty());
}
#[test]
fn native_long_parent_path_keeps_filename_visible_and_full_path_accessible() {
    let path = std::env::temp_dir()
        .join("very-long-owned-parent-".repeat(8))
        .join("02-portrait.png");
    let paths = Paths::from(vec![path.clone()]);
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut menu = Menu::default();
        let size = egui::vec2(1050. / scale, 580. / scale);
        ready(&mut menu, &ctx, &paths, size);
        let (out, _) = frame(&mut menu, &ctx, &paths, vec![], size);
        let (text, clip) = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text().starts_with("IMAGE / 02-portrait.png") =>
                {
                    Some((
                        text.galley.rect.translate(text.pos.to_vec2()),
                        shape.clip_rect,
                    ))
                }
                _ => None,
            })
            .expect("the favorite filename must lead its painted row");
        assert!(
            clip.contains_rect(text),
            "filename clipped at{scale}: {text:?}/{clip:?}"
        );
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|(_, node)| node)
                .any(|node| node.role() == egui::accesskit::Role::Button
                    && node
                        .label()
                        .is_some_and(|label| label.contains(&crate::browser::display_path(&path))))
        );
    }
}
#[test]
fn available_favorite_opens_captured_source_and_duplicates_show_parents() {
    let root = std::env::temp_dir().join(format!(
        "focusview-favorite-ui-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("owned-source.png");
    std::fs::write(&path, b"authored favorite UI proof").unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let paths: Paths = vec![path.clone()].into();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut menu = Menu::default();
    let size = egui::vec2(1050., 580.);
    ready(&mut menu, &ctx, &paths, size);
    wait_availability(&mut menu, &ctx, &paths, size);
    let (_, chosen) = frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
    assert_eq!(chosen, Some(Action::Open(path.clone())));
    menu.close();
    let duplicates: Paths = vec![root.join("A/same.png"), root.join("B/same.png")].into();
    let out = ready(&mut menu, &ctx, &duplicates, size);
    let labels: Vec<_> = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, n)| n.label())
        .collect();
    for path in duplicates.iter() {
        let expected = format!(
            "IMAGE / same.png — {}",
            crate::favorite_labels::parent_label(path)
        );
        assert!(
            labels.iter().any(|s| s.starts_with(&expected)),
            "{expected}"
        );
    }
    menu.close();
    drop(menu);
    assert_eq!(std::fs::read(&path).unwrap(), b"authored favorite UI proof");
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
    let resolved = root.canonicalize().unwrap();
    assert_eq!(
        resolved.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        resolved
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("focusview-favorite-ui-")
    );
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(root).unwrap();
}
#[test]
fn keyboard_menu_open_does_not_activate_first_favorite_on_the_same_enter_event() {
    let paths = Paths::from(vec![std::env::temp_dir().join("favorite-enter-no-io.png")]);
    let current = std::env::temp_dir().join("favorite-current-folder-no-io");
    for scale in [1., 1.5, 2.] {
        let ctx = menu_context();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut menu = Menu::default();
        let mut run = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1050. / scale, 580. / scale),
                    )),
                    ..Default::default()
                },
                |ui| {
                    assert!(
                        menu.button(ui, &Paths::default(), &paths, Some(&current))
                            .is_none(),
                        "opening the menu must not open a source or toggle the folder favorite"
                    );
                },
            );
            out.textures_delta.clear();
            out
        };
        run(vec![]);
        run(key(Key::Tab, true));
        run(key(Key::Tab, false));
        run(key(Key::Enter, true));
        run(key(Key::Enter, false));
        let out = run(vec![]);
        assert!(
            egui::Popup::is_any_open(&ctx),
            "keyboard opening must retain the popup"
        );
        assert!(
            ctx.memory(|m| m.has_focus(search_id())),
            "keyboard opening must focus search"
        );
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|(_, n)| n)
                .any(|n| n.label() == Some("Find favorites"))
        );
    }
}
#[test]
fn changed_snapshot_cannot_reuse_a_previous_rows_enter_target() {
    let root = std::env::temp_dir().join("favorite-snapshot-no-io");
    let old = Paths::from(vec![root.join("old-a.png"), root.join("old-b.png")]);
    let new = Paths::from(vec![root.join("new-a.png"), root.join("new-b.png")]);
    let ctx = egui::Context::default();
    let mut menu = Menu::default();
    let size = egui::vec2(1050., 580.);
    ready(&mut menu, &ctx, &old, size);
    let (_, chosen) = frame(&mut menu, &ctx, &new, key(Key::Enter, true), size);
    assert!(
        chosen.is_none(),
        "a pending/new projection must not redirect an old Enter event"
    );
    frame(&mut menu, &ctx, &new, key(Key::Enter, false), size);
    ready(&mut menu, &ctx, &new, size);
    wait_availability(&mut menu, &ctx, &new, size);
    let (_, chosen) = frame(&mut menu, &ctx, &new, key(Key::Enter, true), size);
    assert!(chosen.is_none());
    assert_eq!(menu.removal.as_ref().unwrap().path, new[0]);
}
#[test]
fn unavailable_favorite_removal_view_takes_keyboard_focus() {
    let paths: Paths = vec![std::env::temp_dir().join("favorite-focus-owned-missing.png")].into();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut menu = Menu::default();
    let size = egui::vec2(1050., 580.);
    ready(&mut menu, &ctx, &paths, size);
    wait_availability(&mut menu, &ctx, &paths, size);
    frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
    let (out, _) = frame(&mut menu, &ctx, &paths, key(Key::Enter, false), size);
    let focused = ctx
        .memory(|m| m.focused())
        .expect("The removal action must take keyboard focus");
    let node = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(id, _)| id.0 == focused.value())
        .expect("Focused removal control must be accessible");
    assert_eq!(node.1.label(), Some("Remove from favorites"));
}
#[test]
fn unavailable_favorite_back_keyboard_action_restores_search_without_removing() {
    let paths: Paths =
        vec![std::env::temp_dir().join("favorite-focus-back-owned-missing.png")].into();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut menu = Menu::default();
    let size = egui::vec2(1050., 580.);
    ready(&mut menu, &ctx, &paths, size);
    wait_availability(&mut menu, &ctx, &paths, size);
    frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
    frame(&mut menu, &ctx, &paths, key(Key::Enter, false), size);
    frame(&mut menu, &ctx, &paths, key(Key::Tab, true), size);
    frame(&mut menu, &ctx, &paths, key(Key::Tab, false), size);
    let (_, action) = frame(&mut menu, &ctx, &paths, key(Key::Enter, true), size);
    assert!(
        action.is_none(),
        "Enter on Back must not remove the favorite"
    );
    assert!(menu.removal.is_none());
    frame(&mut menu, &ctx, &paths, key(Key::Enter, false), size);
    assert!(ctx.memory(|m| m.has_focus(search_id())));
    assert_eq!(paths.len(), 1);
}
fn wait_availability(menu: &mut Menu, ctx: &egui::Context, paths: &Paths, size: egui::Vec2) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        frame(menu, ctx, paths, vec![], size);
        let p = menu.probe(menu.index(menu.selected).unwrap());
        if menu.availability.available(&p.path, p.folder).is_some() {
            break;
        }
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[test]
fn actual_favorite_popup_uses_window_space_for_multiple_complete_rows() {
    let paths: Paths = (0..1000)
        .map(|i| std::env::temp_dir().join(format!("favorite-popup-room-{i:04}.png")))
        .collect();
    for (scale, minimum) in [(1., 4), (1.5, 3), (2., 2)] {
        let ctx = menu_context();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut menu = Menu::default();
        let mut run = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1050. / scale, 580. / scale),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.add_space(150. / scale);
                    assert!(menu.button(ui, &Paths::default(), &paths, None).is_none());
                },
            );
            out.textures_delta.clear();
            out
        };
        let out = run(vec![]);
        let bounds = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.label() == Some("Favorites"))
            .unwrap()
            .bounds()
            .unwrap();
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.) as f32,
            ((bounds.y0 + bounds.y1) / 2.) as f32,
        );
        for pressed in [true, false] {
            run(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        wait_popup(&mut run, 1000);
        let out = run(vec![]);
        let complete = out
            .shapes
            .iter()
            .filter(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("IMAGE / ") => shape
                    .clip_rect
                    .contains_rect(text.galley.rect.translate(text.pos.to_vec2())),
                _ => false,
            })
            .count();
        assert!(
            complete >= minimum,
            "Only{complete} complete rows at{scale}; expected at least{minimum}"
        );
    }
}
