use focusview_analysis::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "fv-bitmap-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        fs::write(
            p.join("source.jxl"),
            b"fake encoded file; bitmap pixels are separate",
        )
        .unwrap();
        Self(p)
    }
    fn source(&self) -> PathBuf {
        self.0.join("source.jxl")
    }
    fn cache(&self) -> PathBuf {
        self.0.join("cache.ron")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
struct Pixels {
    size: [u32; 2],
    rgba: Vec<u8>,
    identity: Identity,
    valid: Arc<AtomicBool>,
}
impl Bitmap for Pixels {
    fn dimensions(&self) -> [u32; 2] {
        self.size
    }
    fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    fn is_current(&self, s: &Identity) -> bool {
        self.valid.load(Ordering::Acquire) && self.identity == *s
    }
}
fn pixels(path: &Path, value: u8) -> Arc<dyn Bitmap> {
    Arc::new(Pixels {
        size: [1, 1],
        rgba: vec![value, 2, 3, 255],
        identity: Identity::capture(path).unwrap(),
        valid: Arc::new(AtomicBool::new(true)),
    })
}
fn receive(s: &mut Service) -> Event {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(e) = s.poll() {
            return e;
        }
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
}
fn stop(s: &mut Service) {
    s.request_stop();
    let end = Instant::now() + Duration::from_secs(8);
    while !s.is_finished() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
    s.finish().unwrap();
}
struct Fake {
    calls: Arc<AtomicUsize>,
    invalidate: Option<Arc<AtomicBool>>,
    cancel_after: bool,
    block: bool,
}
struct PreparePixels {
    base: Arc<dyn Bitmap>,
    identity: Identity,
    owner: thread::ThreadId,
    outcome: u8,
    calls: Arc<AtomicUsize>,
}
impl Bitmap for PreparePixels {
    fn dimensions(&self) -> [u32; 2] {
        self.base.dimensions()
    }
    fn rgba(&self) -> &[u8] {
        self.base.rgba()
    }
    fn is_current(&self, source: &Identity) -> bool {
        self.base.is_current(source)
    }
    fn prepare(&self, _: &AtomicBool) -> Result<Option<Box<dyn Bitmap>>> {
        assert_ne!(
            thread::current().id(),
            self.owner,
            "preparation must stay off its caller's thread"
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.outcome == 1 {
            return Err("deliberate preparation failure".into());
        }
        Ok(Some(Box::new(Pixels {
            size: if self.outcome == 2 { [2, 1] } else { [1, 1] },
            rgba: vec![93, 2, 3, 255],
            identity: self.identity.clone(),
            valid: Arc::new(AtomicBool::new(self.outcome != 3)),
        })))
    }
}
#[test]
fn presentation_preparation_runs_on_worker_and_is_validated_before_backend_or_cache_publication() {
    for outcome in 0..4 {
        let f = Fixture::new();
        let before = seeded(&f);
        let source = f.source();
        let calls = Arc::new(AtomicUsize::new(0));
        let prepared = Arc::new(AtomicUsize::new(0));
        let mut s = start(
            &f,
            Fake {
                calls: calls.clone(),
                invalidate: None,
                cancel_after: false,
                block: false,
            },
        );
        s.submit(Command::RecognizeCurrent {
            source: source.clone(),
            bitmap: Arc::new(PreparePixels {
                base: pixels(&source, 11),
                identity: Identity::capture(&source).unwrap(),
                owner: thread::current().id(),
                outcome,
                calls: prepared.clone(),
            }),
        })
        .unwrap();
        let event = receive(&mut s);
        assert_eq!(prepared.load(Ordering::SeqCst), 1);
        if outcome == 0 {
            assert!(
                matches!(event, Event::Ready { text: Some(text), .. } if text == "loaded pixel 93")
            );
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        } else {
            assert!(matches!(event, Event::Error { fatal: false, .. }));
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert_eq!(
                fs::read(f.cache()).unwrap(),
                before,
                "failed/stale/malformed preparation cannot replace cached text"
            );
        }
        stop(&mut s);
    }
}
impl Backend for Fake {
    fn recognize(&mut self, _: &Identity, _: &AtomicBool) -> Result<String> {
        Ok("cached file OCR".into())
    }
    fn recognize_bitmap(&mut self, _: &Identity, b: &dyn Bitmap, c: &AtomicBool) -> Result<String> {
        self.calls.fetch_add(1, Ordering::Release);
        if let Some(v) = &self.invalidate {
            v.store(false, Ordering::Release);
        }
        if self.cancel_after {
            c.store(true, Ordering::Release);
        }
        let end = Instant::now() + Duration::from_secs(8);
        while self.block && !c.load(Ordering::Acquire) {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(2));
        }
        Ok(format!(" loaded pixel {} ", b.rgba()[0]))
    }
}
fn start(f: &Fixture, fake: Fake) -> Service {
    let mut s = Service::start(f.cache(), Limits::default(), move || Ok(fake)).unwrap();
    assert!(matches!(receive(&mut s), Event::Ready { .. }));
    s
}
#[test]
fn current_bitmap_overrides_file_cache_and_retains_hash_then_file_reuses_its_text() {
    let f = Fixture::new();
    let source = f.source();
    let id = Identity::capture(&source).unwrap();
    {
        let (mut store, snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
        let next = snapshot
            .updated(
                vec![Entry {
                    source: id.clone(),
                    ocr: Some("old file text".into()),
                    average_hash: Some(42),
                    hash_revision: 7,
                }],
                Limits::default(),
            )
            .unwrap();
        store.commit(&next, &AtomicBool::new(false)).unwrap();
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let mut s = start(
        &f,
        Fake {
            calls: calls.clone(),
            invalidate: None,
            cancel_after: false,
            block: false,
        },
    );
    for value in [17, 29] {
        s.submit(Command::RecognizeCurrent {
            source: source.clone(),
            bitmap: pixels(&source, value),
        })
        .unwrap();
        assert!(
            matches!(receive(&mut s),Event::Ready{text:Some(t),text_source:Some(p),..} if t==format!("loaded pixel {value}")&&p==Path::new(&id.path))
        );
    }
    assert_eq!(
        calls.load(Ordering::Acquire),
        2,
        "explicit current scans must not reuse file text"
    );
    s.submit(Command::Recognize(vec![source.clone()])).unwrap();
    assert!(
        matches!(receive(&mut s),Event::Ready{generation:3,text:Some(t),..}if t=="loaded pixel 29")
    );
    stop(&mut s);
    let (_store, snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
    let e = snapshot.current(&id).unwrap();
    assert_eq!(e.average_hash, Some(42));
    assert_eq!(e.hash_revision, 7);
}
#[test]
fn malformed_or_stale_loaded_bitmap_never_reaches_backend_or_cache() {
    let f = Fixture::new();
    let source = f.source();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut s = start(
        &f,
        Fake {
            calls: calls.clone(),
            invalidate: None,
            cancel_after: false,
            block: false,
        },
    );
    for (size, bytes, valid) in [
        ([u32::MAX, u32::MAX], vec![], true),
        ([1, 1], vec![1, 2, 3], true),
        ([0, 1], vec![], true),
        ([1, 1], vec![1, 2, 3, 255], false),
    ] {
        let b = Arc::new(Pixels {
            size,
            rgba: bytes,
            identity: Identity::capture(&source).unwrap(),
            valid: Arc::new(AtomicBool::new(valid)),
        });
        let weak = Arc::downgrade(&b);
        s.submit(Command::RecognizeCurrent {
            source: source.clone(),
            bitmap: b,
        })
        .unwrap();
        assert!(matches!(receive(&mut s), Event::Error { fatal: false, .. }));
        assert!(weak.upgrade().is_none());
        assert!(!f.cache().exists());
    }
    assert_eq!(calls.load(Ordering::Acquire), 0);
    stop(&mut s);
}
#[test]
fn cancel_or_invalidated_source_after_recognition_preserves_complete_cache() {
    for cancel_after in [false, true] {
        let f = Fixture::new();
        let source = f.source();
        let valid = Arc::new(AtomicBool::new(true));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut s = start(
            &f,
            Fake {
                calls,
                invalidate: (!cancel_after).then(|| valid.clone()),
                cancel_after,
                block: false,
            },
        );
        s.submit(Command::Recognize(vec![source.clone()])).unwrap();
        assert!(matches!(receive(&mut s), Event::Ready { .. }));
        let before = fs::read(f.cache()).unwrap();
        let b = Arc::new(Pixels {
            size: [1, 1],
            rgba: vec![1, 2, 3, 255],
            identity: Identity::capture(&source).unwrap(),
            valid,
        });
        let weak = Arc::downgrade(&b);
        s.submit(Command::RecognizeCurrent { source, bitmap: b })
            .unwrap();
        assert!(matches!(receive(&mut s), Event::Error { fatal: false, .. }));
        assert!(weak.upgrade().is_none());
        assert_eq!(fs::read(f.cache()).unwrap(), before);
        stop(&mut s);
    }
}
#[test]
fn active_stop_drains_bitmap_owner_without_publishing_text() {
    let f = Fixture::new();
    let source = f.source();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut s = start(
        &f,
        Fake {
            calls: calls.clone(),
            invalidate: None,
            cancel_after: false,
            block: true,
        },
    );
    let b = pixels(&source, 88);
    let weak = Arc::downgrade(&b);
    s.submit(Command::RecognizeCurrent { source, bitmap: b })
        .unwrap();
    let end = Instant::now() + Duration::from_secs(8);
    while calls.load(Ordering::Acquire) == 0 {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
    assert!(weak.upgrade().is_some());
    stop(&mut s);
    assert!(weak.upgrade().is_none());
    assert!(!f.cache().exists());
}

#[derive(Clone, Copy)]
enum HashOutcome {
    Value,
    Fail,
    Cancel,
    ChangeStamp,
}
struct Hashing {
    calls: Arc<AtomicUsize>,
    outcome: HashOutcome,
    revision: u32,
}
impl Backend for Hashing {
    fn recognize(&mut self, _: &Identity, _: &AtomicBool) -> Result<String> {
        Err("file OCR must not replace a captured bitmap".into())
    }
    fn recognize_bitmap(&mut self, _: &Identity, b: &dyn Bitmap, _: &AtomicBool) -> Result<String> {
        Ok(format!("bitmap text {}", b.rgba()[0]))
    }
    fn hash_revision(&self) -> Option<u32> {
        Some(self.revision)
    }
    fn average_hash(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<u64> {
        let value = self.calls.fetch_add(1, Ordering::AcqRel) + 1;
        match self.outcome {
            HashOutcome::Fail => return Err("owned fake file-hash failure".into()),
            HashOutcome::Cancel => cancel.store(true, Ordering::Release),
            HashOutcome::ChangeStamp => {
                std::fs::File::options()
                    .write(true)
                    .open(&source.path)
                    .unwrap()
                    .set_times(
                        std::fs::FileTimes::new()
                            .set_modified(SystemTime::now() + Duration::from_secs(5)),
                    )
                    .unwrap();
            }
            HashOutcome::Value => {}
        }
        Ok(value as u64)
    }
}
fn seeded(f: &Fixture) -> Vec<u8> {
    let (mut store, snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
    let next = snapshot
        .updated(
            vec![Entry {
                source: Identity::capture(&f.source()).unwrap(),
                ocr: Some("prior text".into()),
                average_hash: Some(88),
                hash_revision: 7,
            }],
            Limits::default(),
        )
        .unwrap();
    store.commit(&next, &AtomicBool::new(false)).unwrap();
    std::fs::read(f.cache()).unwrap()
}
#[test]
fn current_scan_atomically_refreshes_bitmap_text_and_file_hash_even_when_cached() {
    let f = Fixture::new();
    seeded(&f);
    let source = f.source();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let mut s = Service::start(f.cache(), Limits::default(), move || {
        Ok(Hashing {
            calls: counter,
            outcome: HashOutcome::Value,
            revision: 9,
        })
    })
    .unwrap();
    receive(&mut s);
    for (value, generation) in [(31, 2), (46, 3)] {
        s.submit(Command::RecognizeCurrent {
            source: source.clone(),
            bitmap: pixels(&source, value),
        })
        .unwrap();
        assert!(
            matches!(receive(&mut s),Event::Ready{generation:g,text:Some(t),..}if g==generation&&t==format!("bitmap text {value}"))
        );
    }
    assert_eq!(
        calls.load(Ordering::Acquire),
        2,
        "current action refreshes even an existing hash"
    );
    stop(&mut s);
    let (_store, snapshot) = Store::open(f.cache(), Limits::default()).unwrap();
    let e = snapshot
        .current(&Identity::capture(&source).unwrap())
        .unwrap();
    assert_eq!(e.ocr.as_deref(), Some("bitmap text 46"));
    assert_eq!(e.average_hash, Some(2));
    assert_eq!(e.hash_revision, 9);
}
#[test]
fn failed_cancelled_or_source_changed_hash_never_publishes_new_bitmap_text() {
    for outcome in [
        HashOutcome::Fail,
        HashOutcome::Cancel,
        HashOutcome::ChangeStamp,
    ] {
        let f = Fixture::new();
        let before = seeded(&f);
        let source = f.source();
        let mut s = Service::start(f.cache(), Limits::default(), move || {
            Ok(Hashing {
                calls: Arc::new(AtomicUsize::new(0)),
                outcome,
                revision: 2,
            })
        })
        .unwrap();
        receive(&mut s);
        s.submit(Command::RecognizeCurrent {
            source: source.clone(),
            bitmap: pixels(&source, 99),
        })
        .unwrap();
        assert!(matches!(receive(&mut s), Event::Error { fatal: false, .. }));
        assert_eq!(
            std::fs::read(f.cache()).unwrap(),
            before,
            "neither field may commit after the second phase fails"
        );
        stop(&mut s);
    }
}
#[test]
fn invalid_current_hash_revision_preserves_existing_document_without_hashing() {
    let f = Fixture::new();
    let before = seeded(&f);
    let source = f.source();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut s = Service::start(f.cache(), Limits::default(), move || {
        Ok(Hashing {
            calls: count,
            outcome: HashOutcome::Value,
            revision: 0,
        })
    })
    .unwrap();
    receive(&mut s);
    s.submit(Command::RecognizeCurrent {
        source: source.clone(),
        bitmap: pixels(&source, 11),
    })
    .unwrap();
    assert!(matches!(receive(&mut s), Event::Error { fatal: false, .. }));
    assert_eq!(calls.load(Ordering::Acquire), 0);
    assert_eq!(std::fs::read(f.cache()).unwrap(), before);
    stop(&mut s);
}
