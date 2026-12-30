//! Lazy pure-Rust JPEG XL still decoder (MIT OR Apache-2.0). No native DLL
//! or process-wide thread pool. Windows' advertised codec failed initialization.
use jxl_oxide::{AllocTracker, EnumColourEncoding, JxlImage, RenderingIntent};
use std::{
    fs::File,
    io::{Read, Take},
    path::Path,
};

struct Cancellable<'a, F> {
    file: Take<File>,
    cancel: &'a mut F,
}

impl<F: FnMut() -> bool> Read for Cancellable<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if (self.cancel)() {
            return Err(std::io::Error::other("JPEG XL cancelled"));
        }
        self.file.read(buf)
    }
}

/// A normalized full source canvas; no GUI, inference or preview texture.
pub struct Decoded {
    pub pixels: image::RgbaImage,
    pub bit_depth: u32,
}
/// Caller-specific dimension admission runs before expensive frame rendering.
pub fn decode(
    path: &Path,
    mut cancel: impl FnMut() -> bool,
    admit: impl FnOnce(u32, u32) -> Result<(), String>,
) -> Result<Option<Decoded>, String> {
    if cancel() {
        return Ok(None);
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > 256 * 1024 * 1024 {
        return Err("JPEG XL exceeds 256 MiB encoded input limit".into());
    }
    let tracker = AllocTracker::with_limit(384 * 1024 * 1024);
    let decoded = JxlImage::builder()
        .alloc_tracker(tracker)
        .read(Cancellable {
            file: file.take(256 * 1024 * 1024 + 1),
            cancel: &mut cancel,
        });
    if cancel() {
        return Ok(None);
    }
    let mut image = decoded.map_err(|e| format!("JPEG XL decode failed: {e}"))?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err("JPEG XL exceeds 16 MP presentation limit".into());
    }
    let metadata = &image.image_header().metadata;
    if metadata.animation.is_some() {
        return Err("Animated JPEG XL is not accepted by the still-image path".into());
    }
    if matches!(
        metadata.bit_depth,
        jxl_oxide::image::BitDepth::FloatSample { .. }
    ) || matches!(&metadata.colour_encoding,jxl_oxide::image::color::ColourEncoding::Enum(e) if matches!(e.tf,jxl_oxide::image::color::TransferFunction::Pq|jxl_oxide::image::color::TransferFunction::Hlg))
    {
        return Err(
            "HDR/float JPEG XL requires a verified tone mapper; SDR8 conversion is refused".into(),
        );
    }
    let depth = metadata.bit_depth.bits_per_sample();
    if let Some(icc) = image.original_icc() {
        crate::profile::check_icc_sdr(icc)?;
    }
    admit(width, height)?;
    if cancel() {
        return Ok(None);
    }
    image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
    let render = image
        .render_frame(0)
        .map_err(|e| format!("JPEG XL sRGB rendering failed: {e}"))?;
    if cancel() {
        return Ok(None);
    }
    let mut stream = render.stream();
    let (width, height, channels) = (stream.width(), stream.height(), stream.channels() as usize);
    if !(3..=4).contains(&channels) {
        return Err("JPEG XL returned an unsupported channel layout".into());
    }
    let mut row = vec![0u8; width as usize * channels];
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(width as usize * height as usize * 4)
        .map_err(|_| "JPEG XL output allocation failed")?;
    for _ in 0..height {
        if cancel() {
            return Ok(None);
        }
        if stream.write_to_buffer(&mut row) != row.len() {
            return Err("Truncated JPEG XL rendered samples".into());
        }
        for pixel in row.chunks_exact(channels) {
            rgba.extend_from_slice(&pixel[..3]);
            rgba.push(if channels == 4 { pixel[3] } else { 255 });
        }
    }
    let pixels = image::RgbaImage::from_raw(width, height, rgba).ok_or("Invalid JPEG XL pixels")?;
    Ok(Some(Decoded {
        pixels,
        bit_depth: depth,
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_and_truncated_jxl_are_isolated_without_mutating_source() {
        let path =
            std::env::temp_dir().join(format!("focusview-bad-jxl-{}.jxl", std::process::id()));
        let bytes = b"\xff\x0a\x00\x00";
        std::fs::write(&path, bytes).unwrap();
        assert!(decode(&path, || true, |_, _| Ok(())).unwrap().is_none());
        assert!(decode(&path, || false, |_, _| Ok(())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(path).unwrap();
    }
}
