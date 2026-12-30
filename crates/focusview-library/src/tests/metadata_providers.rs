use super::*;
use std::sync::Arc;
struct Reader {
    calls: Arc<AtomicUsize>,
    fail_at: usize,
    cancel: bool,
}
impl focusview_metadata::PhotoReader for Reader {
    fn read(
        &self,
        _path: &Path,
        cancel: &AtomicBool,
    ) -> std::result::Result<focusview_metadata::PhotoMetadata, String> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.cancel {
            cancel.store(true, Ordering::Release);
        }
        if call == self.fail_at {
            return Err("controlled property failure".into());
        }
        Ok(focusview_metadata::PhotoMetadata {
            state: focusview_metadata::State::Read,
            description: "synthetic café keyword".into(),
            ..Default::default()
        })
    }
}
fn service(f: &Fixture, calls: Arc<AtomicUsize>, fail_at: usize, cancel: bool) -> Service {
    Service::start_with_metadata(
        f.store.clone(),
        policy(),
        Limits::default(),
        Arc::new(Reader {
            calls,
            fail_at,
            cancel,
        }),
    )
    .unwrap()
}
#[test]
fn injected_metadata_is_dormant_until_explicit_read_and_persists_search() {
    let f = Fixture::new();
    let p = f.media("source.jpg", b"original source");
    let calls = Arc::new(AtomicUsize::new(0));
    let mut s = service(&f, calls.clone(), usize::MAX, false);
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    run(&s, Command::Query(Query::default()));
    run(&s, Command::SetRating(p.clone(), 4));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    run(&s, Command::EnrichMetadata(vec![p.clone()]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    shutdown(&mut s);
    let c = loaded(&f.store);
    assert_eq!(c.entries[0].rating, 4);
    assert_eq!(c.entries[0].metadata.description, "synthetic café keyword");
    assert_eq!(
        Query {
            text: "keyword".into(),
            ..Default::default()
        }
        .run(&c, &AtomicBool::new(false))
        .unwrap()
        .matches,
        1
    );
    assert_eq!(fs::read(p).unwrap(), b"original source");
}
#[test]
fn provider_failure_and_during_read_cancel_keep_the_saved_snapshot() {
    for cancellation in [false, true] {
        let f = Fixture::new();
        let a = f.media("a.jpg", b"a");
        let b = f.media("b.jpg", b"b");
        let calls = Arc::new(AtomicUsize::new(0));
        let mut s = service(
            &f,
            calls.clone(),
            if cancellation { usize::MAX } else { 2 },
            cancellation,
        );
        ready(&s);
        run(&s, Command::RebuildRoot(f.root.clone()));
        let saved = fs::read(&f.store).unwrap();
        s.submit(Command::EnrichMetadata(vec![a.clone(), b.clone()]))
            .unwrap();
        assert!(matches!(wait(&s), Event::Error { fatal: false, .. }));
        assert_eq!(fs::read(&f.store).unwrap(), saved);
        assert_eq!(fs::read(a).unwrap(), b"a");
        assert_eq!(fs::read(b).unwrap(), b"b");
        shutdown(&mut s);
    }
}
#[cfg(windows)]
fn replace(path: &Path, kept: &Path) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::rename(path, kept).unwrap();
    fs::write(path, b"other123").unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
}
#[cfg(windows)]
#[test]
fn same_stamp_replacement_before_metadata_refuses_before_provider() {
    let f = Fixture::new();
    let p = f.media("photo.jpg", b"first123");
    let calls = Arc::new(AtomicUsize::new(0));
    let mut s = service(&f, calls.clone(), usize::MAX, false);
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let saved = fs::read(&f.store).unwrap();
    let kept = f.root.join("kept.bin");
    replace(&p, &kept);
    s.submit(Command::EnrichMetadata(vec![p.clone()])).unwrap();
    assert!(matches!(wait(&s), Event::Error { fatal: false, .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(fs::read(&f.store).unwrap(), saved);
    assert_eq!(fs::read(p).unwrap(), b"other123");
    assert_eq!(fs::read(kept).unwrap(), b"first123");
    shutdown(&mut s);
}
#[cfg(windows)]
#[test]
fn same_stamp_replacement_during_provider_cannot_publish_derived_metadata() {
    struct Swap(PathBuf);
    impl focusview_metadata::PhotoReader for Swap {
        fn read(
            &self,
            path: &Path,
            _cancel: &AtomicBool,
        ) -> std::result::Result<focusview_metadata::PhotoMetadata, String> {
            replace(path, &self.0);
            Ok(focusview_metadata::PhotoMetadata {
                state: focusview_metadata::State::Read,
                description: "must never publish".into(),
                ..Default::default()
            })
        }
    }
    let f = Fixture::new();
    let p = f.media("photo.jpg", b"first123");
    let kept = f.root.join("kept.bin");
    let mut s = Service::start_with_metadata(
        f.store.clone(),
        policy(),
        Limits::default(),
        Arc::new(Swap(kept.clone())),
    )
    .unwrap();
    ready(&s);
    run(&s, Command::RebuildRoot(f.root.clone()));
    let saved = fs::read(&f.store).unwrap();
    s.submit(Command::EnrichMetadata(vec![p.clone()])).unwrap();
    assert!(matches!(wait(&s), Event::Error { fatal: false, .. }));
    assert_eq!(fs::read(&f.store).unwrap(), saved);
    assert_eq!(fs::read(p).unwrap(), b"other123");
    assert_eq!(fs::read(kept).unwrap(), b"first123");
    shutdown(&mut s);
}
