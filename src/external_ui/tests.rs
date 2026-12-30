use super::*;
use crate::preferences_runtime::{Event as SettingsEvent, Runtime as Settings};
use focusview_external_apps::App;
use std::{
    fs,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);
fn config() -> Config {
    Config {
        apps: vec![App {
            display_name: "Owned editor".into(),
            executable: r"C:\owned-unavailable\editor.exe".into(),
            ..Default::default()
        }],
        switch_to_external: true,
    }
}
fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(modifiers),
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        },
    ]
}
fn frame(
    panel: &mut Panel,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    writable: bool,
    size: egui::Vec2,
) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| {
            let _ = ui.button("Background action");
            assert!(panel.show(ui.ctx(), writable).is_none());
        },
    );
    out.textures_delta.clear();
    out
}
fn focused(out: &egui::FullOutput, ctx: &egui::Context) -> Option<String> {
    let id = ctx.memory(|m| m.focused())?;
    out.platform_output
        .accesskit_update
        .as_ref()?
        .nodes
        .iter()
        .find(|(node, _)| node.0 == id.value())
        .and_then(|(_, node)| node.label())
        .map(str::to_owned)
}
fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn external_manager_modal_wraps_both_directions_and_escape_discards_draft() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::new(config(), None);
    panel.open_manager(&ctx);
    let size = egui::vec2(1050., 580.);
    let out = frame(&mut panel, &ctx, vec![], true, size);
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    let out = frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
        true,
        size,
    );
    assert_eq!(
        focused(&out, &ctx).as_deref(),
        Some("Configure Owned editor")
    );
    frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, false, egui::Modifiers::NONE),
        true,
        size,
    );
    let out = frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, true, egui::Modifiers::SHIFT),
        true,
        size,
    );
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, false, egui::Modifiers::NONE),
        true,
        size,
    );
    panel.draft.rows[0].app.display_name = "Unsaved draft".into();
    let fields = panel.fields.clone();
    assert!(!fields.is_empty());
    frame(
        &mut panel,
        &ctx,
        key(egui::Key::Escape, true, egui::Modifiers::NONE),
        true,
        size,
    );
    assert!(!panel.visible());
    assert_eq!(panel.confirmed, config());
    assert!(panel.fields.is_empty());
    for id in fields {
        assert!(egui::text_edit::TextEditState::load(&ctx, id).is_none());
    }
}
#[test]
fn external_source_modal_exposes_captured_path_and_never_inherits_opening_enter() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::new(Config::default(), Some(1));
    let source = PathBuf::from(r"C:\owned\left\same.png");
    panel.open_source(source.clone());
    let out = frame(
        &mut panel,
        &ctx,
        key(egui::Key::Enter, true, egui::Modifiers::NONE),
        true,
        egui::vec2(1050., 580.),
    );
    assert!(panel.visible());
    assert!(panel.pending_operation.is_none());
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    assert!(out.platform_output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_,n)|n.description()==Some(format!("Source: {}",source.display()).as_str())));
    frame(
        &mut panel,
        &ctx,
        key(egui::Key::Enter, false, egui::Modifiers::NONE),
        true,
        egui::vec2(1050., 580.),
    );
    panel.open_source(r"C:\owned\right\same.png".into());
    assert!(matches!(&panel.view,View::Choose(p) if p==&source));
}
#[test]
fn external_readonly_empty_manager_keeps_focus_on_cancel_and_headless_inspection_does_no_native_work()
 {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::new(Config::default(), None);
    panel.open_manager(&ctx);
    let size = egui::vec2(600., 400.);
    frame(&mut panel, &ctx, vec![], false, size);
    let out = frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
        false,
        size,
    );
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    panel.poll(&ctx);
    assert!(panel.runtime.is_none());
}
#[test]
fn external_manager_fields_and_footer_remain_reachable_at_three_scales() {
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut panel = Panel::new(config(), None);
        panel.open_manager(&ctx);
        let size = egui::vec2(1050. / scale, 580. / scale);
        let out = frame(&mut panel, &ctx, vec![], true, size);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        assert!(
            nodes
                .iter()
                .any(|(_, n)| n.role() == egui::accesskit::Role::Dialog
                    && n.label() == Some("EXTERNAL APPLICATIONS"))
        );
        assert!(
            nodes
                .iter()
                .any(|(_, n)| n.label() == Some("EXECUTABLE PATH"))
        );
        assert!(
            nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Save applications"))
        );
        assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
        let mut reached = std::collections::BTreeSet::new();
        for _ in 0..18 {
            let out = frame(
                &mut panel,
                &ctx,
                key(egui::Key::Tab, true, egui::Modifiers::NONE),
                true,
                size,
            );
            assert_ne!(focused(&out, &ctx).as_deref(), Some("Background action"));
            frame(
                &mut panel,
                &ctx,
                key(egui::Key::Tab, false, egui::Modifiers::NONE),
                true,
                size,
            );
            let settled = frame(&mut panel, &ctx, vec![], true, size);
            let label = focused(&settled, &ctx).expect("Modal control must retain keyboard focus");
            reached.insert(label.clone());
            let id = ctx.memory(|m| m.focused()).unwrap();
            let node = settled
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find(|(node, _)| node.0 == id.value())
                .unwrap();
            let bounds = node.1.bounds().unwrap();
            assert!(
                bounds.y1 > 0. && bounds.y0 < size.y as f64,
                "Focused control {label} clipped at {scale}: {bounds:?}"
            );
        }
        for expected in [
            "Configure Owned editor",
            "APPLICATION NAME",
            "EXECUTABLE PATH",
            "Save applications",
            "Cancel",
        ] {
            assert!(
                reached.contains(expected),
                "Unreachable at {scale}: {expected}; reached {reached:?}"
            );
        }
    }
}
#[test]
fn external_cancelled_manager_drops_queued_discovery_and_close_joins_idle_worker() {
    let ctx = egui::Context::default();
    let mut panel = Panel::new(config(), None);
    panel.open_manager(&ctx);
    panel.pending_operation = Some((Operation::Discover, String::new()));
    panel.finish_manager(&ctx);
    assert!(panel.pending_operation.is_none());
    panel.poll(&ctx);
    assert!(panel.runtime.is_none());
    panel.runtime = Some(Runtime::start(ctx.clone()).unwrap());
    panel.guard_close(&ctx, true);
    until(|| {
        panel.poll(&ctx);
        panel.runtime.is_none()
    });
    assert!(!panel.visible());
    assert!(panel.guard_close(&ctx, false).is_none());
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-external-receipt-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn path(&self) -> PathBuf {
        self.0.join("app.ron")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved external receipt fixture:{}", self.0.display());
            return;
        }
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-external-receipt-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
fn save_roundtrip(fail: bool) {
    use crate::preferences_file::{Disk, Snapshot};
    let f = Fixture::new();
    let before = config();
    let mut after = before.clone();
    after.apps[0].display_name = "Changed editor".into();
    after.switch_to_external = false;
    let (mut disk, _) = Disk::open(f.path()).unwrap();
    disk.save(
        Snapshot {
            preferences: crate::preferences::Preferences {
                external_apps: before.clone(),
                ..Default::default()
            },
            window: None,
            merge_with_loaded: false,
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    drop(disk);
    let old = fs::read(f.path()).unwrap();
    let ctx = egui::Context::default();
    let mut settings = Settings::start(ctx.clone(), Ok(f.path())).unwrap();
    until(|| {
        settings.poll();
        settings.loaded
    });
    #[cfg(windows)]
    let lock = if fail {
        use std::os::windows::fs::OpenOptionsExt;
        Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(f.path())
                .unwrap(),
        )
    } else {
        None
    };
    let mut panel = Panel::new(before.clone(), None);
    panel.open_manager(&ctx);
    panel.draft.rows[0].app.display_name = after.apps[0].display_name.clone();
    let mut current = after.clone();
    let id = settings
        .queue(Snapshot {
            preferences: crate::preferences::Preferences {
                external_apps: after.clone(),
                ..Default::default()
            },
            window: None,
            merge_with_loaded: false,
        })
        .unwrap();
    panel.begin_save(id, before.clone(), after.clone());
    assert_eq!(panel.confirmed, before);
    settings.dispatch();
    let mut saved = None;
    until(|| {
        for event in settings.poll() {
            if let SettingsEvent::Saved { id, result, .. } = event {
                saved = Some((id, result));
            }
        }
        saved.is_some()
    });
    let (id, result) = saved.unwrap();
    assert_eq!(result.is_err(), fail);
    let restored = panel.receipt(
        &ctx,
        id,
        result
            .as_ref()
            .map(|r| &r.preferences.external_apps)
            .map_err(String::as_str),
        &mut current,
    );
    assert_eq!(restored, fail);
    #[cfg(windows)]
    drop(lock);
    drop(settings);
    if fail {
        assert_eq!(panel.confirmed, before);
        assert_eq!(current, before);
        assert!(panel.visible());
        assert_eq!(fs::read(f.path()).unwrap(), old);
    } else {
        assert_eq!(panel.confirmed, after);
        assert!(!panel.visible());
        let (disk, loaded) = Disk::open(f.path()).unwrap();
        assert_eq!(loaded.preferences.external_apps, after);
        drop(disk);
    }
}
#[test]
fn external_settings_become_active_only_after_real_save_acknowledgement() {
    save_roundtrip(false);
}
#[cfg(windows)]
#[test]
fn external_failed_real_save_restores_active_settings_and_preserves_previous_bytes() {
    save_roundtrip(true);
}

#[test]
fn external_menu_target_survives_selection_changes_and_expires_with_popup() {
    use crate::browser_ui::{captured_external_target, maintain_external_target};
    let ctx = egui::Context::default();
    let left = egui::Id::new("owned-left");
    let right = egui::Id::new("owned-right");
    let a = std::path::Path::new(r"C:\owned\left\same.png");
    let b = std::path::Path::new(r"C:\owned\right\same.png");
    assert_eq!(captured_external_target(&ctx, left, a, true), a);
    assert_eq!(captured_external_target(&ctx, left, b, false), a);
    assert_eq!(captured_external_target(&ctx, right, b, false), b);
    maintain_external_target(&ctx);
    assert_eq!(captured_external_target(&ctx, right, a, false), a);
    assert_eq!(captured_external_target(&ctx, right, b, true), b);
}

#[test]
fn external_async_availability_and_messages_preserve_cancel_and_user_chosen_focus() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::new(config(), Some(1));
    panel.open_source(r"C:\owned\captured.png".into());
    let size = egui::vec2(1050., 580.);
    frame(&mut panel, &ctx, vec![], true, size);
    let cancel = ctx.memory(|m| m.focused()).unwrap();
    let icon = ctx.load_texture(
        "owned external icon",
        egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
        Default::default(),
    );
    panel.data = Some(vec![RowData {
        available: true,
        icon: Some(icon),
    }]);
    panel.source_available = true;
    let out = frame(&mut panel, &ctx, vec![], true, size);
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    assert_eq!(ctx.memory(|m| m.focused()), Some(cancel));
    panel.message = "Read-only application status changed.".into();
    let out = frame(&mut panel, &ctx, vec![], true, size);
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
    let manage = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Manage applications…"))
        .unwrap()
        .0
        .0;
    let out = frame(
        &mut panel,
        &ctx,
        vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_node: egui::accesskit::NodeId(manage),
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )],
        true,
        size,
    );
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Manage applications…"));
    panel.data = None;
    panel.message.clear();
    let out = frame(&mut panel, &ctx, vec![], true, size);
    assert_eq!(focused(&out, &ctx).as_deref(), Some("Manage applications…"));
}
#[test]
fn external_initial_manager_cancel_is_visible_after_sizing_without_keyboard_input() {
    for scale in [1., 1.5, 2.] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(scale);
        let mut cfg = config();
        for n in 1..3 {
            let mut app = cfg.apps[0].clone();
            app.display_name = format!("Owned editor {n}");
            app.executable = format!(r"C:\owned\editor{n}.exe").into();
            app.order = n;
            cfg.apps.push(app);
        }
        let mut panel = Panel::new(cfg, None);
        panel.open_manager(&ctx);
        let size = egui::vec2(1050. / scale, 580. / scale);
        for _ in 0..3 {
            frame(&mut panel, &ctx, vec![], true, size);
        }
        let out = frame(&mut panel, &ctx, vec![], true, size);
        assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
        let id = ctx.memory(|m| m.focused()).unwrap();
        let bounds = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(node, _)| node.0 == id.value())
            .unwrap()
            .1
            .bounds()
            .unwrap();
        assert!(
            bounds.y0 >= 0. && bounds.y1 <= size.y as f64,
            "Initial Cancel clipped at {scale}: {bounds:?}"
        );
    }
}

fn access_action(
    out: &egui::FullOutput,
    label: &str,
    action: egui::accesskit::Action,
) -> egui::Event {
    let target_node = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label) && n.role() == egui::accesskit::Role::Button)
        .unwrap_or_else(|| panic!("Missing button {label}"))
        .0;
    egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action,
        target_node,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })
}
fn text_visible(out: &egui::FullOutput, text: &str, size: egui::Vec2) {
    let (clip, bounds) = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some((shape.clip_rect, t.visual_bounding_rect()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing rendered text: {text}"));
    assert!(
        clip.expand(0.5).contains_rect(bounds)
            && egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(bounds),
        "Clipped {text}: bounds{bounds:?} clip{clip:?} size{size:?}"
    );
}
#[test]
fn external_source_header_and_footer_stay_visible_with_four_and_sixty_four_apps() {
    for scale in [1., 1.5, 2.] {
        for count in [4, 64] {
            for width in [800., 1050.] {
                for name in [
                    "captured-source.png".to_string(),
                    format!("{}source.png", "বাংলা & ".repeat(24)),
                ] {
                    let ctx = egui::Context::default();
                    ctx.enable_accesskit();
                    ctx.set_pixels_per_point(scale);
                    let mut cfg = config();
                    cfg.apps = (0..count)
                        .map(|n| App {
                            display_name: format!("Owned editor {n}"),
                            executable: format!(r"C:\owned\editor{n}.exe").into(),
                            order: n,
                            ..Default::default()
                        })
                        .collect();
                    let mut panel = Panel::new(cfg, Some(1));
                    panel.open_source(format!(r"C:\owned\{name}").into());
                    panel.source_available = true;
                    panel.data = Some(
                        (0..count)
                            .map(|_| RowData {
                                available: true,
                                icon: None,
                            })
                            .collect(),
                    );
                    let size = egui::vec2(width / scale, 580. / scale);
                    for _ in 0..4 {
                        frame(&mut panel, &ctx, vec![], true, size);
                    }
                    let out = frame(&mut panel, &ctx, vec![], true, size);
                    for label in [
                        name.as_str(),
                        "Opens the source file in the selected application.",
                        "Choose another app…",
                        "Manage applications…",
                        "Cancel",
                    ] {
                        text_visible(&out, label, size);
                    }
                    assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
                    panel.message = "The configured applications could not be checked. Close and reopen to try again.".into();
                    panel.data = None;
                    panel.failed = true;
                    let out = frame(&mut panel, &ctx, vec![], true, size);
                    text_visible(&out, &panel.message, size);
                    text_visible(&out, name.as_str(), size);
                    text_visible(&out, "Cancel", size);
                    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
                    assert!(nodes.iter().any(|(_, node)| {
                        node.label()
                            .is_some_and(|text| text.contains("(Not checked)"))
                    }));
                    assert!(!nodes.iter().any(|(_, node)| {
                        node.label()
                            .is_some_and(|text| text.contains("(Checking…)"))
                    }));
                }
            }
        }
    }
}
#[test]
fn external_failed_save_returns_safe_focus_without_replaying_activation_and_keeps_footer_visible() {
    for scale in [1., 1.5, 2.] {
        for activation in [egui::Key::Enter, egui::Key::Space] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            ctx.set_pixels_per_point(scale);
            let before = config();
            let mut after = before.clone();
            after.apps[0].display_name = "Retry draft".into();
            let mut panel = Panel::new(before.clone(), None);
            panel.open_manager(&ctx);
            panel.draft.rows[0].app = after.apps[0].clone();
            let size = egui::vec2(1050. / scale, 580. / scale);
            for _ in 0..4 {
                frame(&mut panel, &ctx, vec![], true, size);
            }
            let fixture = Fixture::new();
            let mut settings = Settings::start(ctx.clone(), Ok(fixture.path())).unwrap();
            until(|| {
                settings.poll();
                settings.loaded
            });
            let id = settings
                .queue(crate::preferences_file::Snapshot {
                    preferences: crate::preferences::Preferences {
                        external_apps: after.clone(),
                        ..Default::default()
                    },
                    window: None,
                    merge_with_loaded: false,
                })
                .unwrap();
            panel.begin_save(id, before.clone(), after.clone());
            frame(&mut panel, &ctx, vec![], true, size);
            let mut current = after;
            assert!(panel.receipt(
                &ctx,
                id,
                Err("Access is denied. (os error 5)"),
                &mut current
            ));
            let out = frame(
                &mut panel,
                &ctx,
                key(activation, true, egui::Modifiers::NONE),
                true,
                size,
            );
            assert!(
                panel.visible(),
                "Pending Enter must not dismiss or retry after failure"
            );
            assert!(!panel.pending());
            assert_eq!(current, before);
            assert_eq!(panel.draft.rows[0].app.display_name, "Retry draft");
            assert_eq!(focused(&out, &ctx).as_deref(), Some("Cancel"));
            text_visible(&out, &panel.message, size);
            for label in ["Save applications", "Cancel"] {
                text_visible(&out, label, size);
            }
        }
    }
}
#[test]
fn external_removing_rows_releases_only_their_text_edit_state_during_long_manager_session() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut panel = Panel::new(config(), None);
    panel.open_manager(&ctx);
    let size = egui::vec2(1050., 580.);
    frame(&mut panel, &ctx, vec![], true, size);
    let survivor = panel.fields.clone();
    assert_eq!(survivor.len(), 2);
    for n in 0..96 {
        panel
            .draft
            .add(App {
                display_name: format!("Temporary {n}"),
                executable: format!(r"C:\owned\temporary{n}.exe").into(),
                ..Default::default()
            })
            .unwrap();
        let out = frame(&mut panel, &ctx, vec![], true, size);
        let removed: Vec<_> = panel
            .fields
            .iter()
            .copied()
            .filter(|id| !survivor.contains(id))
            .collect();
        assert_eq!(removed.len(), 2);
        let click = access_action(&out, "Remove application", egui::accesskit::Action::Click);
        frame(&mut panel, &ctx, vec![click], true, size);
        assert_eq!(panel.draft.rows.len(), 1);
        for id in removed {
            assert!(
                egui::text_edit::TextEditState::load(&ctx, id).is_none(),
                "Removed row state retained at iteration {n}"
            );
        }
        for id in &survivor {
            assert!(
                egui::text_edit::TextEditState::load(&ctx, *id).is_some(),
                "Surviving row state was discarded"
            );
        }
        assert_eq!(panel.fields, survivor);
    }
}

#[test]
fn external_reopening_rechecks_executables_instead_of_reusing_prior_availability() {
    let f = Fixture::new();
    let exe = f.0.join("owned-editor.exe");
    let source = f.0.join("source.png");
    fs::write(&exe, b"Non-executed owned availability fixture").unwrap();
    fs::write(&source, b"Owned source presence fixture").unwrap();
    let ctx = egui::Context::default();
    let mut panel = Panel::new(
        Config {
            apps: vec![App {
                display_name: "Owned editor".into(),
                executable: exe.clone(),
                ..Default::default()
            }],
            ..Default::default()
        },
        Some(1),
    );
    panel.open_source(source.clone());
    until(|| {
        panel.poll(&ctx);
        panel.data.is_some()
    });
    assert!(panel.source_available && panel.data.as_ref().unwrap()[0].available);
    panel.close_view(&ctx);
    fs::rename(&exe, f.0.join("held-editor.exe")).unwrap();
    panel.open_source(source.clone());
    assert!(
        panel.data.is_none(),
        "A new source chooser must discard prior executable availability"
    );
    until(|| {
        panel.poll(&ctx);
        panel.data.is_some()
    });
    assert!(!panel.data.as_ref().unwrap()[0].available);
    assert!(panel.source_available);
    panel.close_view(&ctx);
    fs::rename(f.0.join("held-editor.exe"), &exe).unwrap();
    fs::rename(&source, f.0.join("held-source.png")).unwrap();
    panel.open_source(source.clone());
    until(|| {
        panel.poll(&ctx);
        panel.data.is_some()
    });
    assert!(!panel.source_available && panel.data.as_ref().unwrap()[0].available);
    assert!(panel.message.contains("source file is unavailable"));
    panel.close_view(&ctx);
    fs::rename(f.0.join("held-source.png"), &source).unwrap();
    panel.open_source(source);
    until(|| {
        panel.poll(&ctx);
        panel.data.is_some()
    });
    assert!(panel.source_available && panel.data.as_ref().unwrap()[0].available);
    assert!(panel.message.is_empty());
}
#[test]
fn external_absent_captured_source_disables_configured_launch_and_windows_picker() {
    for configured in [true, false] {
        let f = Fixture::new();
        let exe = f.0.join("owned-editor.exe");
        fs::write(&exe, b"Non-executed owned availability fixture").unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut panel = Panel::new(
            Config {
                apps: vec![App {
                    display_name: "Owned editor".into(),
                    executable: exe,
                    ..Default::default()
                }],
                ..Default::default()
            },
            Some(1),
        );
        if !configured {
            panel.confirmed.apps.clear();
        }
        panel.open_source(f.0.join("absent-source.png"));
        until(|| {
            panel.poll(&ctx);
            panel.data.is_some()
        });
        let size = egui::vec2(1050., 580.);
        for _ in 0..3 {
            frame(&mut panel, &ctx, vec![], true, size);
        }
        let out = frame(&mut panel, &ctx, vec![], true, size);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let mut labels = vec!["Choose another app…"];
        if configured {
            labels.push("Open absent-source.png in Owned editor");
        }
        for label in labels {
            let node = nodes
                .iter()
                .find(|(_, n)| n.label().is_some_and(|s| s.starts_with(label)))
                .unwrap();
            assert!(
                node.1.is_disabled(),
                "Missing captured source must disable {label}"
            );
        }
    }
}

// The caller supplies the actual viewer theme/fonts, rather than approximating
// its spacing with egui defaults. Both the first and a scrolled final target
// must retain the whole36-point button/focus boundary inside the body viewport.
pub(crate) fn source_buttons_fit(make_context: impl Fn() -> egui::Context) {
    for scale in [1., 1.5, 2.] {
        for width in [800., 1050.] {
            for count in [4, 64] {
                let ctx = make_context();
                ctx.set_pixels_per_point(scale);
                let cfg = Config {
                    apps: (0..count)
                        .map(|n| App {
                            display_name: format!("Owned editor {n}"),
                            executable: format!(r"C:\owned\editor{n}.exe").into(),
                            order: n,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                let mut panel = Panel::new(cfg, Some(1));
                panel.open_source(r"C:\owned\captured-source.png".into());
                panel.source_available = true;
                panel.data = Some(
                    (0..count)
                        .map(|_| RowData {
                            available: true,
                            icon: None,
                        })
                        .collect(),
                );
                let size = egui::vec2(width / scale, 580. / scale);
                for _ in 0..4 {
                    frame(&mut panel, &ctx, vec![], true, size);
                }
                let mut out = frame(&mut panel, &ctx, vec![], true, size);
                for n in [0, count - 1] {
                    let label = format!(
                        r"Open captured-source.png in Owned editor {n} · C:\owned\editor{n}.exe"
                    );
                    let event = access_action(&out, &label, egui::accesskit::Action::Focus);
                    frame(&mut panel, &ctx, vec![event], true, size);
                    for _ in 0..3 {
                        out = frame(&mut panel, &ctx, vec![], true, size);
                    }
                    let node = out
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .unwrap()
                        .nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(label.as_str()))
                        .unwrap();
                    let b = node.1.bounds().unwrap();
                    let bounds = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    let clip = out
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(t)
                                if t.galley.text() == format!("Owned editor {n}") =>
                            {
                                Some(shape.clip_rect)
                            }
                            _ => None,
                        })
                        .expect("Focused app text must be rendered");
                    assert!(
                        bounds.height() >= 36.
                            && clip.expand(0.5).contains_rect(bounds)
                            && egui::Rect::from_min_size(egui::Pos2::ZERO, size)
                                .contains_rect(bounds),
                        "App button/focus boundary clipped: scale{scale} width{width} count{count} row{n} bounds{bounds:?} clip{clip:?}"
                    );
                    for text in [
                        "captured-source.png",
                        "Choose another app…",
                        "Manage applications…",
                        "Cancel",
                    ] {
                        text_visible(&out, text, size);
                    }
                }
            }
        }
    }
}

#[test]
fn external_manager_pointer_row_selection_hands_keyboard_focus_to_that_row() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let cfg = Config {
        apps: (0..3)
            .map(|n| App {
                display_name: format!("Owned editor {n}"),
                executable: format!(r"C:\owned\editor{n}.exe").into(),
                order: n,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut panel = Panel::new(cfg, None);
    panel.open_manager(&ctx);
    let size = egui::vec2(1050., 580.);
    for _ in 0..3 {
        frame(&mut panel, &ctx, vec![], true, size);
    }
    let out = frame(&mut panel, &ctx, vec![], true, size);
    let b = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Configure Owned editor 1"))
        .unwrap()
        .1
        .bounds()
        .unwrap();
    let pos = egui::pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32);
    for pressed in [true, false] {
        frame(
            &mut panel,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            true,
            size,
        );
    }
    let out = frame(&mut panel, &ctx, vec![], true, size);
    assert_eq!(panel.draft.index(), Some(1));
    assert_eq!(
        focused(&out, &ctx).as_deref(),
        Some("Configure Owned editor 1")
    );
    let out = frame(
        &mut panel,
        &ctx,
        key(egui::Key::Tab, true, egui::Modifiers::NONE),
        true,
        size,
    );
    assert_eq!(
        focused(&out, &ctx).as_deref(),
        Some("Configure Owned editor 2")
    );
}
