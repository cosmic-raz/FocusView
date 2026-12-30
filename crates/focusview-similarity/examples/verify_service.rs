//! Explicit integration proof on owned synthetic fixtures; no desktop control.
use focusview_analysis::{Backend, Command, Event, Identity, Limits, Service};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
struct Real(Arc<AtomicUsize>);
impl Backend for Real {
    fn recognize(&mut self, _: &Identity, _: &AtomicBool) -> Result<String, String> {
        Err("OCR unused in similarity proof".into())
    }
    fn hash_revision(&self) -> Option<u32> {
        Some(focusview_similarity::PREPROCESSING_REVISION)
    }
    fn average_hash(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<u64, String> {
        let value = focusview_similarity::hash_file(source, cancel)?;
        self.0.fetch_add(1, Ordering::Release);
        Ok(value)
    }
}
fn receive(worker: &mut Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Some(event) = worker.poll() {
            return event;
        }
        assert!(Instant::now() < deadline, "similarity worker deadline");
        thread::sleep(Duration::from_millis(2));
    }
}
fn stop(worker: &mut Service) {
    worker.request_stop();
    let deadline = Instant::now() + Duration::from_secs(90);
    while !worker.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    worker.finish().unwrap();
}
fn start(path: PathBuf) -> (Service, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut worker = Service::start(path, Limits::default(), move || Ok(Real(count))).unwrap();
    assert!(matches!(receive(&mut worker), Event::Ready { .. }));
    (worker, calls)
}
fn ranked(event: Event) -> Vec<(String, u32)> {
    let Event::Ready {
        generation, hits, ..
    } = event
    else {
        panic!("comparison failed: {event:?}")
    };
    assert_eq!(generation, 1);
    hits.into_iter()
        .map(|h| {
            (
                h.path.file_name().unwrap().to_string_lossy().into_owned(),
                h.distance.unwrap(),
            )
        })
        .collect()
}
fn main() {
    let workspace =
        fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    let root = workspace.join("artifacts/m6-similarity-20261027");
    assert!(root.is_dir());
    let media = root.join("media");
    let mut paths = fs::read_dir(&media)
        .unwrap()
        .map(|p| p.unwrap().path())
        .filter(|p| p.is_file())
        .collect::<Vec<_>>();
    paths.sort();
    assert!((2..=2000).contains(&paths.len()));
    let source = media.join("lcg-257x193-RGB.png");
    assert!(source.is_file());
    let scratch = root.join(format!("service-proof-{}", std::process::id()));
    fs::create_dir(&scratch).expect("unique private proof directory");
    let cache = scratch.join("analysis.ron");
    let (mut worker, calls) = start(cache.clone());
    assert!(!cache.exists());
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: paths.clone(),
        })
        .unwrap();
    let rows = ranked(receive(&mut worker));
    assert_eq!(rows.len(), (paths.len() - 1).min(50));
    assert_eq!(calls.load(Ordering::Acquire), paths.len());
    let warm = fs::read(&cache).unwrap();
    for (name, distance) in &rows {
        println!("RANK\t{name}\t{distance}");
    }
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: paths.clone(),
        })
        .unwrap();
    assert_eq!(ranked(receive(&mut worker)), rows);
    assert_eq!(calls.load(Ordering::Acquire), paths.len());
    assert_eq!(fs::read(&cache).unwrap(), warm);
    stop(&mut worker);
    let (mut worker, calls) = start(cache.clone());
    worker
        .submit(Command::Similar {
            source: source.clone(),
            candidates: paths,
        })
        .unwrap();
    assert_eq!(ranked(receive(&mut worker)), rows);
    assert_eq!(calls.load(Ordering::Acquire), 0);
    assert_eq!(fs::read(&cache).unwrap(), warm);
    // Real preprocessing must complete at least one large new image before cancel.
    let large = (0..4)
        .map(|i| workspace.join(format!("artifacts/m6-ocr-20261027/load-{i:03}.png")))
        .collect::<Vec<_>>();
    assert!(large.iter().all(|p| p.is_file()));
    worker
        .submit(Command::Similar {
            source,
            candidates: large,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    while calls.load(Ordering::Acquire) == 0 || worker.progress() == 0 {
        assert!(Instant::now() < deadline, "first real large hash deadline");
        thread::sleep(Duration::from_millis(2));
    }
    let completed = calls.load(Ordering::Acquire);
    assert!(completed < 4, "cancel must precede batch completion");
    let at = Instant::now();
    worker.cancel();
    assert!(matches!(
        receive(&mut worker),
        Event::Error { fatal: false, .. }
    ));
    assert_eq!(fs::read(&cache).unwrap(), warm);
    println!(
        "CANCEL\tcompleted={completed}\tlatency_ms={}",
        at.elapsed().as_millis()
    );
    stop(&mut worker);
    let (mut worker, _) = start(cache);
    stop(&mut worker);
    println!(
        "PASS\tfirst/repeat/restart/ranking/cancel/normal-stop\tcache={}",
        scratch.display()
    );
}
