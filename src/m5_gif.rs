//! One bounded GIF canvas/color contract for still previews, thumbs and animation.
//! ICCRGBG1012 application data is global, including profiles after frame data.
//! GIF's binary transparency lets color normalization commute with coalescing.
use crate::m5_animation::{
    FramePixels, MAX_CANVAS_PIXELS, MAX_DECODED_BYTES, MAX_FILE_BYTES, MAX_FRAMES, Sequence,
};
use image::{AnimationDecoder, ImageDecoder};
use std::{
    io::{Cursor, Read},
    path::Path,
};

const MAX_ICC: usize = 4 * 1024 * 1024;
fn take<'a>(bytes: &'a [u8], offset: &mut usize, count: usize) -> Result<&'a [u8], String> {
    let end = offset.checked_add(count).ok_or("GIF offset overflow")?;
    let data = bytes.get(*offset..end).ok_or("Truncated GIF block")?;
    *offset = end;
    Ok(data)
}
fn subblocks(
    bytes: &[u8],
    offset: &mut usize,
    mut profile: Option<&mut Vec<u8>>,
    cancel: &mut impl FnMut() -> bool,
) -> Result<bool, String> {
    for _ in 0..1_000_000 {
        if cancel() {
            return Ok(false);
        }
        let count = usize::from(take(bytes, offset, 1)?[0]);
        if count == 0 {
            return Ok(true);
        }
        let data = take(bytes, offset, count)?;
        if let Some(profile) = &mut profile {
            if profile.len() + count > MAX_ICC {
                return Err("GIF ICC exceeds 4 MiB".into());
            }
            profile.extend_from_slice(data);
        }
    }
    Err("GIF exceeds sub-block scan budget".into())
}
struct Header {
    width: u32,
    height: u32,
    frames: usize,
    icc: Option<Vec<u8>>,
}
fn inspect(bytes: &[u8], cancel: &mut impl FnMut() -> bool) -> Result<Option<Header>, String> {
    let mut offset = 0;
    if !matches!(take(bytes, &mut offset, 6)?, b"GIF87a" | b"GIF89a") {
        return Err("Invalid GIF signature".into());
    }
    let screen = take(bytes, &mut offset, 7)?;
    let width = u32::from(u16::from_le_bytes(screen[..2].try_into().unwrap()));
    let height = u32::from(u16::from_le_bytes(screen[2..4].try_into().unwrap()));
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_CANVAS_PIXELS {
        return Err("GIF canvas exceeds 16 MP".into());
    }
    if screen[4] & 0x80 != 0 {
        take(bytes, &mut offset, 3 << ((screen[4] & 7) + 1))?;
    }
    let mut header = Header {
        width,
        height,
        frames: 0,
        icc: None,
    };
    for _ in 0..100_000 {
        if cancel() {
            return Ok(None);
        }
        match take(bytes, &mut offset, 1)?[0] {
            0x3b => {
                if offset != bytes.len() || header.frames == 0 {
                    return Err("GIF has trailing data or no image frame".into());
                }
                return Ok(Some(header));
            }
            0x2c => {
                header.frames += 1;
                if header.frames > MAX_FRAMES {
                    return Err("GIF exceeds 500 frames".into());
                }
                let frame = take(bytes, &mut offset, 9)?;
                let x = u32::from(u16::from_le_bytes(frame[..2].try_into().unwrap()));
                let y = u32::from(u16::from_le_bytes(frame[2..4].try_into().unwrap()));
                let w = u32::from(u16::from_le_bytes(frame[4..6].try_into().unwrap()));
                let h = u32::from(u16::from_le_bytes(frame[6..8].try_into().unwrap()));
                if w == 0 || h == 0 || x + w > width || y + h > height {
                    return Err("GIF frame lies outside its canvas".into());
                }
                if frame[8] & 0x80 != 0 {
                    take(bytes, &mut offset, 3 << ((frame[8] & 7) + 1))?;
                }
                let code = take(bytes, &mut offset, 1)?[0];
                if !(2..=8).contains(&code) {
                    return Err("Invalid GIF LZW code size".into());
                }
                if !subblocks(bytes, &mut offset, None, cancel)? {
                    return Ok(None);
                }
            }
            0x21 => {
                let label = take(bytes, &mut offset, 1)?[0];
                if label == 0x01 {
                    return Err("GIF plain-text rendering is unsupported".into());
                }
                if label == 0xff {
                    let count = usize::from(take(bytes, &mut offset, 1)?[0]);
                    if count != 11 {
                        return Err("Invalid GIF application header".into());
                    }
                    let name = take(bytes, &mut offset, count)?;
                    if name == b"ICCRGBG1012" {
                        if header.icc.is_some() {
                            return Err("Duplicate GIF ICC declaration".into());
                        }
                        let mut icc = Vec::new();
                        if !subblocks(bytes, &mut offset, Some(&mut icc), cancel)? {
                            return Ok(None);
                        }
                        if icc.is_empty() {
                            return Err("Empty GIF ICC declaration".into());
                        }
                        header.icc = Some(icc);
                        continue;
                    }
                }
                if !subblocks(bytes, &mut offset, None, cancel)? {
                    return Ok(None);
                }
            }
            _ => return Err("Invalid GIF block marker".into()),
        }
    }
    Err("GIF exceeds block scan budget".into())
}
fn read_source(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file()
        || file.metadata().map_err(|e| e.to_string())?.len() > MAX_FILE_BYTES
    {
        return Err("GIF exceeds 256 MiB encoded input".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("GIF grew beyond encoded input limit".into());
    }
    Ok(bytes)
}
fn decode_source(
    path: &Path,
    first_only: bool,
    cancel: &mut impl FnMut() -> bool,
) -> Result<Option<Sequence>, String> {
    if cancel() {
        return Ok(None);
    }
    let bytes = read_source(path)?;
    let Some(header) = inspect(&bytes, cancel)? else {
        return Ok(None);
    };
    let per_frame = u64::from(header.width) * u64::from(header.height) * 4;
    if per_frame * (if first_only { 1 } else { header.frames }) as u64 > MAX_DECODED_BYTES {
        return Err("GIF exceeds 512 MiB decoded-frame budget".into());
    }
    #[cfg(windows)]
    let transform = header
        .icc
        .as_deref()
        .map(crate::m5_color::rgba8_transform)
        .transpose()?;
    #[cfg(not(windows))]
    if header.icc.is_some() {
        return Err("GIF ICC normalization is unavailable on this platform".into());
    }
    let mut decoder =
        image::codecs::gif::GifDecoder::new(Cursor::new(&bytes)).map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let plays = crate::m5_animation::count_plays(decoder.loop_count());
    let mut frames = Vec::new();
    for item in decoder
        .into_frames()
        .take(if first_only { 1 } else { MAX_FRAMES })
    {
        if cancel() {
            return Ok(None);
        }
        let frame = item.map_err(|e| e.to_string())?;
        let delay = crate::m5_animation::frame_delay(frame.delay());
        let mut pixels = frame.into_buffer();
        if pixels.dimensions() != (header.width, header.height) {
            return Err("Invalid GIF composed canvas".into());
        }
        #[cfg(windows)]
        if let Some(transform) = &transform {
            let mut row = vec![0; header.width as usize * 4];
            for pixels in pixels.as_mut().chunks_exact_mut(row.len()) {
                if cancel() {
                    return Ok(None);
                }
                transform
                    .transform(pixels, &mut row)
                    .map_err(|e| e.to_string())?;
                pixels.copy_from_slice(&row);
            }
        }
        for pixel in pixels.as_mut().as_chunks_mut::<4>().0 {
            if pixel[3] == 0 {
                pixel.fill(0);
            }
        }
        frames.push(FramePixels {
            width: header.width,
            height: header.height,
            rgba: pixels.into_raw(),
            delay,
        });
    }
    if cancel() {
        return Ok(None);
    }
    if frames.len() != if first_only { 1 } else { header.frames } {
        return Err("GIF frame count mismatch".into());
    }
    Ok(Some(Sequence {
        description: if header.icc.is_some() {
            "GIF / ICC → sRGB / SDR8"
        } else {
            "GIF / UNTAGGED ASSUMED sRGB / SDR8"
        }
        .into(),
        frames,
        width: header.width,
        height: header.height,
        plays,
    }))
}
pub fn decode(path: &Path, mut cancel: impl FnMut() -> bool) -> Result<Option<Sequence>, String> {
    Ok(decode_source(path, false, &mut cancel)?.filter(|s| s.frames.len() > 1))
}
pub struct Still {
    pub pixels: image::RgbaImage,
    pub source_size: [u32; 2],
    pub description: String,
}
pub fn preview(
    path: &Path,
    edge: u32,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<Still>, String> {
    let Some(mut sequence) = decode_source(path, true, &mut cancel)? else {
        return Ok(None);
    };
    let frame = sequence.frames.pop().ok_or("GIF first frame is missing")?;
    let pixels = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
        .ok_or("Invalid GIF first frame")?;
    let Some(pixels) = crate::m5_pixels::thumbnail(pixels, edge, &mut cancel)? else {
        return Ok(None);
    };
    Ok(Some(Still {
        pixels,
        source_size: [sequence.width, sequence.height],
        description: sequence.description,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    fn fixture(width: u16, height: u16, animated: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut writer = gif::Encoder::new(
                &mut bytes,
                width,
                height,
                &[128, 64, 32, 32, 128, 64, 0, 0, 0, 0, 0, 255],
            )
            .unwrap();
            writer.set_repeat(gif::Repeat::Infinite).unwrap();
            for color in 0..if animated { 2 } else { 1 } {
                let mut pixels = vec![color; width as usize * height as usize];
                // Exactly indexed source colors, no quantizer-generated reference.
                pixels[0] = 2;
                let frame = gif::Frame {
                    width,
                    height,
                    delay: 80,
                    transparent: Some(2),
                    dispose: gif::DisposalMethod::Background,
                    buffer: Cow::Owned(pixels),
                    ..Default::default()
                };
                writer.write_frame(&frame).unwrap();
            }
        }
        bytes
    }
    fn icc_block(profile: &[u8]) -> Vec<u8> {
        let mut block = b"\x21\xff\x0bICCRGBG1012".to_vec();
        for chunk in profile.chunks(255) {
            block.push(chunk.len() as u8);
            block.extend_from_slice(chunk);
        }
        block.push(0);
        block
    }
    #[cfg(windows)]
    fn linear_profile() -> Vec<u8> {
        let mut profile = moxcms::ColorProfile::new_srgb();
        let linear = moxcms::ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        profile.encode().unwrap()
    }
    fn insert_profile(mut bytes: Vec<u8>, profile: &[u8], late: bool) -> Vec<u8> {
        let offset = if late {
            bytes.len() - 1
        } else {
            13 + (3 << ((bytes[10] & 7) + 1))
        };
        bytes.splice(offset..offset, icc_block(profile));
        bytes
    }
    #[test]
    #[cfg(windows)]
    fn gif_global_icc_matches_independent_eotf_and_all_first_canvas_routes() {
        use sha2::{Digest, Sha256};
        let path =
            std::env::temp_dir().join(format!("focusview-gif-icc-{}.gif", std::process::id()));
        for late in [false, true] {
            let source = insert_profile(fixture(400, 250, true), &linear_profile(), late);
            std::fs::write(&path, &source).unwrap();
            let sequence = decode(&path, || false).unwrap().unwrap();
            let preview = preview(&path, 4096, || false).unwrap().unwrap();
            assert_eq!(preview.source_size, [400, 250]);
            assert_eq!(preview.pixels.as_raw(), &sequence.frames[0].rgba);
            assert_eq!(sequence.plays, None);
            assert!(sequence.description.contains("ICC → sRGB"));
            for (frame, source_rgb) in sequence.frames.iter().zip([[128, 64, 32], [32, 128, 64]]) {
                assert_eq!(&frame.rgba[..4], &[0, 0, 0, 0]);
                for (i, code) in source_rgb.iter().enumerate() {
                    let linear = f64::from(*code) / 255.0;
                    let expected =
                        (255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055)).round() as i32;
                    assert!((i32::from(frame.rgba[4 + i]) - expected).abs() <= 1);
                }
                assert_eq!(frame.delay, std::time::Duration::from_millis(800));
            }
            let thumb = crate::thumbnails::decode_thumb(&path, || false)
                .unwrap()
                .unwrap();
            assert_eq!(thumb.size, [256, 160]);
            let center = (80 * 256 + 128) * 4;
            assert_eq!(
                &thumb.rgba[center..center + 4],
                &sequence.frames[0].rgba[4..8]
            );
            let full = crate::windows_imaging::decode_full(&path, 8192, 100_000_000, || false)
                .unwrap()
                .unwrap();
            assert_eq!(full.rgba, sequence.frames[0].rgba);
            assert_eq!(full.backend, crate::decoder::DecodeBackend::ManagedGif);
            assert!(!full.editor_safe);
            assert_eq!(
                Sha256::digest(std::fs::read(&path).unwrap()),
                Sha256::digest(source)
            );
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn gif_single_canvas_is_static_and_untagged_pixels_survive() {
        let path =
            std::env::temp_dir().join(format!("focusview-gif-still-{}.gif", std::process::id()));
        std::fs::write(&path, fixture(8, 6, false)).unwrap();
        assert!(decode(&path, || false).unwrap().is_none());
        let still = preview(&path, 4096, || false).unwrap().unwrap();
        assert_eq!(still.source_size, [8, 6]);
        assert_eq!(&still.pixels.as_raw()[4..8], &[128, 64, 32, 255]);
        assert!(still.description.contains("UNTAGGED ASSUMED sRGB"));
        assert!(preview(&path, 256, || true).unwrap().is_none());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn gif_metadata_bounds_duplicates_truncation_and_cancellation() {
        let bytes = fixture(8, 6, true);
        let meta = inspect(&bytes, &mut || false).unwrap().unwrap();
        assert_eq!(meta.frames, 2);
        let tagged = insert_profile(bytes.clone(), &[0; 128], false);
        let duplicate = insert_profile(tagged.clone(), &[0; 128], true);
        assert!(
            inspect(&duplicate, &mut || false)
                .err()
                .unwrap()
                .contains("Duplicate")
        );
        let oversize = insert_profile(bytes.clone(), &vec![0; MAX_ICC + 1], false);
        assert!(
            inspect(&oversize, &mut || false)
                .err()
                .unwrap()
                .contains("4 MiB")
        );
        for len in [0, 5, 12, bytes.len() - 1] {
            assert!(inspect(&bytes[..len], &mut || false).is_err());
        }
        let mut calls = 0;
        assert!(
            inspect(&tagged, &mut || {
                calls += 1;
                calls > 3
            })
            .unwrap()
            .is_none()
        );
        let path =
            std::env::temp_dir().join(format!("focusview-gif-invalid-{}.gif", std::process::id()));
        std::fs::write(&path, tagged).unwrap();
        assert!(preview(&path, 256, || false).is_err());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    #[ignore = "manual native GIF ICC/still/thumbnail/refinement acceptance fixtures"]
    #[cfg(windows)]
    fn emit_m5_gif_color_fixtures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-gif-color-20261023");
        std::fs::create_dir_all(&root).unwrap();
        for (name, bytes) in [
            (
                "01-linear-profile.gif",
                insert_profile(fixture(400, 250, true), &linear_profile(), false),
            ),
            ("02-untagged.gif", fixture(400, 250, true)),
            (
                "03-late-profile-still.gif",
                insert_profile(fixture(5000, 40, false), &linear_profile(), true),
            ),
            (
                "04-malformed-profile.gif",
                insert_profile(fixture(400, 250, true), &[0; 256], false),
            ),
        ] {
            let path = root.join(name);
            if path.exists() {
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
            } else {
                std::fs::write(path, bytes).unwrap();
            }
        }
        println!("GIF_COLOR_FIXTURES={}", root.display());
    }
}
