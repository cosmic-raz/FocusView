use super::*;

fn command(f: &Fixture, paths: Vec<PathBuf>) -> Command {
    Command::ReconcilePaths {
        root: f.root.clone(),
        paths,
    }
}

#[test]
fn path_refresh_reads_only_requested_sources_and_preserves_unrelated_metadata() {
    let f = Fixture::new();
    let p = f.media("camera.jpg", &photo_header());
    let untouched = f.media("untouched.jpg", &photo_header());
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(
        &s,
        Command::EnrichMetadata(vec![p.clone(), untouched.clone()]),
    );
    run(&s, Command::SetRating(p.clone(), 5));
    run(&s, Command::SetTags(p.clone(), vec!["kept".into()]));
    run(&s, Command::CreateAlbum("Sources".into()));
    let id = run(&s, Command::Query(Query::default())).albums[0].0;
    run(&s, Command::AddToAlbum(id, p.clone()));
    // If a full-root scan leaked into this pass it would exceed the visit budget.
    for i in 0..8 {
        f.media(&format!("unrelated/new{i}.jpg"), b"not selected");
    }
    fs::write(&p, b"changed header").unwrap();
    shutdown(&mut s);
    let mut s = Service::start(
        f.store.clone(),
        policy(),
        Limits {
            visited: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    ready(&s);
    let view = run(&s, command(&f, vec![p.clone(), p.clone()]));
    assert_eq!(s.inspected(), 1);
    assert_eq!(view.total, 2);
    let changed = view.entries.iter().find(|e| e.path == p).unwrap();
    assert_eq!(changed.metadata.state, MetadataState::Unread);
    assert_eq!(changed.rating, 5);
    assert_eq!(changed.tags, ["kept"]);
    assert_eq!(view.albums[0].2, 1);
    assert_eq!(
        view.entries
            .iter()
            .find(|e| e.path == untouched)
            .unwrap()
            .metadata
            .make,
        "Nikon"
    );
    let bytes = fs::read(&f.store).unwrap();
    let generation = view.generation;
    assert_eq!(run(&s, command(&f, vec![p.clone()])).generation, generation);
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
    assert_eq!(fs::read(p).unwrap(), b"changed header");
    shutdown(&mut s);
}

#[test]
fn directory_create_delete_and_rename_refresh_collapse_overlapping_paths() {
    let f = Fixture::new();
    let p = f.media("a/photo.jpg", b"old");
    let keep = f.media("a-other/keep.jpg", b"kept");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(&s, Command::CreateAlbum("Pruned".into()));
    let id = run(&s, Command::Query(Query::default())).albums[0].0;
    run(&s, Command::AddToAlbum(id, p.clone()));
    let before = fs::read(&f.store).unwrap();
    fs::rename(f.root.join("a"), f.root.join("b")).unwrap();
    let q = f.root.join("b/photo.jpg").canonicalize().unwrap();
    let view = run(
        &s,
        command(&f, vec![f.root.join("a"), f.root.join("b"), q.clone()]),
    );
    assert_eq!(s.inspected(), 3); // missing a, b directory, one child; q is collapsed
    assert_eq!(view.total, 2);
    assert!(view.entries.iter().any(|e| e.path == q));
    assert!(view.entries.iter().any(|e| e.path == keep));
    assert_eq!(view.albums[0].2, usize::from(cfg!(windows)));
    if cfg!(windows) {
        let snapshot: Catalog = ron::de::from_bytes(&fs::read(&f.store).unwrap()).unwrap();
        assert_eq!(snapshot.albums[0].paths, std::slice::from_ref(&q));
    }
    assert_ne!(fs::read(&f.store).unwrap(), before);
    fs::remove_file(&q).unwrap();
    fs::remove_dir(f.root.join("b")).unwrap();
    let view = run(&s, command(&f, vec![f.root.join("b"), q]));
    assert_eq!(view.total, 1);
    assert_eq!(view.entries[0].path, keep);
    assert_eq!(view.albums[0].2, 0); // actual deletion still prunes membership
    shutdown(&mut s);
}

#[test]
fn path_batches_refuse_outside_stale_internal_invalid_and_over_budget_work_atomically() {
    let f = Fixture::new();
    let p = f.media("photo.jpg", b"kept");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    for paths in [
        vec![],
        vec![p.clone(); 257],
        vec![f.base.join("media-other/outside.jpg")],
        vec![f.root.join("../outside.jpg")],
        vec![f.root.join(".focusview-work/photo.jpg")],
    ] {
        assert!(!error(&s, command(&f, paths)).is_empty());
        assert_eq!(fs::read(&f.store).unwrap(), before);
    }
    let cancelled = AtomicBool::new(true);
    let catalog = {
        shutdown(&mut s);
        loaded(&f.store)
    };
    assert!(
        crate::scan::reconcile_paths(
            &catalog,
            &f.root,
            vec![p.clone()],
            &policy(),
            Limits::default(),
            &cancelled,
            &AtomicUsize::new(0)
        )
        .is_err()
    );
    assert_eq!(fs::read(&f.store).unwrap(), before);
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RemoveRoot(f.root.clone()));
    let removed = fs::read(&f.store).unwrap();
    assert!(error(&s, command(&f, vec![p])).contains("stale"));
    assert_eq!(fs::read(&f.store).unwrap(), removed);
    shutdown(&mut s);
}

#[test]
fn incomplete_subtree_scan_never_publishes_partial_deletions_or_additions() {
    let f = Fixture::new();
    f.media("nested/old.jpg", b"old");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    shutdown(&mut s);
    let before = fs::read(&f.store).unwrap();
    for i in 0..5 {
        f.media(&format!("nested/new{i}.jpg"), b"new");
    }
    let mut s = Service::start(
        f.store.clone(),
        policy(),
        Limits {
            visited: 2,
            ..Limits::default()
        },
    )
    .unwrap();
    ready(&s);
    assert!(error(&s, command(&f, vec![f.root.join("nested")])).contains("limit"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    shutdown(&mut s);
}

#[test]
fn replaced_non_directory_ancestor_refuses_to_prune_the_previous_snapshot() {
    let f = Fixture::new();
    let p = f.media("nested/photo.jpg", b"kept");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    fs::rename(f.root.join("nested"), f.root.join("preserved")).unwrap();
    fs::write(f.root.join("nested"), b"ordinary file, not a directory").unwrap();
    assert!(error(&s, command(&f, vec![p])).contains("ancestor"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert_eq!(
        fs::read(f.root.join("preserved/photo.jpg")).unwrap(),
        b"kept"
    );
    shutdown(&mut s);
}
