//! Bounded ISO-BMFF color declaration inspection for the optional Windows path.
//! A verified Microsoft AVIF codec converted matrix-6 samples as matrix-1:
//! [128,65,32] became [134,68,29]. Refuse that variant instead of silently
//! presenting wrong colors. No guessed inverse after clipped RGB conversion.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Default)]
pub struct Metadata {
    pub color: Option<[u16; 3]>,
    pub full_range: Option<bool>,
    /// The narrow fallback refuses item transforms/ICC/EXIF until mapped and
    /// verified; the Windows path continues to apply its native orientation.
    pub fallback_unaccepted: bool,
}

pub(crate) fn validate_locations(data: &[u8], file_len: u64) -> Result<(), String> {
    if data.len() < 8 || data[0] > 2 {
        return Err("Invalid HEIF location table".into());
    }
    let version = data[0];
    let sizes = [
        data[4] >> 4,
        data[4] & 15,
        data[5] >> 4,
        if version == 0 { 0 } else { data[5] & 15 },
    ];
    if sizes.iter().any(|n| ![0, 4, 8].contains(n)) {
        return Err("Unsupported HEIF location field size".into());
    }
    let mut pos: usize = 6;
    let mut read = |size: usize| -> Result<u64, String> {
        let end = pos.checked_add(size).ok_or("HEIF location overflow")?;
        let bytes = data.get(pos..end).ok_or("Truncated HEIF location table")?;
        pos = end;
        Ok(bytes.iter().fold(0, |n, b| (n << 8) | u64::from(*b)))
    };
    let items = read(if version == 2 { 4 } else { 2 })?;
    if items > 256 {
        return Err("HEIF location item count exceeds 256".into());
    }
    let mut total = 0;
    let mut total_bytes = 0u64;
    for _ in 0..items {
        read(if version == 2 { 4 } else { 2 })?;
        if version != 0 {
            read(2)?;
        }
        read(2)?;
        read(sizes[2] as usize)?;
        let extents = read(2)?;
        total += extents;
        if extents > 128 || total > 4096 {
            return Err("HEIF location extent count exceeds safety limit".into());
        }
        for _ in 0..extents {
            read(sizes[3] as usize)?;
            read(sizes[0] as usize)?;
            let len = read(sizes[1] as usize)?;
            total_bytes = total_bytes
                .checked_add(if len == 0 { file_len } else { len })
                .ok_or("HEIF extent size overflow")?;
            if total_bytes > 128 * 1024 * 1024 {
                return Err("HEIF collected item data exceeds 128 MiB".into());
            }
        }
    }
    Ok(())
}

fn inspect(
    file: &mut File,
    start: u64,
    end: u64,
    depth: u8,
    visited: &mut usize,
    metadata: &mut Metadata,
) -> Result<(), String> {
    if depth > 8 {
        return Err("HEIF metadata nesting exceeds safety limit".into());
    }
    let mut offset = start;
    while offset < end {
        *visited += 1;
        if *visited > 4096 {
            return Err("HEIF box count exceeds safety limit".into());
        }
        if end - offset < 8 {
            return Err("Truncated HEIF box header".into());
        }
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header).map_err(|e| e.to_string())?;
        let mut len = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
        let mut header_len = 8;
        if len == 1 {
            let mut wide = [0; 8];
            file.read_exact(&mut wide).map_err(|e| e.to_string())?;
            len = u64::from_be_bytes(wide);
            header_len = 16;
        }
        if len == 0 {
            len = end - offset;
        }
        let next = offset
            .checked_add(len)
            .filter(|v| *v <= end)
            .ok_or("HEIF box extends beyond its parent")?;
        if len < header_len {
            return Err("Invalid HEIF box size".into());
        }
        let payload = offset + header_len;
        match &header[4..] {
            b"ftyp" if next - payload > 4096 => {
                return Err("HEIF brand table exceeds safety limit".into());
            }
            b"iloc" => {
                if next - payload > 1024 * 1024 {
                    return Err("HEIF location table exceeds 1 MiB".into());
                }
                let mut bytes = vec![0; (next - payload) as usize];
                file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
                validate_locations(&bytes, file.metadata().map_err(|e| e.to_string())?.len())?;
            }
            b"meta" => {
                if next - payload < 4 {
                    return Err("Truncated HEIF meta box".into());
                }
                inspect(file, payload + 4, next, depth + 1, visited, metadata)?;
            }
            b"iprp" | b"ipco" => inspect(file, payload, next, depth + 1, visited, metadata)?,
            b"irot" => {
                if next - payload != 1 {
                    return Err("Invalid HEIF rotation property".into());
                }
                let mut value = [0];
                file.read_exact(&mut value).map_err(|e| e.to_string())?;
                metadata.fallback_unaccepted |= value[0] != 0;
            }
            b"imir" | b"clap" => metadata.fallback_unaccepted = true,
            b"iinf" => {
                if next - payload < 6 {
                    return Err("Truncated HEIF item inventory".into());
                }
                let mut flags = [0; 4];
                file.read_exact(&mut flags).map_err(|e| e.to_string())?;
                let skip = if flags[0] == 0 { 6 } else { 8 };
                if next - payload < skip {
                    return Err("Truncated HEIF item inventory".into());
                }
                let mut count = vec![0; (skip - 4) as usize];
                file.read_exact(&mut count).map_err(|e| e.to_string())?;
                if count.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) > 256 {
                    return Err("HEIF item inventory exceeds 256 entries".into());
                }
                inspect(file, payload + skip, next, depth + 1, visited, metadata)?;
            }
            b"infe" => {
                if next - payload < 4 {
                    return Err("Truncated HEIF item description".into());
                }
                let mut flags = [0; 4];
                file.read_exact(&mut flags).map_err(|e| e.to_string())?;
                let item_offset = match flags[0] {
                    2 => 8,
                    3 => 10,
                    _ => {
                        metadata.fallback_unaccepted = true;
                        offset = next;
                        continue;
                    }
                };
                if next - payload < item_offset + 4 {
                    return Err("Truncated HEIF item description".into());
                }
                file.seek(SeekFrom::Start(payload + item_offset))
                    .map_err(|e| e.to_string())?;
                let mut kind = [0; 4];
                file.read_exact(&mut kind).map_err(|e| e.to_string())?;
                metadata.fallback_unaccepted |= &kind == b"Exif";
            }
            b"colr" => {
                if next - payload < 4 {
                    return Err("Truncated HEIF color declaration".into());
                }
                let mut kind = [0; 4];
                file.read_exact(&mut kind).map_err(|e| e.to_string())?;
                if &kind == b"nclx" {
                    if next - payload < 11 {
                        return Err("Truncated nclx color declaration".into());
                    }
                    let mut values = [0; 7];
                    file.read_exact(&mut values).map_err(|e| e.to_string())?;
                    let entry = [
                        u16::from_be_bytes([values[0], values[1]]),
                        u16::from_be_bytes([values[2], values[3]]),
                        u16::from_be_bytes([values[4], values[5]]),
                    ];
                    if metadata.color.is_some_and(|old| old != entry) {
                        return Err("Multiple different HEIF color declarations require an unsupported item mapping".into());
                    }
                    metadata.color = Some(entry);
                    let range = values[6] & 0x80 != 0;
                    if metadata.full_range.is_some_and(|old| old != range) {
                        return Err("Conflicting HEIF color ranges".into());
                    }
                    metadata.full_range = Some(range);
                } else if &kind == b"prof" || &kind == b"rICC" {
                    metadata.fallback_unaccepted = true;
                }
            }
            _ => {}
        }
        offset = next;
    }
    Ok(())
}

pub fn read_metadata(path: &Path) -> Result<Metadata, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > 512 * 1024 * 1024 {
        return Err("HEIF/AVIF exceeds the 512 MiB input bound".into());
    }
    let mut metadata = Metadata::default();
    inspect(&mut file, 0, len, 0, &mut 0, &mut metadata)?;
    Ok(metadata)
}

pub fn check_windows_color_policy(path: &Path) -> Result<(), String> {
    if !path.extension().is_some_and(|e| {
        ["avif", "heif", "heic"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    }) {
        return Ok(());
    }
    validate_windows_color(&read_metadata(path)?)
}

/// Apply the verified codec policy to content detected independently of suffix.
pub fn validate_windows_color(metadata: &Metadata) -> Result<(), String> {
    if let Some([_, transfer, matrix]) = metadata.color {
        if transfer == 16 || transfer == 18 {
            return Err(
                "HDR HEIF/AVIF tone mapping is not accepted for this SDR8 Windows path".into(),
            );
        }
        if matrix != 1 {
            return Err(format!(
                "Windows HEIF/AVIF color matrix {matrix} is not accepted: matrix-6 conversion failed independent pixel verification; a color-correct fallback is required"
            ));
        }
    } else {
        return Err("HEIF/AVIF has no verified nclx color declaration; the installed decoder's default matrix failed independent pixel verification".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncated_and_recursive_bmff_metadata_fails_boundedly() {
        let path = std::env::temp_dir().join(format!("focusview-heif-{}.avif", std::process::id()));
        std::fs::write(&path, b"\0\0\0\x40ftypbad").unwrap();
        assert!(check_windows_color_policy(&path).is_err());
        let mut bytes = Vec::from(&b"\0\0\0\x13colrnclx\0\x01\0\x0d\0\x06\x80"[..]);
        std::fs::write(&path, &bytes).unwrap();
        assert!(
            check_windows_color_policy(&path)
                .unwrap_err()
                .contains("matrix 6")
        );
        bytes[17] = 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(check_windows_color_policy(&path).is_ok());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn declared_location_counts_cannot_preallocate_unbounded_metadata() {
        assert!(
            validate_locations(&[2, 0, 0, 0, 0, 0, 255, 255, 255, 255], 64)
                .unwrap_err()
                .contains("count")
        );
        assert!(validate_locations(&[0, 0, 0, 0, 0, 0, 0, 1], 64).is_err());
        assert!(validate_locations(&[0, 0, 0, 0, 0x88, 0, 0, 0], 64).is_ok());
    }
}
