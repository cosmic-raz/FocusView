//! Source preparation never opens a model. One reviewed result stays on worker.
use crate::{Erased, Eraser, Result, Stage};
use focusview_analysis::Identity;
use focusview_image_output::{Destination, Source};
use focusview_matte::erase::Stroke;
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
    Prepare(PathBuf),
    PrepareEdited {
        source: PathBuf,
        edits: InputEdits,
    },
    Generate {
        source: Identity,
        strokes: Vec<Stroke>,
    },
    ApplyEdited {
        source: PathBuf,
        edits: InputEdits,
        strokes: Vec<Stroke>,
    },
    Export {
        source: Identity,
        review: u64,
        target: PathBuf,
    },
    Unload,
}
pub struct Preview {
    pub source: Identity,
    pub full_size: [u32; 2],
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
    pub review: Option<u64>,
}
pub enum Output {
    Preview(Preview),
    Applied(Erased),
    Exported {
        source: Identity,
        target: PathBuf,
        size: [u32; 2],
        review: u64,
    },
    Unloaded,
}
pub struct Event {
    pub id: u64,
    pub result: Result<Output>,
    pub cache_valid: bool,
    pub prepared: bool,
    pub fatal: bool,
}
struct Request {
    id: u64,
    command: Command,
}
struct Cached {
    review: u64,
    image: Erased,
}
#[derive(Default)]
struct State {
    source: Option<Source>,
    edits: Option<InputEdits>,
    cache: Option<Cached>,
}
pub struct Service {
    tx: Option<SyncSender<Request>>,
    rx: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<Stage>>>,
    handle: Option<JoinHandle<()>>,
    busy: bool,
    active: u64,
    disconnected: bool,
}
trait Backend {
    fn generate(
        &mut self,
        raster: Raster,
        strokes: &[Stroke],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Stage),
    ) -> Result<Erased>;
    fn unload(&mut self);
}
impl Backend for Eraser {
    fn generate(
        &mut self,
        raster: Raster,
        strokes: &[Stroke],
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Stage),
    ) -> Result<Erased> {
        self.apply(raster, strokes, cancel, progress)
    }
    fn unload(&mut self) {
        Eraser::unload(self)
    }
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Erase cancelled; no unfinished copy was published.".into())
    } else {
        Ok(())
    }
}
fn validate(command: &Command) -> Result<()> {
    let path = match command {
        Command::Prepare(path)
        | Command::PrepareEdited { source: path, .. }
        | Command::ApplyEdited { source: path, .. } => Some(path.as_path()),
        Command::Generate { source, .. } => Some(std::path::Path::new(&source.path)),
        Command::Export { target, .. } => Some(target.as_path()),
        Command::Unload => None,
    };
    if path.is_some_and(|p| !p.is_absolute() || p.as_os_str().len() > 32768) {
        return Err("Choose an absolute bounded image filename.".into());
    }
    if let Command::Generate { strokes, .. } | Command::ApplyEdited { strokes, .. } = command {
        // Coarse source-independent validation before queue ownership changes.
        focusview_matte::erase::plan([1, 1], strokes, &AtomicBool::new(false))?;
    }
    Ok(())
}
fn preview(
    source: &Source,
    size: [u32; 2],
    rgba: &[u8],
    review: Option<u64>,
    cancel: &AtomicBool,
) -> Result<Preview> {
    if size.contains(&0)
        || size.iter().any(|&n| n > 65535)
        || u64::from(size[0]) * u64::from(size[1]) > 100_000_000
        || u64::from(size[0]) * u64::from(size[1]) * 4 != rgba.len() as u64
    {
        return Err("Erase backend returned unexpected dimensions/bytes.".into());
    }
    let factor = (1600. / f64::from(size[0].max(size[1]))).min(1.);
    let small = size.map(|n| (f64::from(n) * factor).round().max(1.) as u32);
    let rgba = resize_output_rgba(size[0], size[1], rgba, small, Filter::Lanczos, true, cancel)?;
    source.verify(cancel)?;
    Ok(Preview {
        source: source.identity().clone(),
        full_size: size,
        size: small,
        rgba,
        review,
    })
}
fn run<B: Backend>(
    id: u64,
    command: Command,
    backend: &mut B,
    state: &mut State,
    cancel: &AtomicBool,
    progress: &Mutex<Option<Stage>>,
) -> Result<Output> {
    check(cancel)?;
    match command {
        Command::ApplyEdited {
            source,
            edits,
            strokes,
        } => {
            if let Ok(mut p) = progress.lock() {
                *p = Some(Stage::Preparing);
            }
            let expected = edits
                .source_sha256()
                .ok_or("An immutable edit snapshot is required.")?;
            let proof = Source::capture(&source, cancel)?;
            if !proof.matches_sha256(expected) {
                return Err("Editor source changed; reopen it before using Erase.".into());
            }
            Ok(Output::Applied(generate(
                backend,
                &proof,
                Some(&edits),
                &strokes,
                cancel,
                progress,
            )?))
        }
        Command::Unload => {
            *state = State::default();
            backend.unload();
            Ok(Output::Unloaded)
        }
        command @ (Command::Prepare(_) | Command::PrepareEdited { .. }) => {
            let (path, edits) = match command {
                Command::Prepare(path) => (path, None),
                Command::PrepareEdited { source, edits } => (source, Some(edits)),
                _ => unreachable!(),
            };
            *state = State::default();
            if let Ok(mut p) = progress.lock() {
                *p = Some(Stage::Preparing);
            }
            let source = Source::capture(&path, cancel)?;
            if edits
                .as_ref()
                .and_then(InputEdits::source_sha256)
                .is_some_and(|digest| !source.matches_sha256(digest))
            {
                return Err("Editor source changed; reopen it before using Erase.".into());
            }
            let mut raster = decode_file(source.identity(), cancel)?;
            if let Some(edits) = &edits {
                raster = apply_edits(raster, edits, cancel)?;
            }
            let size = [raster.pixels.width(), raster.pixels.height()];
            let out = preview(&source, size, raster.pixels.as_raw(), None, cancel)?;
            state.source = Some(source);
            state.edits = edits;
            Ok(Output::Preview(out))
        }
        Command::Generate { source, strokes } => {
            state.cache = None;
            let proof = state
                .source
                .as_ref()
                .filter(|p| p.identity() == &source)
                .ok_or("Prepare this source before erasing")?
                .clone();
            let image = generate(
                backend,
                &proof,
                state.edits.as_ref(),
                &strokes,
                cancel,
                progress,
            )?;
            let out = preview(&proof, image.size, &image.rgba, Some(id), cancel)?;
            state.cache = Some(Cached { review: id, image });
            Ok(Output::Preview(out))
        }
        Command::Export {
            source,
            review,
            target,
        } => {
            let result = (|| {
                let proof = state
                    .source
                    .as_ref()
                    .filter(|p| p.identity() == &source)
                    .ok_or("Prepare and review this source before saving")?;
                let cache = state
                    .cache
                    .as_ref()
                    .filter(|c| c.review == review)
                    .ok_or("Generate and review this mask before saving")?;
                let destination = Destination::new(&target)?;
                let size =
                    proof.publish_png(destination, cache.image.size, &cache.image.rgba, cancel)?;
                Ok(Output::Exported {
                    source,
                    review,
                    target,
                    size,
                })
            })();
            if result.is_err()
                && !cancel.load(Ordering::Acquire)
                && state
                    .source
                    .as_ref()
                    .is_some_and(|p| p.verify(cancel).is_err())
            {
                *state = State::default();
            }
            result
        }
    }
}

fn generate<B: Backend>(
    backend: &mut B,
    proof: &Source,
    edits: Option<&InputEdits>,
    strokes: &[Stroke],
    cancel: &AtomicBool,
    progress: &Mutex<Option<Stage>>,
) -> Result<Erased> {
    proof.verify(cancel)?;
    let mut raster = decode_file(proof.identity(), cancel)?;
    if let Some(edits) = edits {
        raster = apply_edits(raster, edits, cancel)?;
    }
    let size = [raster.pixels.width(), raster.pixels.height()];
    let image = backend.generate(raster, strokes, cancel, &mut |stage| {
        if let Ok(mut p) = progress.lock() {
            *p = Some(stage);
        }
    })?;
    if image.size != size || u64::from(size[0]) * u64::from(size[1]) * 4 != image.rgba.len() as u64
    {
        return Err(
            "Erase backend changed the source dimensions or returned invalid pixels.".into(),
        );
    }
    proof.verify(cancel)?;
    check(cancel)?;
    Ok(image)
}

impl Service {
    /// Explicit activation; opening a UI panel does not need a Service.
    pub fn start(models: PathBuf, runtime: PathBuf) -> Result<Self> {
        Self::start_with(move || Eraser::new(models, runtime))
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
            .name("focusview-erase".into())
            .spawn(move || {
                let mut backend = factory();
                let mut state = State::default();
                while let Ok(request) = commands.recv() {
                    if s.load(Ordering::Acquire) {
                        break;
                    }
                    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(
                            request.id,
                            request.command,
                            &mut backend,
                            &mut state,
                            &c,
                            &p,
                        )
                    }));
                    let fatal = caught.is_err();
                    if fatal {
                        state = State::default();
                    }
                    let result = caught.unwrap_or_else(|_| {
                        Err("Erase worker panicked; resources released. Start it again.".into())
                    });
                    if events
                        .try_send(Event {
                            id: request.id,
                            result,
                            cache_valid: state.cache.is_some(),
                            prepared: state.source.is_some(),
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
            return Err("Erase worker is busy or stopping.".into());
        }
        validate(&command)?;
        if matches!(
            &command,
            Command::Prepare(_)
                | Command::PrepareEdited { .. }
                | Command::Generate { .. }
                | Command::ApplyEdited { .. }
                | Command::Unload
        ) && let Ok(mut p) = self.progress.lock()
        {
            *p = None;
        }
        self.cancel.store(false, Ordering::Release);
        self.tx
            .as_ref()
            .ok_or("Erase worker stopped")?
            .try_send(Request { id, command })
            .map_err(|_| "Erase worker unavailable")?;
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
                    result: Err("Erase worker stopped unexpectedly; start it again.".into()),
                    cache_valid: false,
                    prepared: false,
                    fatal: true,
                })
            }
            _ => None,
        }
    }
    pub fn progress(&self) -> Option<Stage> {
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
            return Err("Erase worker is still stopping.".into());
        }
        if let Some(handle) = self.handle.take() {
            handle.join().map_err(|_| "Erase worker panicked")?;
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
    use focusview_matte::Point;
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        io::Write,
        sync::atomic::{AtomicU64, AtomicUsize},
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    #[test]
    fn every_viewer_orientation_binds_preparation_mask_generation_and_reviewed_copy() {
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
                let (mut service, calls, _) = service(false, false);
                service
                    .submit(
                        1,
                        Command::PrepareEdited {
                            source: f.path.clone(),
                            edits: InputEdits::ViewerOrientation(orientation),
                        },
                    )
                    .unwrap();
                let Output::Preview(preview) = event(&mut service).result.unwrap() else {
                    panic!("expected preparation");
                };
                assert_eq!(preview.full_size, [w, h]);
                assert_eq!(preview.rgba, *expected.as_raw());
                assert_eq!(
                    calls.load(Ordering::SeqCst),
                    0,
                    "preparation must remain model free"
                );
                service
                    .submit(
                        2,
                        Command::Generate {
                            source: preview.source,
                            strokes: strokes(),
                        },
                    )
                    .unwrap();
                let Output::Preview(preview) = event(&mut service).result.unwrap() else {
                    panic!("expected generation");
                };
                assert_eq!(preview.rgba, *expected.as_raw());
                assert_eq!(preview.full_size, [w, h]);
                let target = f.root.join(format!("orientation-{turns}-{flip}.png"));
                service
                    .submit(
                        3,
                        Command::Export {
                            source: preview.source,
                            review: 2,
                            target: target.clone(),
                        },
                    )
                    .unwrap();
                assert!(
                    matches!(event(&mut service).result, Ok(Output::Exported { size, .. }) if size == [w,h])
                );
                assert_eq!(image::open(target).unwrap().to_rgba8(), expected);
                assert_eq!(calls.load(Ordering::SeqCst), 1);
            }
        }
        assert_eq!(fs::read(&f.path).unwrap(), before);
        assert_eq!(fs::metadata(&f.path).unwrap().modified().unwrap(), stamp);
    }
    #[test]
    fn edited_preparation_and_masks_use_edited_dimensions_and_reapply_frozen_recipe() {
        let f = Fixture::new();
        let bytes = fs::read(&f.path).unwrap();
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(
                Geometry::Resize {
                    width: 30,
                    height: 20,
                },
                [2, 2],
            )
            .unwrap();
        recipe.adjustments.exposure = 1.;
        let (mut s, calls, _) = service(false, false);
        s.submit(
            1,
            Command::PrepareEdited {
                source: f.path.clone(),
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
        assert_eq!(p.full_size, [30, 20]);
        assert!(
            p.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p == &[254, 254, 254, 127])
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        s.submit(
            2,
            Command::Generate {
                source: p.source.clone(),
                strokes: strokes(),
            },
        )
        .unwrap();
        let Output::Preview(p) = event(&mut s).result.unwrap() else {
            panic!()
        };
        assert_eq!(p.full_size, [30, 20]);
        assert!(
            p.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p == &[254, 254, 254, 127])
        );
        let target = f.root.join("edited.png");
        s.submit(
            3,
            Command::Export {
                source: p.source,
                review: 2,
                target,
            },
        )
        .unwrap();
        assert!(matches!(
            event(&mut s).result,
            Ok(Output::Exported { size: [30, 20], .. })
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(&f.path).unwrap(), bytes);
        // Switching to unedited preparation must not retain the old recipe/mask.
        s.submit(4, Command::Prepare(f.path.clone())).unwrap();
        let Output::Preview(p) = event(&mut s).result.unwrap() else {
            panic!()
        };
        assert_eq!(p.full_size, [2, 2]);
        assert!(p.review.is_none());
        assert!(p.rgba.as_chunks::<4>().0.iter().all(|p| p == &[127; 4]));
    }
    #[test]
    fn editor_apply_requires_the_loaded_digest_and_returns_full_pixels_without_a_copy() {
        let f = Fixture::new();
        let before = fs::read(&f.path).unwrap();
        let (mut service, calls, _) = service(false, false);
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(
                Geometry::Resize {
                    width: 5,
                    height: 4,
                },
                [2, 2],
            )
            .unwrap();
        let command = |digest| Command::ApplyEdited {
            source: f.path.clone(),
            edits: InputEdits::Snapshot {
                orientation: Default::default(),
                recipe: recipe.clone(),
                source_sha256: digest,
            },
            strokes: strokes(),
        };
        service.submit(1, command([0; 32])).unwrap();
        assert!(event(&mut service).result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        service
            .submit(2, command(Sha256::digest(&before).into()))
            .unwrap();
        let event = event(&mut service);
        let Output::Applied(result) = event.result.unwrap() else {
            panic!("Missing applied pixels")
        };
        assert_eq!(result.size, [5, 4]);
        assert_eq!(result.rgba.len(), 80);
        assert!(!event.cache_valid && !event.prepared);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(&f.path).unwrap(), before);
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
    }

    #[test]
    fn edited_preparation_refuses_a_different_loaded_digest_before_decoding() {
        let f = Fixture::new();
        let mut bytes = fs::read(&f.path).unwrap();
        let digest = Sha256::digest(&bytes).into();
        let identity = Identity::capture(&f.path).unwrap();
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
            Command::PrepareEdited {
                source: f.path.clone(),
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
        assert!(!e.prepared && !e.cache_valid);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    struct Fixture {
        root: PathBuf,
        path: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "focusview-erase-test-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let path = root.join("source.png");
            let mut encoder = png::Encoder::new(fs::File::create(&path).unwrap(), 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&[127; 16]).unwrap();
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
                        .starts_with("focusview-erase-test-")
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
            strokes: &[Stroke],
            cancel: &AtomicBool,
            _: &mut dyn FnMut(Stage),
        ) -> Result<Erased> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic, "deliberate backend panic");
            if self.block {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(2));
                }
                check(cancel)?;
                return Err("Missed cancellation deadline".into());
            }
            let size = [raster.pixels.width(), raster.pixels.height()];
            let context = focusview_matte::erase::plan(size, strokes, cancel)?;
            Ok(Erased {
                size,
                context,
                rgba: raster.pixels.into_raw(),
            })
        }
        fn unload(&mut self) {}
    }
    fn strokes() -> Vec<Stroke> {
        vec![Stroke {
            radius: 0.05,
            points: vec![Point { x: 0.5, y: 0.5 }],
        }]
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
    fn event(service: &mut Service) -> Event {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(e) = service.poll() {
                return e;
            }
            assert!(Instant::now() < deadline, "worker reply deadline");
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn prepared(service: &mut Service, fixture: &Fixture) -> Identity {
        service
            .submit(1, Command::Prepare(fixture.path.clone()))
            .unwrap();
        let e = event(service);
        assert!(e.prepared && !e.cache_valid);
        let Output::Preview(p) = e.result.unwrap() else {
            panic!("preview expected")
        };
        assert!(p.review.is_none());
        assert_eq!(p.full_size, [2, 2]);
        p.source
    }
    #[test]
    fn preparation_is_model_free_and_export_uses_only_the_reviewed_cache() {
        let f = Fixture::new();
        let original = fs::read(&f.path).unwrap();
        let (mut s, calls, drops) = service(false, false);
        let source = prepared(&mut s, &f);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        s.submit(
            2,
            Command::Generate {
                source: source.clone(),
                strokes: strokes(),
            },
        )
        .unwrap();
        assert!(s.submit(3, Command::Unload).is_err());
        let e = event(&mut s);
        assert!(e.cache_valid);
        let Output::Preview(p) = e.result.unwrap() else {
            panic!()
        };
        assert_eq!(p.review, Some(2));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let target = f.root.join("copy.png");
        s.submit(
            3,
            Command::Export {
                source: source.clone(),
                review: 99,
                target: target.clone(),
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.result.is_err() && e.cache_valid && !target.exists());
        s.submit(
            4,
            Command::Export {
                source: source.clone(),
                review: 2,
                target: target.clone(),
            },
        )
        .unwrap();
        assert!(matches!(
            event(&mut s).result,
            Ok(Output::Exported { review: 2, .. })
        ));
        let bytes = fs::read(&target).unwrap();
        s.submit(
            5,
            Command::Export {
                source,
                review: 2,
                target: target.clone(),
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.result.is_err() && e.cache_valid);
        assert_eq!(fs::read(target).unwrap(), bytes);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(&f.path).unwrap(), original);
        s.submit(6, Command::Unload).unwrap();
        let e = event(&mut s);
        assert!(matches!(e.result, Ok(Output::Unloaded)) && !e.prepared && !e.cache_valid);
        drop(s);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn changed_bytes_with_restored_timestamp_invalidate_prepared_source_and_cache() {
        let f = Fixture::new();
        let (mut s, _, _) = service(false, false);
        let source = prepared(&mut s, &f);
        s.submit(
            2,
            Command::Generate {
                source: source.clone(),
                strokes: strokes(),
            },
        )
        .unwrap();
        assert!(event(&mut s).result.is_ok());
        let stamp = fs::metadata(&f.path).unwrap().modified().unwrap();
        let mut bytes = fs::read(&f.path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let mut file = fs::OpenOptions::new().write(true).open(&f.path).unwrap();
        file.write_all(&bytes).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(stamp))
            .unwrap();
        drop(file);
        assert_eq!(Identity::capture(&f.path).unwrap(), source);
        let target = f.root.join("changed.png");
        s.submit(
            3,
            Command::Export {
                source,
                review: 2,
                target: target.clone(),
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.result.is_err() && !e.cache_valid && !e.prepared && !target.exists());
    }
    #[test]
    fn active_drop_cancels_and_joins_backend_resources() {
        let f = Fixture::new();
        let (mut s, calls, drops) = service(true, false);
        let source = prepared(&mut s, &f);
        s.submit(
            2,
            Command::Generate {
                source,
                strokes: strokes(),
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        let start = Instant::now();
        drop(s);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn invalid_requests_and_backend_panic_are_bounded() {
        let f = Fixture::new();
        let (mut s, _, drops) = service(false, true);
        assert!(
            s.submit(0, Command::Prepare(PathBuf::from("relative.png")))
                .is_err()
        );
        let source = prepared(&mut s, &f);
        assert!(
            s.submit(
                2,
                Command::Generate {
                    source: source.clone(),
                    strokes: vec![]
                }
            )
            .is_err()
        );
        s.submit(
            3,
            Command::Generate {
                source,
                strokes: strokes(),
            },
        )
        .unwrap();
        let e = event(&mut s);
        assert!(e.fatal && e.result.is_err() && !e.prepared && !e.cache_valid);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !s.is_finished() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        s.finish().unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(s.submit(4, Command::Unload).is_err());
    }
}
