use super::*;
use focusview_file_identity::FileIdentity;

fn identity(path: &Path) -> FileIdentity {
    focusview_file_identity::capture(path, &fs::metadata(path).unwrap()).unwrap()
}
fn seed(f: &Fixture) -> (PathBuf, Catalog) {
    let source = f.media("source.jpg", &photo_header());
    let mut service = f.service();
    ready(&service);
    run(&service, Command::RebuildRoot(f.root.clone()));
    run(&service, Command::SetRating(source.clone(), 5));
    run(
        &service,
        Command::SetTags(source.clone(), vec!["owned annotation".into()]),
    );
    run(&service, Command::CreateAlbum("Owned album".into()));
    let id = run(&service, Command::Query(Query::default())).albums[0].0;
    run(&service, Command::AddToAlbum(id, source.clone()));
    run(&service, Command::EnrichMetadata(vec![source.clone()]));
    shutdown(&mut service);
    let (_, catalog) = Store::open(f.store.clone(), Limits::default()).unwrap();
    assert_eq!(catalog.entries[0].metadata.state, MetadataState::Read);
    (source, catalog)
}
fn assert_annotations(catalog: &Catalog, source: &Path) {
    assert_eq!(catalog.entries[0].path, source);
    assert_eq!(catalog.entries[0].rating, 5);
    assert_eq!(catalog.entries[0].tags, ["owned annotation"]);
    assert_eq!(catalog.albums[0].paths, [source]);
}
fn scan(catalog: &Catalog, f: &Fixture, incremental: bool) -> Result<Catalog> {
    if incremental {
        crate::scan::reconcile_paths(
            catalog,
            &f.root,
            vec![f.root.join("source.jpg")],
            &policy(),
            Limits::default(),
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        )
    } else {
        crate::scan::rebuild(
            catalog,
            &f.root,
            &policy(),
            Limits::default(),
            &AtomicBool::new(false),
            &AtomicUsize::new(0),
        )
    }
}

#[test]
fn exact_authorized_replacement_survives_restart_and_retains_annotations_but_not_derived_data() {
    for incremental in [false, true] {
        let f = Fixture::new();
        let (source, catalog) = seed(&f);
        let stage = f.base.join("owned-stage.jpg");
        fs::write(&stage, fs::read(&source).unwrap()).unwrap();
        // A restored size/time must still invalidate all derived metadata.
        fs::File::options()
            .write(true)
            .open(&stage)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(fs::metadata(&source).unwrap().modified().unwrap()),
            )
            .unwrap();
        let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
        let pending = store
            .prepare_metadata_replacement(
                &catalog,
                &source,
                identity(&source),
                identity(&stage),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(pending.schema, 5);
        assert_annotations(&pending, &source);
        assert!(
            Store::open(f.store.clone(), Limits::default()).is_err(),
            "the host retains the exclusive catalog lease across the media commit"
        );
        fs::rename(&source, f.base.join("retained-original.jpg")).unwrap();
        let staged_before_move = identity(&stage);
        fs::rename(&stage, &source).unwrap();
        let published = identity(&source);
        println!(
            "OWNED_METADATA_PUBLICATION_BIRTH_CHANGED={} same_object={}",
            staged_before_move != published,
            staged_before_move.same_file_object(published)
        );
        assert!(staged_before_move.same_file_object(published));
        assert!(
            catalog.entries[0]
                .identity
                .unwrap()
                .proves_different_file(published)
        );
        drop(store); // simulate a committed photo with no completion callback
        let saved = fs::read(&f.store).unwrap();
        let (mut store, reopened) = Store::open(f.store.clone(), Limits::default()).unwrap();
        assert_eq!(reopened, pending);
        assert_eq!(
            fs::read(&f.store).unwrap(),
            saved,
            "opening remains read-only"
        );
        let next = scan(&reopened, &f, incremental).unwrap();
        assert_annotations(&next, &source);
        assert_eq!(next.entries[0].identity, Some(identity(&source)));
        assert_eq!(next.entries[0].metadata.state, MetadataState::Unread);
        assert!(next.metadata_replacements.is_empty());
        store.commit(&next, &AtomicBool::new(false)).unwrap();
        drop(store);
        assert_eq!(
            Store::open(f.store.clone(), Limits::default()).unwrap().1,
            next
        );
        assert_eq!(
            fs::read(&source).unwrap(),
            fs::read(f.base.join("retained-original.jpg")).unwrap()
        );
    }
}

#[test]
fn interrupted_commit_or_foreign_collision_preserves_saved_annotations_until_safe_rollback() {
    for foreign in [false, true] {
        let f = Fixture::new();
        let (source, catalog) = seed(&f);
        let stage = f.base.join("owned-stage.jpg");
        fs::write(&stage, b"owned stage bytes").unwrap();
        let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
        let pending = store
            .prepare_metadata_replacement(
                &catalog,
                &source,
                identity(&source),
                identity(&stage),
                &AtomicBool::new(false),
            )
            .unwrap();
        let backup = f.base.join("retained-original.jpg");
        fs::rename(&source, &backup).unwrap();
        if foreign {
            fs::write(&source, b"foreign occupant").unwrap();
        }
        drop(store);
        let saved = fs::read(&f.store).unwrap();
        let (mut store, reopened) = Store::open(f.store.clone(), Limits::default()).unwrap();
        assert_eq!(reopened, pending);
        for incremental in [false, true] {
            let error = scan(&reopened, &f, incremental).unwrap_err();
            assert!(error.contains("needs recovery"), "{error}");
            assert_eq!(fs::read(&f.store).unwrap(), saved);
            assert_annotations(&reopened, &source);
        }
        if foreign {
            assert_eq!(fs::read(&source).unwrap(), b"foreign occupant");
            fs::rename(&source, f.base.join("retained-foreign.jpg")).unwrap();
        }
        fs::rename(&backup, &source).unwrap();
        let recovered = scan(&reopened, &f, false).unwrap();
        assert_annotations(&recovered, &source);
        assert!(recovered.metadata_replacements.is_empty());
        store.commit(&recovered, &AtomicBool::new(false)).unwrap();
        assert_eq!(fs::read(stage).unwrap(), b"owned stage bytes");
        assert_eq!(fs::read(source).unwrap(), photo_header());
    }
}

#[test]
fn invalid_duplicate_cancelled_or_already_indexed_authorizations_cannot_publish() {
    let f = Fixture::new();
    let (source, catalog) = seed(&f);
    let stage = f.base.join("owned-stage.jpg");
    fs::write(&stage, b"owned stage bytes").unwrap();
    let original = identity(&source);
    let staged = identity(&stage);
    let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
    let saved = fs::read(&f.store).unwrap();
    for (path, a, b) in [
        (source.clone(), staged, original),
        (source.clone(), original, original),
        (f.root.join("absent.jpg"), original, staged),
    ] {
        assert!(
            store
                .prepare_metadata_replacement(&catalog, &path, a, b, &AtomicBool::new(false))
                .is_err()
        );
        assert_eq!(fs::read(&f.store).unwrap(), saved);
    }
    assert!(
        store
            .prepare_metadata_replacement(
                &catalog,
                &source,
                original,
                staged,
                &AtomicBool::new(true)
            )
            .is_err()
    );
    assert_eq!(fs::read(&f.store).unwrap(), saved);
    let pending = store
        .prepare_metadata_replacement(&catalog, &source, original, staged, &AtomicBool::new(false))
        .unwrap();
    let mut invalid = pending.clone();
    invalid
        .metadata_replacements
        .push(invalid.metadata_replacements[0].clone());
    assert!(invalid.validate(Limits::default()).is_err());
    invalid = pending.clone();
    invalid.schema = 4;
    assert!(invalid.validate(Limits::default()).is_err());
    assert!(
        store
            .prepare_metadata_replacement(
                &pending,
                &source,
                original,
                staged,
                &AtomicBool::new(false)
            )
            .is_err()
    );
    let mut aliased = catalog.clone();
    let mut other = aliased.entries[0].clone();
    other.path = f.root.join("hardlink-alias.jpg");
    aliased.entries.push(other);
    assert!(crate::metadata_replacement::prepare(&aliased, &source, original, staged).is_err());
    let mut other = catalog.entries[0].clone();
    other.path = f.root.join("already-indexed.jpg");
    other.identity = Some(staged);
    let mut indexed = catalog.clone();
    indexed.entries.push(other);
    assert!(crate::metadata_replacement::prepare(&indexed, &source, original, staged).is_err());
    assert_eq!(fs::read(&source).unwrap(), photo_header());
}

#[test]
fn single_path_acknowledgement_retains_annotations_updates_observation_and_does_not_scan_other_files()
 {
    for published in [false, true] {
        let f = Fixture::new();
        let (source, catalog) = seed(&f);
        let stage = f.base.join("owned-stage.jpg");
        fs::write(&stage, b"owned edited metadata container").unwrap();
        let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
        let pending = store
            .prepare_metadata_replacement(
                &catalog,
                &source,
                identity(&source),
                identity(&stage),
                &AtomicBool::new(false),
            )
            .unwrap();
        if published {
            fs::rename(&source, f.base.join("retained-original.jpg")).unwrap();
            fs::rename(&stage, &source).unwrap();
        }
        let unseen = f.media("unrelated-not-scanned.jpg", b"must not be opened or added");
        let saved = fs::read(&f.store).unwrap();
        assert!(
            store
                .finish_metadata_replacement(&pending, &source, &AtomicBool::new(true))
                .is_err()
        );
        assert_eq!(fs::read(&f.store).unwrap(), saved);
        let next = store
            .finish_metadata_replacement(&pending, &source, &AtomicBool::new(false))
            .unwrap();
        assert_annotations(&next, &source);
        assert_eq!(next.entries.len(), 1);
        assert_eq!(next.entries[0].bytes, fs::metadata(&source).unwrap().len());
        assert_eq!(next.entries[0].identity, Some(identity(&source)));
        assert_eq!(next.entries[0].metadata.state, MetadataState::Unread);
        assert!(next.metadata_replacements.is_empty());
        assert_eq!(fs::read(unseen).unwrap(), b"must not be opened or added");
        drop(store);
        assert_eq!(
            Store::open(f.store.clone(), Limits::default()).unwrap().1,
            next
        );
    }
}

#[test]
fn a_foreign_object_at_acknowledgement_cannot_consume_intent_or_erase_saved_annotations() {
    let f = Fixture::new();
    let (source, catalog) = seed(&f);
    let stage = f.base.join("owned-stage.jpg");
    fs::write(&stage, b"owned stage").unwrap();
    let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
    let pending = store
        .prepare_metadata_replacement(
            &catalog,
            &source,
            identity(&source),
            identity(&stage),
            &AtomicBool::new(false),
        )
        .unwrap();
    fs::rename(&source, f.base.join("retained-original.jpg")).unwrap();
    fs::write(&source, b"foreign occupant").unwrap();
    let saved = fs::read(&f.store).unwrap();
    assert!(
        store
            .finish_metadata_replacement(&pending, &source, &AtomicBool::new(false))
            .unwrap_err()
            .contains("foreign object")
    );
    assert_eq!(fs::read(&f.store).unwrap(), saved);
    assert_annotations(&pending, &source);
    assert_eq!(fs::read(&source).unwrap(), b"foreign occupant");
    assert_eq!(fs::read(stage).unwrap(), b"owned stage");
}

#[test]
fn failed_catalog_ack_after_publication_keeps_durable_intent_and_restart_can_finish_without_losing_annotations()
 {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let (source, catalog) = seed(&f);
    let stage = f.base.join("owned-stage.jpg");
    fs::write(&stage, b"published owned metadata container").unwrap();
    let (mut store, _) = Store::open(f.store.clone(), Limits::default()).unwrap();
    let pending = store
        .prepare_metadata_replacement(
            &catalog,
            &source,
            identity(&source),
            identity(&stage),
            &AtomicBool::new(false),
        )
        .unwrap();
    let saved = fs::read(&f.store).unwrap();
    fs::rename(&source, f.base.join("retained-original.jpg")).unwrap();
    fs::rename(&stage, &source).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&f.store)
        .unwrap();
    assert!(
        store
            .finish_metadata_replacement(&pending, &source, &AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(fs::read(&f.store).unwrap(), saved);
    assert_eq!(
        fs::read(&source).unwrap(),
        b"published owned metadata container"
    );
    drop(lock);
    drop(store);
    let (mut reopened, catalog) = Store::open(f.store.clone(), Limits::default()).unwrap();
    assert_eq!(catalog, pending);
    assert_annotations(&catalog, &source);
    let next = reopened
        .finish_metadata_replacement(&catalog, &source, &AtomicBool::new(false))
        .unwrap();
    assert_annotations(&next, &source);
    assert!(next.metadata_replacements.is_empty());
    assert_eq!(
        fs::read(f.base.join("retained-original.jpg")).unwrap(),
        photo_header()
    );
}
