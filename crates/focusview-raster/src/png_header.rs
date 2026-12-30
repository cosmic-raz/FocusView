//! Bounded PNG color-header admission. cICP takes precedence over ICC (PNG 3).
//! Selected metadata CRCs are checked before choosing a color interpretation.
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    path::Path,
};

#[derive(Default, Debug)]
pub struct ColorHeader {
    pub icc: bool,
    pub cicp: Option<[u8; 4]>,
    pub max_cll: Option<f32>,
    pub animated: bool,
    pub depth: u8,
    pub color_type: u8,
}
pub const MAX_FILE: u64 = 256 * 1024 * 1024;
fn crc(bytes: &[u8]) -> u32 {
    let mut value = u32::MAX;
    for &byte in bytes {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
        }
    }
    !value
}
pub fn inspect(path: &Path) -> Result<ColorHeader, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_FILE {
        return Err("PNG exceeds 256 MiB encoded input".into());
    }
    let mut file = BufReader::new(file);
    let mut signature = [0; 8];
    file.read_exact(&mut signature).map_err(|e| e.to_string())?;
    if signature != *b"\x89PNG\r\n\x1a\n" {
        return Err("Invalid PNG signature".into());
    }
    let mut result = ColorHeader::default();
    let mut seen_light = false;
    let mut palette = false;
    for n in 0..128 {
        let mut header = [0; 8];
        file.read_exact(&mut header).map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        let offset = file.stream_position().map_err(|e| e.to_string())?;
        if offset.checked_add(size + 4).is_none_or(|end| end > len) {
            return Err("Truncated PNG chunk".into());
        }
        let kind = &header[4..];
        if kind == b"PLTE" {
            palette = true;
        }
        if palette && matches!(kind, b"cICP" | b"iCCP") {
            return Err("PNG color metadata must precede PLTE/IDAT".into());
        }
        if n == 0 && (kind != b"IHDR" || size != 13) {
            return Err("PNG must begin with one IHDR".into());
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return Ok(result);
        }
        if matches!(kind, b"IHDR" | b"cICP" | b"cLLI" | b"acTL") {
            let required = match kind {
                b"IHDR" => 13,
                b"cICP" => 4,
                b"cLLI" | b"acTL" => 8,
                _ => unreachable!(),
            };
            if size != required || (kind == b"IHDR" && n != 0) {
                return Err("Invalid PNG color/header chunk size or duplicate IHDR".into());
            }
            let mut bytes = kind.to_vec();
            bytes.resize(4 + size as usize, 0);
            file.read_exact(&mut bytes[4..])
                .map_err(|e| e.to_string())?;
            let mut checksum = [0; 4];
            file.read_exact(&mut checksum).map_err(|e| e.to_string())?;
            if crc(&bytes) != u32::from_be_bytes(checksum) {
                return Err("PNG color/header CRC mismatch".into());
            }
            match kind {
                b"IHDR" => {
                    result.depth = bytes[12];
                    result.color_type = bytes[13];
                }
                b"cICP" => {
                    if result.cicp.is_some() {
                        return Err("Duplicate PNG cICP declaration".into());
                    }
                    result.cicp = Some(bytes[4..8].try_into().unwrap());
                }
                b"cLLI" => {
                    if seen_light {
                        return Err("Duplicate PNG cLLI declaration".into());
                    }
                    seen_light = true;
                    let max = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
                    let average = u32::from_be_bytes(bytes[8..12].try_into().unwrap());
                    if max != 0 && average > max {
                        return Err("PNG MaxFALL exceeds MaxCLL".into());
                    }
                    result.max_cll = (max != 0).then_some(max as f32 / 10_000.0);
                }
                b"acTL" => result.animated = true,
                _ => unreachable!(),
            }
        } else {
            if kind == b"iCCP" {
                if result.icc || size > 4 * 1024 * 1024 {
                    return Err("Duplicate or oversized PNG ICC chunk".into());
                }
                result.icc = true;
            }
            if kind == b"eXIf" && size > 1024 * 1024 {
                return Err("PNG EXIF exceeds 1 MiB".into());
            }
            file.seek_relative((size + 4) as i64)
                .map_err(|e| e.to_string())?;
        }
    }
    Err("PNG header exceeds 128 chunks".into())
}
