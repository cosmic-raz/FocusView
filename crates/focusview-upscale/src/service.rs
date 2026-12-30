//! Generation returns either a bounded copy preview or an owned editor replacement.
use crate::{Enhanced, Plan, Progress, Result, Scale, Upscaler};
use focusview_analysis::Identity;
use focusview_image_output::{Destination, Source};
use focusview_raster::{Filter, InputEdits, Raster, apply_edits, decode_file, resize_output_rgba};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
};
pub enum Command {
    Generate {
        source: PathBuf,
        scale: Scale,
    },
    GenerateEdited {
        source: PathBuf,
        edits: InputEdits,
        scale: Scale,
    },
    ApplyEdited {
        source: PathBuf,
        edits: InputEdits,
        scale: Scale,
    },
    Export {
        source: Identity,
        scale: Scale,
        target: PathBuf,
    },
    Unload,
}
pub struct Preview {
    pub source: Identity,
    pub plan: Plan,
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}
pub enum Output {
    Preview(Preview),
    Applied(Enhanced),
    Exported {
        source: Identity,
        target: PathBuf,
        size: [u32; 2],
    },
    Unloaded,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Output>,
    pub cache_valid: bool,
    pub fatal: bool,
}
struct Request {
    id: u64,
    command: Command,
}
struct Cached {
    source: Source,
    image: Enhanced,
}
pub struct Service {
    tx: Option<SyncSender<Request>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Progress>>>,
    handle: Option<JoinHandle<()>>,
    busy: bool,
    active: u64,
    disconnected: bool,
}
trait Backend {
    fn generate(
        &mut self,
        raster: Raster,
        scale: Scale,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Enhanced>;
    fn unload(&mut self);
}
impl Backend for Upscaler {
    fn generate(
        &mut self,
        raster: Raster,
        scale: Scale,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Enhanced> {
        self.apply(raster, scale, cancel, progress)
    }
    fn unload(&mut self) {
        Upscaler::unload(self)
    }
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Super-resolution cancelled; no unfinished copy was published.".into())
    } else {
        Ok(())
    }
}
fn validate(command: &Command) -> Result<()> {
    let path = match command {
        Command::Generate { source, .. }
        | Command::GenerateEdited { source, .. }
        | Command::ApplyEdited { source, .. } => Some(source.as_path()),
        Command::Export { target, .. } => Some(target.as_path()),
        Command::Unload => None,
    };
    if path.is_some_and(|p| !p.is_absolute() || p.as_os_str().len() > 32768) {
        return Err("Choose an absolute bounded image filename.".into());
    }
    Ok(())
}
fn run<B: Backend>(
    command: Command,
    backend: &mut B,
    cache: &mut Option<Cached>,
    cancel: &AtomicBool,
    progress: &Mutex<Option<Progress>>,
) -> Result<Output> {
    check(cancel)?;
    match command {
        Command::Unload => {
            *cache = None;
            backend.unload();
            Ok(Output::Unloaded)
        }
        command @ (Command::Generate { .. }
        | Command::GenerateEdited { .. }
        | Command::ApplyEdited { .. }) => {
            let apply_to_editor = matches!(command, Command::ApplyEdited { .. });
            let (source, scale, edits) = match command {
                Command::Generate { source, scale } => (source, scale, None),
                Command::GenerateEdited {
                    source,
                    scale,
                    edits,
                }
                | Command::ApplyEdited {
                    source,
                    scale,
                    edits,
                } => (source, scale, Some(edits)),
                _ => unreachable!(),
            };
            *cache = None;
            let source = Source::capture(&source, cancel)?;
            if edits
                .as_ref()
                .and_then(InputEdits::source_sha256)
                .is_some_and(|digest| !source.matches_sha256(digest))
            {
                return Err("Editor source changed; reopen it before using Upscale.".into());
            }
            let mut raster = decode_file(source.identity(), cancel)?;
            if let Some(edits) = &edits {
                raster = apply_edits(raster, edits, cancel)?;
            }
            let expected = Plan::new([raster.pixels.width(), raster.pixels.height()], scale)?;
            if apply_to_editor {
                focusview_edit::edit_model::check_size(expected.target)?;
            }
            let image = backend.generate(raster, scale, cancel, &mut |p| {
                if let Ok(mut current) = progress.lock() {
                    *current = Some(p);
                }
            })?;
            if image.plan != expected
                || image.rgba.len() as u64
                    != u64::from(expected.target[0]) * u64::from(expected.target[1]) * 4
            {
                return Err("Upscale backend returned unexpected dimensions/bytes.".into());
            }
            source.verify(cancel)?;
            if apply_to_editor {
                return Ok(Output::Applied(image));
            }
            let factor = (1600. / f64::from(expected.target[0].max(expected.target[1]))).min(1.);
            let size = expected
                .target
                .map(|n| (f64::from(n) * factor).round().max(1.) as u32);
            let rgba = resize_output_rgba(
                expected.target[0],
                expected.target[1],
                &image.rgba,
                size,
                Filter::Lanczos,
                true,
                cancel,
            )?;
            source.verify(cancel)?;
            let preview = Preview {
                source: source.identity().clone(),
                plan: expected,
                size,
                rgba,
            };
            *cache = Some(Cached { source, image });
            Ok(Output::Preview(preview))
        }
        Command::Export {
            source,
            scale,
            target,
        } => {
            let result = (|| {
                let cached = cache
                    .as_ref()
                    .filter(|c| c.source.identity() == &source && c.image.plan.scale == scale)
                    .ok_or("Generate and review this source/scale before saving")?;
                let destination = Destination::new(&target)?;
                let size = cached.source.publish_png(
                    destination,
                    cached.image.plan.target,
                    &cached.image.rgba,
                    cancel,
                )?;
                Ok(Output::Exported {
                    source,
                    target,
                    size,
                })
            })();
            if result.is_err()
                && !cancel.load(Ordering::Acquire)
                && cache
                    .as_ref()
                    .is_some_and(|c| c.source.verify(cancel).is_err())
            {
                *cache = None;
            }
            result
        }
    }
}
impl Service {
    /// Explicit activation; opening a UI panel does not need a Service.
    pub fn start(models: PathBuf, runtime: PathBuf) -> Result<Self> {
        Self::start_with(move || Upscaler::new(models, runtime))
    }
    fn start_with<B: Backend + 'static, F: FnOnce() -> B + Send + 'static>(
        factory: F,
    ) -> Result<Self> {
        let (tx, commands) = mpsc::sync_channel::<Request>(1);
        let (events, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(None));
        let (c, s, p) = (cancel.clone(), stop.clone(), progress.clone());
        let handle = thread::Builder::new()
            .name("focusview-upscale".into())
            .spawn(move || {
                let mut backend = factory();
                let mut cache = None;
                while let Ok(request) = commands.recv() {
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(request.command, &mut backend, &mut cache, &c, &p)
                    }));
                    let fatal = caught.is_err();
                    if fatal {
                        cache = None;
                    }
                    let result = caught.unwrap_or_else(|_| {
                        Err("Upscale worker panicked; resources released. Start it again.".into())
                    });
                    if events
                        .try_send(Event {
                            id: request.id,
                            result,
                            cache_valid: cache.is_some(),
                            fatal,
                        })
                        .is_err()
                        || fatal
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx: Some(tx),
            rx,
            cancel,
            stop,
            progress,
            handle: Some(handle),
            busy: false,
            active: 0,
            disconnected: false,
        })
    }
    pub fn submit(&mut self, id: u64, command: Command) -> Result<()> {
        if self.busy || self.stop.load(Ordering::Acquire) || self.is_finished() {
            return Err("Upscale worker is busy or stopping.".into());
        }
        validate(&command)?;
        if matches!(
            &command,
            Command::Generate { .. }
                | Command::GenerateEdited { .. }
                | Command::ApplyEdited { .. }
                | Command::Unload
        ) && let Ok(mut p) = self.progress.lock()
        {
            *p = None;
        }
        self.cancel.store(false, Ordering::Release);
        self.tx
            .as_ref()
            .ok_or("Upscale worker stopped")?
            .try_send(Request { id, command })
            .map_err(|_| "Upscale worker unavailable")?;
        self.active = id;
        self.busy = true;
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(event) => {
                self.busy = false;
                Some(event)
            }
            Err(TryRecvError::Disconnected)
                if !self.disconnected && !self.stop.load(Ordering::Acquire) =>
            {
                self.disconnected = true;
                self.busy = false;
                Some(Event {
                    id: self.active,
                    result: Err("Upscale worker stopped unexpectedly; start it again.".into()),
                    cache_valid: false,
                    fatal: true,
                })
            }
            _ => None,
        }
    }
    pub fn progress(&self) -> Option<Progress> {
        self.progress.lock().ok().and_then(|p| *p)
    }
    pub fn is_busy(&self) -> bool {
        self.busy
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn request_stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.cancel();
        self.tx.take();
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn finish(&mut self) -> Result<()> {
        if !self.is_finished() {
            return Err("Upscale worker is still stopping.".into());
        }
        if let Some(handle) = self.handle.take() {
            handle.join().map_err(|_| "Upscale worker panicked")?;
        }
        self.busy = false;
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use focusview_edit::edit_model::{Geometry, Recipe};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        sync::atomic::{AtomicU64, AtomicUsize},
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct InspectEdited;
    struct InspectOrientation(image::RgbaImage);
    impl Backend for InspectOrientation {
        fn generate(
            &mut self,
            raster: Raster,
            scale: Scale,
            _: &AtomicBool,
            _: &mut dyn FnMut(Progress),
        ) -> Result<Enhanced> {
            assert_eq!(raster.pixels, self.0);
            assert!(raster.alpha && !raster.palette && !raster.cmyk);
            let plan = Plan::new([raster.pixels.width(), raster.pixels.height()], scale)?;
            Ok(Enhanced {
                plan,
                rgba: raster.pixels.into_raw(),
                provider: focusview_onnx::ExecutionProvider::Cpu,
            })
        }
        fn unload(&mut self) {}
    }
    #[test]
    fn every_viewer_orientation_reaches_model_worker_and_exact_reviewed_copy() {
        let f = Fixture::new();
        let pixels = image::RgbaImage::from_fn(7, 5, |x, y| {
            image::Rgba([x as u8 * 30, y as u8 * 45, 93, 127])
        });
        pixels.save(&f.path).unwrap();
        let before = fs::read(&f.path).unwrap();
        let stamp = fs::metadata(&f.path).unwrap().modified().unwrap();
        for turns in 0..4 {
            for flip in [false, true] {
                let orientation = focusview_edit::Orientation::from_parts(turns, flip);
                let [w, h] = orientation.dimensions([7, 5]);
                let expected = image::RgbaImage::from_fn(w, h, |x, y| {
                    let [sx, sy] = orientation.source_pixel([x, y], [7, 5]).unwrap();
                    *pixels.get_pixel(sx, sy)
                });
                let inspected = expected.clone();
                let mut service =
                    Service::start_with(move || InspectOrientation(inspected)).unwrap();
                service
                    .submit(
                        1,
                        Command::GenerateEdited {
                            source: f.path.clone(),
                            scale: Scale::Enhance,
                            edits: InputEdits::ViewerOrientation(orientation),
                        },
                    )
                    .unwrap();
                let Output::Preview(preview) = event(&mut service).result.unwrap() else {
                    panic!("expected preview");
                };
                assert_eq!(preview.plan.source, [w, h]);
                assert_eq!(preview.rgba, *expected.as_raw());
                let target = f.root.join(format!("orientation-{turns}-{flip}.png"));
                service
                    .submit(
                        2,
                        Command::Export {
                            source: preview.source,
                            scale: Scale::Enhance,
                            target: target.clone(),
                        },
                    )
                    .unwrap();
                assert!(
                    matches!(event(&mut service).result, Ok(Output::Exported { size, .. }) if size == [w,h])
                );
                assert_eq!(image::open(target).unwrap().to_rgba8(), expected);
            }
        }
        assert_eq!(fs::read(&f.path).unwrap(), before);
        assert_eq!(fs::metadata(&f.path).unwrap().modified().unwrap(), stamp);
    }
    impl Backend for InspectEdited {
        fn generate(
            &mut self,
            raster: Raster,
            scale: Scale,
            _: &AtomicBool,
            _: &mut dyn FnMut(Progress),
        ) -> Result<Enhanced> {
            assert_eq!(raster.pixels.dimensions(), (3, 2));
            assert!(raster.alpha && !raster.palette && !raster.cmyk);
            assert!(raster.pixels.pixels().all(|p| p.0 == [254, 254, 254, 127]));
            let plan = Plan::new([3, 2], scale)?;
            Ok(Enhanced {
                plan,
                rgba: [254, 254, 254, 127]
                    .repeat(plan.target[0] as usize * plan.target[1] as usize),
                provider: focusview_onnx::ExecutionProvider::Cpu,
            })
        }
        fn unload(&mut self) {}
    }
    #[test]
    fn edited_recipe_reaches_inference_and_reviewed_export_without_touching_source() {
        let f = Fixture::new();
        let bytes = fs::read(&f.path).unwrap();
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(
                Geometry::Resize {
                    width: 3,
                    height: 2,
                },
                [2, 2],
            )
            .unwrap();
        recipe.adjustments.exposure = 1.;
        let mut s = Service::start_with(|| InspectEdited).unwrap();
        s.submit(
            1,
            Command::GenerateEdited {
                source: f.path.clone(),
                scale: Scale::Two,
                edits: InputEdits::Snapshot {
                    orientation: Default::default(),
                    recipe,
                    source_sha256: Sha256::digest(&bytes).into(),
                },
            },
        )
        .unwrap();
        let Output::Preview(p) = event(&mut s).result.unwrap() else {
            panic!()
        };
        assert_eq!(p.plan.target, [6, 4]);
        assert!(
            p.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p == &[254, 254, 254, 127])
        );
        let target = f.root.join("edited.png");
        s.submit(
            2,
            Command::Export {
                source: p.source,
                scale: Scale::Two,
                target: target.clone(),
            },
        )
        .unwrap();
        assert!(matches!(
            event(&mut s).result,
            Ok(Output::Exported { size: [6, 4], .. })
        ));
        let proof = Source::capture(&target, &AtomicBool::new(false)).unwrap();
        let decoded = decode_file(proof.identity(), &AtomicBool::new(false)).unwrap();
        assert!(decoded.pixels.pixels().all(|p| p.0 == [254, 254, 254, 127]));
        assert_eq!(fs::read(&f.path).unwrap(), bytes);
    }
    #[test]
    fn edited_admission_checks_original_digest_even_when_size_and_mtime_are_restored() {
        let f = Fixture::new();
        let identity = Identity::capture(&f.path).unwrap();
        let mut bytes = fs::read(&f.path).unwrap();
        let digest = Sha256::digest(&bytes).into();
        let stamp = fs::metadata(&f.path).unwrap().modified().unwrap();
        bytes[0] ^= 1;
        fs::write(&f.path, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&f.path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(stamp))
            .unwrap();
        assert_eq!(Identity::capture(&f.path).unwrap(), identity);
        let (mut s, calls, _) = service(false, false);
        s.submit(
            1,
            Command::GenerateEdited {
                source: f.path.clone(),
                scale: Scale::Two,
                edits: InputEdits::Snapshot {
                    orientation: Default::default(),
                    recipe: Recipe::default(),
                    source_sha256: digest,
                },
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(matches!(e.result, Err(ref error) if error.contains("Editor source changed")));
        assert!(!e.cache_valid);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    struct Fixture {
        root: PathBuf,
        path: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "focusview-upscale-test-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let path = root.join("source.png");
            let file = fs::File::create(&path).unwrap();
            let mut png = png::Encoder::new(file, 2, 2);
            png.set_color(png::ColorType::Rgba);
            png.set_depth(png::BitDepth::Eight);
            let mut writer = png.write_header().unwrap();
            writer.write_image_data(&[127u8; 16]).unwrap();
            writer.finish().unwrap();
            Self { root, path }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            assert!(
                self.root.is_absolute()
                    && self.root.parent() == Some(std::env::temp_dir().as_path())
                    && self
                        .root
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("focusview-upscale-test-")
            );
            fs::remove_dir_all(&self.root).unwrap();
        }
    }
    struct Fake {
        calls: Arc<AtomicUsize>,
        drops: Arc<AtomicUsize>,
        block: bool,
        panic: bool,
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl Backend for Fake {
        fn generate(
            &mut self,
            raster: Raster,
            scale: Scale,
            cancel: &AtomicBool,
            progress: &mut dyn FnMut(Progress),
        ) -> Result<Enhanced> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic, "injected backend panic");
            while self.block && !cancel.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
            check(cancel)?;
            let plan = Plan::new([raster.pixels.width(), raster.pixels.height()], scale)?;
            progress(Progress {
                pass: 1,
                passes: plan.passes,
                completed: 1,
                total: 1,
            });
            Ok(Enhanced {
                plan,
                rgba: vec![42; plan.target[0] as usize * plan.target[1] as usize * 4],
                provider: focusview_onnx::ExecutionProvider::Cpu,
            })
        }
        fn unload(&mut self) {}
    }
    fn service(block: bool, panic: bool) -> (Service, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let (c, d) = (calls.clone(), drops.clone());
        (
            Service::start_with(move || Fake {
                calls: c,
                drops: d,
                block,
                panic,
            })
            .unwrap(),
            calls,
            drops,
        )
    }
    fn event(s: &mut Service) -> Event {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(e) = s.poll() {
                return e;
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn started(c: &AtomicUsize) {
        let until = Instant::now() + Duration::from_secs(3);
        while c.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(1));
        }
    }
    #[test]
    fn serial_reviewed_cache_exports_without_rerunning_and_preserves_collision() {
        let f = Fixture::new();
        let before = fs::read(&f.path).unwrap();
        let (mut s, calls, drops) = service(false, false);
        s.submit(
            1,
            Command::Generate {
                source: f.path.clone(),
                scale: Scale::Two,
            },
        )
        .unwrap();
        assert!(s.submit(2, Command::Unload).is_err());
        let e = event(&mut s);
        assert_eq!(e.id, 1);
        assert!(e.cache_valid);
        let Output::Preview(p) = e.result.unwrap() else {
            panic!()
        };
        assert_eq!(p.size, [4, 4]);
        assert_eq!(s.progress().unwrap().completed, 1);
        let target = f.root.join("new.png");
        s.submit(
            2,
            Command::Export {
                source: p.source.clone(),
                scale: Scale::Two,
                target: target.clone(),
            },
        )
        .unwrap();
        assert!(matches!(
            event(&mut s).result,
            Ok(Output::Exported { size: [4, 4], .. })
        ));
        let saved = fs::read(&target).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        s.submit(
            3,
            Command::Export {
                source: p.source.clone(),
                scale: Scale::Two,
                target: target.clone(),
            },
        )
        .unwrap();
        let error = event(&mut s);
        assert!(error.result.is_err() && error.cache_valid);
        assert_eq!(fs::read(&target).unwrap(), saved);
        s.submit(
            4,
            Command::Export {
                source: p.source,
                scale: Scale::Four,
                target: f.root.join("wrong.png"),
            },
        )
        .unwrap();
        assert!(event(&mut s).result.is_err());
        assert!(!f.root.join("wrong.png").exists());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(&f.path).unwrap(), before);
        s.submit(5, Command::Unload).unwrap();
        let unloaded = event(&mut s);
        assert!(!unloaded.cache_valid && matches!(unloaded.result, Ok(Output::Unloaded)));
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn cancellation_and_active_drop_join_backend_resources() {
        let f = Fixture::new();
        let (mut s, calls, drops) = service(true, false);
        s.submit(
            1,
            Command::Generate {
                source: f.path.clone(),
                scale: Scale::Two,
            },
        )
        .unwrap();
        started(&calls);
        s.cancel();
        let e = event(&mut s);
        assert!(e.result.is_err() && !e.cache_valid);
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        let (mut s, calls, drops) = service(true, false);
        s.submit(
            2,
            Command::Generate {
                source: f.path.clone(),
                scale: Scale::Two,
            },
        )
        .unwrap();
        started(&calls);
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn restored_source_timestamp_invalidates_reviewed_cache_before_copy() {
        let f = Fixture::new();
        let (mut s, calls, drops) = service(false, false);
        s.submit(
            1,
            Command::Generate {
                source: f.path.clone(),
                scale: Scale::Two,
            },
        )
        .unwrap();
        let Output::Preview(preview) = event(&mut s).result.unwrap() else {
            panic!()
        };
        let modified = fs::metadata(&f.path).unwrap().modified().unwrap();
        let mut bytes = fs::read(&f.path).unwrap();
        bytes[0] ^= 1;
        fs::write(&f.path, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&f.path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert!(preview.source.current());
        let target = f.root.join("stale.png");
        s.submit(
            2,
            Command::Export {
                source: preview.source,
                scale: Scale::Two,
                target: target.clone(),
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.result.is_err() && !e.cache_valid);
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn panic_and_path_admission_are_bounded() {
        let f = Fixture::new();
        let (mut s, calls, drops) = service(false, true);
        assert!(
            s.submit(
                1,
                Command::Generate {
                    source: PathBuf::from("relative.png"),
                    scale: Scale::Two
                }
            )
            .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        s.submit(
            2,
            Command::Generate {
                source: f.path.clone(),
                scale: Scale::Two,
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.fatal && e.result.is_err() && !e.cache_valid);
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}
