use super::*;
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

fn settle(panel: &mut LibraryPanel, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        panel.poll(ctx);
        if !panel.busy && panel.query_at.is_none() {
            break;
        }
        assert!(Instant::now() < deadline, "{}", panel.status);
        std::thread::yield_now();
    }
}

fn frame(
    panel: &mut LibraryPanel,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1050., 580.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            panel.file_job_controls(ui, true);
            panel.show_album_draft(ctx);
        },
    );
    output.textures_delta.clear(); // This headless harness has no renderer.
    output
}

fn point(output: &egui::FullOutput, label: &str, role: egui::accesskit::Role) -> egui::Pos2 {
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label) && node.role() == role)
        .unwrap_or_else(|| {
            let nodes: Vec<_> = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .map(|(_, node)| (node.role(), node.label(), node.value(), node.bounds()))
                .collect();
            panic!("Missing {role:?} {label}; nodes={nodes:?}")
        })
        .1
        .bounds()
        .unwrap();
    egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.) as f32,
        ((bounds.y0 + bounds.y1) / 2.) as f32,
    )
}

fn click(panel: &mut LibraryPanel, ctx: &egui::Context, pos: egui::Pos2) -> egui::FullOutput {
    for pressed in [true, false] {
        frame(
            panel,
            ctx,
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
    frame(panel, ctx, vec![])
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        })
        .collect()
}

#[test]
fn selection_menu_keeps_its_width_and_returns_focus_on_escape() {
    use egui::accesskit::Role;

    let ctx = egui::Context::default();
    crate::viewer::Viewer::set_theme(&ctx);
    ctx.enable_accesskit();
    let mut panel = LibraryPanel::default();
    panel
        .slide_selection
        .toggle(0, PathBuf::from("owned-fixture.png"))
        .unwrap();

    let initial = frame(&mut panel, &ctx, vec![]);
    let label = "SELECTED ACTIONS (1)";
    let trigger = point(&initial, label, Role::Button);
    let trigger_id = initial
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap()
        .0;

    click(&mut panel, &ctx, trigger);
    let open = frame(&mut panel, &ctx, vec![]);
    let copy_bounds = open
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some("Copy to folder…"))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    assert!(copy_bounds.width() >= 164.);

    frame(&mut panel, &ctx, key(egui::Key::Escape));
    let closed = frame(&mut panel, &ctx, vec![]);
    let tree = closed.platform_output.accesskit_update.unwrap();
    assert_eq!(tree.focus, trigger_id);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Copy to folder…"))
    );
    assert_eq!(panel.slide_selection.len(), 1);
}

#[test]
fn selected_album_dialog_keeps_pointer_edit_focus_and_commits_captured_members() {
    use egui::accesskit::Role;
    for keyboard_create in [false, true] {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-album-menu-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let sources: Vec<_> = (0..4)
            .map(|index| {
                let path = root.join(format!("owned-{index}.png"));
                let bytes = format!("Owned catalog-only fixture {index}").into_bytes();
                fs::write(&path, &bytes).unwrap();
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                (path, bytes, modified)
            })
            .collect();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut panel = LibraryPanel::with_active_service_for_test(root.join("catalog.ron"));
        settle(&mut panel, &ctx);
        panel.send(Command::RebuildRoot(root.clone()));
        settle(&mut panel, &ctx);
        let view = panel.view.as_ref().unwrap();
        assert_eq!(view.entries.len(), 4);
        for index in [2, 0] {
            panel
                .slide_selection
                .toggle_entry(index, &view.entries[index])
                .unwrap();
        }
        let captured = panel.slide_selection.snapshot();
        assert_eq!(captured.len(), 2);
        let out = frame(&mut panel, &ctx, vec![]);
        let album = point(&out, "Album…", Role::Button);
        click(&mut panel, &ctx, album);
        // Settle the dialog's measured placement before taking the input bounds.
        frame(&mut panel, &ctx, vec![]);
        let out = frame(&mut panel, &ctx, vec![]);
        let edit = point(&out, "Album name", Role::TextInput);
        eprintln!("Album field visible before pointer click: {edit:?}");
        let out = click(&mut panel, &ctx, edit);
        point(&out, "Album name", Role::TextInput);
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(egui::Id::new("library-selected-album-name"))
        );
        let out = frame(
            &mut panel,
            &ctx,
            vec![egui::Event::Text("Owned Group বাংলা".into())],
        );
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == Role::TextInput
                    && node.label() == Some("Album name")
                    && node.value() == Some("Owned Group বাংলা"))
        );
        assert_eq!(panel.slide_selection.snapshot(), captured);
        panel.slide_selection.clear();
        if keyboard_create {
            frame(&mut panel, &ctx, key(egui::Key::Tab));
            frame(&mut panel, &ctx, key(egui::Key::Enter));
        } else {
            let create = point(&out, "Create", Role::Button);
            click(&mut panel, &ctx, create);
        }
        assert!(panel.busy, "Create did not submit the selected album");
        let closed = frame(&mut panel, &ctx, vec![]);
        assert!(
            !closed
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == Role::TextInput
                    && node.label() == Some("Album name")),
            "Create must close the album dialog"
        );
        settle(&mut panel, &ctx);
        let view = panel.view.as_ref().unwrap();
        let id = panel.query.album.expect("Created album was not selected");
        assert_eq!(panel.target_album, Some(id));
        assert_eq!(
            view.entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            captured
        );
        assert!(
            view.albums
                .iter()
                .any(|album| album.0 == id && album.1 == "Owned Group বাংলা" && album.2 == 2)
        );
        panel.guard_close(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.service.is_some() {
            panel.poll(&ctx);
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let (store, catalog) =
            focusview_library::Store::open(root.join("catalog.ron"), Limits::default()).unwrap();
        assert_eq!(
            catalog
                .albums
                .iter()
                .find(|album| album.id == id)
                .unwrap()
                .paths,
            captured
        );
        drop(store);
        for (path, bytes, modified) in sources {
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
        }
        let resolved = root.canonicalize().unwrap();
        assert_eq!(
            resolved.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            resolved
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-album-menu-")
        );
        fs::remove_dir_all(resolved).unwrap();
    }
}
