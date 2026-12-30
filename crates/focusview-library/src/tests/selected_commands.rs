use super::*;
#[test]
fn selected_ratings_and_album_are_atomic_preserve_query_order_and_reopen_without_media_writes() {
    let f = Fixture::new();
    let a = f.media("a.png", b"owned a");
    let b = f.media("b.png", b"owned b");
    let c = f.media("c.png", b"owned c");
    let originals = [
        (a.clone(), fs::read(&a).unwrap()),
        (b.clone(), fs::read(&b).unwrap()),
        (c.clone(), fs::read(&c).unwrap()),
    ];
    let mut service = f.service();
    ready(&service);
    run(&service, Command::RebuildRoot(f.root.clone()));
    let view = run(
        &service,
        Command::SetSelectedRatings(vec![a.clone(), b.clone()], 4),
    );
    assert_eq!(
        view.entries
            .iter()
            .filter(|entry| entry.rating == 4)
            .count(),
        2
    );
    assert_eq!(
        view.entries
            .iter()
            .find(|entry| entry.path == c)
            .unwrap()
            .rating,
        0
    );
    let before = fs::read(&f.store).unwrap();
    assert!(
        error(
            &service,
            Command::SetSelectedRatings(vec![a.clone(), f.root.join("missing.png")], 1)
        )
        .contains("no longer indexed")
    );
    assert_eq!(fs::read(&f.store).unwrap(), before);
    let view = run(
        &service,
        Command::CreateSelectedAlbum(
            "  Selected trip  ".into(),
            vec![b.clone(), a.clone(), b.clone()],
        ),
    );
    assert_eq!(view.albums.len(), 1);
    assert_eq!(view.albums[0].1, "Selected trip");
    assert_eq!(view.albums[0].2, 2);
    let before = fs::read(&f.store).unwrap();
    error(
        &service,
        Command::CreateSelectedAlbum(
            "Refused".into(),
            vec![a.clone(), f.root.join("missing.png")],
        ),
    );
    assert_eq!(fs::read(&f.store).unwrap(), before);
    shutdown(&mut service);
    let catalog = loaded(&f.store);
    assert_eq!(catalog.albums[0].paths, [b, a]);
    assert_eq!(
        catalog
            .entries
            .iter()
            .filter(|entry| entry.rating == 4)
            .count(),
        2
    );
    let mut service = f.service();
    let view = ready(&service);
    assert_eq!(view.albums[0].2, 2);
    shutdown(&mut service);
    for (path, bytes) in originals {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}
