//! Bounded IFD0 RAW/ICC admission, before a generic decoder can ignore metadata.
use crate::{Result, check, profile::MAX_ICC};
use std::{
    io::{Read, Seek, SeekFrom},
    sync::atomic::AtomicBool,
};
#[derive(Default)]
pub(super) struct Metadata {
    pub raw: bool,
    pub icc: Option<Vec<u8>>,
}
pub(super) fn inspect(
    input: &mut (impl Read + Seek),
    header: &[u8],
    length: u64,
    cancel: &AtomicBool,
) -> Result<Metadata> {
    let little = match header.get(..4) {
        Some(b"II\x2a\x00") => true,
        Some(b"MM\x00\x2a") => false,
        _ => return Err("TIFF container header is not accepted for color admission".into()),
    };
    let u16_at = |b: [u8; 2]| {
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_at = |b: [u8; 4]| {
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let offset = u64::from(u32_at(
        header
            .get(4..8)
            .ok_or("Truncated TIFF header")?
            .try_into()
            .unwrap(),
    ));
    if offset < 8 || offset.checked_add(2).is_none_or(|n| n > length) {
        return Err("Invalid TIFF IFD0 offset".into());
    }
    check(cancel)?;
    input
        .seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut count = [0; 2];
    input.read_exact(&mut count).map_err(|e| e.to_string())?;
    let count = u64::from(u16_at(count));
    if count > 4096 || offset + 2 + count * 12 + 4 > length {
        return Err("TIFF IFD0 exceeds its bounded source table".into());
    }
    let (mut dng, mut cfa, mut private, mut sub, mut dimensions) =
        (false, false, false, false, false);
    let mut icc: Option<(u32, [u8; 4])> = None;
    for _ in 0..count {
        check(cancel)?;
        let mut e = [0; 12];
        input.read_exact(&mut e).map_err(|e| e.to_string())?;
        let tag = u16_at(e[..2].try_into().unwrap());
        let kind = u16_at(e[2..4].try_into().unwrap());
        let size = u32_at(e[4..8].try_into().unwrap());
        match tag {
            50706 => {
                if dng || kind != 1 || size != 4 || e[8] != 1 {
                    return Err("Invalid or unsupported TIFF DNG version".into());
                }
                dng = true;
            }
            262 if kind == 3 && size == 1 => {
                cfa |= u16_at(e[8..10].try_into().unwrap()) == 32803;
            }
            50740 => private = true,
            330 => sub = true,
            256 | 257 => dimensions = true,
            34675 => {
                if icc.is_some() || !matches!(kind, 1 | 7) || size == 0 || size as usize > MAX_ICC {
                    return Err("Invalid, duplicate or oversized TIFF ICC declaration".into());
                }
                icc = Some((size, e[8..12].try_into().unwrap()));
            }
            _ => {}
        }
    }
    if dng || cfa || (private && sub && !dimensions) {
        return Ok(Metadata {
            raw: true,
            icc: None,
        });
    }
    let Some((size, value)) = icc else {
        return Ok(Metadata::default());
    };
    if size <= 4 {
        return Ok(Metadata {
            raw: false,
            icc: Some(value[..size as usize].to_vec()),
        });
    }
    let start = u64::from(u32_at(value));
    if start < 8 || start + u64::from(size) > length {
        return Err("TIFF ICC data exceeds the source bounds".into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| "TIFF ICC allocation failed")?;
    bytes.resize(size as usize, 0);
    input
        .seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    for chunk in bytes.chunks_mut(65536) {
        check(cancel)?;
        input
            .read_exact(chunk)
            .map_err(|e| format!("TIFF ICC data is truncated: {e}"))?;
    }
    Ok(Metadata {
        raw: false,
        icc: Some(bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn file(little: bool, entries: &[(u16, u16, u32, [u8; 4])]) -> Vec<u8> {
        let u16b = |n: u16| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let u32b = |n: u32| {
            if little {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let mut out = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        out.extend(u16b(42));
        out.extend(u32b(8));
        out.extend(u16b(entries.len() as u16));
        for (tag, kind, count, value) in entries {
            out.extend(u16b(*tag));
            out.extend(u16b(*kind));
            out.extend(u32b(*count));
            out.extend(value);
        }
        out.extend([0; 4]);
        out
    }
    fn read(bytes: &[u8]) -> Result<Metadata> {
        inspect(
            &mut Cursor::new(bytes),
            &bytes[..bytes.len().min(32)],
            bytes.len() as u64,
            &AtomicBool::new(false),
        )
    }
    #[test]
    fn byte_and_undefined_profiles_are_collected_exactly_in_both_endians() {
        for little in [true, false] {
            for kind in [1, 7] {
                let inline = file(little, &[(34675, kind, 4, [1, 2, 3, 4])]);
                assert_eq!(read(&inline).unwrap().icc.unwrap(), [1, 2, 3, 4]);
                let offset = if little {
                    26u32.to_le_bytes()
                } else {
                    26u32.to_be_bytes()
                };
                let mut external = file(little, &[(34675, kind, 128, offset)]);
                external.extend(0..128);
                let metadata = read(&external).unwrap();
                assert!(!metadata.raw);
                assert_eq!(metadata.icc.unwrap(), (0..128).collect::<Vec<u8>>());
            }
        }
    }
    #[test]
    fn malformed_icc_declarations_fail_before_an_image_decoder_can_ignore_them() {
        for entries in [
            vec![(34675, 3, 4, [0; 4])],
            vec![(34675, 1, 0, [0; 4])],
            vec![(34675, 1, (MAX_ICC + 1) as u32, [0; 4])],
            vec![(34675, 1, 128, u32::MAX.to_le_bytes())],
            vec![(34675, 7, 128, 26u32.to_le_bytes())],
            vec![(34675, 1, 4, [1; 4]); 2],
        ] {
            assert!(read(&file(true, &entries)).is_err());
        }
        let bytes = file(true, &[]);
        assert!(
            inspect(
                &mut Cursor::new(&bytes),
                &bytes,
                bytes.len() as u64,
                &AtomicBool::new(true)
            )
            .is_err()
        );
    }
}
