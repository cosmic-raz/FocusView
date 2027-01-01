//! Metadata-free upload derivatives and privately owned generated-image review.
//! All decode/render/resize/export work belongs on an explicit worker.
use crate::*;
use focusview_cloud::chat::ImagePayload;
use focusview_edit::InputEdits;
use focusview_image_output::{Destination, Source};
use image::{RgbaImage, codecs::jpeg::JpegEncoder};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
static NONCE: AtomicU64 = AtomicU64::new(0);
#[derive(Clone, Debug, PartialEq)]
pub enum Annotation {
    Freehand(Vec<[f32; 2]>),
    Box([f32; 2], [f32; 2]),
    Arrow([f32; 2], [f32; 2]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub path: PathBuf,
    pub edits: Option<InputEdits>,
}
pub struct Prepared {
    pub payload: ImagePayload,
    pub size: [u32; 2],
    pub source: Source,
    pub preview: Arc<RgbaImage>,
}
impl Prepared {
    pub fn verify(&self, cancel: &Cancellation) -> Result<()> {
        focusview_cloud::check(cancel)?;
        self.source
            .verify(cancel.flag())
            .map_err(|_| Error::InvalidRequest)
    }
}
pub fn prepare(input: &Input, cancel: &Cancellation) -> Result<Prepared> {
    prepare_with_annotations(input, &[], cancel)
}
pub fn prepare_with_annotations(
    input: &Input,
    annotations: &[Annotation],
    cancel: &Cancellation,
) -> Result<Prepared> {
    focusview_cloud::check(cancel)?;
    let source = Source::capture(&input.path, cancel.flag()).map_err(|_| Error::InvalidRequest)?;
    if input
        .edits
        .as_ref()
        .and_then(InputEdits::source_sha256)
        .is_some_and(|digest| !source.matches_sha256(digest))
    {
        return Err(Error::InvalidRequest);
    }
    let mut raster = focusview_raster::decode_file(source.identity(), cancel.flag())
        .map_err(|_| Error::InvalidRequest)?;
    focusview_raster::normalize_cmyk(&mut raster, cancel.flag())
        .map_err(|_| Error::InvalidRequest)?;
    if let Some(edits) = &input.edits {
        raster = focusview_raster::apply_edits(raster, edits, cancel.flag())
            .map_err(|_| Error::InvalidRequest)?;
    }
    let mut pixels = resize(raster.pixels, 1568, cancel)?;
    focusview_raster::flatten_q8(pixels.as_mut(), false, true, [255; 4], cancel.flag())
        .map_err(|_| Error::InvalidRequest)?;
    if !annotations.is_empty() {
        rasterize_annotations(&mut pixels, annotations);
    }
    let mut bytes = jpeg(&pixels, 88, cancel)?;
    if bytes.len() > 8 * 1024 * 1024 {
        pixels = resize(pixels, 1200, cancel)?;
        bytes = jpeg(&pixels, 75, cancel)?;
    }
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    source
        .verify(cancel.flag())
        .map_err(|_| Error::InvalidRequest)?;
    focusview_cloud::check(cancel)?;
    let payload = ImagePayload::new("image/jpeg", &bytes)?;
    Ok(Prepared {
        payload,
        size: [pixels.width(), pixels.height()],
        source,
        preview: Arc::new(pixels),
    })
}

fn rasterize_annotations(pixels: &mut RgbaImage, annotations: &[Annotation]) {
    let w = pixels.width() as f32;
    let h = pixels.height() as f32;
    if w < 4. || h < 4. {
        return;
    }
    let radius = (w.max(h) * 0.0045).clamp(2.5, 7.0);
    let halo_r = radius + 1.8;
    let halo = [10u8, 10, 12, 220];
    let stroke = [245u8, 85, 26, 255]; // FocusView vermilion #F5551A

    let to_px = |p: [f32; 2]| (p[0].clamp(0., 1.) * (w - 1.), p[1].clamp(0., 1.) * (h - 1.));

    for pass_halo in [true, false] {
        let (r, color) = if pass_halo {
            (halo_r, halo)
        } else {
            (radius, stroke)
        };
        for mark in annotations {
            match mark {
                Annotation::Freehand(pts) => {
                    for seg in pts.windows(2) {
                        draw_segment(pixels, to_px(seg[0]), to_px(seg[1]), r, color);
                    }
                    if pts.len() == 1 {
                        let p = to_px(pts[0]);
                        draw_segment(pixels, p, p, r, color);
                    }
                }
                Annotation::Box(a, b) => {
                    let (x0, y0) = to_px(*a);
                    let (x1, y1) = to_px(*b);
                    let (l, right) = (x0.min(x1), x0.max(x1));
                    let (t, bottom) = (y0.min(y1), y0.max(y1));
                    draw_segment(pixels, (l, t), (right, t), r, color);
                    draw_segment(pixels, (right, t), (right, bottom), r, color);
                    draw_segment(pixels, (right, bottom), (l, bottom), r, color);
                    draw_segment(pixels, (l, bottom), (l, t), r, color);
                }
                Annotation::Arrow(a, b) => {
                    let p0 = to_px(*a);
                    let p1 = to_px(*b);
                    draw_segment(pixels, p0, p1, r, color);
                    let dx = p1.0 - p0.0;
                    let dy = p1.1 - p0.1;
                    let len = (dx * dx + dy * dy).sqrt();
                    if len > 4. {
                        let ux = dx / len;
                        let uy = dy / len;
                        let head = (len * 0.24).clamp(radius * 3.5, w.max(h) * 0.045);
                        let nx = -uy;
                        let ny = ux;
                        let w1 = (
                            p1.0 - ux * head + nx * head * 0.55,
                            p1.1 - uy * head + ny * head * 0.55,
                        );
                        let w2 = (
                            p1.0 - ux * head - nx * head * 0.55,
                            p1.1 - uy * head - ny * head * 0.55,
                        );
                        draw_segment(pixels, p1, w1, r, color);
                        draw_segment(pixels, p1, w2, r, color);
                    }
                }
            }
        }
    }
}

fn draw_segment(
    pixels: &mut RgbaImage,
    (x0, y0): (f32, f32),
    (x1, y1): (f32, f32),
    radius: f32,
    color: [u8; 4],
) {
    let w = pixels.width() as i32;
    let h = pixels.height() as i32;
    let min_x = (x0.min(x1) - radius - 1.).floor().max(0.) as i32;
    let max_x = (x0.max(x1) + radius + 1.).ceil().min((w - 1) as f32) as i32;
    let min_y = (y0.min(y1) - radius - 1.).floor().max(0.) as i32;
    let max_y = (y0.max(y1) + radius + 1.).ceil().min((h - 1) as f32) as i32;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    let r_sq = radius * radius;
    let alpha = color[3] as f32 / 255.0;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32;
            let fy = py as f32;
            let t = if len_sq > 1e-4 {
                (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let dist_sq = (fx - cx) * (fx - cx) + (fy - cy) * (fy - cy);
            if dist_sq <= r_sq {
                let dst = pixels.get_pixel_mut(px as u32, py as u32);
                for c in 0..3 {
                    dst[c] = ((color[c] as f32) * alpha + (dst[c] as f32) * (1.0 - alpha))
                        .round()
                        .clamp(0., 255.) as u8;
                }
                dst[3] = 255;
            }
        }
    }
}
fn resize(pixels: RgbaImage, edge: u32, cancel: &Cancellation) -> Result<RgbaImage> {
    if pixels.width().max(pixels.height()) <= edge {
        return Ok(pixels);
    }
    resize_borrowed(&pixels, edge, cancel)
}
fn resize_borrowed(pixels: &RgbaImage, edge: u32, cancel: &Cancellation) -> Result<RgbaImage> {
    let long = pixels.width().max(pixels.height());
    if long <= edge {
        return Ok(pixels.clone());
    }
    let width = ((u64::from(pixels.width()) * u64::from(edge) + u64::from(long) / 2)
        / u64::from(long))
    .max(1) as u32;
    let height = ((u64::from(pixels.height()) * u64::from(edge) + u64::from(long) / 2)
        / u64::from(long))
    .max(1) as u32;
    let bytes = focusview_raster::resize_output_rgba(
        pixels.width(),
        pixels.height(),
        pixels.as_raw(),
        [width, height],
        focusview_raster::Filter::Lanczos,
        true,
        cancel.flag(),
    )
    .map_err(|_| Error::InvalidRequest)?;
    RgbaImage::from_raw(width, height, bytes).ok_or(Error::InvalidResponse)
}
fn jpeg(pixels: &RgbaImage, quality: u8, cancel: &Cancellation) -> Result<Vec<u8>> {
    focusview_cloud::check(cancel)?;
    let rgb = image::DynamicImage::ImageRgba8(pixels.clone()).to_rgb8();
    let mut bytes = vec![];
    JpegEncoder::new_with_quality(&mut bytes, quality)
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|_| Error::InvalidResponse)?;
    focusview_cloud::check(cancel)?;
    Ok(bytes)
}
fn ordinary(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(|_| Error::InvalidRequest)?;
        if !metadata.is_dir() || focusview_file_identity::is_reparse_or_link(ancestor, &metadata) {
            return Err(Error::InvalidRequest);
        }
    }
    Ok(())
}
struct Owned {
    directory: PathBuf,
    file: PathBuf,
}
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.directory);
    }
}
pub struct Generated {
    _owned: Owned,
    source: Source,
    original: Option<Source>,
    pixels: RgbaImage,
    pub preview: Arc<RgbaImage>,
}
impl Generated {
    pub fn size(&self) -> [u32; 2] {
        [self.pixels.width(), self.pixels.height()]
    }
    pub fn save(&self, path: &Path, cancel: &Cancellation) -> Result<PathBuf> {
        focusview_cloud::check(cancel)?;
        if let Some(original) = &self.original {
            original
                .verify(cancel.flag())
                .map_err(|_| Error::InvalidRequest)?;
        }
        let destination = Destination::new(path).map_err(|_| Error::InvalidRequest)?;
        let target = destination.path().to_owned();
        self.source
            .publish_png(
                destination,
                self.size(),
                self.pixels.as_raw(),
                cancel.flag(),
            )
            .map_err(|_| Error::InvalidRequest)?;
        Ok(target)
    }
}
pub fn generated(
    root: &Path,
    mime: &str,
    bytes: &[u8],
    original: Option<Source>,
    cancel: &Cancellation,
) -> Result<Generated> {
    focusview_cloud::check(cancel)?;
    if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 || !root.is_absolute() {
        return Err(Error::Limit);
    }
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return Err(Error::InvalidResponse),
    };
    fs::create_dir_all(root).map_err(|_| Error::InvalidRequest)?;
    ordinary(root)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::InvalidRequest)?
        .as_nanos();
    let directory = root.join(format!(
        "preview-{}-{stamp}-{}",
        std::process::id(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&directory).map_err(|_| Error::InvalidRequest)?;
    let owned = Owned {
        file: directory.join(format!("provider.{extension}")),
        directory,
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&owned.file)
        .map_err(|_| Error::InvalidRequest)?;
    for chunk in bytes.chunks(65536) {
        focusview_cloud::check(cancel)?;
        file.write_all(chunk).map_err(|_| Error::InvalidRequest)?;
    }
    file.sync_all().map_err(|_| Error::InvalidRequest)?;
    drop(file);
    let source = Source::capture(&owned.file, cancel.flag()).map_err(|_| Error::InvalidResponse)?;
    let mut raster = focusview_raster::decode_file(source.identity(), cancel.flag())
        .map_err(|_| Error::InvalidResponse)?;
    focusview_raster::normalize_cmyk(&mut raster, cancel.flag())
        .map_err(|_| Error::InvalidResponse)?;
    let preview = Arc::new(resize_borrowed(&raster.pixels, 1568, cancel)?);
    focusview_cloud::check(cancel)?;
    Ok(Generated {
        _owned: owned,
        source,
        original,
        pixels: raster.pixels,
        preview,
    })
}
