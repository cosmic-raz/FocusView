//! Off-UI-thread decodes with independently versioned pane requests,
//! per-pane queue coalescing and a byte-budgeted preview LRU.
use crate::model::Pane;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
#[cfg(test)]
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub const MAX_SOURCE_PIXELS: u64 = 100_000_000;
pub const MAX_PREVIEW_EDGE: u32 = 4096;
pub const PREVIEW_CACHE_BYTES: usize = 96 * 1024 * 1024;
pub const PREFETCH_MAX_SOURCE_PIXELS: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreviewSize(pub u32, pub u32);

impl PreviewSize {
    pub(crate) const fn square(edge: u32) -> Self {
        Self(edge, edge)
    }

    pub(crate) fn viewport(width: u32, height: u32) -> Self {
        let bucket = |pixels: u32| pixels.clamp(1, MAX_PREVIEW_EDGE).div_ceil(32) * 32;
        Self(bucket(width), bucket(height))
    }

    pub(crate) fn longest(self) -> u32 {
        self.0.max(self.1)
    }

    pub(crate) const fn transpose(self) -> Self {
        Self(self.1, self.0)
    }

    pub(crate) fn fit(self, width: u32, height: u32) -> (u32, u32) {
        if width <= self.0 && height <= self.1 {
            return (width, height);
        }
        let (width, height) = (u64::from(width), u64::from(height));
        let (target_width, target_height) = (u64::from(self.0), u64::from(self.1));
        if width * target_height >= height * target_width {
            let scaled_height = (height * target_width + width / 2) / width;
            (self.0, scaled_height.max(1) as u32)
        } else {
            let scaled_width = (width * target_height + height / 2) / height;
            (scaled_width.max(1) as u32, self.1)
        }
    }

    fn quick(self) -> Self {
        let edge = self.longest();
        let preview_edge = (edge * 55 / 100).clamp(384, 1024).min(edge);
        let (width, height) = Self::square(preview_edge).fit(self.0, self.1);
        Self(width, height)
    }

    fn is_satisfied_by(self, frame: &DecodedFrame) -> bool {
        let (width, height) = self.fit(frame.original_width, frame.original_height);
        frame.width >= width as usize && frame.height >= height as usize
    }
}

#[derive(Debug)]
pub struct DecodeRequest {
    pub pane: Pane,
    pub generation: u64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeBackend {
    Portable,
    ManagedWebP,
    ManagedGif,
    #[cfg(windows)]
    ManagedPng,
    #[cfg(windows)]
    ToneMappedHdr,
    #[cfg(windows)]
    RustJxl,
    #[cfg(windows)]
    RustAvif,
    #[cfg(windows)]
    WindowsNative,
}
impl DecodeBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Portable => "PORTABLE / COLOR UNMANAGED",
            Self::ManagedGif => "GIF / COLOR → sRGB / SDR8",
            Self::ManagedWebP => "WEBP / ICC + EXIF / SDR8",
            #[cfg(windows)]
            Self::ManagedPng => "PNG / COLOR → sRGB / SDR8",
            #[cfg(windows)]
            Self::ToneMappedHdr => "PQ → SDR / DISPLAY TARGET",
            #[cfg(windows)]
            Self::RustJxl => "RUST JPEG XL / sRGB / SDR8",
            #[cfg(windows)]
            Self::RustAvif => "RUST AVIF / SDR8",
            #[cfg(windows)]
            Self::WindowsNative => "WINDOWS / EXIF + sRGB",
        }
    }
}

#[derive(Debug)]
pub struct DecodedFrame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub original_width: u32,
    pub original_height: u32,
    pub file_bytes: u64,
    pub stamp: SourceStamp,
    pub backend: DecodeBackend,
    pub description: String,
    pub editor_safe: bool,
}
impl DecodedFrame {
    fn bytes(&self) -> usize {
        self.rgba.len()
    }
}

#[derive(Debug)]
pub struct DecodeResult {
    pub pane: Pane,
    pub generation: u64,
    pub path: PathBuf,
    pub frame: Result<Arc<DecodedFrame>, String>,
    pub provisional: bool,
    pub cache_hit: bool,
    pub worker_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceStamp {
    len: u64,
    modified: Option<SystemTime>,
}
impl SourceStamp {
    pub(crate) fn agrees_with(self, facts: crate::folder_index::FileFacts) -> bool {
        self.modified.is_some() && self.modified == facts.modified && self.len == facts.bytes
    }

    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let metadata = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Not a regular image file".into());
        }
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

struct Entry {
    stamp: SourceStamp,
    frame: Arc<DecodedFrame>,
    touched: u64,
}
struct PreviewCache {
    entries: HashMap<PathBuf, Entry>,
    budget: usize,
    used: usize,
    tick: u64,
}
impl PreviewCache {
    fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            used: 0,
            tick: 0,
        }
    }
    fn remove(&mut self, path: &Path) {
        if let Some(entry) = self.entries.remove(path) {
            self.used = self.used.saturating_sub(entry.frame.bytes());
        }
    }
    fn get(&mut self, path: &Path, stamp: SourceStamp) -> Option<Arc<DecodedFrame>> {
        let stale = self.entries.get(path).is_some_and(|e| e.stamp != stamp);
        if stale {
            self.remove(path);
        }
        let entry = self.entries.get_mut(path)?;
        self.tick = self.tick.wrapping_add(1);
        entry.touched = self.tick;
        Some(Arc::clone(&entry.frame))
    }

    fn get_sized(
        &mut self,
        path: &Path,
        stamp: SourceStamp,
        target: PreviewSize,
    ) -> Option<Arc<DecodedFrame>> {
        self.get(path, stamp)
            .filter(|frame| target.is_satisfied_by(frame))
    }
    fn insert(&mut self, path: PathBuf, stamp: SourceStamp, frame: Arc<DecodedFrame>) {
        self.remove(&path);
        let cost = frame.bytes();
        if cost > self.budget {
            return; // Still deliver the frame, but do not retain an extra cache reference.
        }
        while self.used.saturating_add(cost) > self.budget {
            let least = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.touched)
                .map(|(p, _)| p.clone());
            let Some(least) = least else { break };
            self.remove(&least);
        }
        self.tick = self.tick.wrapping_add(1);
        self.used += cost;
        self.entries.insert(
            path,
            Entry {
                stamp,
                frame,
                touched: self.tick,
            },
        );
    }
}

/// Route common still images through Windows' native scaled/oriented/sRGB
/// imaging pipeline. Native failures are reported, not silently downgraded to
/// an unmanaged/incorrectly oriented image. GIF and WebP retain the old path.
fn decode_at_edge<F>(
    path: &Path,
    stamp: SourceStamp,
    target: PreviewSize,
    cancelled: F,
) -> Result<Option<DecodedFrame>, String>
where
    F: FnMut() -> bool,
{
    #[cfg(windows)]
    if crate::m5_formats::native(path) {
        return crate::windows_imaging::decode_preview_sized(
            path,
            target,
            MAX_SOURCE_PIXELS,
            cancelled,
        )
        .map_err(|error| {
            if matches!(
                crate::m5_formats::classify(path),
                Some(crate::m5_formats::Route::OptionalWindows)
            ) {
                let advertised = crate::windows_imaging::installed_codecs().ok().map(|codecs| {
                    let ext = path.extension().unwrap_or_default().to_string_lossy();
                    codecs.iter().any(|c| c.extensions.iter().any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext)))
                });
                let reason = match advertised {
                    _ if error.contains("0x88982F8B") => "An installed Windows image codec failed to initialize",
                    Some(false) => "No installed Windows image decoder advertises this extension",
                    Some(true) => "An installed Windows image codec could not decode this file (corrupt or unsupported variant)",
                    None => crate::m5_formats::optional_codec_message(),
                };
                format!("{reason}: {error}")
            } else {
                error
            }
        })
        .map(|frame| {
            frame.map(|native| DecodedFrame {
                width: native.width as usize,
                height: native.height as usize,
                rgba: native.rgba,
                original_width: native.oriented_width,
                original_height: native.oriented_height,
                file_bytes: stamp.len,
                stamp,
                backend: native.backend,
                description: native.description,
                editor_safe: native.editor_safe,
            })
        });
    }
    let _ = target;
    decode_portable_with_cancel(path, stamp, cancelled)
}

#[cfg(test)]
fn decode_with_cancel(
    path: &Path,
    stamp: SourceStamp,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<DecodedFrame>, String> {
    decode_at_edge(
        path,
        stamp,
        PreviewSize::square(MAX_PREVIEW_EDGE),
        cancelled,
    )
}

/// Portable codec fallback for the formats not yet migrated. Cancellation is
/// only possible around (not inside) the synchronous image crate decode.
fn decode_portable_with_cancel<F>(
    path: &Path,
    stamp: SourceStamp,
    mut cancelled: F,
) -> Result<Option<DecodedFrame>, String>
where
    F: FnMut() -> bool,
{
    if cancelled() {
        return Ok(None);
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    {
        return crate::m5_gif::preview(path, MAX_PREVIEW_EDGE, cancelled).map(|frame| {
            frame.map(|f| DecodedFrame {
                width: f.pixels.width() as usize,
                height: f.pixels.height() as usize,
                rgba: f.pixels.into_raw(),
                original_width: f.source_size[0],
                original_height: f.source_size[1],
                file_bytes: stamp.len,
                stamp,
                backend: DecodeBackend::ManagedGif,
                description: f.description,
                editor_safe: false,
            })
        });
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webp"))
    {
        return crate::m5_webp::preview(path, MAX_PREVIEW_EDGE, cancelled).map(|frame| {
            frame.map(|f| DecodedFrame {
                width: f.pixels.width() as usize,
                height: f.pixels.height() as usize,
                rgba: f.pixels.into_raw(),
                original_width: f.source_size[0],
                original_height: f.source_size[1],
                file_bytes: stamp.len,
                stamp,
                backend: DecodeBackend::ManagedWebP,
                description: f.description,
                editor_safe: false,
            })
        });
    }
    let (w, h) = image::image_dimensions(path).map_err(|e| e.to_string())?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_SOURCE_PIXELS {
        return Err("Image exceeds the experimental decoder's 100 MP safety limit".into());
    }
    if cancelled() {
        return Ok(None);
    }
    let reader = image::ImageReader::open(path).map_err(|e| e.to_string())?;
    let reader = reader.with_guessed_format().map_err(|e| e.to_string())?;
    if cancelled() {
        return Ok(None);
    }
    // The Rust image crate currently expands full-size pixels before preview scaling.
    // We cannot abort in the middle of this call or guarantee a memory cap here.
    let source =
        if crate::m5_formats::classify(path) == Some(crate::m5_formats::Route::PortableIcon) {
            crate::m5_icon::decode(path)?
        } else {
            reader.decode().map_err(|e| e.to_string())?
        };
    if cancelled() {
        return Ok(None);
    }
    // A multi-entry icon can choose a different raster than image_dimensions.
    let (w, h) = (source.width(), source.height());
    let preview = if w > MAX_PREVIEW_EDGE || h > MAX_PREVIEW_EDGE {
        source.thumbnail(MAX_PREVIEW_EDGE, MAX_PREVIEW_EDGE)
    } else {
        source
    };
    if cancelled() {
        return Ok(None);
    }
    let rgba = preview.to_rgba8();
    if cancelled() {
        return Ok(None);
    }
    Ok(Some(DecodedFrame {
        width: rgba.width() as usize,
        height: rgba.height() as usize,
        rgba: rgba.into_raw(),
        original_width: w,
        original_height: h,
        file_bytes: stamp.len,
        stamp,
        backend: DecodeBackend::Portable,
        description: "Portable SDR8; source ICC/orientation and original depth are not normalized"
            .into(),
        editor_safe: false,
    }))
}

#[cfg(test)]
fn decode(path: &Path, stamp: SourceStamp) -> Result<DecodedFrame, String> {
    decode_with_cancel(path, stamp, || false)?.ok_or_else(|| "Unexpected cancellation".into())
}

#[path = "decoder_runtime.rs"]
mod runtime;
pub use runtime::{PrefetchControl, Requests, start_worker};

#[cfg(test)]
mod tests {
    use super::*;
    fn stamp(len: u64) -> SourceStamp {
        SourceStamp {
            len,
            modified: None,
        }
    }
    fn frame(n: usize) -> Arc<DecodedFrame> {
        Arc::new(DecodedFrame {
            width: n,
            height: 1,
            original_width: n as u32,
            original_height: 1,
            rgba: vec![0; n],
            file_bytes: n as u64,
            stamp: stamp(n as u64),
            backend: DecodeBackend::Portable,
            description:
                "Portable SDR8; source ICC/orientation and original depth are not normalized".into(),
            editor_safe: false,
        })
    }
    #[test]
    fn cache_evicts_lru_with_byte_budget() {
        let mut cache = PreviewCache::new(11);
        cache.insert("a".into(), stamp(6), frame(6));
        cache.insert("b".into(), stamp(4), frame(4));
        assert!(cache.get(Path::new("a"), stamp(6)).is_some());
        cache.insert("c".into(), stamp(5), frame(5));
        assert!(cache.get(Path::new("b"), stamp(4)).is_none());
        assert!(cache.get(Path::new("a"), stamp(6)).is_some());
        assert!(cache.used <= 11);
        cache.insert("huge".into(), stamp(100), frame(100));
        assert!(!cache.entries.contains_key(Path::new("huge")));
        assert!(cache.used <= 11);
    }
    #[test]
    fn stale_file_signature_invalidates_preview() {
        let mut cache = PreviewCache::new(1024);
        cache.insert("a".into(), stamp(4), frame(4));
        assert!(cache.get(Path::new("a"), stamp(5)).is_none());
        assert_eq!(cache.used, 0);
    }
    #[test]
    #[cfg(windows)]
    fn display_invalidation_rejects_inflight_cache_epoch_without_changing_file_identity() {
        let (_requests, _results, _latest, control) =
            start_worker(eframe::egui::Context::default());
        let cache = control.test_cache();
        let source_identity = stamp(4);
        cache
            .lock()
            .unwrap()
            .insert("same-file.png".into(), source_identity, frame(4));
        let old_epoch = control.test_epoch();
        control.invalidate_display();
        assert_ne!(control.test_epoch(), old_epoch);
        assert!(
            cache
                .lock()
                .unwrap()
                .get(Path::new("same-file.png"), source_identity)
                .is_none()
        );
        assert_eq!(cache.lock().unwrap().used, 0);
        assert_eq!(source_identity, stamp(4));
    }
    #[test]
    fn decodes_disposable_png_pixels() {
        use image::{ImageFormat, Rgba, RgbaImage};
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "focusview-decode-{}-{nonce}.png",
            std::process::id()
        ));
        let fixture = RgbaImage::from_pixel(3, 2, Rgba([12, 34, 56, 255]));
        fixture
            .save_with_format(&path, ImageFormat::Png)
            .expect("save test png");
        let stamp = SourceStamp::read(&path).expect("metadata");
        let decoded = decode(&path, stamp);
        std::fs::remove_file(&path).expect("cleanup fixture");
        let decoded = decoded.expect("decode test png");
        assert_eq!((decoded.original_width, decoded.original_height), (3, 2));
        assert_eq!((decoded.width, decoded.height), (3, 2));
        assert_eq!(decoded.rgba.len(), 3 * 2 * 4);
        assert_eq!(&decoded.rgba[..4], &[12, 34, 56, 255]);
    }
    #[test]
    fn cancellation_returns_no_frame_before_opening_file() {
        let path = Path::new("Z:/focusview/cancelled-source.png");
        let cancelled = decode_with_cancel(path, stamp(0), || true).expect("cancelled");
        assert!(cancelled.is_none());
    }

    #[test]
    fn cancellation_at_header_boundary_avoids_full_decode() {
        use image::{ImageFormat, Rgba, RgbaImage};
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "focusview-cancel-{}-{nonce}.png",
            std::process::id()
        ));
        RgbaImage::from_pixel(16, 16, Rgba([12, 34, 56, 255]))
            .save_with_format(&path, ImageFormat::Png)
            .expect("save fixture");
        let mut checkpoints = 0;
        let cancelled =
            decode_with_cancel(&path, SourceStamp::read(&path).expect("metadata"), || {
                checkpoints += 1;
                checkpoints >= 3
            });
        std::fs::remove_file(&path).expect("cleanup");
        assert!(cancelled.expect("cancel at header").is_none());
        assert_eq!(checkpoints, 3);
    }

    #[test]
    fn speculative_neighbor_decode_is_reused_by_foreground_worker() {
        use image::{ImageFormat, Rgba, RgbaImage};
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "focusview-prefetch-{}-{nonce}.png",
            std::process::id()
        ));
        let image = RgbaImage::from_pixel(32, 32, Rgba([245, 85, 26, 255]));
        image
            .save_with_format(&path, ImageFormat::Png)
            .expect("write fixture");

        let (requests, results, generations, prefetch) =
            start_worker(eframe::egui::Context::default());
        prefetch.schedule(vec![path.clone()]);
        let deadline = Instant::now() + Duration::from_secs(8);
        while prefetch.completed() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(prefetch.completed(), 1, "prefetch should finish");
        generations[Pane::Primary.index()].store(1, Ordering::Release);
        requests
            .send(DecodeRequest {
                pane: Pane::Primary,
                generation: 1,
                path: path.clone(),
            })
            .expect("foreground request");
        let response = results
            .recv_timeout(Duration::from_secs(8))
            .expect("foreground result");
        assert!(
            response.cache_hit,
            "next navigation should reuse the prefetched frame"
        );
        assert_eq!(response.frame.expect("decoded").rgba.len(), 32 * 32 * 4);
        prefetch.cancel();
        std::fs::remove_file(path).expect("cleanup fixture");
    }

    /// Same-build decoder timing only: not keyboard-to-display latency and not
    /// C# parity. Run deliberately in release mode; normal CI skips this load.
    #[cfg(windows)]
    #[test]
    #[ignore = "manual release-mode decoder benchmark"]
    fn compare_native_and_portable_large_jpeg_preview() {
        use image::{Rgb, RgbImage};
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!("native-decode-benchmark-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("synthetic-8192x4096.jpg");
        let source = RgbImage::from_fn(8192, 4096, |x, y| {
            Rgb([
                ((x / 32) % 256) as u8,
                ((y / 16) % 256) as u8,
                (((x / 64) + (y / 32)) % 256) as u8,
            ])
        });
        source.save(&path).unwrap();
        drop(source);
        let stamp = SourceStamp::read(&path).unwrap();
        // Prime native activation and codec loading, then pair AB/BA runs.
        drop(decode_with_cancel(&path, stamp, || false).unwrap().unwrap());
        drop(
            decode_portable_with_cancel(&path, stamp, || false)
                .unwrap()
                .unwrap(),
        );
        let mut native_ms = Vec::new();
        let mut portable_ms = Vec::new();
        for pair in 0..5 {
            let order = if pair % 2 == 0 {
                [true, false]
            } else {
                [false, true]
            };
            for native in order {
                let began = Instant::now();
                let frame = if native {
                    decode_with_cancel(&path, stamp, || false)
                } else {
                    decode_portable_with_cancel(&path, stamp, || false)
                }
                .unwrap()
                .unwrap();
                let elapsed = began.elapsed().as_secs_f64() * 1000.0;
                assert_eq!((frame.width, frame.height), (4096, 2048));
                assert_eq!(frame.rgba.len(), 4096 * 2048 * 4);
                if native {
                    native_ms.push(elapsed);
                } else {
                    portable_ms.push(elapsed);
                }
                drop(frame);
            }
        }
        let mut native_sorted = native_ms.clone();
        native_sorted.sort_by(f64::total_cmp);
        let mut portable_sorted = portable_ms.clone();
        portable_sorted.sort_by(f64::total_cmp);
        let report = format!(
            "{{\n  \"kind\": \"warm paired decoder-only synthetic JPEG\",\n  \"optimized_build\": {},\n  \"input_pixels\": [8192, 4096],\n  \"output_pixels\": [4096, 2048],\n  \"output_bytes\": 33554432,\n  \"pairs\": 5,\n  \"native_ms\": {:?},\n  \"portable_ms\": {:?},\n  \"native_median_ms\": {:.3},\n  \"portable_median_ms\": {:.3},\n  \"limitations\": \"Warm cached file; differing native Fant and portable thumbnail kernels; no GPU, UI, cold-start or C# comparison. Not a peak-memory measurement.\"\n}}\n",
            !cfg!(debug_assertions),
            native_ms,
            portable_ms,
            native_sorted[2],
            portable_sorted[2]
        );
        std::fs::write(root.join("report.json"), &report).unwrap();
        println!("{report}");
        println!(
            "NATIVE_BENCHMARK_REPORT={}",
            root.join("report.json").display()
        );
    }

    #[test]
    fn watch_invalidation_reloads_bytes_even_when_size_and_timestamp_are_preserved() {
        use image::{ImageFormat, Rgb, RgbImage};
        let nonce = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "fv-cache-change-{}-{nonce}.bmp",
            std::process::id()
        ));
        RgbImage::from_pixel(8, 8, Rgb([255, 0, 0]))
            .save_with_format(&path, ImageFormat::Bmp)
            .unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let (requests, results, generations, control) =
            start_worker(eframe::egui::Context::default());
        generations[0].store(1, Ordering::Release);
        requests
            .send(DecodeRequest {
                pane: Pane::Primary,
                generation: 1,
                path: path.clone(),
            })
            .unwrap();
        let first = results
            .recv_timeout(Duration::from_secs(8))
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(&first.rgba[..3], &[255, 0, 0]);
        RgbImage::from_pixel(8, 8, Rgb([0, 0, 255]))
            .save_with_format(&path, ImageFormat::Bmp)
            .unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(SourceStamp::read(&path).unwrap(), first.stamp);
        control.invalidate(&crate::live_folder::ChangeSet::full(
            path.parent().unwrap().to_path_buf(),
        ));
        generations[0].store(2, Ordering::Release);
        requests
            .send(DecodeRequest {
                pane: Pane::Primary,
                generation: 2,
                path: path.clone(),
            })
            .unwrap();
        let result = results.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(!result.cache_hit);
        assert_eq!(&result.frame.unwrap().rgba[..3], &[0, 0, 255]);
        control.cancel();
        drop(requests);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn preview_bounds() {
        assert_eq!(MAX_PREVIEW_EDGE, 4096);
        let source_pixels = 20_000u64 * 20_000;
        assert!(source_pixels > MAX_SOURCE_PIXELS);
    }

    #[test]
    fn portable_ico_decodes_png_backed_icons_without_windows_codec() {
        for image in [
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                16,
                10,
                image::Rgba([128, 64, 32, 99]),
            )),
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                16,
                10,
                image::Rgb([128, 64, 32]),
            )),
        ] {
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let png = png.into_inner();
            let mut ico = vec![0, 0, 1, 0, 1, 0, 16, 10, 0, 0, 1, 0, 32, 0];
            ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
            ico.extend_from_slice(&22u32.to_le_bytes());
            ico.extend_from_slice(&png);
            let path =
                std::env::temp_dir().join(format!("focusview-icon-{}.ico", std::process::id()));
            std::fs::write(&path, ico).unwrap();
            assert_eq!(
                crate::m5_formats::classify(&path),
                Some(crate::m5_formats::Route::PortableIcon)
            );
            let frame = decode(&path, SourceStamp::read(&path).unwrap()).unwrap();
            assert_eq!((frame.width, frame.height), (16, 10));
            assert_eq!(frame.rgba, image.to_rgba8().into_raw());
            assert!(!frame.editor_safe);
            std::fs::remove_file(path).unwrap();
        }
    }
}
