//! One lazy, cancellable editor worker: immutable source loading, latest-only
//! preview rendering, and full-resolution transactional output. Copies refuse
//! existing destinations; a distinct explicit overwrite job replaces only its
//! fingerprint-checked loaded source. No image uploads.
use crate::{
    edit_model::{MAX_EDIT_EDGE, Recipe, TonalFilter, check_size},
    edit_pixels,
};
use image::{ImageEncoder, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "edit_worker_runtime.rs"]
mod runtime;
pub use runtime::{EditWorker, ThumbSource};

pub const EDIT_PREVIEW_EDGE: u32 = 1600;
pub const FILTER_THUMB_SIZE: [u32; 2] = [108, 80];
const MAX_ENCODED_SOURCE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterThumbKey {
    pub sha256: [u8; 32],
    pub orientation: focusview_edit::Orientation,
    pub replacement_id: usize,
}

/// Center-cropped aspect-fill downscale to `FILTER_THUMB_SIZE` (`108×80`), followed by
/// rendering all 16 `TonalFilter::ALL` presets through `focusview-edit`.
pub fn render_filter_thumbnails(
    pixels: &RgbaImage,
    cancel: &dyn Fn() -> bool,
) -> Result<Box<[RgbaImage; 16]>, String> {
    canceled(&cancel)?;
    let base = aspect_fill_thumbnail(pixels, FILTER_THUMB_SIZE, cancel)?;
    let mut rendered = Vec::with_capacity(TonalFilter::ALL.len());
    for filter in TonalFilter::ALL {
        canceled(&cancel)?;
        let mut recipe = Recipe::default();
        recipe.adjustments.filter = filter;
        recipe.adjustments.filter_strength = 100.0;
        let mut thumb = edit_pixels::render(&base, &recipe, None, cancel)?;
        apply_rounded_corner_alpha(&mut thumb, 4.8);
        rendered.push(thumb);
    }
    let array: [RgbaImage; 16] = rendered
        .try_into()
        .map_err(|_| "Unexpected tonal filter count".to_owned())?;
    Ok(Box::new(array))
}

fn aspect_fill_thumbnail(
    source: &RgbaImage,
    [dst_w, dst_h]: [u32; 2],
    cancel: &dyn Fn() -> bool,
) -> Result<RgbaImage, String> {
    let src_w = source.width().max(1) as f32;
    let src_h = source.height().max(1) as f32;
    let dst_aspect = dst_w as f32 / dst_h.max(1) as f32;
    let src_aspect = src_w / src_h;
    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
        let w = src_h * dst_aspect;
        ((src_w - w) * 0.5, 0.0, w, src_h)
    } else {
        let h = src_w / dst_aspect;
        (0.0, (src_h - h) * 0.5, src_w, h)
    };
    let scale_x = crop_w / dst_w as f32;
    let scale_y = crop_h / dst_h as f32;
    // Cap supersampling taps per axis so downscaling stays crisp and sub-millisecond.
    let taps_x = (scale_x.ceil() as u32).clamp(1, 4);
    let taps_y = (scale_y.ceil() as u32).clamp(1, 4);
    let max_x = source.width().saturating_sub(1) as f32;
    let max_y = source.height().saturating_sub(1) as f32;
    let mut out = RgbaImage::new(dst_w, dst_h);
    for dy in 0..dst_h {
        if dy % 16 == 0 {
            canceled(&cancel)?;
        }
        for dx in 0..dst_w {
            let mut acc = [0.0f32; 4];
            let mut count = 0.0f32;
            for ty in 0..taps_y {
                let sy = (crop_y + (dy as f32 + (ty as f32 + 0.5) / taps_y as f32) * scale_y - 0.5)
                    .clamp(0.0, max_x.min(max_y).max(max_y));
                let sy = sy.clamp(0.0, max_y);
                let y0 = sy.floor() as u32;
                let y1 = (y0 + 1).min(source.height().saturating_sub(1));
                let fy = sy - y0 as f32;
                for tx in 0..taps_x {
                    let sx = (crop_x + (dx as f32 + (tx as f32 + 0.5) / taps_x as f32) * scale_x
                        - 0.5)
                        .clamp(0.0, max_x);
                    let x0 = sx.floor() as u32;
                    let x1 = (x0 + 1).min(source.width().saturating_sub(1));
                    let fx = sx - x0 as f32;
                    for (xx, yy, w) in [
                        (x0, y0, (1.0 - fx) * (1.0 - fy)),
                        (x1, y0, fx * (1.0 - fy)),
                        (x0, y1, (1.0 - fx) * fy),
                        (x1, y1, fx * fy),
                    ] {
                        let p = source.get_pixel(xx, yy).0;
                        let a = p[3] as f32 / 255.0;
                        // Composite transparent pixels over dark matte tile background (#18181C).
                        let r = p[0] as f32 * a + 24.0 * (1.0 - a);
                        let g = p[1] as f32 * a + 24.0 * (1.0 - a);
                        let b = p[2] as f32 * a + 28.0 * (1.0 - a);
                        acc[0] += r * w;
                        acc[1] += g * w;
                        acc[2] += b * w;
                        acc[3] += 255.0 * w;
                    }
                    count += 1.0;
                }
            }
            out.put_pixel(
                dx,
                dy,
                image::Rgba([
                    (acc[0] / count).round().clamp(0.0, 255.0) as u8,
                    (acc[1] / count).round().clamp(0.0, 255.0) as u8,
                    (acc[2] / count).round().clamp(0.0, 255.0) as u8,
                    255,
                ]),
            );
        }
    }
    Ok(out)
}

fn apply_rounded_corner_alpha(image: &mut RgbaImage, radius: f32) {
    let w = image.width() as f32;
    let h = image.height() as f32;
    let r = radius.min(w * 0.5).min(h * 0.5);
    let edge = r.ceil() as u32;
    for y in 0..image.height() {
        let cy = if y < edge {
            Some(r - (y as f32 + 0.5))
        } else if y >= image.height().saturating_sub(edge) {
            Some((y as f32 + 0.5) - (h - r))
        } else {
            None
        };
        let Some(dy) = cy else { continue };
        if dy <= 0.0 {
            continue;
        }
        for x in 0..image.width() {
            let cx = if x < edge {
                Some(r - (x as f32 + 0.5))
            } else if x >= image.width().saturating_sub(edge) {
                Some((x as f32 + 0.5) - (w - r))
            } else {
                None
            };
            let Some(dx) = cx else { continue };
            if dx <= 0.0 {
                continue;
            }
            let dist = (dx * dx + dy * dy).sqrt();
            let coverage = (r + 0.5 - dist).clamp(0.0, 1.0);
            if coverage < 1.0 {
                let p = image.get_pixel_mut(x, y);
                p[3] = (p[3] as f32 * coverage).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}
#[derive(Debug)]
pub struct EditSource {
    pub path: PathBuf,
    pub sha256: [u8; 32],
    pub pixels: RgbaImage,
    pub orientation: focusview_edit::Orientation,
}
impl EditSource {
    pub fn size(&self) -> [u32; 2] {
        [self.pixels.width(), self.pixels.height()]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExportFormat {
    #[default]
    Png,
    Jpeg,
    WebP,
    Tiff,
    Bmp,
}
impl ExportFormat {
    pub fn for_path(path: &Path) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.accepts(path))
    }
    pub const ALL: [Self; 5] = [Self::Png, Self::Jpeg, Self::WebP, Self::Tiff, Self::Bmp];
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG · LOSSLESS RGBA",
            Self::Jpeg => "JPEG · LOSSY / MATTE",
            Self::WebP => "WEBP · LOSSLESS RGBA",
            Self::Tiff => "TIFF · LOSSLESS RGBA",
            Self::Bmp => "BMP · RGB / MATTE",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Tiff => "tif",
            Self::Bmp => "bmp",
        }
    }
    fn accepts(self, path: &Path) -> bool {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            Self::Jpeg => ext == "jpg" || ext == "jpeg",
            Self::Tiff => ext == "tif" || ext == "tiff",
            _ => ext == self.extension(),
        }
    }
}
#[derive(Clone)]
pub struct ExportOptions {
    pub path: PathBuf,
    pub format: ExportFormat,
    pub quality: u8,
    pub matte: [u8; 3],
    pub allow_changed_source: bool,
}
pub enum Job {
    EraseMarkup {
        recipe: Recipe,
        paths: Vec<Vec<[f32; 2]>>,
        width_percent: f32,
    },
    Load {
        path: PathBuf,
        orientation: focusview_edit::Orientation,
    },
    Preview {
        source: Arc<EditSource>,
        recipe: Recipe,
    },
    Export {
        source: Arc<EditSource>,
        recipe: Recipe,
        options: ExportOptions,
    },
    SaveCopy {
        source: Arc<EditSource>,
        recipe: Recipe,
    },
    Overwrite {
        source: Arc<EditSource>,
        recipe: Recipe,
    },
}
pub enum Outcome {
    Erased {
        recipe: Recipe,
    },
    Loaded {
        source: Arc<EditSource>,
        preview: RgbaImage,
    },
    Preview {
        pixels: RgbaImage,
    },
    Exported {
        path: PathBuf,
        size: [u32; 2],
        recipe: Recipe,
    },
}
fn canceled(cancel: &impl Fn() -> bool) -> Result<(), String> {
    if cancel() {
        Err("Edit operation cancelled; original and existing files are unchanged.".into())
    } else {
        Ok(())
    }
}
pub fn fingerprint(path: &Path, cancel: &impl Fn() -> bool) -> Result<[u8; 32], String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("Cannot read source: {e}"))?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_ENCODED_SOURCE {
        return Err("Editor source exceeds 512 MiB encoded-file budget.".into());
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut total = 0u64;
    loop {
        canceled(cancel)?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_ENCODED_SOURCE {
            return Err("Source grew beyond the encoded-file limit.".into());
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().into())
}
fn load(
    path: &Path,
    orientation: focusview_edit::Orientation,
    cancel: &impl Fn() -> bool,
) -> Result<EditSource, String> {
    canceled(cancel)?;
    let path = path
        .canonicalize()
        .map_err(|e| format!("Cannot open edit source: {e}"))?;
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "bmp" | "dib" | "tif" | "tiff"
    ) {
        return Err("The compact editor currently accepts JPEG, PNG, BMP and TIFF still images. Animated/advanced sources remain viewer-only.".into());
    }
    let sha256 = fingerprint(&path, cancel)?;
    #[cfg(windows)]
    let pixels = {
        let native = crate::windows_imaging::decode_full(
            &path,
            MAX_EDIT_EDGE,
            crate::decoder::MAX_SOURCE_PIXELS,
            cancel,
        )?
        .ok_or("Source loading cancelled")?;
        if !native.editor_safe {
            return Err("This source has high or unknown decoded bit depth. The compact SDR8 editor cannot preserve it; viewing remains available.".into());
        }
        RgbaImage::from_raw(native.width, native.height, native.rgba)
            .ok_or("Invalid native edit-source buffer")?
    };
    #[cfg(not(windows))]
    let pixels = {
        let (w, h) = image::image_dimensions(&path).map_err(|e| e.to_string())?;
        check_size([w, h])?;
        image::open(&path).map_err(|e| e.to_string())?.into_rgba8()
    };
    check_size([pixels.width(), pixels.height()])?;
    let pixels = orientation.apply_owned(pixels, cancel)?;
    if fingerprint(&path, cancel)? != sha256 {
        return Err(
            "Source changed while opening the editor; reopen to avoid mixing versions.".into(),
        );
    }
    Ok(EditSource {
        path,
        sha256,
        pixels,
        orientation,
    })
}
fn execute(job: Job, cancel: &impl Fn() -> bool) -> Result<Outcome, String> {
    match job {
        Job::EraseMarkup {
            mut recipe,
            paths,
            width_percent,
        } => {
            recipe.strokes = focusview_edit::markup_erase::erase_crossed(
                &recipe.strokes,
                &paths,
                width_percent,
                cancel,
            )?;
            Ok(Outcome::Erased { recipe })
        }
        Job::SaveCopy { source, recipe } => {
            let options = copy_options(&source.path, cancel)?;
            let size = save_copy(&source, &recipe, &options, cancel)?;
            Ok(Outcome::Exported {
                path: options.path,
                size,
                recipe,
            })
        }
        Job::Overwrite { source, recipe } => {
            let options = ExportOptions {
                path: source.path.clone(),
                format: ExportFormat::for_path(&source.path)
                    .ok_or("This source format cannot be overwritten; save a PNG copy instead.")?,
                quality: 95,
                matte: [255; 3],
                allow_changed_source: false,
            };
            let size = save_output(&source, &recipe, &options, cancel, true)?;
            Ok(Outcome::Exported {
                path: options.path,
                size,
                recipe,
            })
        }
        Job::Load { path, orientation } => {
            let source = Arc::new(load(&path, orientation, cancel)?);
            let preview = edit_pixels::render(
                &source.pixels,
                &Recipe::default(),
                Some(EDIT_PREVIEW_EDGE),
                cancel,
            )?;
            Ok(Outcome::Loaded { source, preview })
        }
        Job::Preview { source, recipe } => {
            let pixels =
                edit_pixels::render(&source.pixels, &recipe, Some(EDIT_PREVIEW_EDGE), cancel)?;
            Ok(Outcome::Preview { pixels })
        }
        Job::Export {
            source,
            recipe,
            options,
        } => {
            let size = save_copy(&source, &recipe, &options, cancel)?;
            Ok(Outcome::Exported {
                path: options.path,
                size,
                recipe,
            })
        }
    }
}

// Runs on the editor's owned worker, never in the UI frame. The final
// no-replace commit still refuses a file created after this name was chosen.
fn copy_options(path: &Path, cancel: &impl Fn() -> bool) -> Result<ExportOptions, String> {
    let format = ExportFormat::for_path(path).unwrap_or(ExportFormat::Png);
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|_| ExportFormat::for_path(path).is_some())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| "png".into());
    let stem = path
        .file_stem()
        .ok_or("Source filename missing")?
        .to_string_lossy();
    for suffix in 1..=10_000 {
        canceled(cancel)?;
        let name = if suffix == 1 {
            format!("{stem}_edited.{extension}")
        } else {
            format!("{stem}_edited_{suffix}.{extension}")
        };
        let target = path.with_file_name(name);
        if !target.try_exists().map_err(|e| e.to_string())? {
            return Ok(ExportOptions {
                path: target,
                format,
                quality: 95,
                matte: [255; 3],
                allow_changed_source: false,
            });
        }
    }
    Err("No free edited-copy name within the 10,000-name budget. Use Save As.".into())
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
struct CancelWriter<'a, W> {
    inner: W,
    cancel: &'a dyn Fn() -> bool,
}
impl<W: Write> Write for CancelWriter<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if (self.cancel)() {
            return Err(std::io::Error::other("Export cancelled"));
        }
        self.inner.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
impl<W: std::io::Seek> std::io::Seek for CancelWriter<'_, W> {
    fn seek(&mut self, p: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(p)
    }
}
fn matte(image: &RgbaImage, color: [u8; 3]) -> image::RgbImage {
    image::RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let p = image.get_pixel(x, y);
        let a = p[3] as u32;
        image::Rgb(std::array::from_fn(|c| {
            ((p[c] as u32 * a + color[c] as u32 * (255 - a) + 127) / 255) as u8
        }))
    })
}
pub fn save_copy(
    source: &EditSource,
    recipe: &Recipe,
    options: &ExportOptions,
    cancel: &impl Fn() -> bool,
) -> Result<[u32; 2], String> {
    save_output(source, recipe, options, cancel, false)
}
fn save_output(
    source: &EditSource,
    recipe: &Recipe,
    options: &ExportOptions,
    cancel: &impl Fn() -> bool,
    overwrite: bool,
) -> Result<[u32; 2], String> {
    canceled(cancel)?;
    let size = recipe.output_size(source.size())?;
    if !options.path.is_absolute() || options.path.file_name().is_none() {
        return Err("Save a Copy requires an absolute output filename.".into());
    }
    if !options.format.accepts(&options.path) {
        return Err("The filename extension must match the selected output format.".into());
    }
    if !overwrite && crate::live_folder::same_path(&source.path, &options.path) {
        return Err(
            "The original source cannot be overwritten. Choose a new copy filename.".into(),
        );
    }
    if !overwrite && options.path.try_exists().map_err(|e| e.to_string())? {
        return Err(
            "That destination already exists. Choose a new name; nothing was overwritten.".into(),
        );
    }
    let parent = options.path.parent().ok_or("Output folder missing")?;
    let metadata = std::fs::symlink_metadata(parent)
        .map_err(|e| format!("Output folder is not accessible: {e}"))?;
    if !metadata.is_dir() {
        return Err("Output parent is not a directory.".into());
    }
    // Resolve the parent before staging; a late target collision is still
    // refused atomically by MoveFileW / hard_link (never REPLACE_EXISTING).
    let parent = parent.canonicalize().map_err(|e| e.to_string())?;
    let target = parent.join(options.path.file_name().unwrap());
    if overwrite {
        if !crate::live_folder::same_path(&source.path, &target)
            || std::fs::symlink_metadata(&target)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
        {
            return Err("Overwrite requires the loaded regular source file.".into());
        }
    } else if crate::live_folder::same_path(&source.path, &target) {
        return Err("The selected destination resolves to the original file.".into());
    }
    if !options.allow_changed_source {
        match fingerprint(&source.path,cancel){Ok(hash) if hash==source.sha256=>{},_=>return Err("The source changed or disappeared externally. Edits are retained. Explicitly enable exporting the loaded snapshot, or reopen the source.".into())}
    }
    let pixels = edit_pixels::render(&source.pixels, recipe, None, cancel)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = parent.join(format!(
        ".focusview-edit-{}-{nonce}.tmp",
        std::process::id()
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("Cannot create temporary export: {e}"))?;
    let _cleanup = Stage(dir.clone());
    let staging = dir.join("rendered-image");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)
        .map_err(|e| e.to_string())?;
    let mut writer = CancelWriter {
        inner: std::io::BufWriter::new(file),
        cancel,
    };
    match options.format {
        ExportFormat::Png => {
            let mut encoder = png::Encoder::new(&mut writer, pixels.width(), pixels.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            let mut png = encoder.write_header().map_err(|e| e.to_string())?;
            png.write_image_data(pixels.as_raw())
                .map_err(|e| e.to_string())?;
            png.finish().map_err(|e| e.to_string())?;
        }
        ExportFormat::Jpeg => {
            let rgb = matte(&pixels, options.matte);
            image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut writer,
                options.quality.clamp(1, 100),
            )
            .encode(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| e.to_string())?;
        }
        ExportFormat::WebP => image::codecs::webp::WebPEncoder::new_lossless(&mut writer)
            .write_image(
                pixels.as_raw(),
                pixels.width(),
                pixels.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| e.to_string())?,
        ExportFormat::Tiff => image::codecs::tiff::TiffEncoder::new(&mut writer)
            .write_image(
                pixels.as_raw(),
                pixels.width(),
                pixels.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| e.to_string())?,
        ExportFormat::Bmp => {
            let rgb = matte(&pixels, options.matte);
            image::codecs::bmp::BmpEncoder::new(&mut writer)
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| e.to_string())?;
        }
    }
    writer.flush().map_err(|e| e.to_string())?;
    writer
        .inner
        .get_ref()
        .sync_all()
        .map_err(|e| e.to_string())?;
    drop(writer);
    canceled(cancel)?;
    if overwrite {
        preserve_overwrite_metadata(&source.path, &staging, options.format, size);
        canceled(cancel)?;
        // Check again after encoding. A failed comparison, cancellation or
        // replacement leaves the immutable draft available to retry as a copy.
        if fingerprint(&target, cancel)? != source.sha256 {
            return Err(
                "The source changed externally; overwrite refused. Reopen it or save a copy."
                    .into(),
            );
        }
        canceled(cancel)?;
        #[cfg(windows)]
        crate::native_shell::replace_existing_file(&staging, &target)?;
        #[cfg(not(windows))]
        std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    } else {
        #[cfg(windows)]
        crate::native_shell::rename_no_replace(&staging, &target)?;
        #[cfg(not(windows))]
        {
            std::fs::hard_link(&staging, &target).map_err(|e| e.to_string())?;
            std::fs::remove_file(&staging).map_err(|e| e.to_string())?;
        }
    }
    // No cancellation failure after this point: the copy now exists.
    Ok(size)
}

const MAX_METADATA_CONTAINER_BYTES: u64 = 128 * 1024 * 1024;

/// Best-effort preservation of non-dimensional camera/text metadata on Overwrite
/// for JPEG (`APP1` EXIF/GPS/XMP + `APP13` IPTC) and PNG (`eXIf`, `tEXt`, `zTXt`, `iTXt`).
/// Resets EXIF/XMP `Orientation` to `1` (since pixels are already oriented), updates
/// EXIF pixel dimensions, and unlinks any embedded IFD1 thumbnail so cropped content never leaks.
fn preserve_overwrite_metadata(
    source_path: &Path,
    staged_path: &Path,
    format: ExportFormat,
    size: [u32; 2],
) {
    let Ok(src_meta) = std::fs::metadata(source_path) else {
        return;
    };
    let Ok(dst_meta) = std::fs::metadata(staged_path) else {
        return;
    };
    if src_meta.len() > MAX_METADATA_CONTAINER_BYTES
        || dst_meta.len() > MAX_METADATA_CONTAINER_BYTES
    {
        return;
    }
    let patched = match format {
        ExportFormat::Jpeg => {
            let (Ok(src), Ok(dst)) = (std::fs::read(source_path), std::fs::read(staged_path))
            else {
                return;
            };
            inject_jpeg_metadata(&src, &dst, size)
        }
        ExportFormat::Png => {
            let (Ok(src), Ok(dst)) = (std::fs::read(source_path), std::fs::read(staged_path))
            else {
                return;
            };
            inject_png_metadata(&src, &dst, size)
        }
        _ => None,
    };
    if let Some(bytes) = patched
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(staged_path)
    {
        if f.write_all(&bytes).is_ok() {
            let _ = f.sync_all();
        }
    }
}

fn inject_jpeg_metadata(src: &[u8], dst: &[u8], size: [u32; 2]) -> Option<Vec<u8>> {
    if src.len() < 4 || dst.len() < 4 || src[..2] != [0xFF, 0xD8] || dst[..2] != [0xFF, 0xD8] {
        return None;
    }
    let mut preserved = Vec::new();
    let mut pos = 2usize;
    while pos + 4 <= src.len() {
        if src[pos] != 0xFF {
            break;
        }
        while pos < src.len() && src[pos] == 0xFF {
            pos += 1;
        }
        if pos >= src.len() {
            break;
        }
        let marker = src[pos];
        pos += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if pos + 2 > src.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([src[pos], src[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > src.len() {
            break;
        }
        let payload = &src[pos + 2..pos + seg_len];
        if marker == 0xE1 {
            if let Some(tiff) = payload.strip_prefix(b"Exif\0\0") {
                let mut patched_tiff = tiff.to_vec();
                patch_tiff_orientation_and_dims(&mut patched_tiff, size);
                let total_len = 2 + 6 + patched_tiff.len();
                if let Ok(len16) = u16::try_from(total_len) {
                    preserved.extend_from_slice(&[0xFF, 0xE1]);
                    preserved.extend_from_slice(&len16.to_be_bytes());
                    preserved.extend_from_slice(b"Exif\0\0");
                    preserved.extend_from_slice(&patched_tiff);
                }
            } else if payload.starts_with(b"http://ns.adobe.com/xap/1.0/\0") {
                let patched_xmp = patch_xmp_orientation(payload);
                let total_len = 2 + patched_xmp.len();
                if let Ok(len16) = u16::try_from(total_len) {
                    preserved.extend_from_slice(&[0xFF, 0xE1]);
                    preserved.extend_from_slice(&len16.to_be_bytes());
                    preserved.extend_from_slice(&patched_xmp);
                }
            }
        } else if marker == 0xED {
            preserved.extend_from_slice(&[0xFF, 0xED]);
            preserved.extend_from_slice(&(seg_len as u16).to_be_bytes());
            preserved.extend_from_slice(payload);
        }
        pos += seg_len;
    }
    if preserved.is_empty() {
        return None;
    }
    // Insert right after SOI (and APP0 JFIF if present at offset 2).
    let mut insert_at = 2usize;
    if dst.len() >= 6 && dst[2] == 0xFF && dst[3] == 0xE0 {
        let app0_len = u16::from_be_bytes([dst[4], dst[5]]) as usize;
        if app0_len >= 2 && 4 + app0_len <= dst.len() {
            insert_at = 4 + app0_len;
        }
    }
    let mut out = Vec::with_capacity(dst.len() + preserved.len());
    out.extend_from_slice(&dst[..insert_at]);
    out.extend_from_slice(&preserved);
    out.extend_from_slice(&dst[insert_at..]);
    Some(out)
}

fn inject_png_metadata(src: &[u8], dst: &[u8], size: [u32; 2]) -> Option<Vec<u8>> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if !src.starts_with(SIG) || !dst.starts_with(SIG) {
        return None;
    }
    let mut preserved = Vec::new();
    let mut pos = 8usize;
    while pos + 12 <= src.len() {
        let len = u32::from_be_bytes(src[pos..pos + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = src[pos + 4..pos + 8].try_into().ok()?;
        let end = pos.checked_add(12)?.checked_add(len)?;
        if end > src.len() {
            break;
        }
        let data = &src[pos + 8..pos + 8 + len];
        if &kind == b"eXIf" {
            let mut patched = data.to_vec();
            patch_tiff_orientation_and_dims(&mut patched, size);
            write_png_chunk(&mut preserved, kind, &patched);
        } else if matches!(&kind, b"tEXt" | b"zTXt" | b"iTXt") {
            write_png_chunk(&mut preserved, kind, data);
        } else if &kind == b"IEND" {
            break;
        }
        pos = end;
    }
    if preserved.is_empty() {
        return None;
    }
    // Insert right before the first IDAT chunk in `dst`.
    let mut dpos = 8usize;
    let mut insert_at = None;
    while dpos + 12 <= dst.len() {
        let len = u32::from_be_bytes(dst[dpos..dpos + 4].try_into().ok()?) as usize;
        let kind: [u8; 4] = dst[dpos + 4..dpos + 8].try_into().ok()?;
        if &kind == b"IDAT" {
            insert_at = Some(dpos);
            break;
        }
        dpos = dpos.checked_add(12)?.checked_add(len)?;
    }
    let insert_at = insert_at?;
    let mut out = Vec::with_capacity(dst.len() + preserved.len());
    out.extend_from_slice(&dst[..insert_at]);
    out.extend_from_slice(&preserved);
    out.extend_from_slice(&dst[insert_at..]);
    Some(out)
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    let Ok(len) = u32::try_from(data.len()) else {
        return;
    };
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

fn patch_xmp_orientation(payload: &[u8]) -> Vec<u8> {
    let header = b"http://ns.adobe.com/xap/1.0/\0";
    let Some(xml_bytes) = payload.strip_prefix(header) else {
        return payload.to_vec();
    };
    let Ok(mut xml) = std::str::from_utf8(xml_bytes).map(str::to_owned) else {
        return payload.to_vec();
    };
    for old in ['2', '3', '4', '5', '6', '7', '8'] {
        xml = xml.replace(
            &format!("tiff:Orientation=\"{old}\""),
            "tiff:Orientation=\"1\"",
        );
        xml = xml.replace(&format!("tiff:Orientation='{old}'"), "tiff:Orientation='1'");
        xml = xml.replace(
            &format!("<tiff:Orientation>{old}</tiff:Orientation>"),
            "<tiff:Orientation>1</tiff:Orientation>",
        );
    }
    let mut out = Vec::with_capacity(header.len() + xml.len());
    out.extend_from_slice(header);
    out.extend_from_slice(xml.as_bytes());
    out
}

fn patch_tiff_orientation_and_dims(tiff: &mut [u8], [new_w, new_h]: [u32; 2]) {
    if tiff.len() < 8 {
        return;
    }
    let le = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return,
    };
    let r16 = |buf: &[u8], off: usize| -> u16 {
        let b = [buf[off], buf[off + 1]];
        if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let r32 = |buf: &[u8], off: usize| -> u32 {
        let b = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
        if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let w16 = |buf: &mut [u8], off: usize, v: u16| {
        let b = if le { v.to_le_bytes() } else { v.to_be_bytes() };
        buf[off..off + 2].copy_from_slice(&b);
    };
    let w32 = |buf: &mut [u8], off: usize, v: u32| {
        let b = if le { v.to_le_bytes() } else { v.to_be_bytes() };
        buf[off..off + 4].copy_from_slice(&b);
    };
    if r16(tiff, 2) != 42 {
        return;
    }
    let ifd0 = r32(tiff, 4) as usize;
    if ifd0 < 8 || ifd0.checked_add(2).is_none_or(|n| n > tiff.len()) {
        return;
    }
    let count = r16(tiff, ifd0) as usize;
    let Some(entries_end) = count
        .checked_mul(12)
        .and_then(|n| ifd0.checked_add(2 + n))
        .filter(|&end| end.checked_add(4).is_some_and(|total| total <= tiff.len()))
    else {
        return;
    };
    let mut exif_ifd = None;
    for i in 0..count {
        let off = ifd0 + 2 + i * 12;
        let tag = r16(tiff, off);
        let ty = r16(tiff, off + 2);
        let cnt = r32(tiff, off + 4);
        if tag == 0x0112 && ty == 3 && cnt == 1 {
            w16(tiff, off + 8, 1);
            w16(tiff, off + 10, 0);
        } else if (tag == 0x0100 || tag == 0x0101) && cnt == 1 {
            let dim = if tag == 0x0100 { new_w } else { new_h };
            if ty == 3 && dim <= u32::from(u16::MAX) {
                w16(tiff, off + 8, dim as u16);
                w16(tiff, off + 10, 0);
            } else if ty == 4 {
                w32(tiff, off + 8, dim);
            }
        } else if tag == 0x8769 && ty == 4 && cnt == 1 {
            exif_ifd = Some(r32(tiff, off + 8) as usize);
        }
    }
    // Unlink any stale IFD1 embedded thumbnail while keeping ExifIFD/GPSInfoIFD intact.
    w32(tiff, entries_end, 0);

    if let Some(eifd) = exif_ifd
        && eifd >= 8
        && eifd.checked_add(2).is_some_and(|n| n <= tiff.len())
    {
        let ecount = r16(tiff, eifd) as usize;
        if let Some(eend) = ecount
            .checked_mul(12)
            .and_then(|n| eifd.checked_add(2 + n))
            .filter(|&end| end <= tiff.len())
        {
            let _ = eend;
            for j in 0..ecount {
                let off = eifd + 2 + j * 12;
                let tag = r16(tiff, off);
                let ty = r16(tiff, off + 2);
                let cnt = r32(tiff, off + 4);
                if (tag == 0xA002 || tag == 0xA003) && cnt == 1 {
                    let dim = if tag == 0xA002 { new_w } else { new_h };
                    if ty == 3 && dim <= u32::from(u16::MAX) {
                        w16(tiff, off + 8, dim as u16);
                        w16(tiff, off + 10, 0);
                    } else if ty == 4 {
                        w32(tiff, off + 8, dim);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_model::*;
    use image::Rgba;
    fn fixture() -> (PathBuf, EditSource) {
        let root = std::env::temp_dir().join(format!(
            "focusview-editor-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("original.png");
        let pixels = RgbaImage::from_fn(6, 4, |x, y| {
            Rgba([
                (x * 35) as u8,
                (y * 50) as u8,
                90,
                if x == 0 { 0 } else { 128 },
            ])
        });
        pixels.save(&path).unwrap();
        let sha256 = fingerprint(&path, &|| false).unwrap();
        (
            root,
            EditSource {
                path,
                sha256,
                pixels,
                orientation: Default::default(),
            },
        )
    }
    fn opts(path: PathBuf, format: ExportFormat) -> ExportOptions {
        ExportOptions {
            path,
            format,
            quality: 95,
            matte: [255; 3],
            allow_changed_source: false,
        }
    }
    #[test]
    fn legacy_copy_names_skip_existing_files_and_openable_pixels_match_the_recipe() {
        let (root, source) = fixture();
        std::fs::write(root.join("original_edited.png"), b"keep first").unwrap();
        std::fs::write(root.join("original_edited_2.png"), b"keep second").unwrap();
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(Geometry::Clockwise, source.size())
            .unwrap();
        let expected = edit_pixels::render(&source.pixels, &recipe, None, || false).unwrap();
        let sha256 = source.sha256;
        let source_path = source.path.clone();
        let result = execute(
            Job::SaveCopy {
                source: Arc::new(source),
                recipe,
            },
            &|| false,
        )
        .unwrap();
        let Outcome::Exported { path, .. } = result else {
            panic!("copy result")
        };
        assert_eq!(path, root.join("original_edited_3.png"));
        assert_eq!(image::open(path).unwrap().to_rgba8(), expected);
        assert_eq!(fingerprint(&source_path, &|| false).unwrap(), sha256);
        assert_eq!(
            std::fs::read(root.join("original_edited.png")).unwrap(),
            b"keep first"
        );
        assert_eq!(
            std::fs::read(root.join("original_edited_2.png")).unwrap(),
            b"keep second"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_overwrite_replaces_only_the_loaded_source_with_full_recipe_pixels() {
        let (root, source) = fixture();
        let path = source.path.clone();
        let before = std::fs::read(&path).unwrap();
        let unrelated = root.join("unrelated.png");
        std::fs::write(&unrelated, b"untouched").unwrap();
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(Geometry::Clockwise, source.size())
            .unwrap();
        let expected = edit_pixels::render(&source.pixels, &recipe, None, || false).unwrap();
        let result = execute(
            Job::Overwrite {
                source: Arc::new(source),
                recipe,
            },
            &|| false,
        )
        .unwrap();
        assert!(matches!(result, Outcome::Exported { path: p, size: [4,6], .. } if p == path));
        assert_ne!(std::fs::read(&path).unwrap(), before);
        assert_eq!(image::open(&path).unwrap().to_rgba8(), expected);
        assert_eq!(std::fs::read(unrelated).unwrap(), b"untouched");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn canceled_or_externally_changed_overwrite_keeps_source_and_cleans_staging() {
        for changed in [false, true] {
            let (root, source) = fixture();
            if changed {
                std::fs::write(&source.path, b"external version").unwrap();
            }
            let before = std::fs::read(&source.path).unwrap();
            let result = execute(
                Job::Overwrite {
                    source: Arc::new(source),
                    recipe: Recipe::default(),
                },
                &|| {
                    !changed
                        && std::fs::read_dir(&root).unwrap().any(|e| {
                            e.unwrap()
                                .file_name()
                                .to_string_lossy()
                                .starts_with(".focusview-edit-")
                        })
                },
            );
            assert!(result.is_err());
            assert_eq!(std::fs::read(root.join("original.png")).unwrap(), before);
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn loaded_viewer_orientation_is_the_clean_editor_base_and_survives_full_resolution_export() {
        let (root, original) = fixture();
        let before = std::fs::read(&original.path).unwrap();
        let time = std::fs::metadata(&original.path)
            .unwrap()
            .modified()
            .unwrap();
        let raw = load(&original.path, Default::default(), &|| false).unwrap();
        for turns in 0..4 {
            for flip in [false, true] {
                let orientation = focusview_edit::Orientation::from_parts(turns, flip);
                let loaded = execute(
                    Job::Load {
                        path: original.path.clone(),
                        orientation,
                    },
                    &|| false,
                )
                .unwrap();
                let Outcome::Loaded { source, preview } = loaded else {
                    panic!("expected editor source");
                };
                assert_eq!(source.orientation, orientation);
                assert_eq!(source.sha256, original.sha256);
                assert_eq!(source.size(), orientation.dimensions(raw.size()));
                assert_eq!(preview, source.pixels);
                for y in 0..source.size()[1] {
                    for x in 0..source.size()[0] {
                        let [sx, sy] = orientation.source_pixel([x, y], raw.size()).unwrap();
                        assert_eq!(source.pixels.get_pixel(x, y), raw.pixels.get_pixel(sx, sy));
                    }
                }
                let history = crate::edit_model::History::default();
                assert!(
                    !history.dirty(),
                    "a saved viewer base is not an unsaved editor operation"
                );
                let target = root.join(format!("oriented-{}-{}.png", turns, flip));
                save_copy(
                    &source,
                    &history.current,
                    &opts(target.clone(), ExportFormat::Png),
                    &|| false,
                )
                .unwrap();
                assert_eq!(image::open(&target).unwrap().to_rgba8(), source.pixels);
            }
        }
        assert_eq!(std::fs::read(&original.path).unwrap(), before);
        assert_eq!(
            std::fs::metadata(&original.path)
                .unwrap()
                .modified()
                .unwrap(),
            time
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn png_export_is_tagged_exact_rgba_and_never_changes_original() {
        let (root, source) = fixture();
        let mut r = Recipe::default();
        r.apply_geometry(Geometry::Clockwise, source.size())
            .unwrap();
        r.apply_geometry(
            Geometry::Crop {
                x: 1,
                y: 1,
                width: 2,
                height: 3,
            },
            source.size(),
        )
        .unwrap();
        let target = root.join("copy.png");
        save_copy(
            &source,
            &r,
            &opts(target.clone(), ExportFormat::Png),
            &|| false,
        )
        .unwrap();
        assert_eq!(
            image::open(&target).unwrap().to_rgba8(),
            edit_pixels::render(&source.pixels, &r, None, || false).unwrap()
        );
        assert!(
            std::fs::read(&target)
                .unwrap()
                .windows(4)
                .any(|w| w == b"sRGB")
        );
        assert_eq!(fingerprint(&source.path, &|| false).unwrap(), source.sha256);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn source_existing_collision_and_missing_folder_are_refused() {
        let (root, source) = fixture();
        assert!(
            save_copy(
                &source,
                &Recipe::default(),
                &opts(source.path.clone(), ExportFormat::Png),
                &|| false
            )
            .is_err()
        );
        let existing = root.join("exists.png");
        std::fs::write(&existing, b"keep").unwrap();
        assert!(
            save_copy(
                &source,
                &Recipe::default(),
                &opts(existing.clone(), ExportFormat::Png),
                &|| false
            )
            .is_err()
        );
        assert_eq!(std::fs::read(existing).unwrap(), b"keep");
        assert!(
            save_copy(
                &source,
                &Recipe::default(),
                &opts(root.join("missing/copy.png"), ExportFormat::Png),
                &|| false
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn external_replacement_requires_explicit_snapshot_consent() {
        let (root, source) = fixture();
        std::fs::write(&source.path, b"changed original").unwrap();
        let mut o = opts(root.join("copy.png"), ExportFormat::Png);
        assert!(save_copy(&source, &Recipe::default(), &o, &|| false).is_err());
        o.allow_changed_source = true;
        save_copy(&source, &Recipe::default(), &o, &|| false).unwrap();
        assert_eq!(std::fs::read(&source.path).unwrap(), b"changed original");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn all_output_formats_roundtrip_dimensions_and_lossless_alpha() {
        let (root, source) = fixture();
        for f in ExportFormat::ALL {
            let path = root.join(format!("out.{}", f.extension()));
            save_copy(&source, &Recipe::default(), &opts(path.clone(), f), &|| {
                false
            })
            .unwrap();
            let decoded = image::open(&path).unwrap().to_rgba8();
            assert_eq!(decoded.dimensions(), source.pixels.dimensions());
            if matches!(
                f,
                ExportFormat::Png | ExportFormat::WebP | ExportFormat::Tiff
            ) {
                assert_eq!(decoded, source.pixels);
            }
        }
        assert_eq!(fingerprint(&source.path, &|| false).unwrap(), source.sha256);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancellation_leaves_no_target_or_staging_files() {
        let (root, source) = fixture();
        let target = root.join("never.png");
        let count = std::cell::Cell::new(0);
        let cancel = || {
            count.set(count.get() + 1);
            count.get() > 5
        };
        let _ = save_copy(
            &source,
            &Recipe::default(),
            &opts(target.clone(), ExportFormat::Png),
            &cancel,
        );
        assert!(!target.exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn filename_format_mismatch_and_relative_destinations_fail() {
        let (root, source) = fixture();
        assert!(
            save_copy(
                &source,
                &Recipe::default(),
                &opts(root.join("copy.jpg"), ExportFormat::Png),
                &|| false
            )
            .is_err()
        );
        assert!(
            save_copy(
                &source,
                &Recipe::default(),
                &opts("copy.png".into(), ExportFormat::Png),
                &|| false
            )
            .is_err()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn worker_preview_is_latest_only_and_reports_export_outcome() {
        let (root, source) = fixture();
        let worker = EditWorker::new(eframe::egui::Context::default());
        let source = Arc::new(source);
        let mut recipe = Recipe::default();
        recipe.adjustments.exposure = 1.0;
        let mut last = 0;
        for _ in 0..20 {
            last = worker
                .submit(Job::Preview {
                    source: source.clone(),
                    recipe: recipe.clone(),
                })
                .unwrap();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut got = None;
        while std::time::Instant::now() < deadline {
            if let Some(r) = worker.take() {
                got = Some(r);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (id, result) = got.expect("preview completion");
        assert_eq!(id, last);
        assert!(matches!(result, Ok(Outcome::Preview { .. })));
        drop(worker);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "manual editor native fixture generation; writes disposable artifacts only"]
    fn emit_editor_acceptance_fixtures() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!(
                "m4-editor-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_millis()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let image = RgbaImage::from_fn(960, 640, |x, y| {
            let checker = ((x / 40 + y / 40) % 2) as u8;
            Rgba([
                (x * 255 / 960) as u8,
                (y * 255 / 640) as u8,
                if checker == 0 { 240 } else { 35 },
                if x < 200 { 128 } else { 255 },
            ])
        });
        image.save(root.join("grid-alpha.png")).unwrap();
        RgbaImage::from_pixel(640, 480, Rgba([245, 85, 26, 255]))
            .save(root.join("next.png"))
            .unwrap();
        println!("EDITOR_FIXTURES={}", root.display());
    }
}
