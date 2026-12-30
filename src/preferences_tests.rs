use super::*;
use crate::{browser::SortField, preferences_runtime::Runtime};
use std::{
    fs,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
static FIXTURE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "focusview-preferences-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> PathBuf {
        self.0.join("app.ron")
    }
    fn seed(&self, preferences: &Preferences, window: Option<Placement>) {
        let (mut d, _) = Disk::open(self.path()).unwrap();
        d.save(
            Snapshot {
                preferences: preferences.clone(),
                window,
                merge_with_loaded: false,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserving failed settings fixture: {}", self.0.display());
            return;
        }
        let p = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            p.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-preferences-")
        );
        fs::remove_dir_all(p).unwrap();
    }
}
fn raw(preferences: &Preferences) -> Vec<u8> {
    let values = Values::from([(KEY.into(), ron::to_string(preferences).unwrap())]);
    ron::to_string(&values).unwrap().into_bytes()
}
fn snapshot(preferences: Preferences, early: bool) -> Snapshot {
    Snapshot {
        preferences,
        window: None,
        merge_with_loaded: early,
    }
}
#[test]
fn legacy_ron_schema_normalizes_and_roundtrips_without_losing_opaque_keys_or_window_geometry() {
    let f = Fixture::new();
    let legacy = Preferences {
        schema: 1,
        explorer: true,
        ..Default::default()
    };
    let window = Placement {
        outer_position_pixels: Some(Point { x: -1600., y: 40. }),
        inner_size_points: Some(Point { x: 920., y: 620. }),
        ..Default::default()
    };
    let values = Values::from([
        (KEY.into(), ron::to_string(&legacy).unwrap()),
        ("window".into(), ron::to_string(&window).unwrap()),
        (
            "external-opaque-key".into(),
            "unchanged opaque bytes".into(),
        ),
    ]);
    fs::write(f.path(), ron::to_string(&values).unwrap()).unwrap();
    assert_eq!(classify(&fs::read(f.path()).unwrap()), DocumentKind::Legacy);
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.component_enabled.values().all(|x| *x));
    assert_eq!(loaded.window, Some(window));
    assert!(!loaded.readonly);
    disk.save(snapshot(loaded.preferences, false), &AtomicBool::new(false))
        .unwrap();
    drop(disk);
    let values: Values = ron::de::from_bytes(&fs::read(f.path()).unwrap()).unwrap();
    assert_eq!(values["external-opaque-key"], "unchanged opaque bytes");
    assert_eq!(
        classify(&fs::read(f.path()).unwrap()),
        DocumentKind::Current
    );
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.explorer);
}
#[test]
fn actual_legacy_v2_without_transform_field_loads_without_rewrite_then_commits_v3_with_orientation()
{
    let f = Fixture::new();
    let original = ron::to_string(&Values::from([
        (KEY.into(), "(schema:2,info:true)".into()),
        ("opaque-value".into(), "retain exactly".into()),
    ]))
    .unwrap();
    fs::write(f.path(), &original).unwrap();
    let modified = fs::metadata(f.path()).unwrap().modified().unwrap();
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(classify(original.as_bytes()), DocumentKind::Legacy);
    assert_eq!(loaded.preferences.schema, crate::preferences::SCHEMA);
    assert!(loaded.preferences.info);
    assert_eq!(fs::read_to_string(f.path()).unwrap(), original);
    assert_eq!(
        fs::metadata(f.path()).unwrap().modified().unwrap(),
        modified
    );
    let path = f.0.join("source.png");
    let mut preferences = loaded.preferences;
    preferences
        .viewer_transforms
        .set(&path, focusview_edit::Orientation::from_parts(1, true))
        .unwrap();
    disk.save(
        snapshot(preferences.clone(), false),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(disk.committed(), &preferences);
    drop(disk);
    let values: Values = ron::from_str(&fs::read_to_string(f.path()).unwrap()).unwrap();
    assert_eq!(values["opaque-value"], "retain exactly");
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences, preferences);
}
#[test]
fn future_ron_settings_are_never_overwritten_including_unknown_future_fields() {
    for body in [
        "(schema:999,unknown:Alien(value:42))",
        "Preferences(schema:999,unknown:Alien(value:42))",
    ] {
        let f = Fixture::new();
        let bytes = ron::to_string(&Values::from([(KEY.into(), body.into())])).unwrap();
        fs::write(f.path(), &bytes).unwrap();
        assert_eq!(classify(bytes.as_bytes()), DocumentKind::Future, "{body}");
        let (mut disk, loaded) = Disk::open(f.path()).unwrap();
        assert!(loaded.readonly);
        assert_eq!(loaded.source, DocumentSource::Future);
        assert!(
            disk.save(
                snapshot(Preferences::default(), false),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(fs::read(f.path()).unwrap(), bytes.as_bytes());
    }
}
#[test]
fn early_user_changes_merge_with_saved_preferences_without_dropping_saved_favorites() {
    let f = Fixture::new();
    let saved_image = f.0.join("saved.png");
    let new_image = f.0.join("new.png");
    let mut saved = Preferences {
        sort_field: SortField::Size,
        favorite_images: vec![saved_image.clone()].into(),
        last_directory: Some(f.0.join("old-folder")),
        ..Default::default()
    };
    saved.agent.provider = focusview_cloud::Provider::Gemini;
    saved
        .component_enabled
        .insert(focusview_components::catalog::LIBRARY.into(), true);
    f.seed(&saved, None);
    let early = Preferences {
        info: true,
        favorite_images: vec![new_image.clone()].into(),
        last_directory: Some(f.0.join("current-open")),
        ..Default::default()
    };
    let (mut disk, _) = Disk::open(f.path()).unwrap();
    disk.save(snapshot(early, true), &AtomicBool::new(false))
        .unwrap();
    drop(disk);
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(
        loaded.preferences.favorite_images,
        vec![saved_image, new_image]
    );
    assert!(loaded.preferences.info);
    assert_eq!(loaded.preferences.sort_field, SortField::Size);
    assert_eq!(
        loaded.preferences.agent.provider,
        focusview_cloud::Provider::Gemini
    );
    assert!(loaded.preferences.component_enabled[focusview_components::catalog::LIBRARY]);
    assert_eq!(
        loaded.preferences.last_directory,
        Some(f.0.join("current-open"))
    );
}
#[test]
fn large_favorites_restart_and_oversized_save_keep_previous_primary_and_backup_bytes() {
    let f = Fixture::new();
    let saved = Preferences {
        favorite_images: (0..1000).map(|i| f.0.join(format!("{i}.png"))).collect(),
        ..Default::default()
    };
    f.seed(&saved, None);
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences.favorite_images, saved.favorite_images);
    let primary = fs::read(f.path()).unwrap();
    let backup = f.0.join("app.ron.bak");
    let backup_before = fs::read(&backup).unwrap();
    let oversized = Preferences {
        favorite_images: (0..100_000)
            .map(|i| {
                f.0.join(format!("{i:06}-{}.png", "long-owned-path".repeat(5)))
            })
            .collect(),
        ..Default::default()
    };
    assert!(ron::to_string(&oversized).unwrap().len() > BODY_LIMIT);
    let error = disk
        .save(snapshot(oversized, false), &AtomicBool::new(false))
        .unwrap_err();
    assert!(error.contains("4 MiB"));
    assert_eq!(fs::read(f.path()).unwrap(), primary);
    assert_eq!(fs::read(&backup).unwrap(), backup_before);
    drop(disk);
    let (_, reopened) = Disk::open(f.path()).unwrap();
    assert_eq!(reopened.preferences.favorite_images, saved.favorite_images);
}
#[test]
fn corrupt_primary_uses_real_ron_backup_and_keeps_corruption_after_repair() {
    let f = Fixture::new();
    f.seed(
        &Preferences {
            info: true,
            ..Default::default()
        },
        None,
    );
    let corrupt = b"broken RON document";
    fs::write(f.path(), corrupt).unwrap();
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.source, DocumentSource::Backup);
    assert!(loaded.preferences.info);
    disk.save(snapshot(loaded.preferences, false), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(fs::read(f.0.join("app.ron.corrupt")).unwrap(), corrupt);
}
#[test]
fn oversized_or_invalid_settings_cannot_allocate_an_unbounded_document_or_replace_sources() {
    let f = Fixture::new();
    let bytes = vec![b'x'; FILE_LIMIT + 1];
    fs::write(f.path(), &bytes).unwrap();
    assert!(Disk::open(f.path()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), bytes);
    let malformed = raw(&Preferences {
        schema: 2,
        ..Default::default()
    });
    assert_eq!(classify(&malformed), DocumentKind::Legacy);
    assert_eq!(classify(b"[]"), DocumentKind::Invalid);
}
#[test]
fn legacy_v3_histogram_default_and_saved_preference_preserve_opaque_data_without_open_write() {
    let f = Fixture::new();
    let old = Preferences {
        schema: 3,
        info: true,
        ..Default::default()
    };
    let body = ron::to_string(&old).unwrap();
    assert!(body.contains("histogram:false,"));
    let values = Values::from([
        (
            KEY.into(),
            body.replace("histogram:false,", "")
                .replace("external_apps:(apps:[],switch_to_external:true),", ""),
        ),
        ("opaque".into(), "retained original value".into()),
    ]);
    let original = ron::to_string(&values).unwrap().into_bytes();
    fs::write(f.path(), &original).unwrap();
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences.schema, SCHEMA);
    assert!(loaded.preferences.info);
    assert!(!loaded.preferences.histogram);
    assert_eq!(
        fs::read(f.path()).unwrap(),
        original,
        "Opening old settings must not rewrite them"
    );
    let mut saved = loaded.preferences;
    saved.histogram = true;
    disk.save(snapshot(saved, false), &AtomicBool::new(false))
        .unwrap();
    drop(disk);
    let (disk, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.histogram && loaded.preferences.info);
    assert_eq!(loaded.preferences.schema, SCHEMA);
    drop(disk);
    let actual: Values = ron::from_str(&fs::read_to_string(f.path()).unwrap()).unwrap();
    assert_eq!(actual["opaque"], "retained original value");
}
#[test]
fn accepted_early_close_flushes_and_joins_without_a_final_gui_poll() {
    let f = Fixture::new();
    let saved = Preferences {
        sort_field: SortField::Size,
        favorite_images: vec![f.0.join("saved.png")].into(),
        ..Default::default()
    };
    f.seed(&saved, None);
    let before = fs::read(f.path()).unwrap();
    let early = Preferences {
        info: true,
        last_directory: Some(f.0.join("current-open")),
        ..Default::default()
    };
    let snapshot = snapshot(early, true);
    let mut runtime = Runtime::start(eframe::egui::Context::default(), Ok(f.path())).unwrap();
    assert_eq!(runtime.guard_close(false, snapshot.clone()), None);
    assert_eq!(fs::read(f.path()).unwrap(), before);
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.guard_close(true, snapshot.clone()) != Some(true) {
        assert!(Instant::now() < deadline, "settings worker failed to join");
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(runtime);
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.info);
    assert_eq!(loaded.preferences.sort_field, SortField::Size);
    assert_eq!(loaded.preferences.favorite_images, saved.favorite_images);
    assert_eq!(
        loaded.preferences.last_directory,
        Some(f.0.join("current-open"))
    );
}
#[test]
fn queued_changes_are_coalesced_and_the_accepted_close_snapshot_wins() {
    let f = Fixture::new();
    let mut runtime = Runtime::start(eframe::egui::Context::default(), Ok(f.path())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !runtime.loaded {
        runtime.poll();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    for width in 88..176 {
        runtime
            .queue(snapshot(
                Preferences {
                    thumbnail_width: width as f32,
                    ..Default::default()
                },
                false,
            ))
            .unwrap();
    }
    let final_snapshot = snapshot(
        Preferences {
            thumbnail_width: 171.,
            info: true,
            ..Default::default()
        },
        false,
    );
    loop {
        runtime.poll();
        if runtime.guard_close(true, final_snapshot.clone()) == Some(true) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(runtime);
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences.thumbnail_width, 171.);
    assert!(loaded.preferences.info);
}

#[test]
fn receipts_identify_actual_merged_normalized_commits_and_skip_coalesced_requests() {
    use crate::preferences_runtime::Event;
    use std::sync::mpsc;
    let f = Fixture::new();
    let saved = Preferences {
        favorite_images: vec![f.0.join("saved.png")].into(),
        ..Default::default()
    };
    f.seed(&saved, None);
    let (entered, observed) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let mut runtime =
        Runtime::observed(eframe::egui::Context::default(), Ok(f.path()), move || {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !runtime.loaded {
        runtime.poll();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let first = runtime
        .queue(snapshot(
            Preferences {
                thumbnail_width: 9999.,
                info: true,
                ..Default::default()
            },
            true,
        ))
        .unwrap();
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    let skipped = runtime
        .queue(snapshot(
            Preferences {
                thumbnail_width: 120.,
                ..Default::default()
            },
            false,
        ))
        .unwrap();
    let last_preferences = Preferences {
        thumbnail_width: 144.,
        ..Default::default()
    };
    let last = runtime
        .queue(snapshot(last_preferences.clone(), false))
        .unwrap();
    assert!(first < skipped && skipped < last);
    release.send(()).unwrap();
    loop {
        let mut done = false;
        for event in runtime.poll() {
            if let Event::Saved { id, result, .. } = event {
                assert_eq!(id, first);
                let receipt = result.unwrap();
                assert_eq!(receipt.preferences.thumbnail_width, 176.);
                assert!(receipt.preferences.info);
                assert_eq!(receipt.preferences.favorite_images, saved.favorite_images);
                done = true;
            }
        }
        if done {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        observed.recv_timeout(Duration::from_millis(50)).is_err(),
        "poll must not dispatch stale pending intent before its caller sees the receipt"
    );
    runtime.dispatch();
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(()).unwrap();
    loop {
        let mut done = false;
        for event in runtime.poll() {
            if let Event::Saved { id, result, .. } = event {
                assert_eq!(
                    id, last,
                    "coalesced requests must never receive an acknowledgment"
                );
                assert_eq!(result.unwrap().preferences, last_preferences);
                done = true;
            }
        }
        if done {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(runtime);
    assert_eq!(
        Disk::open(f.path()).unwrap().1.preferences,
        last_preferences
    );
}

#[test]
fn failed_real_commit_has_no_success_receipt_and_cannot_dispatch_a_stale_queued_intent() {
    use crate::preferences_runtime::Event;
    use std::sync::mpsc;
    let f = Fixture::new();
    f.seed(&Preferences::default(), None);
    let (entered, observed) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    let mut runtime =
        Runtime::observed(eframe::egui::Context::default(), Ok(f.path()), move || {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !runtime.loaded {
        runtime.poll();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let first = runtime
        .queue(snapshot(
            Preferences {
                info: true,
                ..Default::default()
            },
            false,
        ))
        .unwrap();
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    let skipped = runtime
        .queue(snapshot(
            Preferences {
                info: true,
                filmstrip: true,
                ..Default::default()
            },
            false,
        ))
        .unwrap();
    // A concurrent future writer is an actual storage refusal, not a mocked ACK.
    let future = raw(&Preferences {
        schema: 999,
        ..Default::default()
    });
    fs::write(f.path(), &future).unwrap();
    release.send(()).unwrap();
    loop {
        let mut done = false;
        for event in runtime.poll() {
            if let Event::Saved { id, result, .. } = event {
                assert_eq!(id, first);
                assert!(result.is_err());
                done = true;
            }
        }
        if done {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(observed.recv_timeout(Duration::from_millis(50)).is_err());
    let restored = runtime
        .queue(snapshot(Preferences::default(), false))
        .unwrap();
    assert!(restored > skipped);
    observed.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(()).unwrap();
    loop {
        let mut done = false;
        for event in runtime.poll() {
            if let Event::Saved { id, result, .. } = event {
                assert_eq!(id, restored);
                assert!(
                    result.is_err(),
                    "future data must remain protected on retry"
                );
                done = true;
            }
        }
        if done {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    drop(runtime);
    assert_eq!(fs::read(f.path()).unwrap(), future);
}
#[test]
fn early_close_preserves_future_document_and_reports_read_only_on_load() {
    let f = Fixture::new();
    let future = raw(&Preferences {
        schema: 999,
        ..Default::default()
    });
    fs::write(f.path(), &future).unwrap();
    let mut runtime = Runtime::start(eframe::egui::Context::default(), Ok(f.path())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let final_snapshot = snapshot(
        Preferences {
            info: true,
            ..Default::default()
        },
        true,
    );
    while runtime.guard_close(true, final_snapshot.clone()) != Some(true) {
        runtime.poll();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    runtime.poll();
    assert!(runtime.loaded && runtime.readonly);
    drop(runtime);
    assert_eq!(fs::read(f.path()).unwrap(), future);
}

#[test]
fn unknown_setting_enums_and_provider_keys_normalize_without_losing_valid_fields_or_changing_protocols()
 {
    let f = Fixture::new();
    let image = f.0.join("saved.png");
    let preferences = Preferences {
        info: true,
        favorite_images: vec![image.clone()].into(),
        ..Default::default()
    };
    let mut body = ron::to_string(&preferences).unwrap();
    for required in [
        "sort_field:Name",
        "provider:OpenAI",
        "skill:Chat",
        "access:AskForApproval",
        "models:{",
    ] {
        assert!(
            body.contains(required),
            "fixture replacement missing {required}"
        );
    }
    body = body
        .replace("sort_field:Name", "sort_field:UnknownSort")
        .replace("provider:OpenAI", "provider:UnknownProvider")
        .replace("skill:Chat", "skill:UnknownSkill")
        .replace("access:AskForApproval", "access:UnknownAccess");
    body = body.replace(
        "models:{",
        "models:{UnknownProvider:(chat:\"secret-looking-unknown-value\",image:\"ignored\"),",
    );
    let bytes = ron::to_string(&Values::from([(KEY.into(), body)])).unwrap();
    fs::write(f.path(), bytes).unwrap();
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.source, DocumentSource::Primary);
    assert!(loaded.preferences.info);
    assert_eq!(loaded.preferences.favorite_images, vec![image]);
    assert_eq!(loaded.preferences.sort_field, SortField::Name);
    assert_eq!(
        loaded.preferences.agent.provider,
        focusview_cloud::Provider::OpenAI
    );
    assert_eq!(
        loaded.preferences.agent.access,
        focusview_cloud::AccessMode::AskForApproval
    );
    assert_eq!(
        loaded.preferences.agent.skill,
        crate::agent_ui::settings::Skill::Chat
    );
    assert_eq!(
        loaded.preferences.agent.models.len(),
        focusview_cloud::PROVIDERS.len()
    );
    assert!(
        loaded
            .preferences
            .agent
            .models
            .values()
            .all(|m| !m.chat.contains("unknown-value"))
    );
    assert!(
        serde_json::from_str::<focusview_cloud::Provider>("\"UnknownProvider\"").is_err(),
        "network/provider types must stay strict outside settings"
    );
}

#[test]
fn absent_model_map_normalizes_per_provider_without_discarding_unrelated_settings() {
    let f = Fixture::new();
    let preferences = Preferences {
        info: true,
        ..Default::default()
    };
    let encoded = ron::to_string(&preferences.agent.models).unwrap();
    let old = format!("models:{encoded}");
    let original = ron::to_string(&preferences).unwrap();
    assert!(original.contains(&old));
    let body = original.replace(&old, "models:None");
    fs::write(
        f.path(),
        ron::to_string(&Values::from([(KEY.into(), body)])).unwrap(),
    )
    .unwrap();
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.source, DocumentSource::Primary);
    assert!(loaded.preferences.info);
    for provider in focusview_cloud::PROVIDERS {
        assert_eq!(
            loaded.preferences.agent.models[&provider].chat,
            provider.profile().model
        );
        assert_eq!(
            loaded.preferences.agent.models[&provider].image,
            provider.profile().image_model.unwrap_or("")
        );
    }
}

#[test]
fn external_settings_upgrade_v4_without_open_write_then_persist_current_configuration() {
    let f = Fixture::new();
    let old = Preferences {
        schema: 4,
        info: true,
        ..Default::default()
    };
    let old_body = ron::to_string(&old).unwrap();
    let field = "external_apps:(apps:[],switch_to_external:true),";
    assert!(old_body.contains(field));
    let values = Values::from([
        (KEY.into(), old_body.replace(field, "")),
        (
            "opaque".into(),
            "untouched external settings migration".into(),
        ),
    ]);
    let original = ron::to_string(&values).unwrap().into_bytes();
    fs::write(f.path(), &original).unwrap();
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences.schema, SCHEMA);
    assert_eq!(
        loaded.preferences.external_apps,
        focusview_external_apps::Config::default()
    );
    assert_eq!(fs::read(f.path()).unwrap(), original);
    let mut preferences = loaded.preferences;
    preferences.external_apps = focusview_external_apps::Config {
        apps: vec![focusview_external_apps::App {
            display_name: "Owned বাংলা editor".into(),
            executable: r"C:\owned\space & literal\editor.exe".into(),
            enabled: false,
            order: 0,
        }],
        switch_to_external: false,
    };
    let expected = preferences.clone();
    disk.save(snapshot(preferences, false), &AtomicBool::new(false))
        .unwrap();
    drop(disk);
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(loaded.preferences, expected);
    let values: Values = ron::from_str(&fs::read_to_string(f.path()).unwrap()).unwrap();
    assert_eq!(values["opaque"], "untouched external settings migration");
}

#[test]
fn m9_b3_settings_transaction_preserves_session_across_restart_and_forget() {
    use crate::audio_sessions::{Repeat, Session};
    let f = Fixture::new();
    let mut prefs = Preferences::default();
    let folder = f.0.join("music");
    let track = folder.join("02.mp3");
    let session = Session {
        version: 1,
        folder: folder.clone(),
        tracks: vec![track.clone(), folder.join("01.wav")],
        current: track,
        position_ms: 4500,
        volume: 0.4,
        muted: true,
        rate: 2.,
        repeat: Repeat::All,
        equalizer: [0; 10],
    };
    prefs.audio_sessions.save(session.clone()).unwrap();
    let renamed_folder = f.0.join("music-renamed");
    let mut relocated_prefs = prefs.clone();
    relocated_prefs.relocate(&folder, &renamed_folder);
    assert!(relocated_prefs.audio_sessions.get(&folder).is_none());
    assert!(
        relocated_prefs
            .audio_sessions
            .get(&renamed_folder)
            .is_some()
    );
    f.seed(&prefs, None);
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert_eq!(
        loaded.preferences.audio_sessions.get(&folder),
        Some(&session)
    );
    // Ordinary early preference writes must not discard saved audio.
    disk.save(
        snapshot(
            Preferences {
                info: true,
                ..Default::default()
            },
            true,
        ),
        &AtomicBool::new(false),
    )
    .unwrap();
    drop(disk);
    let (mut disk, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.info);
    assert_eq!(
        loaded.preferences.audio_sessions.get(&folder),
        Some(&session)
    );
    let mut prefs = loaded.preferences;
    prefs.audio_sessions.forget(&folder);
    disk.save(snapshot(prefs, false), &AtomicBool::new(false))
        .unwrap();
    drop(disk);
    let (_, loaded) = Disk::open(f.path()).unwrap();
    assert!(loaded.preferences.audio_sessions.get(&folder).is_none());
}
