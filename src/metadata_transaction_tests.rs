use super::*;
use std::{
    fs,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-metadata-transaction-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("recovery")).unwrap();
        image::RgbaImage::from_fn(7, 5, |x, y| {
            image::Rgba([x as u8 * 31, y as u8 * 43, 17, if x == 0 { 0 } else { 173 }])
        })
        .save(path.join("owned.png"))
        .unwrap();
        Self(path)
    }
    fn request(&self) -> Request {
        Request {
            captured: Arc::new(
                info::read(&self.0.join("owned.png"), &AtomicBool::new(false), ".").unwrap(),
            ),
            value: WriteValue::Title("Edited বাংলা".into()).into(),
            catalog: self.0.join("catalog.ron"),
            recovery_directory: self.0.join("recovery"),
        }
    }
    fn seed(&self) {
        let request = self.request();
        let (mut store, mut catalog) = Store::open(request.catalog, Limits::default()).unwrap();
        catalog.schema = 4;
        catalog.roots.push(self.0.clone());
        catalog.entries.push(focusview_library::Entry {
            path: request.captured.source.path().to_owned(),
            root: self.0.clone(),
            bytes: request.captured.source.bytes(),
            modified_ms: 0,
            modified_subsec_ns: 0,
            created_ms: 0,
            metadata: Default::default(),
            identity: Some(request.captured.source.identity()),
            rating: 5,
            tags: vec!["kept annotation".into()],
            kind: focusview_library::MediaKind::Photo,
        });
        catalog.albums.push(focusview_library::Album {
            id: 1,
            name: "Kept album".into(),
            paths: vec![request.captured.source.path().to_owned()],
        });
        store.commit(&catalog, &AtomicBool::new(false)).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let path = self.0.canonicalize().unwrap();
        assert_eq!(
            path.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-metadata-transaction-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
#[test]
fn real_host_transaction_preserves_pixels_backup_and_indexed_annotations_then_reopens() {
    let f = Fixture::new();
    f.seed();
    let request = f.request();
    let before = request.captured.clone();
    let original = fs::read(before.source.path()).unwrap();
    let cancel = AtomicBool::new(false);
    let integrity =
        focusview_raster::metadata_integrity::capture(before.source.path(), &cancel).unwrap();
    let out = save(request, &cancel);
    assert!(out.published, "{}", out.message);
    assert!(!out.message.contains("required"), "{}", out.message);
    assert_eq!(out.path, before.source.path());
    let journal = Journal::open(out.journal.as_ref().unwrap(), &cancel).unwrap();
    assert_eq!(journal.inspect(&cancel).unwrap(), State::Published);
    assert_eq!(fs::read(journal.backup_path()).unwrap(), original);
    let after = info::read(&out.path, &cancel, ".").unwrap();
    assert_eq!(after.title.as_deref(), Ok("Edited বাংলা"));
    assert_eq!(after.created_ticks, before.created_ticks);
    assert_eq!(
        focusview_raster::metadata_integrity::capture(&out.path, &cancel).unwrap(),
        integrity
    );
    let (_, catalog) = Store::open(f.0.join("catalog.ron"), Limits::default()).unwrap();
    assert!(catalog.metadata_replacements.is_empty());
    assert_eq!(catalog.entries[0].rating, 5);
    assert_eq!(catalog.entries[0].tags, ["kept annotation"]);
    assert_eq!(catalog.albums[0].paths, [out.path]);
    assert_eq!(catalog.entries[0].identity, Some(after.source.identity()));
}
#[test]
fn active_catalog_lease_stale_capture_and_precancel_refuse_before_media_publication() {
    for case in 0..3 {
        let f = Fixture::new();
        f.seed();
        let request = f.request();
        let captured = request.captured.clone();
        let original = fs::read(captured.source.path()).unwrap();
        let held = if case == 0 {
            Some(Store::open(request.catalog.clone(), Limits::default()).unwrap())
        } else {
            None
        };
        if case == 1 {
            image::RgbaImage::from_pixel(7, 5, image::Rgba([99, 3, 4, 255]))
                .save(captured.source.path())
                .unwrap();
        }
        let actual = fs::read(captured.source.path()).unwrap();
        let out = save(request, &AtomicBool::new(case == 2));
        assert!(!out.published, "case{case}:{}", out.message);
        assert_eq!(fs::read(captured.source.path()).unwrap(), actual);
        assert!(out.journal.is_none(), "{}", out.message);
        assert_eq!(fs::read_dir(f.0.join("recovery")).unwrap().count(), 0);
        if case != 1 {
            assert_eq!(actual, original);
        }
        drop(held);
    }
}

#[test]
fn unicode_windows_alias_retains_catalog_annotations_and_acknowledges_the_stored_path() {
    let f = Fixture::new();
    f.seed();
    let path = f.0.join("Alias বাংলা.png");
    let stored = f.0.join("alias বাংলা.PNG");
    fs::rename(f.0.join("owned.png"), &path).unwrap();
    assert!(stored.exists(), "native Windows case alias fixture");
    let captured = Arc::new(info::read(&path, &AtomicBool::new(false), ".").unwrap());
    let (mut store, mut catalog) = Store::open(f.0.join("catalog.ron"), Limits::default()).unwrap();
    catalog.entries[0].path = stored.clone();
    catalog.entries[0].identity = Some(captured.source.identity());
    catalog.albums[0].paths = vec![stored.clone()];
    store.commit(&catalog, &AtomicBool::new(false)).unwrap();
    drop(store);
    let out = save(
        Request {
            captured,
            value: WriteValue::Title("Alias metadata".into()).into(),
            catalog: f.0.join("catalog.ron"),
            recovery_directory: f.0.join("recovery"),
        },
        &AtomicBool::new(false),
    );
    assert!(out.published, "{}", out.message);
    let (_, catalog) = Store::open(f.0.join("catalog.ron"), Limits::default()).unwrap();
    let actual = info::read(&path, &AtomicBool::new(false), ".").unwrap();
    assert_eq!(catalog.entries[0].identity, Some(actual.source.identity()));
    assert_eq!(catalog.entries[0].path, stored);
    assert_eq!(catalog.entries[0].rating, 5);
    assert_eq!(catalog.entries[0].tags, ["kept annotation"]);
    assert_eq!(catalog.albums[0].paths, [stored]);
    assert!(catalog.metadata_replacements.is_empty());
}
#[test]
fn stale_catalog_rename_is_not_misclassified_as_an_unindexed_metadata_image() {
    let f = Fixture::new();
    f.seed();
    let path = f.0.join("moved.png");
    fs::rename(f.0.join("owned.png"), &path).unwrap();
    let captured = Arc::new(info::read(&path, &AtomicBool::new(false), ".").unwrap());
    let before = captured.source.clone();
    let catalog_bytes = fs::read(f.0.join("catalog.ron")).unwrap();
    let out = save(
        Request {
            captured,
            value: WriteValue::Title("Must not publish".into()).into(),
            catalog: f.0.join("catalog.ron"),
            recovery_directory: f.0.join("recovery"),
        },
        &AtomicBool::new(false),
    );
    assert!(!out.published, "{}", out.message);
    assert!(before.still_matches(&AtomicBool::new(false)).unwrap());
    assert_eq!(fs::read(f.0.join("catalog.ron")).unwrap(), catalog_bytes);
    assert!(out.journal.is_none());
}

#[test]
fn unresolved_or_ambiguous_catalog_identity_refuses_before_staging() {
    for case in 0..3 {
        let f = Fixture::new();
        f.seed();
        let request = f.request();
        let before = request.captured.source.clone();
        let (mut store, mut catalog) =
            Store::open(request.catalog.clone(), Limits::default()).unwrap();
        if case == 0 {
            catalog.entries[0].identity = None;
        } else if case == 1 {
            let mut duplicate = catalog.entries[0].clone();
            duplicate.path = f.0.join("another.png");
            catalog.entries.push(duplicate);
        } else {
            // Ordinal equality need not imply that the volume resolves an
            // alias. An unavailable stored spelling must never be published.
            catalog.entries[0].path = f.0.join("absent.png");
            catalog.albums[0].paths = vec![catalog.entries[0].path.clone()];
        }
        store.commit(&catalog, &AtomicBool::new(false)).unwrap();
        drop(store);
        let catalog_bytes = fs::read(&request.catalog).unwrap();
        let out = save(request, &AtomicBool::new(false));
        assert!(!out.published, "case{case}:{}", out.message);
        assert!(out.journal.is_none());
        assert!(before.still_matches(&AtomicBool::new(false)).unwrap());
        assert_eq!(fs::read(f.0.join("catalog.ron")).unwrap(), catalog_bytes);
        assert_eq!(fs::read_dir(f.0.join("recovery")).unwrap().count(), 0);
        assert!(!fs::read_dir(&f.0).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".focusview-metadata-stage-")
        }));
    }
}

#[test]
fn explicit_restart_review_acknowledges_known_saves_and_cleans_only_the_verified_copy() {
    use crate::metadata_recovery::{self, Command, Request as Recovery};
    let f = Fixture::new();
    f.seed();
    let mut request = f.request();
    request.recovery_directory = f.0.join("metadata-recovery");
    let cancel = AtomicBool::new(false);
    let out = save(request, &cancel);
    assert!(out.published, "{}", out.message);
    let journal = out.journal.unwrap();
    let current = info::read(&out.path, &cancel, ".").unwrap().source;
    let catalog_bytes = fs::read(f.0.join("catalog.ron")).unwrap();
    let report = metadata_recovery::run(
        Recovery {
            catalog: f.0.join("catalog.ron"),
            command: Command::Review,
        },
        &cancel,
    );
    assert_eq!(report.rows.len(), 1, "{}", report.message);
    assert_eq!(report.rows[0].state, Ok(State::Published));
    assert_eq!(fs::read(f.0.join("catalog.ron")).unwrap(), catalog_bytes);
    assert!(report.changed.is_empty());
    let held = Store::open(f.0.join("catalog.ron"), Limits::default()).unwrap();
    let refused = metadata_recovery::run(
        Recovery {
            catalog: f.0.join("catalog.ron"),
            command: Command::Resolve {
                journal: journal.clone(),
                finish: true,
            },
        },
        &cancel,
    );
    assert!(refused.message.contains("needs review") && journal.exists());
    assert!(current.still_matches(&cancel).unwrap());
    drop(held);
    for finish in [false, true] {
        let report = metadata_recovery::run(
            Recovery {
                catalog: f.0.join("catalog.ron"),
                command: Command::Resolve {
                    journal: journal.clone(),
                    finish,
                },
            },
            &cancel,
        );
        assert!(
            !report.message.contains("needs review"),
            "{}",
            report.message
        );
        assert!(current.still_matches(&cancel).unwrap());
        assert_eq!(journal.exists(), !finish);
        assert_eq!(report.rows.len(), usize::from(!finish));
    }
    let (_, catalog) = Store::open(f.0.join("catalog.ron"), Limits::default()).unwrap();
    assert_eq!(catalog.entries[0].rating, 5);
    assert_eq!(catalog.entries[0].tags, ["kept annotation"]);
    assert_eq!(catalog.albums[0].paths, [out.path]);
    assert!(catalog.metadata_replacements.is_empty());
}

#[test]
fn restart_host_restores_missing_original_and_catalog_intent_but_preserves_a_foreign_occupant() {
    use crate::metadata_recovery::{self, Command, Request as Recovery};
    for foreign in [false, true] {
        let f = Fixture::new();
        f.seed();
        let request = f.request();
        let cancel = AtomicBool::new(false);
        let stage = staged::prepare(
            &request.captured,
            &WriteValue::Title("Interrupted edit".into()),
            &cancel,
        )
        .unwrap();
        let directory = f.0.join("metadata-recovery");
        fs::create_dir(&directory).unwrap();
        let journal = Journal::prepare(&stage, &directory, &cancel).unwrap();
        let (mut store, catalog) = Store::open(request.catalog.clone(), Limits::default()).unwrap();
        store
            .prepare_metadata_replacement(
                &catalog,
                request.captured.source.path(),
                request.captured.source.identity(),
                stage.information().source.identity(),
                &cancel,
            )
            .unwrap();
        drop(store);
        let stage_path = stage.path().to_owned();
        drop(stage);
        fs::rename(request.captured.source.path(), journal.backup_path()).unwrap();
        if foreign {
            fs::write(request.captured.source.path(), b"foreign current occupant").unwrap();
        }
        let original = fs::read(journal.backup_path()).unwrap();
        let staged = fs::read(&stage_path).unwrap();
        let report = metadata_recovery::run(
            Recovery {
                catalog: request.catalog.clone(),
                command: Command::Resolve {
                    journal: journal.path().to_owned(),
                    finish: false,
                },
            },
            &cancel,
        );
        let (_, catalog) = Store::open(request.catalog, Limits::default()).unwrap();
        assert_eq!(catalog.entries[0].rating, 5);
        assert_eq!(catalog.entries[0].tags, ["kept annotation"]);
        if foreign {
            assert_eq!(
                fs::read(request.captured.source.path()).unwrap(),
                b"foreign current occupant"
            );
            assert_eq!(fs::read(journal.backup_path()).unwrap(), original);
            assert_eq!(catalog.metadata_replacements.len(), 1);
            assert!(report.changed.is_empty());
            assert!(report.message.contains("needs review"));
        } else {
            assert_eq!(fs::read(request.captured.source.path()).unwrap(), original);
            assert_eq!(report.changed, [request.captured.source.path()]);
            assert!(catalog.metadata_replacements.is_empty());
            assert_eq!(journal.inspect(&cancel).unwrap(), State::OriginalIntact);
        }
        assert_eq!(fs::read(&stage_path).unwrap(), staged);
        assert!(journal.path().exists());
    }
}

#[test]
fn recovery_review_preserves_corrupt_records_refuses_directory_overflow_and_outside_paths() {
    use crate::metadata_recovery::{self, Command, Request as Recovery};
    let f = Fixture::new();
    let cancel = AtomicBool::new(false);
    let source = f.request().captured.source.clone();
    let directory = f.0.join("metadata-recovery");
    fs::create_dir(&directory).unwrap();
    let corrupt = directory.join("corrupt.ron");
    fs::write(&corrupt, b"invalid retained record (").unwrap();
    let report = metadata_recovery::run(
        Recovery {
            catalog: f.0.join("catalog.ron"),
            command: Command::Review,
        },
        &cancel,
    );
    assert_eq!(report.rows.len(), 1);
    assert!(report.rows[0].state.is_err());
    let refused = metadata_recovery::run(
        Recovery {
            catalog: f.0.join("catalog.ron"),
            command: Command::Resolve {
                journal: f.0.join("foreign.ron"),
                finish: true,
            },
        },
        &cancel,
    );
    assert!(refused.message.contains("outside this profile"));
    assert!(!f.0.join("catalog.ron").exists());
    for index in 0..128 {
        fs::write(directory.join(format!("retained-{index}.txt")), b"retained").unwrap();
    }
    let report = metadata_recovery::run(
        Recovery {
            catalog: f.0.join("catalog.ron"),
            command: Command::Review,
        },
        &cancel,
    );
    assert!(report.rows.is_empty() && report.message.contains("More than128"));
    assert_eq!(fs::read(&corrupt).unwrap(), b"invalid retained record (");
    assert!(source.still_matches(&cancel).unwrap());
}
