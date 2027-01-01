//! Bounded ICO loading, including RGB PNG entries rejected by image's ICO
//! decoder. Windows icon canvases are at most 256x256; no speculative full
//! image allocation is needed before checking the embedded PNG dimensions.
use std::{io::Read, path::Path};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub fn decode(path: &Path) -> Result<image::DynamicImage, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_BYTES {
        return Err("ICO exceeds the 16 MiB input limit".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("ICO changed beyond the input limit".into());
    }
    decode_bytes(&bytes)
}

fn decode_bytes(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if bytes.get(..4) != Some(&[0, 0, 1, 0]) || bytes.len() < 6 {
        return Err("Invalid ICO header".into());
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if !(1..=256).contains(&count) || bytes.len() < 6 + count * 16 {
        return Err("Invalid or excessive ICO directory".into());
    }
    let entry = bytes[6..6 + count * 16]
        .as_chunks::<16>()
        .0
        .iter()
        .max_by_key(|entry| {
            let edge = |n: u8| if n == 0 { 256u32 } else { u32::from(n) };
            (
                edge(entry[0]) * edge(entry[1]),
                u16::from_le_bytes([entry[6], entry[7]]),
            )
        })
        .ok_or("Empty ICO directory")?;
    let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
    let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
    let end = offset.checked_add(len).ok_or("ICO entry overflow")?;
    if offset < 6 + count * 16 || end > bytes.len() {
        return Err("Truncated or overlapping ICO entry".into());
    }
    let payload = &bytes[offset..end];
    if payload.starts_with(b"\x89PNG\r\n\x1a\n") {
        let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(payload))
            .map_err(|e| e.to_string())?;
        use image::ImageDecoder;
        let edge = |n: u8| if n == 0 { 256 } else { u32::from(n) };
        if decoder.dimensions() != (edge(entry[0]), edge(entry[1])) {
            return Err("ICO PNG dimensions do not match its bounded directory".into());
        }
        image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())
    } else {
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Ico);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(256);
        limits.max_image_height = Some(256);
        limits.max_alloc = Some(16 * 1024 * 1024);
        reader.limits(limits);
        reader.decode().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_icon_directory_and_large_embedded_canvas_are_refused() {
        assert!(decode_bytes(&[0, 0, 1, 0, 0, 1]).is_err());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(257, 1, image::Rgb([1, 2, 3]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut ico = vec![0, 0, 1, 0, 1, 0, 0, 1, 0, 0, 1, 0, 24, 0];
        ico.extend_from_slice(&(png.get_ref().len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(png.get_ref());
        assert!(decode_bytes(&ico).unwrap_err().contains("dimensions"));
        ico.truncate(30);
        assert!(decode_bytes(&ico).is_err());
    }
}
