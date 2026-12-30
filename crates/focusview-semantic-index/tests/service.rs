use focusview_analysis::Identity;
use focusview_semantic::index::FileIdentity;
use focusview_semantic_index::{
    Backend, Command, Event, Outcome, Result, Service, Store, capture_file,
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};
static NONCE: AtomicUsize = AtomicUsize::new(0);
#[path = "support/sparse.rs"]
mod sparse;
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-semantic-worker-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn index(&self) -> PathBuf {
        self.0.join("semantic-index.bin")
    }
    fn files(&self, count: usize) -> Vec<FileIdentity> {
        (0..count)
            .map(|i| {
                let path = self.0.join(format!("photo-{i:04}.png"));
                fs::write(&path, vec![(i % 8) as u8; 17]).unwrap();
                capture_file(&path).unwrap()
            })
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let target = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            target.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-semantic-worker-test-")
        );
        let _ = fs::remove_dir_all(target);
    }
}
#[derive(Default)]
struct Counts {
    images: AtomicUsize,
    texts: AtomicUsize,
    verifies: AtomicUsize,
    unloads: AtomicUsize,
}
struct Gate {
    at: usize,
    entered: SyncSender<()>,
    release: Receiver<()>,
}
struct Mock {
    counts: Arc<Counts>,
    gate: Option<Gate>,
    fail_verify: bool,
    change: bool,
    panic_at: Option<usize>,
}
impl Mock {
    fn new() -> Self {
        Self {
            counts: Arc::new(Counts::default()),
            gate: None,
            fail_verify: false,
            change: false,
            panic_at: None,
        }
    }
}
impl Backend for Mock {
    fn revision(&self) -> &str {
        "mock-meaning-v1"
    }
    fn verify(&mut self, _: &AtomicBool) -> Result<()> {
        self.counts.verifies.fetch_add(1, Ordering::Relaxed);
        if self.fail_verify {
            Err("Model files missing; previous index preserved".into())
        } else {
            Ok(())
        }
    }
    fn image(&mut self, source: &Identity, _: &AtomicBool) -> Result<[f32; 512]> {
        let call = self.counts.images.fetch_add(1, Ordering::Relaxed) + 1;
        if self.panic_at == Some(call) {
            panic!("controlled backend failure");
        }
        if let Some(gate) = &self.gate
            && gate.at == call
        {
            gate.entered.send(()).unwrap();
            gate.release.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let data = fs::read(&source.path).unwrap();
        let mut vector = [0.; 512];
        vector[usize::from(data[0]) % 8] = 1.;
        if self.change {
            fs::write(&source.path, b"changed source with different size").unwrap();
        }
        Ok(vector)
    }
    fn text(&mut self, _: &str, _: &AtomicBool) -> Result<[f32; 512]> {
        self.counts.texts.fetch_add(1, Ordering::Relaxed);
        let mut vector = [0.; 512];
        vector[0] = 1.;
        Ok(vector)
    }
    fn unload(&mut self) {
        self.counts.unloads.fetch_add(1, Ordering::Release);
    }
}
fn event(service: &mut Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(event) = service.poll() {
            return event;
        }
        assert!(Instant::now() < deadline, "Semantic worker timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn ready(service: &mut Service) {
    assert!(matches!(event(service).outcome, Outcome::Ready));
    assert!(!service.is_busy());
}
fn close(service: &mut Service) {
    service.begin_close();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !service.finish_close() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn oversized_index_recovery_is_explicit_and_invokes_no_backend() {
    let f = Fixture::new();
    let files = f.files(1);
    let previous = fs::File::create(f.index()).unwrap();
    let length = focusview_semantic::index::MAX_INDEX_BYTES as u64 + 1;
    sparse::set_len(&previous, length).unwrap();
    drop(previous);
    let mock = Mock::new();
    let counts = Arc::clone(&mock.counts);
    let mut service = Service::start(f.index(), mock).unwrap();
    let opened = event(&mut service);
    assert!(matches!(opened.outcome, Outcome::Ready));
    let report = opened.report.unwrap();
    assert!(report.recovery_required);
    assert_eq!(report.stored_bytes, length);
    for command in [
        Command::Index(files.clone()),
        Command::Clear,
        Command::Search {
            query: "a photo".into(),
            eligible: files.clone(),
            maximum: 500,
        },
    ] {
        service.submit(command).unwrap();
        assert!(matches!(event(&mut service).outcome, Outcome::Failed(_)));
    }
    assert_eq!(counts.verifies.load(Ordering::Acquire), 0);
    assert_eq!(counts.images.load(Ordering::Acquire), 0);
    assert_eq!(counts.texts.load(Ordering::Acquire), 0);
    service.submit(Command::Recover).unwrap();
    let recovered = event(&mut service);
    let Outcome::Recovered(backup) = recovered.outcome else {
        panic!("Expected explicit recovery")
    };
    assert_eq!(fs::metadata(&backup).unwrap().len(), length);
    assert!(!recovered.report.unwrap().recovery_required);
    assert!(!f.index().exists());
    assert_eq!(counts.verifies.load(Ordering::Acquire), 0);
    service.submit(Command::Index(files)).unwrap();
    let indexed = event(&mut service);
    assert!(matches!(
        indexed.outcome,
        Outcome::Indexed { first_error: None }
    ));
    assert_eq!(indexed.progress.added, 1);
    assert_eq!(counts.images.load(Ordering::Acquire), 1);
    assert_eq!(fs::metadata(backup).unwrap().len(), length);
    close(&mut service);
}

#[test]
fn cold_warm_filtered_search_clear_and_unload_have_explicit_lifetimes() {
    let f = Fixture::new();
    let files = f.files(8);
    let mock = Mock::new();
    let counts = Arc::clone(&mock.counts);
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    assert!(!f.index().exists());
    assert_eq!(counts.verifies.load(Ordering::Relaxed), 0);
    assert_eq!(counts.images.load(Ordering::Relaxed), 0);
    let id = service.submit(Command::Index(files.clone())).unwrap();
    let cold = event(&mut service);
    assert_eq!(id, cold.operation);
    assert!(matches!(
        cold.outcome,
        Outcome::Indexed { first_error: None }
    ));
    assert_eq!(
        (
            cold.progress.added,
            cold.progress.cached,
            cold.progress.skipped,
            cold.progress.checkpointed
        ),
        (8, 0, 0, 8)
    );
    assert_eq!(cold.report.unwrap().entries, 8);
    let previous = fs::read(f.index()).unwrap();
    service.submit(Command::Index(files.clone())).unwrap();
    let warm = event(&mut service);
    assert_eq!((warm.progress.added, warm.progress.cached), (0, 8));
    assert_eq!(fs::read(f.index()).unwrap(), previous);
    assert_eq!(counts.images.load(Ordering::Relaxed), 8);
    service
        .submit(Command::Search {
            query: "first image".into(),
            eligible: vec![files[0].clone(), files[1].clone()],
            maximum: 500,
        })
        .unwrap();
    let Outcome::Found(hits) = event(&mut service).outcome else {
        panic!("Expected ranked results")
    };
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].path, files[0].path);
    assert_eq!(hits[0].score, 1.);
    service
        .submit(Command::Search {
            query: " ".into(),
            eligible: files.clone(),
            maximum: 5,
        })
        .unwrap();
    assert!(matches!(event(&mut service).outcome, Outcome::Failed(_)));
    assert_eq!(counts.texts.load(Ordering::Relaxed), 1);
    let verifies = counts.verifies.load(Ordering::Relaxed);
    service
        .submit(Command::Reconcile(files[..7].to_vec()))
        .unwrap();
    let reconciled = event(&mut service);
    assert!(matches!(reconciled.outcome, Outcome::Reconciled));
    assert_eq!(reconciled.report.unwrap().entries, 7);
    assert_eq!(counts.verifies.load(Ordering::Relaxed), verifies);
    assert_eq!(counts.images.load(Ordering::Relaxed), 8);
    assert_eq!(counts.texts.load(Ordering::Relaxed), 1);
    service.submit(Command::Unload).unwrap();
    assert!(matches!(event(&mut service).outcome, Outcome::Unloaded));
    assert_eq!(counts.unloads.load(Ordering::Acquire), 1);
    service.submit(Command::Clear).unwrap();
    assert!(matches!(event(&mut service).outcome, Outcome::Cleared));
    assert!(!f.index().exists());
    close(&mut service);
    assert_eq!(counts.unloads.load(Ordering::Acquire), 2);
    for file in files {
        assert_eq!(fs::read(file.path).unwrap().len(), 17);
    }
}
#[test]
fn cancellation_keeps_completed_checkpoint_and_resume_only_encodes_pending() {
    let f = Fixture::new();
    let files = f.files(103);
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let mut mock = Mock::new();
    mock.gate = Some(Gate {
        at: 51,
        entered: entered_tx,
        release: release_rx,
    });
    let counts = Arc::clone(&mock.counts);
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    service.submit(Command::Index(files.clone())).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(service.progress().checkpointed, 50);
    assert!(service.submit(Command::Clear).is_err());
    service.cancel();
    release_tx.send(()).unwrap();
    let stopped = event(&mut service);
    assert!(matches!(stopped.outcome, Outcome::Cancelled));
    assert_eq!(stopped.progress.checkpointed, 50);
    assert_eq!(stopped.report.unwrap().entries, 50);
    assert_eq!(counts.images.load(Ordering::Relaxed), 51);
    close(&mut service);
    let mock = Mock::new();
    let counts = Arc::clone(&mock.counts);
    let mut resumed = Service::start(f.index(), mock).unwrap();
    ready(&mut resumed);
    resumed.submit(Command::Index(files.clone())).unwrap();
    let done = event(&mut resumed);
    assert!(matches!(done.outcome, Outcome::Indexed { .. }));
    assert_eq!((done.progress.cached, done.progress.added), (50, 53));
    assert_eq!(counts.images.load(Ordering::Relaxed), 53);
    assert_eq!(done.report.unwrap().entries, 103);
    close(&mut resumed);
    for file in files {
        assert_eq!(fs::read(file.path).unwrap().len(), 17);
    }
}
#[test]
fn joint_close_waits_for_worker_then_releases_store_lease() {
    let f = Fixture::new();
    let files = f.files(103);
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let mut mock = Mock::new();
    mock.gate = Some(Gate {
        at: 51,
        entered: entered_tx,
        release: release_rx,
    });
    let counts = Arc::clone(&mock.counts);
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    service.submit(Command::Index(files)).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    service.begin_close();
    assert!(!service.finish_close());
    assert!(service.submit(Command::Clear).is_err());
    assert!(Store::open(f.index(), "mock-meaning-v1", &AtomicBool::new(false)).is_err());
    release_tx.send(()).unwrap();
    close(&mut service);
    let restored = Store::open(f.index(), "mock-meaning-v1", &AtomicBool::new(false)).unwrap();
    assert_eq!(restored.snapshot().entries().len(), 50);
    assert_eq!(counts.unloads.load(Ordering::Acquire), 1);
}
#[test]
fn changed_sources_and_failed_model_verification_do_not_publish_embeddings() {
    let f = Fixture::new();
    let files = f.files(1);
    let mut mock = Mock::new();
    mock.change = true;
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    service.submit(Command::Index(files)).unwrap();
    let skipped = event(&mut service);
    assert!(matches!(
        skipped.outcome,
        Outcome::Indexed {
            first_error: Some(_)
        }
    ));
    assert_eq!((skipped.progress.added, skipped.progress.skipped), (0, 1));
    assert!(!f.index().exists());
    close(&mut service);
    let files = f.files(2);
    let mut store = Store::open(f.index(), "mock-meaning-v1", &AtomicBool::new(false)).unwrap();
    let mut vector = [0; 512];
    vector[0] = 127;
    store
        .checkpoint(
            vec![
                focusview_semantic::index::Entry::new(
                    &files[0].path,
                    files[0].size,
                    files[0].modified_ticks,
                    &vector,
                )
                .unwrap(),
            ],
            focusview_semantic_index::UNIX_EPOCH_TICKS,
            &AtomicBool::new(false),
        )
        .unwrap();
    drop(store);
    let previous = fs::read(f.index()).unwrap();
    let mut mock = Mock::new();
    mock.fail_verify = true;
    let counts = Arc::clone(&mock.counts);
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    service.submit(Command::Index(files)).unwrap();
    assert!(matches!(event(&mut service).outcome, Outcome::Failed(_)));
    assert_eq!(counts.images.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read(f.index()).unwrap(), previous);
    close(&mut service);
}
#[test]
fn backend_panic_is_reported_and_prior_checkpoint_can_be_reopened() {
    let f = Fixture::new();
    let files = f.files(103);
    let mut mock = Mock::new();
    mock.panic_at = Some(51);
    let mut service = Service::start(f.index(), mock).unwrap();
    ready(&mut service);
    service.submit(Command::Index(files)).unwrap();
    let failed = event(&mut service);
    assert!(matches!(failed.outcome, Outcome::Failed(_)));
    assert!(failed.report.is_none());
    assert_eq!(failed.progress.checkpointed, 50);
    assert!(service.submit(Command::Clear).is_err());
    let store = Store::open(f.index(), "mock-meaning-v1", &AtomicBool::new(false)).unwrap();
    assert_eq!(store.snapshot().entries().len(), 50);
}
