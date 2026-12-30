//! File/raster adapter for the C# Q8 auto-orient→8×8→gray mean-hash contract.
//! No GUI, inference runtime, model, network or background service.
use focusview_analysis::{Identity, Result};
use std::sync::atomic::{AtomicBool, Ordering};
// Revision4 normalizes declared PNG/JPEG/TIFF SDR color before sampling.
// Revision3 replaces RAW TIFF thumbnails with the viewer's full working-SDR
// Windows decode. Revision2 introduced pinned libjpeg-turbo 3.2.1.
pub const PREPROCESSING_REVISION: u32 = 4;
pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Similarity cancelled; no result published.".into())
    } else {
        Ok(())
    }
}
pub fn samples_file(source: &Identity, cancel: &AtomicBool) -> Result<[u8; 64]> {
    check(cancel)?;
    if !source.current() {
        return Err("Similarity source is no longer current.".into());
    }
    let raster = focusview_raster::decode_file(source, cancel)?;
    check(cancel)?;
    let samples = samples(
        raster.pixels.width(),
        raster.pixels.height(),
        raster.pixels.as_raw(),
        (raster.alpha, raster.palette, raster.cmyk),
        cancel,
    )?;
    if !source.current() {
        return Err("Similarity source changed; result discarded.".into());
    }
    Ok(samples)
}
pub fn samples_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    alpha: bool,
    palette: bool,
    cancel: &AtomicBool,
) -> Result<[u8; 64]> {
    samples(width, height, pixels, (alpha, palette, false), cancel)
}
/// CMYK channels must be resized before converting to RGB, matching the Q8 reference.
pub fn samples_cmyk(
    width: u32,
    height: u32,
    pixels: &[u8],
    cancel: &AtomicBool,
) -> Result<[u8; 64]> {
    samples(width, height, pixels, (false, false, true), cancel)
}
fn samples(
    width: u32,
    height: u32,
    pixels: &[u8],
    (alpha, palette, cmyk): (bool, bool, bool),
    cancel: &AtomicBool,
) -> Result<[u8; 64]> {
    check(cancel)?;
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > 100_000_000
        || u64::from(width) * u64::from(height) * 4 != pixels.len() as u64
    {
        return Err("Invalid or oversized similarity raster.".into());
    }
    let filter = if alpha || palette || 64.0 / (f64::from(width) * f64::from(height)) > 1.0 {
        focusview_raster::Filter::Mitchell
    } else {
        focusview_raster::Filter::Lanczos
    };
    let mut small =
        focusview_raster::resize_rgba(width, height, pixels, [8, 8], filter, alpha, cancel)?;
    if cmyk {
        for pixel in small.as_chunks_mut::<4>().0 {
            let black = 1.0 - f64::from(pixel[3]) / 255.0;
            for channel in &mut pixel[..3] {
                *channel = ((255.0 - f64::from(*channel)) * black + 0.5)
                    .floor()
                    .clamp(0.0, 255.0) as u8;
            }
            pixel[3] = 255;
        }
    }
    let mut gray = [0; 64];
    for (out, pixel) in gray.iter_mut().zip(small.as_chunks::<4>().0) {
        *out = (0.212656 * f64::from(pixel[0])
            + 0.715158 * f64::from(pixel[1])
            + 0.072186 * f64::from(pixel[2])
            + 0.5)
            .floor()
            .clamp(0.0, 255.0) as u8;
    }
    Ok(gray)
}
pub fn hash_file(source: &Identity, cancel: &AtomicBool) -> Result<u64> {
    focusview_analysis::average_hash(&samples_file(source, cancel)?)
}
