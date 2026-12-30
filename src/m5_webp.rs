//! Bounded WebP ANMF composition. Decode individual VP8/VP8L fragments through
//! image, but own disposal: the underlying animation decoder retained disposed
//! rectangles when a subsequent frame did not overlap them (regression fixture).
//! Container rules: https://developers.google.com/speed/webp/docs/riff_container
use crate::m5_animation::{
    FramePixels, MAX_CANVAS_PIXELS, MAX_DECODED_BYTES, MAX_FILE_BYTES, MAX_FRAMES, Sequence,
};
use image::{DynamicImage, ImageDecoder, metadata::Orientation};
use std::{
    io::{Cursor, Read},
    path::Path,
    time::Duration,
};

fn u24(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | u32::from(bytes[1]) << 8 | u32::from(bytes[2]) << 16
}
fn copy_pixels(source: &[u8]) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(source.len())
        .map_err(|_| "WebP canvas allocation failed")?;
    v.extend_from_slice(source);
    Ok(v)
}

fn read_source(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_FILE_BYTES {
        return Err("WebP exceeds the 256 MiB encoded-file limit".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES
        || bytes.len() < 12
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WEBP"
    {
        return Err("Invalid or oversized animated WebP".into());
    }
    Ok(bytes)
}

pub fn decode(path: &Path, mut cancel: impl FnMut() -> bool) -> Result<Option<Sequence>, String> {
    if cancel() {
        return Ok(None);
    }
    let bytes = read_source(path)?;
    decode_bytes(&bytes, false, cancel)
}

pub struct Still {
    pub pixels: image::RgbaImage,
    pub source_size: [u32; 2],
    pub description: String,
}

/// Decode one normalized, oriented canvas only. Thumbnails must not retain or
/// decode all animation frames merely to obtain a color-correct first image.
pub fn preview(
    path: &Path,
    edge: u32,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<Still>, String> {
    if cancel() {
        return Ok(None);
    }
    let bytes = read_source(path)?;
    let mut decoder =
        image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes)).map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_CANVAS_PIXELS {
        return Err("WebP canvas exceeds 16 MP".into());
    }
    let (pixels, description) = if decoder.has_animation() {
        drop(decoder);
        let Some(mut sequence) = decode_bytes(&bytes, true, &mut cancel)? else {
            return Ok(None);
        };
        let frame = sequence.frames.pop().ok_or("WebP first frame is missing")?;
        (
            DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
                    .ok_or("Invalid WebP first frame")?,
            ),
            sequence.description,
        )
    } else {
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        decoder.set_limits(limits).map_err(|e| e.to_string())?;
        let icc = decoder.icc_profile().map_err(|e| e.to_string())?;
        let exif = decoder.exif_metadata().map_err(|e| e.to_string())?;
        if exif.as_ref().is_some_and(|v| v.len() > 1024 * 1024) {
            return Err("WebP EXIF exceeds 1 MiB".into());
        }
        let orientation = exif
            .as_deref()
            .and_then(|v| Orientation::from_exif_chunk(v.strip_prefix(b"Exif\0\0").unwrap_or(v)))
            .unwrap_or(Orientation::NoTransforms);
        if cancel() {
            return Ok(None);
        }
        let mut pixels = DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        #[cfg(windows)]
        if let Some(icc) = &icc {
            let transform = crate::m5_color::rgba8_transform(icc)?;
            let mut row = vec![0; w as usize * 4];
            for pixels in pixels.as_mut().chunks_exact_mut(w as usize * 4) {
                if cancel() {
                    return Ok(None);
                }
                transform
                    .transform(pixels, &mut row)
                    .map_err(|e| e.to_string())?;
                pixels.copy_from_slice(&row);
            }
        }
        #[cfg(not(windows))]
        if icc.is_some() {
            return Err("WebP ICC normalization is unavailable on this platform".into());
        }
        let mut pixels = DynamicImage::ImageRgba8(pixels);
        pixels.apply_orientation(orientation);
        (
            pixels,
            format!(
                "WEBP / SDR8 / {} / EXIF APPLIED",
                if icc.is_some() {
                    "ICC → sRGB"
                } else {
                    "ASSUMED sRGB"
                }
            ),
        )
    };
    if cancel() {
        return Ok(None);
    }
    let source_size = [pixels.width(), pixels.height()];
    let Some(pixels) = crate::m5_pixels::thumbnail(pixels.into_rgba8(), edge, &mut cancel)? else {
        return Ok(None);
    };
    Ok(Some(Still {
        pixels,
        source_size,
        description,
    }))
}

fn decode_bytes(
    bytes: &[u8],
    first_only: bool,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<Sequence>, String> {
    let end = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize + 8;
    if end != bytes.len() {
        return Err("Truncated or trailing WebP container data".into());
    }
    let mut offset = 12;
    let mut size = None;
    let mut background = [0; 4];
    let mut plays = None;
    let mut anim = false;
    let mut frames = Vec::new();
    let mut icc = None;
    let mut orientation = Orientation::NoTransforms;
    while offset < end {
        if cancel() {
            return Ok(None);
        }
        let header = bytes
            .get(offset..offset + 8)
            .ok_or("Truncated WebP chunk header")?;
        let len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let next = offset
            .checked_add(8)
            .and_then(|p| p.checked_add(len))
            .ok_or("WebP chunk size overflow")?;
        let data = bytes.get(offset + 8..next).ok_or("Truncated WebP chunk")?;
        match &header[..4] {
            b"VP8X" => {
                if data.len() != 10 || size.is_some() {
                    return Err("Invalid WebP extended header".into());
                }
                if data[0] & 2 == 0 {
                    return Ok(None);
                }
                size = Some((u24(&data[4..7]) + 1, u24(&data[7..10]) + 1));
            }
            b"ANIM" => {
                if data.len() != 6 || anim || size.is_none() {
                    return Err("Invalid WebP animation header".into());
                }
                background = [data[2], data[1], data[0], data[3]];
                let n = u16::from_le_bytes(data[4..6].try_into().unwrap());
                plays = (n != 0).then_some(u32::from(n));
                anim = true;
            }
            b"ANMF" => {
                if !anim || frames.len() >= MAX_FRAMES || data.len() < 16 {
                    return Err("Invalid/excessive WebP frame sequence".into());
                }
                frames.push(data);
            }
            b"ICCP" => {
                if icc.is_some() || data.len() > 4 * 1024 * 1024 || anim {
                    return Err("Invalid/oversized WebP ICC chunk".into());
                }
                icc = Some(data);
            }
            b"EXIF" => {
                if data.len() > 1024 * 1024 {
                    return Err("WebP EXIF exceeds 1 MiB".into());
                }
                orientation =
                    Orientation::from_exif_chunk(data.strip_prefix(b"Exif\0\0").unwrap_or(data))
                        .unwrap_or(Orientation::NoTransforms);
            }
            _ => {}
        }
        offset = next.checked_add(len % 2).ok_or("WebP padding overflow")?;
        if offset > end {
            return Err("Truncated WebP padding".into());
        }
    }
    let (width, height) = size.ok_or("WebP animation canvas missing")?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_CANVAS_PIXELS {
        return Err("WebP canvas exceeds 16 MP".into());
    }
    let count = pixels * 4;
    if count * (if first_only { 1 } else { frames.len() }) as u64 > MAX_DECODED_BYTES {
        return Err("Animation exceeds 512 MiB decoded-frame budget".into());
    }
    #[cfg(windows)]
    let transform = icc.map(crate::m5_color::rgba8_transform).transpose()?;
    #[cfg(not(windows))]
    if icc.is_some() {
        return Err("WebP ICC normalization is unavailable on this platform".into());
    }
    #[cfg(windows)]
    if let Some(transform) = &transform {
        let mut managed = [0; 4];
        transform
            .transform(&background, &mut managed)
            .map_err(|e| e.to_string())?;
        background = managed;
    }
    let mut canvas = Vec::new();
    canvas
        .try_reserve_exact(count as usize)
        .map_err(|_| "WebP canvas allocation failed")?;
    for _ in 0..pixels {
        canvas.extend_from_slice(&background);
    }
    let mut output = Vec::new();
    for frame in frames
        .into_iter()
        .take(if first_only { 1 } else { MAX_FRAMES })
    {
        if cancel() {
            return Ok(None);
        }
        let (x, y, w, h) = (
            u24(&frame[..3]) * 2,
            u24(&frame[3..6]) * 2,
            u24(&frame[6..9]) + 1,
            u24(&frame[9..12]) + 1,
        );
        if x.checked_add(w).is_none_or(|v| v > width) || y.checked_add(h).is_none_or(|v| v > height)
        {
            return Err("WebP frame rectangle exceeds its canvas".into());
        }
        let mut still = Vec::from(&b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0"[..]);
        still.extend_from_slice(&[0x10, 0, 0, 0]);
        still.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        still.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        still.extend_from_slice(&frame[16..]);
        let len = (still.len() - 8) as u32;
        still[4..8].copy_from_slice(&len.to_le_bytes());
        let mut decoder =
            image::codecs::webp::WebPDecoder::new(Cursor::new(still)).map_err(|e| e.to_string())?;
        if decoder.dimensions() != (w, h) {
            return Err("WebP fragment size disagrees with ANMF rectangle".into());
        }
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(128 * 1024 * 1024);
        decoder.set_limits(limits).map_err(|e| e.to_string())?;
        let mut source = DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgba8()
            .into_raw();
        #[cfg(windows)]
        if let Some(transform) = &transform {
            let mut row = vec![0; w as usize * 4];
            for pixels in source.chunks_exact_mut(w as usize * 4) {
                if cancel() {
                    return Ok(None);
                }
                transform
                    .transform(pixels, &mut row)
                    .map_err(|e| e.to_string())?;
                pixels.copy_from_slice(&row);
            }
        }
        for row in 0..h as usize {
            if cancel() {
                return Ok(None);
            }
            let start = ((y as usize + row) * width as usize + x as usize) * 4;
            let dest = &mut canvas[start..start + w as usize * 4];
            let src = &source[row * w as usize * 4..(row + 1) * w as usize * 4];
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dest.as_chunks_mut::<4>().0.iter_mut())
            {
                if frame[15] & 2 != 0 || s[3] == 255 {
                    *d = *s;
                } else {
                    blend(s, d);
                }
            }
        }
        let mut displayed = DynamicImage::ImageRgba8(
            image::RgbaImage::from_raw(width, height, copy_pixels(&canvas)?)
                .ok_or("WebP canvas size mismatch")?,
        );
        displayed.apply_orientation(orientation);
        let displayed = displayed.into_rgba8();
        output.push(FramePixels {
            width: displayed.width(),
            height: displayed.height(),
            rgba: displayed.into_raw(),
            delay: Duration::from_millis(u64::from(u24(&frame[12..15]).clamp(20, 10_000))),
        });
        // Disposal applies to the entire previous rectangle, independently of
        // where the next fragment lands on the canvas.
        if frame[15] & 1 != 0 {
            for row in 0..h {
                let start = ((y + row) * width + x) as usize * 4;
                for p in canvas[start..start + w as usize * 4].as_chunks_mut::<4>().0 {
                    *p = background;
                }
            }
        }
    }
    if output.is_empty() || (!first_only && output.len() <= 1) {
        return Ok(None);
    }
    let (width, height) = (output[0].width, output[0].height);
    Ok(Some(Sequence {
        frames: output,
        width,
        height,
        plays,
        description: format!(
            "ANIMATION / WEBP / SDR8 / {} / EXIF APPLIED",
            if icc.is_some() {
                "ICC → sRGB"
            } else {
                "ASSUMED sRGB"
            }
        ),
    }))
}

/// Straight-alpha source-over in the sRGB working representation, matching
/// the accepted C# normalize-then-coalesce policy (not a linear-light blend).
fn blend(source: &[u8; 4], dest: &mut [u8; 4]) {
    let sa = u32::from(source[3]);
    let da = u32::from(dest[3]);
    let alpha = sa * 255 + da * (255 - sa);
    if alpha == 0 {
        *dest = [0; 4];
        return;
    }
    for i in 0..3 {
        dest[i] =
            ((u32::from(source[i]) * sa * 255 + u32::from(dest[i]) * da * (255 - sa) + alpha / 2)
                / alpha) as u8;
    }
    dest[3] = ((alpha + 127) / 255) as u8;
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn static_icc_exif_and_alpha_match_independent_srgb_reference() {
        let mut profile = moxcms::ColorProfile::new_srgb();
        let linear = moxcms::ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        let icc = profile.encode().unwrap();
        let mut still = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut still)
            .encode(
                &[128, 64, 32, 99].repeat(8 * 6),
                8,
                6,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        let mut bytes = Vec::from(&b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x38\0\0\0\x07\0\0\x05\0\0"[..]);
        bytes.extend_from_slice(b"ICCP");
        bytes.extend_from_slice(&(icc.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&icc);
        if !icc.len().is_multiple_of(2) {
            bytes.push(0);
        }
        bytes.extend_from_slice(&still[12..]);
        let exif = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ];
        bytes.extend_from_slice(b"EXIF");
        bytes.extend_from_slice(&(exif.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&exif);
        let length = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        let path =
            std::env::temp_dir().join(format!("fv-static-webp-color-{}.webp", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let frame = preview(&path, 4096, || false).unwrap().unwrap();
        assert_eq!(frame.source_size, [6, 8]);
        let full = crate::windows_imaging::decode_full(&path, 8192, 100_000_000, || false)
            .unwrap()
            .unwrap();
        assert_eq!([full.width, full.height], frame.source_size);
        assert_eq!(full.rgba, *frame.pixels.as_raw());
        for pixel in frame.pixels.as_raw().as_chunks::<4>().0 {
            for i in 0..3 {
                assert!((i16::from(pixel[i]) - [188, 137, 99][i]).abs() <= 2);
            }
            assert_eq!(pixel[3], 99);
        }
        let thumb = preview(&path, 4, || false).unwrap().unwrap();
        assert_eq!(thumb.source_size, [6, 8]);
        assert_eq!(thumb.pixels.dimensions(), (3, 4));
        assert!(decode(&path, || false).unwrap().is_none());
        bytes.truncate(35);
        std::fs::write(&path, &bytes).unwrap();
        assert!(preview(&path, 256, || false).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
