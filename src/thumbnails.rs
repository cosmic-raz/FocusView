//! Optional viewport-priority thumbnails, independent of foreground decoding.
//! One lazy worker, at most 96 wanted paths, eight bounded pixel results, and a
//! 24 MiB/512-entry GPU-payload LRU. Nothing is decoded when both browsers hide.
//! Native cancellation remains cooperative, not hard codec interruption.
use crate::decoder::SourceStamp;
use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub const THUMB_EDGE: u32 = 256;
pub const MAX_WANTED: usize = 96;
pub const MAX_RESULTS: usize = 24;
pub const GPU_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 512;

pub struct ThumbPixels {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    pub stamp: SourceStamp,
}
pub(crate) fn decode_thumb(
    path: &Path,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<ThumbPixels>, String> {
    if cancel() {
        return Ok(None);
    }
    let stamp = SourceStamp::read(path)?;
    if crate::m5_formats::audio(path) {
        #[cfg(windows)]
        if let Ok(Some(native)) =
            crate::windows_imaging::shell_thumbnail::decode(path, THUMB_EDGE, &mut cancel)
        {
            if SourceStamp::read(path)? != stamp {
                return Err("Audio changed while loading thumbnail".into());
            }
            return Ok(Some(ThumbPixels {
                size: [native.width as usize, native.height as usize],
                rgba: native.rgba,
                stamp,
            }));
        }
        if cancel() {
            return Ok(None);
        }
        return Ok(Some(ThumbPixels {
            size: [1, 1],
            rgba: vec![32, 32, 32, 255],
            stamp,
        }));
    }
    #[cfg(windows)]
    if matches!(
        crate::m5_formats::classify(path),
        Some(crate::m5_formats::Route::Video)
    ) {
        let Some(native) =
            crate::windows_imaging::decode_video_thumbnail(path, THUMB_EDGE, &mut cancel)?
        else {
            return Ok(None);
        };
        if SourceStamp::read(path)? != stamp {
            return Err("Video changed while loading thumbnail".into());
        }
        return Ok(Some(ThumbPixels {
            size: [native.width as usize, native.height as usize],
            rgba: native.rgba,
            stamp,
        }));
    }

    #[cfg(windows)]
    if crate::m5_formats::classify(path) == Some(crate::m5_formats::Route::RustAvif) {
        let Some(native) = crate::m5_avif::decode(path, THUMB_EDGE, false, &mut cancel)? else {
            return Ok(None);
        };
        if SourceStamp::read(path)? != stamp {
            return Err("AVIF changed while loading thumbnail".into());
        }
        return Ok(Some(ThumbPixels {
            size: [native.width as usize, native.height as usize],
            rgba: native.rgba,
            stamp,
        }));
    }
    #[cfg(windows)]
    if crate::m5_formats::classify(path) == Some(crate::m5_formats::Route::RustJxl) {
        let Some(native) = crate::m5_jxl::decode(path, THUMB_EDGE, false, &mut cancel)? else {
            return Ok(None);
        };
        if SourceStamp::read(path)? != stamp {
            return Err("JXL changed while loading thumbnail".into());
        }
        return Ok(Some(ThumbPixels {
            size: [native.width as usize, native.height as usize],
            rgba: native.rgba,
            stamp,
        }));
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    {
        let Some(frame) = crate::m5_gif::preview(path, THUMB_EDGE, &mut cancel)? else {
            return Ok(None);
        };
        if SourceStamp::read(path)? != stamp {
            return Err("GIF changed while loading thumbnail".into());
        }
        return Ok(Some(ThumbPixels {
            size: [
                frame.pixels.width() as usize,
                frame.pixels.height() as usize,
            ],
            rgba: frame.pixels.into_raw(),
            stamp,
        }));
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
    {
        let Some(frame) = crate::m5_webp::preview(path, THUMB_EDGE, &mut cancel)? else {
            return Ok(None);
        };
        if SourceStamp::read(path)? != stamp {
            return Err("WebP changed while loading thumbnail".into());
        }
        return Ok(Some(ThumbPixels {
            size: [
                frame.pixels.width() as usize,
                frame.pixels.height() as usize,
            ],
            rgba: frame.pixels.into_raw(),
            stamp,
        }));
    }
    #[cfg(windows)]
    if crate::m5_formats::native(path) {
        if let Ok(opt) =
            crate::windows_imaging::decode_preview(path, THUMB_EDGE, 100_000_000, &mut cancel)
        {
            let Some(native) = opt else {
                return Ok(None);
            };
            if SourceStamp::read(path)? != stamp {
                return Err("Image changed while loading thumbnail".into());
            }
            return Ok(Some(ThumbPixels {
                size: [native.width as usize, native.height as usize],
                rgba: native.rgba,
                stamp,
            }));
        }
        if cancel() {
            return Ok(None);
        }
    }
    let (w, h) = image::image_dimensions(path).map_err(|e| e.to_string())?;
    // Non-native codecs still expand the source first; refuse speculative huge
    // allocations rather than making the main viewer unresponsive.
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_000_000 {
        return Err("Thumbnail requires a native reduced-resolution decoder".into());
    }
    if cancel() {
        return Ok(None);
    }
    let image = if crate::m5_formats::classify(path) == Some(crate::m5_formats::Route::PortableIcon)
    {
        crate::m5_icon::decode(path)?
    } else {
        image::ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?
    };
    if cancel() {
        return Ok(None);
    }
    let rgba = image.thumbnail(THUMB_EDGE, THUMB_EDGE).to_rgba8();
    if cancel() {
        return Ok(None);
    }
    if SourceStamp::read(path)? != stamp {
        return Err("Image changed while loading thumbnail".into());
    }
    Ok(Some(ThumbPixels {
        size: [rgba.width() as usize, rgba.height() as usize],
        rgba: rgba.into_raw(),
        stamp,
    }))
}
#[path = "thumbnails_runtime.rs"]
mod runtime;
use runtime::Worker;
#[cfg(test)]
use runtime::wanted_paths;

struct Resident {
    texture: Option<TextureHandle>,
    size: [usize; 2],
    stamp: Option<SourceStamp>,
    touched: u64,
}
impl Resident {
    fn bytes(&self) -> usize {
        if self.texture.is_some() {
            self.size[0] * self.size[1] * 4
        } else {
            0
        }
    }
}
#[derive(Clone, Copy)]
pub struct ThumbView {
    pub texture: Option<TextureId>,
    pub size: Vec2,
    pub failed: bool,
}
#[derive(Default)]
pub struct Thumbnails {
    shell: bool,
    worker: Option<Worker>,
    cache: HashMap<PathBuf, Resident>,
    used: usize,
    epoch: u64,
    tick: u64,
    requested: Vec<PathBuf>,
    visible: bool,
    closing: bool,
}
impl Thumbnails {
    /// Browser presentation follows the legacy Shell preview contract. The
    /// raster adapter remains available to independent pixel consumers/tests.
    pub fn for_browser() -> Self {
        Self {
            shell: cfg!(windows),
            ..Self::default()
        }
    }
    pub fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.cache.clear();
        self.used = 0;
        self.requested.clear();
        if let Some(worker) = &self.worker {
            worker.submit(self.epoch, vec![], true);
        }
    }
    /// Cancel stale worker results, but retain unaffected resident textures.
    pub fn invalidate(&mut self, changes: &crate::live_folder::ChangeSet) {
        self.epoch = self.epoch.wrapping_add(1);
        let remove: Vec<_> = self
            .cache
            .keys()
            .filter(|p| changes.affects(p))
            .cloned()
            .collect();
        for path in remove {
            self.remove(&path);
        }
        self.requested.clear();
        if let Some(worker) = &self.worker {
            worker.submit(self.epoch, vec![], true);
        }
    }
    pub fn begin_frame(&mut self, ctx: &egui::Context, visible: bool) {
        if self.closing {
            return;
        }
        self.requested.clear();
        if !visible {
            if self.visible {
                self.reset();
            }
            self.visible = false;
            return;
        }
        self.visible = true;
        // Upload up to 8 ready thumbnails per frame, and keep repainting while
        // more decoded results remain queued so no tile ever strands blank.
        for _ in 0..8 {
            let Some(result) = self.worker.as_ref().and_then(Worker::take) else {
                break;
            };
            if result.epoch != self.epoch {
                continue;
            }
            self.remove(&result.path);
            self.tick = self.tick.wrapping_add(1);
            let resident = match result.pixels {
                Ok(pixels) => {
                    let bytes = pixels.rgba.len();
                    if bytes > THUMB_EDGE as usize * THUMB_EDGE as usize * 4
                        || pixels.size[0] * pixels.size[1] * 4 != bytes
                    {
                        continue;
                    }
                    self.make_room(bytes);
                    let texture = ctx.load_texture(
                        format!("folder-thumb-{}-{}", self.epoch, self.tick),
                        ColorImage::from_rgba_unmultiplied(pixels.size, &pixels.rgba),
                        TextureOptions::LINEAR,
                    );
                    Resident {
                        texture: Some(texture),
                        size: pixels.size,
                        stamp: Some(pixels.stamp),
                        touched: self.tick,
                    }
                }
                Err(error) => {
                    tracing::debug!(%error,"thumbnail isolated per-file error");
                    self.make_room(0);
                    Resident {
                        texture: None,
                        size: [0, 0],
                        stamp: None,
                        touched: self.tick,
                    }
                }
            };
            self.used += resident.bytes();
            self.cache.insert(result.path, resident);
        }
        if self.worker.as_ref().is_some_and(Worker::has_results) {
            ctx.request_repaint();
        }
    }
    fn remove(&mut self, path: &Path) {
        if let Some(resident) = self.cache.remove(path) {
            self.used = self.used.saturating_sub(resident.bytes());
        }
    }
    fn make_room(&mut self, bytes: usize) {
        while self.used.saturating_add(bytes) > GPU_BYTES || self.cache.len() >= MAX_ENTRIES {
            let Some(path) = self
                .cache
                .iter()
                .min_by_key(|(_, v)| v.touched)
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            self.remove(&path);
        }
    }
    pub fn get(&mut self, path: &Path) -> ThumbView {
        if self.closing {
            return ThumbView {
                texture: None,
                size: Vec2::ZERO,
                failed: false,
            };
        }
        self.tick = self.tick.wrapping_add(1);
        if let Some(item) = self.cache.get_mut(path) {
            item.touched = self.tick;
            return ThumbView {
                texture: item.texture.as_ref().map(TextureHandle::id),
                size: egui::vec2(item.size[0] as f32, item.size[1] as f32),
                failed: item.texture.is_none(),
            };
        }
        if self.requested.len() < MAX_WANTED && !self.requested.iter().any(|p| p == path) {
            self.requested.push(path.to_path_buf());
        }
        ThumbView {
            texture: None,
            size: Vec2::ZERO,
            failed: false,
        }
    }
    pub fn validate(&mut self, path: &Path, stamp: SourceStamp) {
        if self
            .cache
            .get(path)
            .is_some_and(|item| item.stamp != Some(stamp))
        {
            self.remove(path);
        }
    }
    pub fn end_frame(&mut self, ctx: &egui::Context, paused: bool) {
        if self.closing {
            return;
        }
        if !self.visible {
            return;
        }
        if self.worker.is_none() && !self.requested.is_empty() {
            self.worker = Some(Worker::start_browser(ctx.clone(), self.shell));
        }
        if let Some(worker) = &self.worker {
            worker.submit(self.epoch, std::mem::take(&mut self.requested), paused);
        }
        if paused
            && self
                .worker
                .as_ref()
                .is_some_and(Worker::has_unfinished_work)
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }
    pub fn ready(&self) -> usize {
        self.cache.values().filter(|v| v.texture.is_some()).count()
    }
    pub fn guard_close(&mut self, requested: bool) -> Option<bool> {
        if !requested {
            return None;
        }
        self.closing = true;
        self.visible = false;
        self.requested.clear();
        if let Some(worker) = &mut self.worker {
            worker.stop();
            Some(worker.stopped())
        } else {
            Some(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn duplicate_viewport_requests_are_bounded_not_whole_folder() {
        let paths = (0..12000).map(|i| PathBuf::from(format!("image{}.png", i / 2)));
        let wanted = wanted_paths(paths);
        assert_eq!(wanted.len(), MAX_WANTED);
        assert_eq!(wanted[1], PathBuf::from("image1.png"));
    }
    #[test]
    fn thumbnail_decode_bounds_pixels_and_preserves_alpha() {
        let path = std::env::temp_dir().join(format!("fv-thumb-alpha-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(1200, 600, image::Rgba([25, 50, 75, 128]))
            .save(&path)
            .unwrap();
        let result = decode_thumb(&path, || false);
        std::fs::remove_file(path).unwrap();
        let frame = result.unwrap().unwrap();
        assert_eq!(frame.size, [256, 128]);
        assert_eq!(frame.rgba.len(), 256 * 128 * 4);
        // Native Fant downsampling can round an 8-bit color by one unit;
        // alpha must remain straight and exact for this constant-alpha source.
        for pixel in frame.rgba.as_chunks::<4>().0 {
            for (actual, expected) in pixel[..3].iter().zip([25i16, 50, 75]) {
                assert!((i16::from(*actual) - expected).abs() <= 1);
            }
            assert_eq!(pixel[3], 128);
        }
    }
    #[test]
    fn hidden_thumbnail_surface_does_not_start_a_worker() {
        let ctx = egui::Context::default();
        let mut thumbs = Thumbnails::default();
        thumbs.begin_frame(&ctx, false);
        thumbs.end_frame(&ctx, false);
        assert!(thumbs.worker.is_none());
        assert_eq!(thumbs.used, 0);
    }
    #[test]
    fn cancelled_or_corrupt_thumbnail_is_isolated() {
        assert!(
            decode_thumb(Path::new("missing.png"), || true)
                .unwrap()
                .is_none()
        );
        assert!(decode_thumb(Path::new("missing.png"), || false).is_err());
    }
    #[test]
    fn rgb_png_in_ico_uses_the_same_bounded_thumbnail_route() {
        let source = image::RgbImage::from_pixel(64, 40, image::Rgb([128, 64, 32]));
        let mut png = std::io::Cursor::new(Vec::new());
        source.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut ico = vec![0, 0, 1, 0, 1, 0, 64, 40, 0, 0, 1, 0, 24, 0];
        ico.extend_from_slice(&(png.get_ref().len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(png.get_ref());
        let path =
            std::env::temp_dir().join(format!("fv-rgb-icon-thumb-{}.ico", std::process::id()));
        std::fs::write(&path, ico).unwrap();
        let result = decode_thumb(&path, || false);
        std::fs::remove_file(path).unwrap();
        let frame = result.unwrap().unwrap();
        assert_eq!(frame.size, [256, 160]);
        assert!(
            frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [128, 64, 32, 255])
        );
    }
    #[test]
    fn worker_pauses_for_foreground_and_discards_old_folder() {
        let ctx = egui::Context::default();
        let worker = Worker::start(ctx);
        let path = std::env::temp_dir().join(format!("fv-thumb-worker-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        worker.submit(1, vec![path.clone()], true);
        std::thread::sleep(Duration::from_millis(40));
        assert!(worker.take().is_none());
        worker.submit(2, vec![path.clone()], false);
        let until = Instant::now() + Duration::from_secs(5);
        let result = loop {
            if let Some(result) = worker.take() {
                break result;
            }
            assert!(Instant::now() < until, "thumbnail worker timeout");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(result.epoch, 2);
        assert!(result.pixels.is_ok());
        worker.submit(3, vec![], true);
        drop(worker);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "manual browser UI fixtures"]
    fn emit_browser_acceptance_fixtures() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("browser-fixtures-{nonce}"));
        std::fs::create_dir_all(root.join("child-folder")).unwrap();
        std::fs::create_dir(root.join("empty-folder")).unwrap();
        for i in 1..=64u32 {
            let mut image = image::RgbaImage::from_pixel(640, 400, image::Rgba([7, 7, 7, 255]));
            for (x, y, pixel) in image.enumerate_pixels_mut() {
                if (40..600).contains(&x) && (40..360).contains(&y) {
                    *pixel = image::Rgba([
                        ((i * 31) % 220 + 25) as u8,
                        ((i * 73) % 220 + 25) as u8,
                        ((x / 32 + y / 32 + i) * 19 % 220 + 25) as u8,
                        if x > 320 && i % 3 == 0 { 128 } else { 255 },
                    ]);
                }
            }
            let path = root.join(format!("image{i}.png"));
            image.save(&path).unwrap();
            if i <= 3 {
                std::fs::copy(
                    &path,
                    root.join("child-folder").join(format!("child{i}.png")),
                )
                .unwrap();
            }
        }
        std::fs::write(root.join("image65-corrupt.png"), b"invalid png").unwrap();
        println!(
            "BROWSER_FIXTURE_IMAGE={}",
            root.join("image1.png").display()
        );
        println!("BROWSER_FIXTURE_FOLDER={}", root.display());
    }

    #[test]
    fn successful_thumbnail_payload_lru_evicts_and_releases_hidden_images() {
        let ctx = egui::Context::default();
        let mut thumbs = Thumbnails::default();
        thumbs.begin_frame(&ctx, true);
        let side = THUMB_EDGE as usize;
        let bytes = side * side * 4;
        for index in 0..160u64 {
            thumbs.make_room(bytes);
            let texture = ctx.load_texture(
                format!("thumbnail-budget-test-{index}"),
                ColorImage::from_rgba_unmultiplied([side, side], &vec![255; bytes]),
                TextureOptions::LINEAR,
            );
            thumbs.cache.insert(
                PathBuf::from(format!("image{index}.png")),
                Resident {
                    texture: Some(texture),
                    size: [side, side],
                    stamp: None,
                    touched: index,
                },
            );
            thumbs.used += bytes;
            assert!(thumbs.used <= GPU_BYTES);
            assert!(thumbs.cache.len() <= MAX_ENTRIES);
        }
        assert_eq!(thumbs.used, GPU_BYTES);
        assert_eq!(thumbs.ready(), GPU_BYTES / bytes);
        assert!(!thumbs.cache.contains_key(Path::new("image0.png")));
        thumbs.begin_frame(&ctx, false);
        assert_eq!(thumbs.used, 0);
        assert_eq!(thumbs.ready(), 0);
    }

    #[test]
    #[ignore = "manual 12000-image browser UI fixture"]
    fn emit_large_browser_validation_fixture() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("browser-large-fixtures-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("image1.png");
        image::RgbaImage::from_fn(64, 40, |x, y| {
            image::Rgba([245, (y * 5) as u8, (x * 3) as u8, 255])
        })
        .save(&first)
        .unwrap();
        let pixels = std::fs::read(&first).unwrap();
        for i in 2..=12000 {
            std::fs::write(root.join(format!("image{i}.png")), &pixels).unwrap();
        }
        println!("LARGE_BROWSER_FIXTURE_FOLDER={}", root.display());
        println!(
            "LARGE_BROWSER_FIXTURE_IMAGE={}",
            root.join("image11999.png").display()
        );
    }

    #[test]
    fn failed_entry_lru_is_also_bounded() {
        let mut t = Thumbnails::default();
        for i in 0..800 {
            t.make_room(0);
            t.cache.insert(
                PathBuf::from(format!("bad{i}")),
                Resident {
                    texture: None,
                    size: [0, 0],
                    stamp: None,
                    touched: i,
                },
            );
        }
        assert_eq!(t.cache.len(), MAX_ENTRIES);
        assert_eq!(t.used, 0);
        t.reset();
        assert!(t.cache.is_empty());
    }
}
