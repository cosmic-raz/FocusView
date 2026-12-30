use focusview_analysis::*;
use std::{
    fs::{self, File, FileTimes},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
static NONCE: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "focusview-analysis-test-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn source(&self) -> PathBuf {
        let p = self.0.join("Receipt-ß-4821.png");
        fs::write(&p, b"disposable fake-backend input").unwrap();
        p
    }
    fn cache(&self) -> PathBuf {
        self.0.join("analysis.ron")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn receive(service: &mut Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(e) = service.poll() {
            return e;
        }
        assert!(Instant::now() < deadline, "worker response deadline");
        thread::sleep(Duration::from_millis(2));
    }
}
fn stop(service: &mut Service) {
    service.request_stop();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !service.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    service.finish().unwrap();
}
struct Fake {
    calls: Arc<AtomicUsize>,
    mutate: bool,
    cancel: bool,
}
impl Backend for Fake {
    fn recognize(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<String> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.mutate {
            let f = File::options().write(true).open(&source.path).unwrap();
            f.set_times(FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(5)))
                .unwrap();
        }
        if self.cancel {
            cancel.store(true, Ordering::Release);
        }
        if std::path::Path::new(&source.path)
            .file_name()
            .is_some_and(|s| s == "blank.png")
        {
            Ok(String::new())
        } else {
            Ok("  Receipt 4821 — local Äpfel  ".into())
        }
    }
}
fn service(f: &Fixture, mutate: bool, cancel: bool) -> (Service, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let mut service = Service::start(f.cache(), Limits::default(), move || {
        Ok(Fake {
            calls: c,
            mutate,
            cancel,
        })
    })
    .unwrap();
    assert!(matches!(
        receive(&mut service),
        Event::Ready { entries: 0, .. }
    ));
    (service, calls)
}
#[test]
fn reference_average_hash_bits_and_distance() {
    assert_eq!(average_hash(&[0; 64]).unwrap(), u64::MAX);
    let mut samples = [0; 64];
    samples[32..].fill(255);
    assert_eq!(
        format!("{:016X}", average_hash(&samples).unwrap()),
        "FFFFFFFF00000000"
    );
    assert_eq!(hash_distance(0xA0, 0xB1), 2);
    assert!(average_hash(&[0; 63]).is_err());
    let ascending: Vec<u8> = (0..64).collect();
    assert_eq!(average_hash(&ascending).unwrap(), 0xFFFFFFFF00000000);
}
#[test]
fn an_empty_ocr_result_is_reused_after_service_restart() {
    let fixture = Fixture::new();
    let source = fixture.0.join("blank.png");
    fs::write(&source, b"fake-backend blank image").unwrap();
    let (mut worker, calls) = service(&fixture, false, false);
    worker
        .submit(Command::Recognize(vec![source.clone()]))
        .unwrap();
    assert!(matches!(receive(&mut worker),Event::Ready{text:Some(text),..} if text.is_empty()));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    stop(&mut worker);
    let count = calls.clone();
    let mut reopened = Service::start(fixture.cache(), Limits::default(), move || {
        Ok(Fake {
            calls: count,
            mutate: false,
            cancel: false,
        })
    })
    .unwrap();
    assert!(matches!(
        receive(&mut reopened),
        Event::Ready { entries: 1, .. }
    ));
    reopened.submit(Command::Recognize(vec![source])).unwrap();
    assert!(
        matches!(receive(&mut reopened),Event::Ready{generation:1,text:Some(text),..} if text.is_empty())
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "empty recognition is a completed cached result"
    );
    stop(&mut reopened);
}
#[test]
fn cache_reuses_recognized_text_and_rejects_changed_source() {
    let f = Fixture::new();
    let source = f.source();
    let (mut s, calls) = service(&f, false, false);
    assert!(!f.cache().exists());
    s.submit(Command::Recognize(vec![source.clone()])).unwrap();
    assert!(s.submit(Command::Search("x".into())).is_err());
    assert!(
        matches!(receive(&mut s),Event::Ready{generation:1,text:Some(text),..} if text=="Receipt 4821 — local Äpfel")
    );
    let saved = fs::read(f.cache()).unwrap();
    s.submit(Command::Recognize(vec![source.clone()])).unwrap();
    assert!(matches!(
        receive(&mut s),
        Event::Ready { generation: 1, .. }
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(f.cache()).unwrap(), saved);
    s.submit(Command::Search("äPFEL".into())).unwrap();
    assert!(matches!(receive(&mut s),Event::Ready{hits,..} if hits.len()==1));
    File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(3)))
        .unwrap();
    s.submit(Command::Search("4821".into())).unwrap();
    assert!(matches!(receive(&mut s),Event::Ready{hits,..} if hits.is_empty()));
    assert_eq!(fs::read(f.cache()).unwrap(), saved);
    stop(&mut s);
    let (_store, snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
    assert_eq!(snapshot.generation, 1);
    assert_eq!(snapshot.entries.len(), 1);
}
#[test]
fn mutation_or_cancellation_never_publishes_ocr() {
    for (mutate, cancel) in [(true, false), (false, true)] {
        let f = Fixture::new();
        let source = f.source();
        let (mut s, _) = service(&f, mutate, cancel);
        s.submit(Command::Recognize(vec![source])).unwrap();
        assert!(matches!(receive(&mut s), Event::Error { fatal: false, .. }));
        assert!(!f.cache().exists());
        stop(&mut s);
    }
}
#[test]
fn cache_lock_cancel_external_edits_and_clear_preserve_contracts() {
    let f = Fixture::new();
    let identity = Identity::capture(&f.source()).unwrap();
    let cancel = AtomicBool::new(false);
    let (mut store, empty) = Store::open(f.cache(), Limits::default()).unwrap();
    assert!(Store::open(f.cache(), Limits::default()).is_err());
    assert!(!f.cache().exists());
    let next = empty
        .updated(
            vec![Entry {
                source: identity,
                ocr: Some("".into()),
                average_hash: Some(u64::MAX),
                hash_revision: 1,
            }],
            Limits::default(),
        )
        .unwrap();
    store.commit(&next, &cancel).unwrap();
    let saved = fs::read(f.cache()).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(store.clear(&cancel).is_err());
    assert!(store.commit(&next, &cancel).is_err());
    assert_eq!(fs::read(f.cache()).unwrap(), saved);
    cancel.store(false, Ordering::Release);
    fs::write(f.cache(), b"external owner edit").unwrap();
    assert!(store.commit(&next, &cancel).is_err());
    assert!(store.clear(&cancel).is_err());
    assert_eq!(fs::read(f.cache()).unwrap(), b"external owner edit");
    drop(store);
    assert!(Store::open(f.cache(), Limits::default()).is_err());
    assert_eq!(fs::read(f.cache()).unwrap(), b"external owner edit");
    fs::write(f.cache(), saved).unwrap();
    let (mut store, _) = Store::open(f.cache(), Limits::default()).unwrap();
    store.clear(&cancel).unwrap();
    assert!(!f.cache().exists());
    store.commit(&next, &cancel).unwrap();
    assert!(f.cache().exists());
    assert!(fs::read_dir(&f.0).unwrap().all(|p| {
        !p.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".focusview-state-")
    }));
}
#[test]
fn invalid_budgets_schema_batch_and_queries_do_not_poison_service() {
    let f = Fixture::new();
    let source = f.source();
    let (mut s, calls) = service(&f, false, false);
    s.submit(Command::Recognize(vec![source.clone(); 1001]))
        .unwrap();
    assert!(matches!(receive(&mut s), Event::Error { .. }));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    s.submit(Command::Search("a".repeat(1025))).unwrap();
    assert!(matches!(receive(&mut s), Event::Error { .. }));
    s.submit(Command::Recognize(vec![source])).unwrap();
    assert!(matches!(
        receive(&mut s),
        Event::Ready { generation: 1, .. }
    ));
    stop(&mut s);
    let (mut store, mut snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
    let saved = fs::read(f.cache()).unwrap();
    snapshot.schema = 99;
    assert!(store.commit(&snapshot, &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(f.cache()).unwrap(), saved);
    drop(store);
    let limits = Limits {
        entries: 0,
        ..Limits::default()
    };
    assert!(Store::open(f.cache(), limits).is_err());
    assert_eq!(fs::read(f.cache()).unwrap(), saved);
}

struct HashBackend {
    calls: Arc<AtomicUsize>,
    revision: u32,
    cancel_at: Option<usize>,
    mutate: bool,
}
impl Backend for HashBackend {
    fn recognize(&mut self, _: &Identity, _: &AtomicBool) -> Result<String> {
        Ok("OCR added after similarity".into())
    }
    fn hash_revision(&self) -> Option<u32> {
        Some(self.revision)
    }
    fn average_hash(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<u64> {
        let count = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
        if self.cancel_at == Some(count) {
            cancel.store(true, Ordering::Release);
        }
        if self.mutate {
            File::options()
                .write(true)
                .open(&source.path)
                .unwrap()
                .set_times(
                    FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(10)),
                )
                .unwrap();
        }
        let value = fs::read(&source.path).map_err(|e| e.to_string())?[0];
        Ok(if value == 255 {
            u64::MAX
        } else {
            u64::from(value)
        })
    }
}
fn hash_service(
    f: &Fixture,
    revision: u32,
    cancel_at: Option<usize>,
    mutate: bool,
) -> (Service, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut worker = Service::start(f.cache(), Limits::default(), move || {
        Ok(HashBackend {
            calls: count,
            revision,
            cancel_at,
            mutate,
        })
    })
    .unwrap();
    assert!(matches!(receive(&mut worker), Event::Ready { .. }));
    (worker, calls)
}
fn hash_input(f: &Fixture, name: &str, value: u8) -> PathBuf {
    let path = f.0.join(name);
    fs::write(&path, [value]).unwrap();
    path
}
fn seeded_text(f: &Fixture, paths: &[PathBuf]) {
    let (mut store, empty) = Store::open(f.cache(), Limits::default()).unwrap();
    let next = empty
        .updated(
            paths
                .iter()
                .map(|p| Entry {
                    source: Identity::capture(p).unwrap(),
                    ocr: Some("retained OCR".into()),
                    average_hash: None,
                    hash_revision: 0,
                })
                .collect(),
            Limits::default(),
        )
        .unwrap();
    store.commit(&next, &AtomicBool::new(false)).unwrap();
}
#[test]
fn similarity_ranks_deduplicates_reuses_and_versions_hashes_without_losing_ocr() {
    let fixture = Fixture::new();
    let source = hash_input(&fixture, "reference.png", 0);
    let near = hash_input(&fixture, "near.png", 1);
    let twin = hash_input(&fixture, "twin.png", 0);
    let far = hash_input(&fixture, "far.png", 255);
    seeded_text(&fixture, &[source.clone(), near.clone()]);
    let candidates = vec![
        far.clone(),
        source.clone(),
        twin.clone(),
        near.clone(),
        near.clone(),
        fixture.0.join("missing.png"),
    ];
    let (mut worker, calls) = hash_service(&fixture, 1, None, false);
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: candidates.clone(),
        })
        .unwrap();
    let Event::Ready {
        generation,
        hits,
        message,
        ..
    } = receive(&mut worker)
    else {
        panic!("comparison failed")
    };
    assert_eq!(generation, 2);
    assert_eq!(hits.len(), 3);
    assert!(message.contains("1 skipped"));
    assert_eq!(
        hits.iter().map(|h| h.distance.unwrap()).collect::<Vec<_>>(),
        [0, 1, 64]
    );
    assert_eq!(hits[0].path.file_name().unwrap(), "twin.png");
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    let saved = fs::read(fixture.cache()).unwrap();
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: candidates.clone(),
        })
        .unwrap();
    assert!(matches!(
        receive(&mut worker),
        Event::Ready { generation: 2, .. }
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 4);
    assert_eq!(fs::read(fixture.cache()).unwrap(), saved);
    // Adding OCR to a hash-only entry must preserve its versioned hash too.
    worker
        .submit(Command::Recognize(vec![twin.clone()]))
        .unwrap();
    assert!(matches!(
        receive(&mut worker),
        Event::Ready { generation: 3, .. }
    ));
    stop(&mut worker);
    {
        let (_store, snapshot) = Store::open(fixture.cache(), Limits::default()).unwrap();
        for path in [&source, &near] {
            assert_eq!(
                snapshot
                    .current(&Identity::capture(path).unwrap())
                    .unwrap()
                    .ocr
                    .as_deref(),
                Some("retained OCR")
            );
        }
        let twin = snapshot
            .current(&Identity::capture(&twin).unwrap())
            .unwrap();
        assert_eq!(twin.hash_revision, 1);
        assert_eq!(twin.average_hash, Some(0));
        assert_eq!(twin.ocr.as_deref(), Some("OCR added after similarity"));
    }
    let (mut worker, calls) = hash_service(&fixture, 2, None, false);
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates,
        })
        .unwrap();
    assert!(matches!(
        receive(&mut worker),
        Event::Ready { generation: 4, .. }
    ));
    assert_eq!(
        calls.load(Ordering::Relaxed),
        4,
        "new preprocessing revision must recompute all hashes"
    );
    stop(&mut worker);
    let (_store, snapshot) = Store::open(fixture.cache(), Limits::default()).unwrap();
    assert!(snapshot.entries.values().all(|e| e.hash_revision == 2));
}
#[test]
fn similarity_cancel_source_mutation_and_bad_requests_preserve_warm_cache() {
    for (cancel_at, mutate) in [(Some(3), false), (None, true)] {
        let fixture = Fixture::new();
        let source = hash_input(&fixture, "source.png", 0);
        let paths = (0..4)
            .map(|i| hash_input(&fixture, &format!("candidate-{i}.png"), i))
            .collect::<Vec<_>>();
        seeded_text(&fixture, std::slice::from_ref(&source));
        let saved = fs::read(fixture.cache()).unwrap();
        let (mut worker, calls) = hash_service(&fixture, 1, cancel_at, mutate);
        worker
            .submit(Command::Similar {
                source: source.clone(),
                candidates: vec![source.clone(); 2001],
            })
            .unwrap();
        assert!(matches!(
            receive(&mut worker),
            Event::Error { fatal: false, .. }
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        worker
            .submit(Command::Similar {
                source,
                candidates: paths,
            })
            .unwrap();
        assert!(matches!(
            receive(&mut worker),
            Event::Error { fatal: false, .. }
        ));
        assert_eq!(fs::read(fixture.cache()).unwrap(), saved);
        stop(&mut worker);
    }
}
#[test]
fn similarity_caps_ranking_and_invalidates_changed_source_ocr() {
    let fixture = Fixture::new();
    let source = hash_input(&fixture, "source.png", 0);
    let candidates = (0..72)
        .map(|i| hash_input(&fixture, &format!("candidate-{i:03}.png"), i))
        .collect::<Vec<_>>();
    seeded_text(&fixture, std::slice::from_ref(&candidates[0]));
    fs::write(&candidates[0], [255]).unwrap();
    File::options()
        .write(true)
        .open(&candidates[0])
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(5)))
        .unwrap();
    let (mut worker, _) = hash_service(&fixture, 1, None, false);
    worker
        .submit(Command::Similar {
            source,
            candidates: candidates.clone(),
        })
        .unwrap();
    let Event::Ready { hits, .. } = receive(&mut worker) else {
        panic!("ranking failed")
    };
    assert_eq!(hits.len(), 50);
    assert!(hits.windows(2).all(|v| v[0].distance <= v[1].distance));
    assert!(
        hits.windows(2)
            .filter(|v| v[0].distance == v[1].distance)
            .all(|v| v[0].path < v[1].path)
    );
    stop(&mut worker);
    let (_store, snapshot) = Store::open(fixture.cache(), Limits::default()).unwrap();
    let changed = snapshot
        .current(&Identity::capture(&candidates[0]).unwrap())
        .unwrap();
    assert!(changed.ocr.is_none());
    assert_eq!(changed.average_hash, Some(u64::MAX));
}
#[test]
fn legacy_analysis_migrates_in_memory_and_unversioned_hashes_are_recomputed() {
    let fixture = Fixture::new();
    let source = hash_input(&fixture, "source.png", 0);
    let candidate = hash_input(&fixture, "candidate.png", 1);
    let identity = Identity::capture(&source).unwrap();
    let mut legacy = Snapshot::default()
        .updated(
            vec![Entry {
                source: identity,
                ocr: Some("legacy text".into()),
                average_hash: Some(u64::MAX),
                hash_revision: 9,
            }],
            Limits::default(),
        )
        .unwrap();
    legacy.schema = 1;
    let serialized = ron::ser::to_string(&legacy).unwrap();
    assert!(serialized.contains(",hash_revision:9"));
    let bytes = serialized.replace(",hash_revision:9", "").into_bytes();
    fs::write(fixture.cache(), &bytes).unwrap();
    {
        let (_store, migrated) = Store::open(fixture.cache(), Limits::default()).unwrap();
        assert_eq!(migrated.schema, 2);
        assert_eq!(migrated.entries.values().next().unwrap().hash_revision, 0);
        assert_eq!(
            fs::read(fixture.cache()).unwrap(),
            bytes,
            "opening never rewrites the legacy document"
        );
    }
    let (mut worker, calls) = hash_service(&fixture, 1, None, false);
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: vec![candidate],
        })
        .unwrap();
    assert!(matches!(
        receive(&mut worker),
        Event::Ready { generation: 2, .. }
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    stop(&mut worker);
    let (_store, snapshot) = Store::open(fixture.cache(), Limits::default()).unwrap();
    assert_eq!(snapshot.schema, 2);
    let entry = snapshot
        .current(&Identity::capture(&source).unwrap())
        .unwrap();
    assert_eq!(entry.average_hash, Some(0));
    assert_eq!(entry.ocr.as_deref(), Some("legacy text"));
}
