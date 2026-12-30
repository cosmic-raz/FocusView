//! Real Windows OCR batch cancellation on owned synthetic files. No desktop input.
use focusview_analysis::{Backend, Command, Event, Identity, Limits, Service, Store};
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
struct Real {
    native: focusview_ocr_windows::NativeOcr,
    completed: Arc<AtomicUsize>,
}
impl Backend for Real {
    fn recognize(
        &mut self,
        source: &Identity,
        cancel: &AtomicBool,
    ) -> focusview_analysis::Result<String> {
        let text = self.native.recognize(source, cancel)?;
        self.completed.fetch_add(1, Ordering::Release);
        Ok(text)
    }
}
fn receive(worker: &mut Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(event) = worker.poll() {
            return event;
        }
        assert!(Instant::now() < deadline, "native worker deadline");
        thread::sleep(Duration::from_millis(2));
    }
}
fn main() {
    let root = fs::canonicalize(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/m6-ocr-20261027"),
    )
    .unwrap();
    let source_cache = root.join("state/analysis.ron");
    let original = fs::read(&source_cache).unwrap();
    assert!(original.len() < 2 * 1024 * 1024);
    let scratch = root.join(format!("backend-cancel-{}", std::process::id()));
    fs::create_dir(&scratch).expect("unique private proof directory");
    let path = scratch.join("analysis.ron");
    fs::copy(&source_cache, &path).unwrap();
    let images: Vec<PathBuf> = (0..512)
        .map(|i| root.join(format!("load-{i:03}.png")))
        .collect();
    assert!(images.iter().all(|p| p.is_file()));
    let completed = Arc::new(AtomicUsize::new(0));
    let count = completed.clone();
    let mut worker = Service::start(path.clone(), Limits::default(), move || {
        Ok(Real {
            native: focusview_ocr_windows::NativeOcr,
            completed: count,
        })
    })
    .unwrap();
    assert!(matches!(
        receive(&mut worker),
        Event::Ready {
            generation: 3,
            entries: 133,
            ..
        }
    ));
    for cycle in 0..3 {
        let before = completed.load(Ordering::Acquire);
        worker.submit(Command::Recognize(images.clone())).unwrap();
        let started = Instant::now();
        while completed.load(Ordering::Acquire) <= before || worker.progress() == 0 {
            assert!(started.elapsed() < Duration::from_secs(60));
            assert!(!worker.is_finished(), "worker must still be live");
            thread::sleep(Duration::from_millis(2));
        }
        worker.cancel();
        let event = receive(&mut worker);
        assert!(
            matches!(&event,Event::Error{message,fatal:false} if message.to_lowercase().contains("cancel")),
            "must cancel before completion: {event:?}"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            original,
            "cancel publishes no partial OCR updates"
        );
        println!(
            "cycle={cycle} real_recognitions={} processed={} cancelled=true cache_unchanged=true elapsed_ms={}",
            completed.load(Ordering::Acquire) - before,
            worker.progress(),
            started.elapsed().as_millis()
        );
    }
    worker.request_stop();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !worker.is_finished() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    worker.finish().unwrap();
    let (store, snapshot) = Store::open(path, Limits::default()).unwrap();
    assert_eq!(snapshot.generation, 3);
    assert_eq!(snapshot.entries.len(), 133);
    drop(store);
    assert_eq!(
        fs::read(source_cache).unwrap(),
        original,
        "live UI checkpoint preserved"
    );
    println!(
        "Native-backed cancellation cycles=3; normal worker shutdown and reopen passed; UI interaction not exercised."
    );
}
