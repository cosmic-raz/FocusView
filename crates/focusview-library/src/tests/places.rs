use super::*;
pub(super) fn gps() -> Vec<u8> {
    fn entry(b: &mut Vec<u8>, tag: u16, form: u16, n: u32, v: u32) {
        b.extend(tag.to_le_bytes());
        b.extend(form.to_le_bytes());
        b.extend(n.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    let mut t = b"II*\0\x08\0\0\0".to_vec();
    t.extend(1u16.to_le_bytes());
    entry(&mut t, 0x8825, 4, 1, 26);
    t.extend(0u32.to_le_bytes());
    t.extend(5u16.to_le_bytes());
    entry(&mut t, 1, 2, 2, u32::from_le_bytes(*b"N\0\0\0"));
    entry(&mut t, 2, 5, 3, 92);
    entry(&mut t, 3, 2, 2, u32::from_le_bytes(*b"E\0\0\0"));
    entry(&mut t, 4, 5, 3, 116);
    let area = b"ASCII\0\0\0Disposable Place\0";
    entry(&mut t, 0x1c, 7, area.len() as u32, 140);
    t.extend(0u32.to_le_bytes());
    for (n, d) in [
        (48u32, 1u32),
        (51, 1),
        (3024, 100),
        (2, 1),
        (17, 1),
        (402, 10),
    ] {
        t.extend(n.to_le_bytes());
        t.extend(d.to_le_bytes());
    }
    t.extend(area);
    let mut b = vec![255, 216, 255, 225];
    b.extend(((t.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(t);
    b.extend([255, 217]);
    b
}
fn catalog(f: &Fixture) -> Catalog {
    ron::de::from_bytes(&fs::read(&f.store).unwrap()).unwrap()
}
fn setup() -> (Fixture, Service, PathBuf) {
    let f = Fixture::new();
    let path = f.media("gps.jpg", &gps());
    let s = f.service();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    (f, s, path)
}
#[test]
fn places_requires_opt_in_persists_searches_and_forgets_only_cached_locations() {
    let (f, mut s, path) = setup();
    f.media("plain.jpg", b"plain");
    run(&s, Command::RebuildRoot(f.root.clone()));
    let bytes = fs::read(&path).unwrap();
    let before = fs::read(&f.store).unwrap();
    assert!(
        !String::from_utf8(before.clone())
            .unwrap()
            .contains("places")
    );
    assert_eq!(catalog(&f).schema, if cfg!(windows) { 4 } else { 2 });
    assert!(error(&s, Command::EnrichPlaces(vec![path.clone()])).contains("off"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    run(&s, Command::SetRating(path.clone(), 4));
    run(&s, Command::SetTags(path.clone(), vec!["kept".into()]));
    let v = run(&s, Command::SetPlaces(true));
    assert_eq!(v.places.unwrap().checked, 0);
    assert_eq!(catalog(&f).schema, if cfg!(windows) { 4 } else { 3 });
    let v = run(&s, Command::EnrichPlaces(vec![path.clone(), path.clone()]));
    let p = v.places.unwrap();
    assert_eq!(p.checked, 1);
    assert_eq!(
        p.locations[&path_key(&path)].coordinate_text(),
        "48.858400, 2.294500"
    );
    assert_eq!(
        run(
            &s,
            Command::Query(Query {
                text: "disposable place".into(),
                ..Default::default()
            })
        )
        .matches,
        1
    );
    assert_eq!(
        run(
            &s,
            Command::Query(Query {
                places_only: true,
                ..Default::default()
            })
        )
        .matches,
        1
    );
    shutdown(&mut s);
    let mut s = f.service();
    assert_eq!(ready(&s).places.unwrap().locations.len(), 1);
    run(
        &s,
        Command::Query(Query {
            places_only: true,
            ..Default::default()
        }),
    );
    let v = run(&s, Command::SetPlaces(false));
    assert!(v.places.is_none());
    assert_eq!(v.matches, 2);
    let c = catalog(&f);
    assert!(!c.places_enabled && c.places.is_empty());
    let p = c.entries.iter().find(|e| e.path == path).unwrap();
    assert_eq!(p.rating, 4);
    assert_eq!(p.tags, ["kept"]);
    let text = String::from_utf8(fs::read(&f.store).unwrap()).unwrap();
    assert!(!text.contains("Disposable Place") && !text.contains("latitude_microdegrees"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        run(
            &s,
            Command::Query(Query {
                places_only: true,
                ..Default::default()
            })
        )
        .matches,
        0
    );
    shutdown(&mut s);
}
#[test]
fn location_batches_are_atomic_and_settled_hints_invalidate_restored_time_gps() {
    let (f, mut s, path) = setup();
    run(&s, Command::SetPlaces(true));
    run(&s, Command::EnrichPlaces(vec![path.clone()]));
    let c = catalog(&f);
    let before = fs::read(&f.store).unwrap();
    let progress = AtomicUsize::new(0);
    assert!(
        crate::places::enrich(
            &c,
            vec![path.clone()],
            Limits::default(),
            &AtomicBool::new(true),
            &progress
        )
        .is_err()
    );
    assert!(
        crate::places::enrich(
            &c,
            vec![path.clone(); 129],
            Limits::default(),
            &AtomicBool::new(false),
            &progress
        )
        .is_err()
    );
    assert!(
        crate::places::enrich(
            &c,
            vec![f.root.join("absent.jpg")],
            Limits::default(),
            &AtomicBool::new(false),
            &progress
        )
        .is_err()
    );
    assert_eq!(fs::read(&f.store).unwrap(), before);
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = gps();
    bytes[104..108].copy_from_slice(&49u32.to_le_bytes());
    fs::write(&path, &bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(stamp))
        .unwrap();
    let v = run(
        &s,
        Command::ReconcilePaths {
            root: f.root.clone(),
            paths: vec![path.clone()],
        },
    );
    assert_eq!(v.places.unwrap().checked, 0);
    assert_eq!(
        run(
            &s,
            Command::Query(Query {
                places_only: true,
                ..Default::default()
            })
        )
        .matches,
        0
    );
    let v = run(&s, Command::EnrichPlaces(vec![path.clone()]));
    assert_eq!(
        v.places.unwrap().locations[&path_key(&path)].coordinate_text(),
        "49.858400, 2.294500"
    );
    shutdown(&mut s);
}
#[test]
fn invalid_opt_in_orphan_stale_and_out_of_range_records_refuse_publication() {
    let (f, mut s, path) = setup();
    run(&s, Command::SetPlaces(true));
    run(&s, Command::EnrichPlaces(vec![path.clone()]));
    shutdown(&mut s);
    let (mut store, c) = Store::open(f.store.clone(), Limits::default()).unwrap();
    let before = fs::read(&f.store).unwrap();
    let mut candidates = Vec::new();
    let mut bad = c.clone();
    bad.schema = 2;
    candidates.push(bad);
    let mut bad = c.clone();
    bad.places_enabled = false;
    candidates.push(bad);
    let mut bad = c.clone();
    let p = bad.places.remove(&path_key(&path)).unwrap();
    bad.places.insert(path_key(&f.root.join("orphan.jpg")), p);
    candidates.push(bad);
    let mut bad = c.clone();
    bad.entries[0].bytes += 1;
    candidates.push(bad);
    let mut bad = c.clone();
    bad.places.values_mut().next().unwrap().state = MetadataState::Unread;
    candidates.push(bad);
    let invalid =
        ron::from_str("(latitude_microdegrees:90000001,longitude_microdegrees:0,label:\"\")")
            .unwrap();
    let mut bad = c.clone();
    bad.places.values_mut().next().unwrap().location = Some(invalid);
    candidates.push(bad);
    for bad in candidates {
        assert!(store.commit(&bad, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read(&f.store).unwrap(), before);
    }
}
#[test]
fn failed_forgetting_keeps_old_memory_and_disk_and_drop_joins_the_worker() {
    let (f, s, path) = setup();
    run(&s, Command::SetPlaces(true));
    run(&s, Command::EnrichPlaces(vec![path]));
    let mut external = catalog(&f);
    external.generation += 9;
    let bytes = ron::ser::to_string(&external).unwrap().into_bytes();
    fs::write(&f.store, &bytes).unwrap();
    assert!(error(&s, Command::SetPlaces(false)).contains("changed"));
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
    assert!(run(&s, Command::Query(Query::default())).places.is_some());
    s.submit(Command::RebuildRoot(f.root.clone())).unwrap();
    drop(s);
    let (_, reopened) = Store::open(f.store.clone(), Limits::default()).unwrap();
    assert!(reopened.places_enabled);
    assert_eq!(fs::read(&f.store).unwrap(), bytes);
}
#[test]
fn whole_saved_places_operation_skips_video_and_is_explicit_and_atomic() {
    let (f, mut s, path) = setup();
    f.media("second.jpg", &gps());
    f.media("video.mp4", b"video");
    run(&s, Command::RebuildRoot(f.root.clone()));
    let before = fs::read(&f.store).unwrap();
    assert!(error(&s, Command::EnrichAllPlaces).contains("off"));
    assert_eq!(fs::read(&f.store).unwrap(), before);
    run(&s, Command::SetPlaces(true));
    let v = run(&s, Command::EnrichAllPlaces);
    let p = v.places.unwrap();
    assert_eq!(p.checked, 2);
    assert_eq!(p.locations.len(), 2);
    assert!(p.locations.contains_key(&path_key(&path)));
    let c = catalog(&f);
    assert!(
        crate::places::enrich_all(
            &c,
            Limits::default(),
            &AtomicBool::new(true),
            &AtomicUsize::new(0)
        )
        .is_err()
    );
    shutdown(&mut s);
}
