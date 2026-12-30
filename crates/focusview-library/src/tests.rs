use super::*;
#[cfg(windows)]
mod identities;
mod incremental;
mod metadata_providers;
#[cfg(windows)]
mod metadata_replacement;
mod places;
mod selected_commands;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
static SERIAL: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    base: PathBuf,
    root: PathBuf,
    store: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!(
            "focusview-library-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let root = base.join("media");
        fs::create_dir_all(&root).unwrap();
        Self {
            store: base.join("state/catalog.ron"),
            base,
            root,
        }
    }
    fn media(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path.canonicalize().unwrap()
    }
    fn service(&self) -> Service {
        Service::start(self.store.clone(), policy(), Limits::default()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        assert!(
            self.base.is_absolute()
                && self.base.parent() == Some(std::env::temp_dir().as_path())
                && self
                    .base
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-library-test-")
        );
        let _ = fs::remove_dir_all(&self.base);
    }
}
fn policy() -> MediaPolicy {
    MediaPolicy {
        extensions: vec![
            "jpg".into(),
            "png".into(),
            "gif".into(),
            "webp".into(),
            "mp4".into(),
            "mp3".into(),
        ],
        video: vec!["mp4".into()],
        audio: vec!["mp3".into()],
    }
}
fn wait(service: &Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(e) = service.poll() {
            return e;
        }
        assert!(Instant::now() < deadline, "Library response timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn library_view_modes_group_folders_and_use_explicit_membership() {
    let fixture = Fixture::new();
    let first = fixture.media("Alpha/z.jpg", b"alpha");
    let second = fixture.media("Beta/a.jpg", b"beta");
    let mut service = fixture.service();
    ready(&service);
    run(&service, Command::RebuildRoot(fixture.root.clone()));
    let paths = |view: View| {
        view.entries
            .into_iter()
            .map(|entry| entry.path)
            .collect::<Vec<_>>()
    };
    let query = |mode| Query {
        view_mode: mode,
        ..Query::default()
    };
    assert_eq!(
        paths(run(&service, Command::Query(query(ViewMode::Timeline)))),
        [second.clone(), first.clone()]
    );
    assert_eq!(
        paths(run(&service, Command::Query(query(ViewMode::Folders)))),
        [first.clone(), second.clone()]
    );
    let favorite = Query {
        favorite_keys: Some(std::sync::Arc::new(
            [path_key(&first)].into_iter().collect(),
        )),
        ..query(ViewMode::Favorites)
    };
    assert_eq!(
        paths(run(&service, Command::Query(favorite))).as_slice(),
        std::slice::from_ref(&first)
    );
    for mode in [ViewMode::Albums, ViewMode::Duplicates, ViewMode::Places] {
        assert_eq!(run(&service, Command::Query(query(mode))).matches, 0);
    }
    let album = run(
        &service,
        Command::CreateSelectedAlbum("Owned".into(), vec![second.clone()]),
    )
    .albums[0]
        .0;
    assert_eq!(
        paths(run(
            &service,
            Command::Query(Query {
                album: Some(album),
                ..query(ViewMode::Albums)
            })
        ))
        .as_slice(),
        std::slice::from_ref(&second)
    );
    shutdown(&mut service);
    assert_eq!(fs::read(first).unwrap(), b"alpha");
    assert_eq!(fs::read(second).unwrap(), b"beta");
}

#[test]
fn date_size_filters_and_paging_reach_every_match_without_mutating_catalog() {
    let f = Fixture::new();
    f.media("source.jpg", b"abc");
    let mut s = Service::start(f.store.clone(), policy(), Limits::default()).unwrap();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    shutdown(&mut s);
    let (_, mut catalog) = Store::open(f.store.clone(), Limits::default()).unwrap();
    let prototype = catalog.entries[0].clone();
    catalog.entries = (0..1207)
        .map(|i| {
            let mut e = prototype.clone();
            e.path = f.root.join(format!("photo{i}.jpg"));
            e.bytes = i + 1;
            e.modified_ms = 1000 + i * 1000;
            e
        })
        .collect();
    let cancel = AtomicBool::new(false);
    let mut names = Vec::new();
    for page in 0..3 {
        let view = Query {
            offset: page * PAGE_SIZE,
            ..Default::default()
        }
        .run(&catalog, &cancel)
        .unwrap();
        assert_eq!(view.matches, 1207);
        assert_eq!(view.offset, page * PAGE_SIZE);
        names.extend(view.entries.iter().map(Entry::name));
    }
    assert_eq!(names.len(), 1207);
    assert_eq!(names[0], "photo0.jpg");
    assert_eq!(names[1206], "photo1206.jpg");
    assert_eq!(
        names.iter().collect::<std::collections::HashSet<_>>().len(),
        1207
    );
    let view = Query {
        offset: usize::MAX,
        ..Default::default()
    }
    .run(&catalog, &cancel)
    .unwrap();
    assert_eq!(view.offset, 1000);
    assert_eq!(view.entries.len(), 207);
    // Explicit UTC capture overrides modified time for date filtering.
    catalog.entries[1].metadata.captured = Some(CaptureDate {
        local: "1970-01-01 00:05:00".into(),
        offset_minutes: Some(0),
        utc_ms: Some(300_000),
    });
    let query = Query {
        dates: Some(UtcDateRange {
            from_ms: 300_000,
            exclusive_end_ms: 302_000,
        }),
        ..Default::default()
    };
    let view = query.run(&catalog, &cancel).unwrap();
    assert_eq!(
        view.entries.iter().map(Entry::name).collect::<Vec<_>>(),
        ["photo1.jpg", "photo299.jpg", "photo300.jpg"]
    );
    let view = Query {
        minimum_bytes: Some(300),
        maximum_bytes: Some(300),
        ..query.clone()
    }
    .run(&catalog, &cancel)
    .unwrap();
    assert_eq!(view.matches, 1);
    assert_eq!(view.entries[0].name(), "photo299.jpg");
    assert!(
        Query {
            minimum_bytes: Some(2),
            maximum_bytes: Some(1),
            ..Default::default()
        }
        .run(&catalog, &cancel)
        .is_err()
    );
    let none = Query {
        text: "no-such-name".into(),
        offset: 1000,
        ..Default::default()
    }
    .run(&catalog, &cancel)
    .unwrap();
    assert_eq!((none.matches, none.offset, none.entries.len()), (0, 0, 0));
}

#[test]
fn exact_duplicates_hash_only_size_candidates_preserve_sources_and_catalog_and_invalidate_on_refresh()
 {
    let f = Fixture::new();
    let a = f.media("a.jpg", b"abc");
    let b = f.media("b.jpg", b"abc");
    let different = f.media("different.jpg", b"xyz");
    let unique = f.media("unique.jpg", b"longer");
    f.media("zero.jpg", b"");
    let mut s = Service::start(f.store.clone(), policy(), Limits::default()).unwrap();
    ready(&s);
    let before = run(&s, Command::RebuildRoot(f.root.clone()));
    let bytes = fs::read(&f.store).unwrap();
    // An inaccessible unique-size file must not be opened by the hash pass.
    fs::remove_file(unique).unwrap();
    let view = run(
        &s,
        Command::FindDuplicates(Query::default(), DuplicateOptions { max_bytes: 9 }),
    );
    assert_eq!(view.generation, before.generation);
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
    let summary = view.duplicates.unwrap();
    assert_eq!(
        (
            summary.candidates,
            summary.hashed,
            summary.skipped,
            summary.bytes_read
        ),
        (3, 3, 0, 9)
    );
    assert_eq!(
        (summary.groups, summary.matching_files, view.matches),
        (1, 2, 2)
    );
    for label in view.duplicate_labels.values() {
        assert_eq!(
            label,
            "2 exact · SHA256 BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
    }
    let rated = run(&s, Command::SetRating(a.clone(), 4));
    assert!(rated.duplicates.is_some());
    assert_eq!(rated.matches, 2);
    assert_eq!(fs::read(&a).unwrap(), b"abc");
    assert_eq!(fs::read(&b).unwrap(), b"abc");
    assert_eq!(fs::read(&different).unwrap(), b"xyz");
    let refreshed = run(&s, Command::RebuildRoot(f.root.clone()));
    assert!(refreshed.duplicates.is_none());
    assert!(!refreshed.duplicates_only);
    assert_eq!(refreshed.matches, 4);
    shutdown(&mut s);
}

#[test]
fn duplicate_budget_refuses_before_reads_and_changed_candidates_are_skipped() {
    let f = Fixture::new();
    let a = f.media("a.jpg", b"abc");
    f.media("b.jpg", b"abc");
    let mut s = Service::start(f.store.clone(), policy(), Limits::default()).unwrap();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    let message = error(
        &s,
        Command::FindDuplicates(Query::default(), DuplicateOptions { max_bytes: 5 }),
    );
    assert!(message.contains("6 bytes"));
    assert_eq!(s.inspected(), 0);
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert!(
        error(
            &s,
            Command::FindDuplicates(Query::default(), DuplicateOptions { max_bytes: 0 })
        )
        .contains("budget")
    );
    fs::write(&a, b"xyz").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&a)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1234)))
        .unwrap();
    let view = run(
        &s,
        Command::FindDuplicates(Query::default(), DuplicateOptions { max_bytes: 6 }),
    );
    let summary = view.duplicates.unwrap();
    assert_eq!(
        (
            summary.groups,
            summary.hashed,
            summary.skipped,
            summary.bytes_read
        ),
        (0, 1, 1, 3)
    );
    assert_eq!(view.matches, 0);
    assert_eq!(fs::read(&f.store).unwrap(), before);
    // A rejected query must not poison subsequent successful mutations.
    assert!(
        error(
            &s,
            Command::Query(Query {
                text: "x".repeat(257),
                ..Default::default()
            })
        )
        .contains("256")
    );
    let after = run(&s, Command::SetRating(a, 4));
    assert_eq!(after.generation, 2);
    shutdown(&mut s);
}

fn ready(service: &Service) -> View {
    match wait(service) {
        Event::Ready(v) => v,
        Event::PhotoPaths { .. } | Event::PhotoStamps { .. } => {
            panic!("Expected a library view, not a photo selection")
        }
        Event::Error { message, .. } => panic!("Unexpected library error: {message}"),
    }
}
#[test]
fn saved_photo_selection_reaches_beyond_pages_preserves_queries_and_never_rescans_sources() {
    let f = Fixture::new();
    for i in 0..1005 {
        f.media(
            &format!("photo-{i:04}.png"),
            b"disposable selection fixture",
        );
    }
    let motion = f.media("motion.gif", b"disposable animation fixture");
    let video = f.media("video.mp4", b"disposable video fixture");
    let mut s = f.service();
    ready(&s);
    let indexed = run(&s, Command::RebuildRoot(f.root.clone()));
    assert_eq!(indexed.total, 1007);
    assert_eq!(indexed.entries.len(), 500);
    let before = fs::read(&f.store).unwrap();
    let query = Query {
        text: "no such literal media name".into(),
        ..Default::default()
    };
    assert_eq!(run(&s, Command::Query(query.clone())).matches, 0);
    let last = fs::canonicalize(f.root.join("photo-1004.png")).unwrap();
    fs::remove_file(&last).unwrap();
    s.submit(Command::PhotoPaths(1000)).unwrap();
    match wait(&s) {
        Event::PhotoPaths { generation, paths } => {
            assert_eq!(generation, indexed.generation);
            assert_eq!(paths.len(), 1000);
            assert!(!paths.contains(&video));
        }
        _ => panic!("expected frozen selection"),
    }
    s.submit(Command::PhotoPaths(2000)).unwrap();
    match wait(&s) {
        Event::PhotoPaths { paths, .. } => {
            assert_eq!(paths.len(), 1006);
            assert!(paths.contains(&motion));
            assert!(
                paths.contains(&last),
                "selection reads saved snapshot; consumers revalidate source identities"
            );
        }
        _ => panic!("expected full photo selection"),
    }
    assert_eq!(
        run(&s, Command::Query(query)).matches,
        0,
        "selection must not replace the active query"
    );
    assert!(error(&s, Command::PhotoPaths(2001)).contains("2000"));
    assert_eq!(
        fs::read(&f.store).unwrap(),
        before,
        "selection never publishes a catalog"
    );
    shutdown(&mut s);
}
fn run(service: &Service, command: Command) -> View {
    service.submit(command).unwrap();
    ready(service)
}
#[test]
fn frozen_photo_identities_cover_whole_catalog_and_preserve_filters_precision_and_bytes() {
    let f = Fixture::new();
    for i in 0..2137 {
        f.media(
            &format!("photo-{i:04}.png"),
            b"disposable typed snapshot fixture",
        );
    }
    let motion = f.media("motion.gif", b"animation");
    let video = f.media("video.mp4", b"video");
    let chosen = fs::canonicalize(f.root.join("photo-2051.png")).unwrap();
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let view = run(&s, Command::SetRating(chosen.clone(), 4));
    let before = fs::read(&f.store).unwrap();
    let expected = fs::metadata(&chosen).unwrap();
    let modified = expected
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap();
    fs::remove_file(&chosen).unwrap();
    s.submit(Command::PhotoStamps(None)).unwrap();
    match wait(&s) {
        Event::PhotoStamps { generation, stamps } => {
            assert_eq!(generation, view.generation);
            assert_eq!(stamps.len(), 2138);
            assert!(stamps.iter().any(|s| s.path == motion));
            assert!(!stamps.iter().any(|s| s.path == video));
            let stamp = stamps.iter().find(|s| s.path == chosen).unwrap();
            assert_eq!(stamp.bytes, expected.len());
            assert_eq!(stamp.modified_ms, modified.as_millis() as u64);
            assert_eq!(stamp.modified_subsec_ns, modified.subsec_nanos());
        }
        _ => panic!("Expected whole metadata snapshot"),
    }
    let query = Query {
        text: "literal text intentionally ignored".into(),
        minimum_rating: 4,
        offset: 500,
        media: MediaFilter::Photos,
        ..Default::default()
    };
    s.submit(Command::PhotoStamps(Some(query.clone()))).unwrap();
    match wait(&s) {
        Event::PhotoStamps { stamps, .. } => assert_eq!(
            stamps.iter().map(|s| s.path.clone()).collect::<Vec<_>>(),
            vec![chosen]
        ),
        _ => panic!("Expected filtered metadata snapshot"),
    }
    s.submit(Command::PhotoStamps(Some(Query {
        media: MediaFilter::Videos,
        ..query
    })))
    .unwrap();
    assert!(matches!(wait(&s),Event::PhotoStamps{stamps,..}if stamps.is_empty()));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    shutdown(&mut s);
}
fn error(service: &Service, command: Command) -> String {
    service.submit(command).unwrap();
    match wait(service) {
        Event::Error { message, .. } => message,
        Event::Ready(_) | Event::PhotoPaths { .. } | Event::PhotoStamps { .. } => {
            panic!("Expected refusal")
        }
    }
}
fn shutdown(service: &mut Service) {
    service.begin_shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !service.finish() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn loaded(path: &Path) -> Catalog {
    let (_store, catalog) = Store::open(path.to_owned(), Limits::default()).unwrap();
    catalog
}

fn photo_header() -> Vec<u8> {
    // Minimal classic TIFF header with camera make, dimensions and GPS pointer
    // intentionally outside the buffer. Header facts only, no decoded pixels.
    let mut b = b"II*\0\x08\0\0\0\x03\0".to_vec();
    for (tag, form, count, value) in [
        (0x100u16, 4u16, 1u32, 1600u32),
        (0x101, 4, 1, 1000),
        (0x10f, 2, 6, 50),
    ] {
        b.extend(tag.to_le_bytes());
        b.extend(form.to_le_bytes());
        b.extend(count.to_le_bytes());
        b.extend(value.to_le_bytes());
    }
    b.extend([0; 4]);
    b.extend(b"Nikon\0");
    b
}
#[test]
fn enrichment_is_searchable_persistent_and_refresh_invalidates_only_changed_metadata() {
    let f = Fixture::new();
    let bytes = photo_header();
    let p = f.media("camera.jpg", &bytes);
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(&s, Command::SetRating(p.clone(), 4));
    run(&s, Command::SetTags(p.clone(), vec!["kept".into()]));
    run(&s, Command::CreateAlbum("Watch checks".into()));
    let id = run(&s, Command::Query(Query::default())).albums[0].0;
    run(&s, Command::AddToAlbum(id, p.clone()));
    let v = run(&s, Command::EnrichMetadata(vec![p.clone()]));
    assert_eq!(v.entries[0].metadata.make, "Nikon");
    assert_eq!(v.entries[0].metadata.width, Some(1600));
    let q = Query {
        text: "NIKON".into(),
        ..Query::default()
    };
    assert_eq!(run(&s, Command::Query(q.clone())).matches, 1);
    let generation = run(&s, Command::ReconcileRoot(f.root.clone())).generation;
    assert_eq!(
        run(&s, Command::ReconcileRoot(f.root.clone())).generation,
        generation
    );
    shutdown(&mut s);
    let c = loaded(&f.store);
    assert_eq!(c.entries[0].metadata.make, "Nikon");
    assert_eq!(fs::read(&p).unwrap(), bytes);
    let mut s = f.service();
    ready(&s);
    fs::write(&p, b"changed photo header").unwrap();
    let v = run(&s, Command::ReconcileRoot(f.root.clone()));
    assert_eq!(v.entries[0].metadata.state, MetadataState::Unread);
    assert_eq!(v.entries[0].rating, 4);
    assert_eq!(v.entries[0].tags, ["kept"]);
    assert_eq!(v.albums[0].2, 1);
    assert_eq!(run(&s, Command::Query(q)).matches, 0);
    shutdown(&mut s);
}
#[test]
fn stale_or_inaccessible_metadata_batch_preserves_previous_catalog_bytes() {
    let f = Fixture::new();
    let p = f.media("camera.jpg", &photo_header());
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    fs::write(&p, b"changed while old metadata job was pending").unwrap();
    assert!(error(&s, Command::EnrichMetadata(vec![p.clone()])).contains("Source changed"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert!(error(&s, Command::EnrichMetadata(vec![p; 129])).contains("128"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    shutdown(&mut s);
}
#[test]
fn removed_root_cannot_be_resurrected_by_stale_watch_command() {
    let f = Fixture::new();
    f.media("photo.jpg", b"media");
    let mut s = f.service();
    ready(&s);
    let root = run(&s, Command::RebuildRoot(f.root.clone())).roots[0].clone();
    run(&s, Command::RemoveRoot(root.clone()));
    let bytes = fs::read(&f.store).unwrap();
    assert!(error(&s, Command::ReconcileRoot(root)).contains("removed"));
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
    shutdown(&mut s);
}
#[test]
fn version_one_catalog_opens_without_rewrite_and_upgrades_only_on_successful_mutation() {
    let f = Fixture::new();
    let p = f.media("old.jpg", b"old");
    let root = f.root.canonicalize().unwrap();
    let text = format!(
        "(application:\"focusview-rust-library\",schema:1,generation:9,roots:[{}],entries:[(path:{},root:{},bytes:3,modified_ms:0,rating:4,tags:[\"old\"],kind:Photo)],albums:[])",
        ron::ser::to_string(&root).unwrap(),
        ron::ser::to_string(&p).unwrap(),
        ron::ser::to_string(&root).unwrap()
    );
    fs::create_dir_all(f.store.parent().unwrap()).unwrap();
    fs::write(&f.store, &text).unwrap();
    let mut s = f.service();
    let v = ready(&s);
    assert_eq!(v.entries[0].metadata.state, MetadataState::Unread);
    assert_eq!(v.entries[0].rating, 4);
    assert_eq!(fs::read_to_string(&f.store).unwrap(), text);
    run(&s, Command::SetTags(p, vec!["upgraded".into()]));
    shutdown(&mut s);
    assert_eq!(loaded(&f.store).schema, 2);
    assert_eq!(loaded(&f.store).entries[0].rating, 4);
}
#[test]
fn metadata_cancellation_and_text_limits_preserve_the_old_snapshot() {
    let f = Fixture::new();
    let p = f.media("camera.jpg", &photo_header());
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    shutdown(&mut s);
    let c = loaded(&f.store);
    let before = fs::read(&f.store).unwrap();
    assert!(
        crate::enrichment::enrich(
            &c,
            vec![p],
            Limits::default(),
            &AtomicBool::new(true),
            &AtomicUsize::new(0),
            &focusview_metadata::HeaderReader
        )
        .is_err()
    );
    let mut bad = c.clone();
    bad.entries[0].metadata.make = "x".repeat(257);
    assert!(bad.validate(Limits::default()).is_err());
    assert_eq!(fs::read(&f.store).unwrap(), before);
}

#[test]
fn capture_sort_uses_explicit_utc_and_unknown_zone_falls_back_to_file_time() {
    let f = Fixture::new();
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        f.media(name, b"fixture");
    }
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    shutdown(&mut s);
    let mut c = loaded(&f.store);
    for (e, created, modified) in c
        .entries
        .iter_mut()
        .zip([2000, 1000, 3000])
        .zip([9000, 1000, 500])
        .map(|((e, a), b)| (e, a, b))
    {
        e.created_ms = created;
        e.modified_ms = modified;
    }
    c.entries[0].metadata.state = MetadataState::Read;
    c.entries[0].metadata.captured = Some(CaptureDate {
        local: "1970-01-01 00:00:00".into(),
        offset_minutes: Some(0),
        utc_ms: Some(0),
    });
    c.entries[2].metadata.state = MetadataState::Read;
    c.entries[2].metadata.captured = Some(CaptureDate {
        local: "2030-01-01 00:00:00".into(),
        offset_minutes: None,
        utc_ms: None,
    });
    c.validate(Limits::default()).unwrap();
    let names = |sort, descending| {
        Query {
            sort,
            descending,
            ..Query::default()
        }
        .run(&c, &AtomicBool::new(false))
        .unwrap()
        .entries
        .iter()
        .map(Entry::name)
        .collect::<Vec<_>>()
    };
    assert_eq!(
        names(SortField::Captured, false),
        ["a.jpg", "c.jpg", "b.jpg"]
    );
    assert_eq!(
        names(SortField::Captured, true),
        ["b.jpg", "c.jpg", "a.jpg"]
    );
    assert_eq!(
        names(SortField::Created, false),
        ["b.jpg", "a.jpg", "c.jpg"]
    );
}

#[test]
fn optional_load_does_not_scan_or_create_catalog_until_mutation() {
    let f = Fixture::new();
    let image = f.media("nested/photo2.jpg", b"immutable photo");
    assert!(!f.store.exists());
    let mut s = f.service();
    assert_eq!(ready(&s).total, 0);
    assert!(!f.store.exists());
    let view = run(&s, Command::RebuildRoot(f.root.clone()));
    assert_eq!(view.total, 1);
    assert_eq!(view.entries[0].path, image);
    shutdown(&mut s);
    let mut restored = f.service();
    assert_eq!(ready(&restored).total, 1);
    shutdown(&mut restored);
    assert_eq!(fs::read(image).unwrap(), b"immutable photo");
}
#[test]
fn recursive_recognition_excludes_notes_internal_exports_and_internal_folders() {
    let f = Fixture::new();
    f.media("photo10.jpg", b"a");
    f.media("nested/photo2.PNG", b"bb");
    f.media("clip.MP4", b"ccc");
    f.media("motion.gif", b"d");
    f.media("notes.txt", b"ignore");
    f.media(".focusview-export.png", b"ignore");
    f.media(".focusview-staging/hidden.jpg", b"ignore");
    let mut s = f.service();
    ready(&s);
    let v = run(&s, Command::RebuildRoot(f.root.clone()));
    assert_eq!(v.total, 4);
    assert_eq!(
        v.entries
            .iter()
            .filter(|e| e.kind == MediaKind::Video)
            .count(),
        1
    );
    assert_eq!(
        v.entries
            .iter()
            .filter(|e| e.kind == MediaKind::Motion)
            .count(),
        1
    );
    shutdown(&mut s);
}
#[test]
fn ratings_tags_and_albums_survive_rebuild_and_restart() {
    let f = Fixture::new();
    let a = f.media("nested/a.jpg", b"one");
    let b = f.media("b.png", b"two");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(&s, Command::SetRating(a.clone(), 5));
    run(
        &s,
        Command::SetTags(
            a.clone(),
            vec![" Holiday ".into(), "holiday".into(), "Family".into()],
        ),
    );
    let album = run(&s, Command::CreateAlbum("Trip".into())).albums[0].0;
    run(&s, Command::AddToAlbum(album, a.clone()));
    run(&s, Command::AddToAlbum(album, a.clone()));
    run(&s, Command::AddToAlbum(album, b.clone()));
    fs::remove_file(&b).unwrap();
    f.media("new.png", b"new");
    run(&s, Command::RebuildRoot(f.root.clone()));
    shutdown(&mut s);
    let mut s = f.service();
    let v = ready(&s);
    let e = v.entries.iter().find(|e| e.path == a).unwrap();
    assert_eq!(e.rating, 5);
    assert_eq!(e.tags, vec!["Holiday", "Family"]);
    assert_eq!(v.albums[0].2, 1);
    let v = run(
        &s,
        Command::Query(Query {
            album: Some(album),
            ..Query::default()
        }),
    );
    assert_eq!(v.matches, 1);
    assert_eq!(v.entries[0].path, a);
    shutdown(&mut s);
}
#[test]
fn remove_root_prunes_references_and_never_touches_media() {
    let f = Fixture::new();
    let a = f.media("a.jpg", b"source a");
    let b = f.media("nested/b.png", b"source b");
    let mut s = f.service();
    ready(&s);
    let root = run(&s, Command::RebuildRoot(f.root.clone())).roots[0].clone();
    let id = run(&s, Command::CreateAlbum("Keep album".into())).albums[0].0;
    run(&s, Command::AddToAlbum(id, a.clone()));
    let v = run(&s, Command::RemoveRoot(root));
    assert!(v.roots.is_empty());
    assert_eq!(v.total, 0);
    assert_eq!(v.albums[0].2, 0);
    shutdown(&mut s);
    assert_eq!(fs::read(a).unwrap(), b"source a");
    assert_eq!(fs::read(b).unwrap(), b"source b");
    assert_eq!(loaded(&f.store).entries.len(), 0);
}
#[test]
fn overlap_refusal_is_transactional_and_path_segments_are_distinct() {
    let f = Fixture::new();
    f.media("nested/a.png", b"a");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    assert!(error(&s, Command::RebuildRoot(f.root.join("nested"))).contains("overlap"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert!(error(&s, Command::RebuildRoot(f.base.clone())).contains("overlap"));
    let sibling = f.base.join("media2");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("b.jpg"), b"b").unwrap();
    assert_eq!(run(&s, Command::RebuildRoot(sibling)).total, 2);
    shutdown(&mut s);
}
#[test]
fn corrupt_and_unknown_catalogs_are_preserved_instead_of_replaced() {
    let f = Fixture::new();
    fs::create_dir_all(f.store.parent().unwrap()).unwrap();
    for bytes in [
        b"garbage, not a catalog".to_vec(),
        ron::ser::to_string(&Catalog {
            schema: 999,
            ..Catalog::default()
        })
        .unwrap()
        .into_bytes(),
    ] {
        fs::write(&f.store, &bytes).unwrap();
        assert!(Store::open(f.store.clone(), Limits::default()).is_err());
        assert_eq!(fs::read(&f.store).unwrap(), bytes);
    }
}
#[test]
fn single_writer_lease_is_released_on_deactivation() {
    let f = Fixture::new();
    let mut s = f.service();
    ready(&s);
    assert!(Store::open(f.store.clone(), Limits::default()).is_err());
    shutdown(&mut s);
    assert!(Store::open(f.store.clone(), Limits::default()).is_ok());
}
#[test]
fn external_catalog_change_refuses_publication_and_cleans_staging() {
    let f = Fixture::new();
    let (mut store, mut catalog) = Store::open(f.store.clone(), Limits::default()).unwrap();
    store.commit(&catalog, &AtomicBool::new(false)).unwrap();
    fs::write(&f.store, b"externally changed").unwrap();
    catalog.generation = 1;
    assert!(
        store
            .commit(&catalog, &AtomicBool::new(false))
            .unwrap_err()
            .contains("changed outside")
    );
    assert_eq!(fs::read(&f.store).unwrap(), b"externally changed");
    assert!(!fs::read_dir(f.store.parent().unwrap()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".focusview-library-")
    }));
}
#[test]
fn cancelled_commit_preserves_previous_file() {
    let f = Fixture::new();
    let (mut store, mut c) = Store::open(f.store.clone(), Limits::default()).unwrap();
    store.commit(&c, &AtomicBool::new(false)).unwrap();
    let before = fs::read(&f.store).unwrap();
    c.generation = 9;
    assert!(store.commit(&c, &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(&f.store).unwrap(), before);
}
#[test]
fn active_scan_cancel_keeps_previous_snapshot_bytes_and_acknowledges_shutdown() {
    let f = Fixture::new();
    f.media("initial.jpg", b"old");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    for i in 0..2500 {
        f.media(&format!("bulk/image{i}.jpg"), b"new");
    }
    s.submit(Command::RebuildRoot(f.root.clone())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.inspected() == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        s.inspected() < 2501,
        "Scan finished before active cancellation"
    );
    s.cancel();
    match wait(&s) {
        Event::Error { message, .. } => assert!(message.contains("Cancelled")),
        Event::Ready(_) | Event::PhotoPaths { .. } | Event::PhotoStamps { .. } => {
            panic!("Cancelled scan published")
        }
    };
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert_eq!(run(&s, Command::Query(Query::default())).total, 1);
    shutdown(&mut s);
}
#[test]
fn bounded_worker_refuses_additional_commands_until_response_consumed() {
    let f = Fixture::new();
    let mut s = f.service();
    assert!(s.submit(Command::Query(Query::default())).is_err());
    ready(&s);
    s.submit(Command::Query(Query::default())).unwrap();
    assert!(s.submit(Command::CreateAlbum("overflow".into())).is_err());
    ready(&s);
    shutdown(&mut s);
}
#[test]
fn item_visit_and_depth_limits_fail_without_partial_snapshot() {
    let f = Fixture::new();
    f.media("one.jpg", b"1");
    f.media("nested/two.jpg", b"2");
    let c = Catalog::default();
    for limits in [
        Limits {
            items: 1,
            ..Limits::default()
        },
        Limits {
            visited: 1,
            ..Limits::default()
        },
        Limits {
            depth: 0,
            ..Limits::default()
        },
        Limits {
            text_bytes: 1,
            ..Limits::default()
        },
    ] {
        assert!(
            crate::scan::rebuild(
                &c,
                &f.root,
                &policy(),
                limits,
                &AtomicBool::new(false),
                &AtomicUsize::new(0)
            )
            .is_err()
        );
        assert!(c.entries.is_empty());
        assert!(!f.store.exists());
    }
}
#[test]
fn query_filters_rating_kind_tags_root_and_natural_order_with_bounded_results() {
    let f = Fixture::new();
    let root = f.root.canonicalize().unwrap();
    let mut c = Catalog {
        roots: vec![root.clone()],
        ..Catalog::default()
    };
    for i in (1..=600).rev() {
        c.entries.push(Entry {
            path: root.join(format!("image{i}.jpg")),
            root: root.clone(),
            bytes: i,
            modified_ms: i,
            modified_subsec_ns: 0,
            created_ms: i,
            metadata: Default::default(),
            identity: None,
            rating: if i % 2 == 0 { 5 } else { 0 },
            tags: vec!["Family holiday".into()],
            kind: MediaKind::Photo,
        });
    }
    let v = Query::default().run(&c, &AtomicBool::new(false)).unwrap();
    assert!(Query::default().run(&c, &AtomicBool::new(true)).is_err());
    assert_eq!(v.matches, 600);
    assert_eq!(v.entries.len(), 500);
    assert_eq!(v.entries[1].name(), "image2.jpg");
    assert_eq!(v.entries[9].name(), "image10.jpg");
    let q = Query {
        text: "FAMILY HOLIDAY".into(),
        minimum_rating: 4,
        media: MediaFilter::Photos,
        root: Some(root),
        sort: SortField::Size,
        descending: true,
        ..Query::default()
    };
    let v = q.run(&c, &AtomicBool::new(false)).unwrap();
    assert_eq!(v.matches, 300);
    assert_eq!(v.entries[0].bytes, 600);
    assert_eq!(
        Query {
            media: MediaFilter::Videos,
            ..q.clone()
        }
        .run(&c, &AtomicBool::new(false))
        .unwrap()
        .matches,
        0
    );
    assert_eq!(
        Query {
            text: "holiday family".into(),
            ..q
        }
        .run(&c, &AtomicBool::new(false))
        .unwrap()
        .matches,
        0
    );
}
#[test]
fn missing_or_unreadable_root_does_not_replace_existing_catalog() {
    let f = Fixture::new();
    f.media("a.jpg", b"a");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    error(&s, Command::RebuildRoot(f.base.join("absent")));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    assert_eq!(run(&s, Command::Query(Query::default())).total, 1);
    shutdown(&mut s);
}
#[test]
fn invalid_metadata_is_rejected_and_album_identifiers_are_not_reused() {
    let f = Fixture::new();
    let path = f.media("a.jpg", b"a");
    let mut s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    error(&s, Command::SetTags(path, vec!["x".repeat(65)]));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    error(&s, Command::CreateAlbum("  ".into()));
    let first = run(&s, Command::CreateAlbum("first".into())).albums[0].0;
    run(&s, Command::RemoveAlbum(first));
    let second = run(&s, Command::CreateAlbum("second".into())).albums[0].0;
    assert!(second > first);
    shutdown(&mut s);
}
#[test]
fn text_and_serialized_size_budgets_preserve_catalog() {
    let f = Fixture::new();
    let (mut store, mut c) = Store::open(
        f.store.clone(),
        Limits {
            catalog_bytes: 200,
            ..Limits::default()
        },
    )
    .unwrap();
    store.commit(&c, &AtomicBool::new(false)).unwrap();
    let before = fs::read(&f.store).unwrap();
    c.albums.push(Album {
        id: 1,
        name: "x".repeat(128),
        paths: vec![],
    });
    assert!(store.commit(&c, &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(&f.store).unwrap(), before);
}

fn native_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("artifacts/m6-library-20261025")
}

#[test]
#[ignore = "explicit native UI persistence readback; requires the disposable M6 catalog after deactivation"]
fn verify_native_library_metadata_readback() {
    let root = native_root();
    let catalog = loaded(&root.join("state/catalog.ron"));
    assert_eq!(catalog.roots.len(), 1);
    assert_eq!(catalog.entries.len(), 5);
    let path = root.join("media/image2.png").canonicalize().unwrap();
    let entry = catalog.entries.iter().find(|e| e.path == path).unwrap();
    assert_eq!(entry.rating, 4);
    assert_eq!(entry.tags, ["family", "verified"]);
    assert!(catalog.entries.iter().any(|e| e.name() == "03-café.png"));
    assert!(
        !catalog
            .entries
            .iter()
            .any(|e| e.name().contains("escaped") || e.name().contains("private"))
    );
    let album = catalog
        .albums
        .iter()
        .find(|a| a.name == "Native checks")
        .unwrap();
    assert_eq!(album.paths, vec![path.clone()]);
    let query = Query {
        text: "VERIFIED".into(),
        minimum_rating: 4,
        album: Some(album.id),
        ..Query::default()
    };
    let view = query.run(&catalog, &AtomicBool::new(false)).unwrap();
    assert_eq!(view.matches, 1);
    assert_eq!(view.entries[0].path, path);
    println!(
        "NATIVE_LIBRARY_READBACK=5 sources; Unicode; rating 4; exact tags; one album member; filtered match; generation {}",
        catalog.generation
    );
}

#[test]
#[ignore = "explicit native root-removal readback; never deletes media, requires the post-removal disposable M6 catalog"]
fn verify_native_library_removal_readback() {
    let root = native_root();
    let catalog = loaded(&root.join("state/catalog.ron"));
    assert!(catalog.roots.is_empty());
    assert!(catalog.entries.is_empty());
    assert!(catalog.albums.iter().all(|a| a.paths.is_empty()));
    for name in [
        "media/image2.png",
        "media/image10.png",
        "media/nested/03-café.png",
        "media/nested/motion.gif",
        "media/movie.mp4",
        "outside/escaped.png",
    ] {
        assert!(root.join(name).is_file(), "Source missing: {name}");
    }
    println!(
        "NATIVE_LIBRARY_REMOVAL=empty roots/items and pruned albums; all source files remain; generation {}",
        catalog.generation
    );
}

#[test]
#[ignore = "explicit M6 watched/metadata native checkpoint; requires deactivated isolated catalog and optional original-stage environment"]
fn verify_native_watched_metadata_checkpoint() {
    let root = native_root().with_file_name("m6-watch-metadata-20261026");
    let c = loaded(&root.join("state/catalog.ron"));
    let original = std::env::var_os("FOCUSVIEW_M6_ORIGINAL_CHECKPOINT").is_some();
    assert_eq!(c.schema, 2);
    assert_eq!(c.roots.len(), 1);
    assert_eq!(c.entries.len(), if original { 3 } else { 4 });
    let item = c
        .entries
        .iter()
        .find(|e| e.name() == "camera-café.jpg")
        .unwrap();
    assert_eq!(item.rating, 4);
    assert_eq!(item.tags, ["family", "verified"]);
    assert_eq!(item.metadata.state, MetadataState::Read);
    assert_eq!(item.metadata.make, if original { "Nikon" } else { "Canon" });
    assert_eq!(item.metadata.model, if original { "Z8" } else { "R5" });
    assert_eq!(
        (item.metadata.width, item.metadata.height),
        if original {
            (Some(1600), Some(1000))
        } else {
            (Some(1200), Some(800))
        }
    );
    let date = item.metadata.captured.as_ref().unwrap();
    assert_eq!(date.local, "2026-08-20 06:30:00");
    assert_eq!(date.offset_minutes, if original { Some(360) } else { None });
    assert_eq!(
        date.utc_ms,
        if original { Some(1787185800000) } else { None }
    );
    let v = Query {
        text: format!("{} {}", item.metadata.make, item.metadata.model),
        ..Query::default()
    }
    .run(&c, &AtomicBool::new(false))
    .unwrap();
    assert_eq!(v.matches, 1);
    println!(
        "NATIVE_WATCH_METADATA={} entries; {} {}; {}x{}; offset {:?}; UTC {:?}; rating/tags retained; generation {}",
        c.entries.len(),
        item.metadata.make,
        item.metadata.model,
        item.metadata.width.unwrap(),
        item.metadata.height.unwrap(),
        date.offset_minutes,
        date.utc_ms,
        c.generation
    );
}

#[test]
fn m9_audio_catalog_is_first_class_but_excluded_from_photo_consumers() {
    let f = Fixture::new();
    let photo = f.media("photo.jpg", b"photo");
    let video = f.media("movie.mp4", b"video");
    let audio = f.media("track.MP3", b"audio");
    let mut service = f.service();
    ready(&service);
    let view = run(&service, Command::RebuildRoot(f.root.clone()));
    assert_eq!(view.matches, 3);
    assert!(
        view.entries
            .iter()
            .any(|e| e.path == audio && e.kind == MediaKind::Audio)
    );
    for (media, expected) in [
        (MediaFilter::Photos, &photo),
        (MediaFilter::Videos, &video),
        (MediaFilter::Audio, &audio),
    ] {
        let result = run(
            &service,
            Command::Query(Query {
                media,
                ..Default::default()
            }),
        );
        assert_eq!(result.matches, 1);
        assert_eq!(&result.entries[0].path, expected);
    }
    service.submit(Command::PhotoPaths(10)).unwrap();
    assert!(
        matches!(wait(&service), Event::PhotoPaths { paths, .. } if paths == vec![photo.clone()])
    );
    service.submit(Command::PhotoStamps(None)).unwrap();
    assert!(
        matches!(wait(&service), Event::PhotoStamps { stamps, .. } if stamps.len() == 1 && stamps[0].path == photo)
    );
    assert!(
        error(&service, Command::EnrichMetadata(vec![audio.clone()]))
            .contains("not available for audio")
    );
    run(&service, Command::SetPlaces(true));
    assert!(
        error(&service, Command::EnrichPlaces(vec![audio.clone()]))
            .contains("not available for audio")
    );
    shutdown(&mut service);
    let catalog = loaded(&f.store);
    assert!(
        catalog
            .entries
            .iter()
            .any(|e| e.kind == MediaKind::Audio && e.path == audio)
    );
    assert_eq!(fs::read(audio).unwrap(), b"audio");
}
