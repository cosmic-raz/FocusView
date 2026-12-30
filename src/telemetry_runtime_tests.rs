use super::*;
use std::{
    fs,
    sync::{Mutex, atomic::AtomicUsize},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture {
    root: PathBuf,
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-histogram-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("owned-source.bin");
        fs::write(&path, b"owned source proof").unwrap();
        Self { root, path }
    }
    fn capture(&self, bitmap: Arc<dyn Bitmap>, generation: u64) -> Capture {
        Capture {
            pane: 1,
            generation,
            path: self.path.clone(),
            bitmap,
            orientation: Orientation::from_parts(1, true),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved histogram fixture: {}", self.root.display());
            return;
        }
        let root = fs::canonicalize(&self.root).unwrap();
        assert_eq!(
            root.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-histogram-")
        );
        fs::remove_file(root.join("owned-source.bin")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
struct Buffer {
    rgba: Vec<u8>,
    identity: Identity,
    calls: Arc<AtomicUsize>,
    gate: Mutex<Option<mpsc::Receiver<()>>>,
    entered: Option<mpsc::SyncSender<()>>,
}
impl Buffer {
    fn new(
        path: &std::path::Path,
        blocked: bool,
    ) -> (
        Arc<Self>,
        mpsc::Receiver<()>,
        mpsc::SyncSender<()>,
        Arc<AtomicUsize>,
    ) {
        let (enter, entered) = mpsc::sync_channel(1);
        let (release, gate) = mpsc::sync_channel(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let rgba = (0..64 * 48)
            .flat_map(|i| {
                [
                    (i * 17 % 256) as u8,
                    (i * 41 % 256) as u8,
                    (i * 73 % 256) as u8,
                    (i * 19 % 256) as u8,
                ]
            })
            .collect();
        (
            Arc::new(Self {
                rgba,
                identity: Identity::capture(path).unwrap(),
                calls: calls.clone(),
                gate: Mutex::new(blocked.then_some(gate)),
                entered: blocked.then_some(enter),
            }),
            entered,
            release,
            calls,
        )
    }
}
impl Bitmap for Buffer {
    fn dimensions(&self) -> [u32; 2] {
        [64, 48]
    }
    fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    fn is_current(&self, source: &Identity) -> bool {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(gate) = self.gate.lock().unwrap().take() {
            self.entered.as_ref().unwrap().send(()).unwrap();
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        self.identity == *source
    }
}
fn until(mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !test() {
        assert!(
            Instant::now() < deadline,
            "Histogram worker failed to acknowledge"
        );
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn coalesced_histogram_uses_latest_owned_pane_bitmap_and_drops_superseded_pixels() {
    let f = Fixture::new();
    let original = fs::read(&f.path).unwrap();
    let modified = fs::metadata(&f.path).unwrap().modified().unwrap();
    let mut runtime = Runtime::start(egui::Context::default()).unwrap();
    let (old, entered, release, _) = Buffer::new(&f.path, true);
    let weak = Arc::downgrade(&old);
    let first = runtime.request(f.capture(old.clone(), 1)).unwrap();
    drop(old);
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    let (skipped, _, _, skipped_calls) = Buffer::new(&f.path, false);
    runtime.request(f.capture(skipped, 2)).unwrap();
    let (latest, _, _, _) = Buffer::new(&f.path, false);
    let expected = Pixels::new(&latest.rgba, [64, 48])
        .unwrap()
        .histogram(Orientation::from_parts(1, true), || false)
        .unwrap()
        .rgba();
    let final_id = runtime.request(f.capture(latest, 3)).unwrap();
    release.send(()).unwrap();
    let mut results = Vec::new();
    until(|| {
        results.extend(runtime.poll().unwrap());
        results.iter().any(|e| e.id == final_id)
    });
    assert!(
        results
            .iter()
            .find(|e| e.id == first)
            .unwrap()
            .result
            .is_err()
    );
    assert_eq!(
        results
            .iter()
            .find(|e| e.id == final_id)
            .unwrap()
            .result
            .as_ref()
            .unwrap(),
        &expected
    );
    assert_eq!(
        skipped_calls.load(Ordering::Relaxed),
        0,
        "The overwritten pending capture must never run"
    );
    assert!(
        weak.upgrade().is_none(),
        "Old loaded pixels must be released"
    );
    runtime.stop();
    until(|| runtime.stopped());
    assert_eq!(fs::read(&f.path).unwrap(), original);
    assert_eq!(fs::metadata(&f.path).unwrap().modified().unwrap(), modified);
}
#[test]
fn active_histogram_stop_joins_without_a_final_result_poll_and_releases_loaded_pixels() {
    let f = Fixture::new();
    let mut runtime = Runtime::start(egui::Context::default()).unwrap();
    let (pixels, entered, release, _) = Buffer::new(&f.path, true);
    let weak = Arc::downgrade(&pixels);
    runtime.request(f.capture(pixels.clone(), 1)).unwrap();
    drop(pixels);
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    runtime.stop();
    assert!(!runtime.stopped());
    release.send(()).unwrap();
    until(|| runtime.stopped());
    assert!(weak.upgrade().is_none());
    assert_eq!(fs::read(&f.path).unwrap(), b"owned source proof");
}
#[test]
fn histogram_never_publishes_pixels_after_source_changes_during_owned_work() {
    let f = Fixture::new();
    let mut runtime = Runtime::start(egui::Context::default()).unwrap();
    let (pixels, entered, release, _) = Buffer::new(&f.path, true);
    runtime.request(f.capture(pixels, 1)).unwrap();
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    fs::write(&f.path, b"intentionally changed owned proof bytes").unwrap();
    release.send(()).unwrap();
    let mut result = None;
    until(|| {
        result = runtime.poll().unwrap().pop();
        result.is_some()
    });
    assert!(result.unwrap().result.is_err());
    runtime.stop();
    until(|| runtime.stopped());
    assert_eq!(
        fs::read(&f.path).unwrap(),
        b"intentionally changed owned proof bytes"
    );
}
