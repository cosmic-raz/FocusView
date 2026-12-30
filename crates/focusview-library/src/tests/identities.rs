use super::*;

#[test]
fn cross_root_moves_never_inherit_annotations_in_either_reconciliation_order() {
    for destination_first in [false, true] {
        let f = Fixture::new();
        let source = f.media("source.jpg", &photo_header());
        let bytes = fs::read(&source).unwrap();
        let mut s = annotated(&f, &source);
        run(&s, Command::EnrichMetadata(vec![source.clone()]));
        let old = snapshot(&f.store);
        let id = old.entries[0].identity;
        let second = f.base.join("second root");
        fs::create_dir(&second).unwrap();
        let second = second.canonicalize().unwrap();
        run(&s, Command::RebuildRoot(second.clone()));
        let destination = second.join("moved.jpg");
        fs::rename(&source, &destination).unwrap();
        let destination = destination.canonicalize().unwrap();
        let from = hints(&f, vec![source.clone()]);
        let to = Command::ReconcilePaths {
            root: second.clone(),
            paths: vec![destination.clone()],
        };
        let commands = if destination_first {
            [to, from]
        } else {
            [from, to]
        };
        for command in commands {
            run(&s, command);
        }
        let next = snapshot(&f.store);
        assert_eq!(next.entries.len(), 1);
        let e = &next.entries[0];
        assert_eq!(e.path, destination);
        assert_eq!(e.root, second);
        assert_eq!(e.identity, id);
        assert_eq!(e.rating, 0);
        assert!(e.tags.is_empty());
        assert_eq!(e.metadata.state, MetadataState::Unread);
        assert!(next.albums[0].paths.is_empty());
        assert_eq!(fs::read(&destination).unwrap(), bytes);
        shutdown(&mut s);
        let mut s = f.service();
        ready(&s);
        assert_eq!(snapshot(&f.store), next);
        assert_eq!(
            run(&s, Command::Query(Query::default())).entries[0].rating,
            0
        );
        shutdown(&mut s);
    }
}

#[test]
fn unavailable_previous_identity_does_not_guess_a_rename_from_same_bytes_and_stamps() {
    let f = Fixture::new();
    let source = f.media(
        "source.jpg",
        b"identical bytes cannot prove a file identity",
    );
    let mut s = annotated(&f, &source);
    shutdown(&mut s);
    let mut unsupported = snapshot(&f.store);
    unsupported.entries[0].identity = None;
    unsupported.schema = 3;
    fs::write(&f.store, ron::ser::to_string(&unsupported).unwrap()).unwrap();
    let before = fs::read(&f.store).unwrap();
    let destination = f.root.join("renamed.jpg");
    fs::rename(&source, &destination).unwrap();
    let destination = destination.canonicalize().unwrap();
    let bytes = fs::read(&destination).unwrap();
    let mut s = f.service();
    ready(&s);
    assert_eq!(fs::read(&f.store).unwrap(), before);
    run(&s, hints(&f, vec![source, destination.clone()]));
    let next = snapshot(&f.store);
    assert_eq!(next.entries.len(), 1);
    assert_eq!(next.entries[0].path, destination);
    assert!(next.entries[0].identity.is_some());
    assert_eq!(next.entries[0].rating, 0);
    assert!(next.entries[0].tags.is_empty());
    assert!(next.albums[0].paths.is_empty());
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    shutdown(&mut s);
}
fn snapshot(path: &Path) -> Catalog {
    ron::de::from_bytes(&fs::read(path).unwrap()).unwrap()
}

fn annotated(f: &Fixture, source: &Path) -> Service {
    let s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(&s, Command::SetRating(source.to_owned(), 5));
    run(
        &s,
        Command::SetTags(source.to_owned(), vec!["travels-with-file".into()]),
    );
    run(&s, Command::CreateAlbum("Identity".into()));
    let album = run(&s, Command::Query(Query::default())).albums[0].0;
    run(&s, Command::AddToAlbum(album, source.to_owned()));
    s
}
fn hints(f: &Fixture, paths: Vec<PathBuf>) -> Command {
    Command::ReconcilePaths {
        root: f.root.clone(),
        paths,
    }
}

#[test]
fn persisted_identity_moves_annotations_and_album_but_not_derived_metadata() {
    let f = Fixture::new();
    let source = f.media("before.jpg", &photo_header());
    let bytes = fs::read(&source).unwrap();
    let mut s = annotated(&f, &source);
    run(&s, Command::EnrichMetadata(vec![source.clone()]));
    let old = snapshot(&f.store);
    let id = old.entries[0].identity.unwrap();
    assert_eq!(old.schema, 4);
    assert_eq!(old.entries[0].metadata.state, MetadataState::Read);
    shutdown(&mut s);
    fs::create_dir(f.root.join("new folder")).unwrap();
    let dest = f.root.join("new folder/café-renamed.jpg");
    fs::rename(&source, &dest).unwrap();
    let dest = dest.canonicalize().unwrap();
    let mut s = f.service();
    ready(&s);
    assert_eq!(snapshot(&f.store), old); // opening never scans the now-missing old path
    let view = run(
        &s,
        hints(&f, vec![source.clone(), f.root.join("new folder")]),
    );
    assert_eq!(view.total, 1);
    let e = &view.entries[0];
    assert_eq!(e.path, dest);
    assert_eq!(e.identity, Some(id));
    assert_eq!(e.rating, 5);
    assert_eq!(e.tags, ["travels-with-file"]);
    assert_eq!(e.metadata.state, MetadataState::Unread);
    assert_eq!(
        snapshot(&f.store).albums[0].paths,
        std::slice::from_ref(&dest)
    );
    assert_eq!(fs::read(&dest).unwrap(), bytes);
    assert!(!source.exists());
    let stored = fs::read(&f.store).unwrap();
    let prior_snapshot = snapshot(&f.store);
    let generation = view.generation;
    assert_eq!(
        run(&s, hints(&f, vec![dest.clone()])).generation,
        generation,
        "before: {prior_snapshot:#?}\nafter: {:#?}",
        snapshot(&f.store)
    );
    assert_eq!(fs::read(&f.store).unwrap(), stored);
    // Explicit user refresh has always advanced the generation. Its only
    // change here must be that transaction revision, not identity/annotations.
    run(&s, Command::RebuildRoot(f.root.clone()));
    let mut expected = prior_snapshot;
    expected.generation += 1;
    assert_eq!(snapshot(&f.store), expected);
    shutdown(&mut s);
    let mut s = f.service();
    ready(&s);
    let v = run(&s, Command::Query(Query::default()));
    assert_eq!(v.entries[0].identity, Some(id));
    assert_eq!(v.entries[0].rating, 5);
    assert_eq!(snapshot(&f.store).albums[0].paths, [dest]);
    shutdown(&mut s);
}

#[test]
fn replacement_at_old_name_cannot_steal_annotations_or_restored_stamp_places() {
    let f = Fixture::new();
    let source = f.media("before.jpg", &super::places::gps());
    let mut s = annotated(&f, &source);
    run(&s, Command::EnrichMetadata(vec![source.clone()]));
    run(&s, Command::SetPlaces(true));
    run(&s, Command::EnrichAllPlaces);
    let old = snapshot(&f.store);
    assert_eq!(old.places.len(), 1);
    let source_meta = fs::metadata(&source).unwrap();
    let bytes = fs::read(&source).unwrap();
    let dest = f.root.join("renamed.jpg");
    fs::rename(&source, &dest).unwrap();
    let dest = dest.canonicalize().unwrap();
    fs::write(&source, &bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(source_meta.modified().unwrap()))
        .unwrap();
    run(&s, Command::RebuildRoot(f.root.clone()));
    let next = snapshot(&f.store);
    assert_eq!(next.schema, 4);
    assert!(next.places_enabled);
    assert!(next.places.is_empty());
    let replacement = next.entries.iter().find(|e| e.path == source).unwrap();
    let moved = next.entries.iter().find(|e| e.path == dest).unwrap();
    assert_ne!(replacement.identity, old.entries[0].identity);
    assert_eq!(replacement.rating, 0);
    assert!(replacement.tags.is_empty());
    assert_eq!(replacement.metadata.state, MetadataState::Unread);
    assert_eq!(moved.identity, old.entries[0].identity);
    assert_eq!(moved.rating, 5);
    assert_eq!(moved.tags, ["travels-with-file"]);
    assert_eq!(moved.metadata.state, MetadataState::Unread);
    assert_eq!(next.albums[0].paths, [dest.canonicalize().unwrap()]);
    assert_eq!(fs::read(source).unwrap(), bytes);
    assert_eq!(fs::read(dest).unwrap(), bytes);
    shutdown(&mut s);
}

#[test]
fn ambiguous_hardlinks_do_not_copy_annotations_to_an_unproved_alias() {
    let f = Fixture::new();
    let a = f.media("a.jpg", b"source");
    let b = f.root.join("b.jpg");
    fs::hard_link(&a, &b).unwrap();
    let mut s = annotated(&f, &a);
    let old = snapshot(&f.store);
    assert_eq!(old.entries[0].identity, old.entries[1].identity);
    let c = f.root.join("c.jpg");
    fs::rename(&a, &c).unwrap();
    run(&s, hints(&f, vec![a.clone(), c.clone()]));
    let next = snapshot(&f.store);
    assert_eq!(next.entries.len(), 2);
    assert_eq!(next.albums[0].paths.len(), 0);
    for e in &next.entries {
        assert_eq!(e.rating, 0);
        assert!(e.tags.is_empty());
    }
    assert_eq!(fs::read(b).unwrap(), b"source");
    assert_eq!(fs::read(c).unwrap(), b"source");
    shutdown(&mut s);
}

#[test]
fn legacy_open_is_read_only_and_explicit_scan_upgrades_without_losing_annotations() {
    let f = Fixture::new();
    let source = f.media("legacy.jpg", b"source");
    let mut s = annotated(&f, &source);
    shutdown(&mut s);
    let mut legacy = snapshot(&f.store);
    legacy.schema = 2;
    for e in &mut legacy.entries {
        e.identity = None;
    }
    fs::write(&f.store, ron::ser::to_string(&legacy).unwrap()).unwrap();
    let before = fs::read(&f.store).unwrap();
    let saved = f.base.join("kept-source.jpg");
    fs::rename(&source, &saved).unwrap();
    let mut s = f.service();
    ready(&s);
    assert_eq!(snapshot(&f.store), legacy);
    assert_eq!(
        run(&s, Command::Query(Query::default())).entries[0].rating,
        5
    );
    assert_eq!(fs::read(&f.store).unwrap(), before);
    shutdown(&mut s);
    fs::rename(&saved, &source).unwrap();
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let next = snapshot(&f.store);
    assert_eq!(next.schema, 4);
    assert!(next.entries[0].identity.is_some());
    assert_eq!(next.entries[0].rating, 5);
    assert_eq!(next.entries[0].tags, ["travels-with-file"]);
    assert_eq!(next.albums[0].paths, std::slice::from_ref(&source));
    assert_eq!(fs::read(source).unwrap(), b"source");
    let mut unsupported = next.clone();
    unsupported.schema = 3;
    assert!(unsupported.validate(Limits::default()).is_err());
    shutdown(&mut s);
}

#[test]
fn cancelled_or_failed_relink_keeps_previous_memory_catalog_and_membership() {
    let f = Fixture::new();
    let source = f.media("before.jpg", b"source");
    let mut s = annotated(&f, &source);
    let old = snapshot(&f.store);
    let bytes = fs::read(&f.store).unwrap();
    let dest = f.root.join("after.jpg");
    fs::rename(&source, &dest).unwrap();
    assert!(
        crate::scan::reconcile_paths(
            &old,
            &f.root,
            vec![source.clone(), dest.clone()],
            &policy(),
            Limits::default(),
            &AtomicBool::new(true),
            &AtomicUsize::new(0)
        )
        .is_err()
    );
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
    let mut external = bytes.clone();
    external.push(b' ');
    fs::write(&f.store, &external).unwrap();
    assert!(error(&s, hints(&f, vec![source.clone(), dest.clone()])).contains("changed"));
    assert_eq!(fs::read(&f.store).unwrap(), external);
    let view = run(&s, Command::Query(Query::default()));
    assert_eq!(view.entries[0].path, source);
    assert_eq!(view.entries[0].rating, 5);
    assert_eq!(view.albums[0].2, 1);
    assert_eq!(fs::read(dest).unwrap(), b"source");
    shutdown(&mut s);
}

#[test]
fn editable_creation_time_on_the_same_file_does_not_erase_user_annotations() {
    let f = Fixture::new();
    let source = f.media("same-file.jpg", &photo_header());
    let mut s = annotated(&f, &source);
    run(&s, Command::EnrichMetadata(vec![source.clone()]));
    shutdown(&mut s);
    let mut old = snapshot(&f.store);
    // Seed the prior creation-time observation, retaining the actual OS key.
    // This models a creation-date edit since the preceding explicit scan.
    let key = ron::ser::to_string(&old.entries[0].identity.unwrap()).unwrap();
    let (prefix, suffix) = key.split_once("birth_ns:").unwrap();
    let birth: u64 = suffix.trim_end_matches(')').parse().unwrap();
    old.entries[0].identity =
        Some(ron::de::from_str(&format!("{prefix}birth_ns:{})", birth - 1_000_000_000)).unwrap());
    old.entries[0].created_ms -= 1000;
    fs::write(&f.store, ron::ser::to_string(&old).unwrap()).unwrap();
    let bytes = fs::read(&source).unwrap();
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let next = snapshot(&f.store);
    assert_ne!(next.entries[0].identity, old.entries[0].identity);
    assert_eq!(next.entries[0].created_ms, old.entries[0].created_ms + 1000);
    assert_eq!(next.entries[0].rating, 5);
    assert_eq!(next.entries[0].tags, ["travels-with-file"]);
    assert_eq!(next.entries[0].metadata, old.entries[0].metadata);
    assert_eq!(next.albums, old.albums);
    assert_eq!(fs::read(source).unwrap(), bytes);
    shutdown(&mut s);
}

#[test]
fn stale_directory_stamp_recovers_actual_replacement_identity_and_length() {
    let f = Fixture::new();
    let source = f.media("candidate.jpg", b"original");
    let cached = fs::read_dir(&f.root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .metadata()
        .unwrap();
    let old_key = focusview_file_identity::capture(&source, &cached).unwrap();
    let saved = f.root.join("retained-original.jpg");
    fs::rename(&source, &saved).unwrap();
    fs::write(&source, b"a replacement with a different length").unwrap();
    assert!(focusview_file_identity::capture(&source, &cached).is_none());
    let (observed, key) = crate::scan::file_observation(&source, cached, true).unwrap();
    let actual = fs::symlink_metadata(&source).unwrap();
    assert_eq!(observed.len(), actual.len());
    assert_eq!(observed.created().unwrap(), actual.created().unwrap());
    assert_eq!(observed.modified().unwrap(), actual.modified().unwrap());
    assert_eq!(key, focusview_file_identity::capture(&source, &actual));
    assert!(old_key.proves_different_file(key.unwrap()));
    assert_eq!(fs::read(saved).unwrap(), b"original");
    assert_eq!(
        fs::read(source).unwrap(),
        b"a replacement with a different length"
    );
}

#[test]
fn cached_file_that_became_a_directory_or_disappeared_is_not_admitted() {
    let f = Fixture::new();
    let source = f.media("candidate.jpg", b"original");
    let cached = fs::read_dir(&f.root)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .metadata()
        .unwrap();
    let saved = f.root.join("retained-original.jpg");
    fs::rename(&source, &saved).unwrap();
    fs::create_dir(&source).unwrap();
    assert!(crate::scan::file_observation(&source, cached.clone(), true).is_err());
    assert!(crate::scan::file_observation(&f.root.join("missing.jpg"), cached, true).is_err());
    assert_eq!(fs::read(saved).unwrap(), b"original");
    assert!(source.is_dir());
}
