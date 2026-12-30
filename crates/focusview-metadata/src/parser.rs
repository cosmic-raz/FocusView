use crate::{PhotoMetadata, State, capture};
type R<T> = Result<T, &'static str>;
fn part(b: &[u8], at: usize, count: usize) -> R<&[u8]> {
    b.get(at..at.checked_add(count).ok_or("Header offset overflow")?)
        .ok_or("Truncated header or metadata exceeds 256 KiB budget")
}
fn dimension(v: u32) -> R<u32> {
    if v == 0 || v > 1_000_000 {
        Err("Invalid header dimensions")
    } else {
        Ok(v)
    }
}
pub(crate) fn parse(b: &[u8]) -> R<PhotoMetadata> {
    let mut out = PhotoMetadata {
        state: State::Read,
        ..Default::default()
    };
    if b.starts_with(&[0xff, 0xd8]) {
        let mut at = 2;
        for _ in 0..512 {
            if *part(b, at, 1)?.first().unwrap() != 0xff {
                return Err("Invalid JPEG marker");
            }
            while part(b, at, 1)?[0] == 0xff {
                at += 1;
            }
            let marker = part(b, at, 1)?[0];
            at += 1;
            if marker == 0xda || marker == 0xd9 {
                return Ok(out);
            }
            if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                continue;
            }
            let len = u16::from_be_bytes(part(b, at, 2)?.try_into().unwrap()) as usize;
            if len < 2 {
                return Err("Invalid JPEG segment length");
            }
            let body = part(b, at + 2, len - 2)?;
            if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
                embedded_tiff(&body[6..], &mut out)?;
            }
            if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) {
                out.height = Some(dimension(u16::from_be_bytes(
                    part(body, 1, 2)?.try_into().unwrap(),
                ) as u32)?);
                out.width = Some(dimension(
                    u16::from_be_bytes(part(body, 3, 2)?.try_into().unwrap()) as u32,
                )?);
            }
            at += len;
        }
        return Err("JPEG marker budget exceeded");
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        for n in 0..512 {
            let len = u32::from_be_bytes(part(b, at, 4)?.try_into().unwrap()) as usize;
            let kind = part(b, at + 4, 4)?;
            if n == 0 && (kind != b"IHDR" || len != 13) {
                return Err("Invalid PNG IHDR");
            }
            if kind == b"IDAT" || kind == b"IEND" {
                return Ok(out);
            }
            let payload = part(b, at + 8, len)?;
            let crc = u32::from_be_bytes(part(b, at + 8 + len, 4)?.try_into().unwrap());
            if crc32(part(b, at + 4, len + 4)?) != crc {
                return Err("PNG header CRC mismatch");
            }
            if n == 0 {
                if kind != b"IHDR" || len != 13 {
                    return Err("Invalid PNG IHDR");
                }
                out.width = Some(dimension(u32::from_be_bytes(
                    payload[..4].try_into().unwrap(),
                ))?);
                out.height = Some(dimension(u32::from_be_bytes(
                    payload[4..8].try_into().unwrap(),
                ))?);
            }
            if kind == b"eXIf" {
                embedded_tiff(payload, &mut out)?;
            }
            at = at.checked_add(len + 12).ok_or("PNG offset overflow")?;
        }
        return Err("PNG chunk budget exceeded");
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        tiff(b, &mut out)?;
        return Ok(out);
    }
    out.state = State::Unsupported;
    Ok(out)
}
pub(crate) fn crc32(b: &[u8]) -> u32 {
    let mut c = !0u32;
    for v in b {
        c ^= u32::from(*v);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(c & 1)));
        }
    }
    !c
}
fn embedded_tiff(b: &[u8], out: &mut PhotoMetadata) -> R<()> {
    let (width, height) = (out.width, out.height);
    tiff(b, out)?;
    out.width = width.or(out.width);
    out.height = height.or(out.height);
    Ok(())
}
fn tiff(b: &[u8], out: &mut PhotoMetadata) -> R<()> {
    let le = match part(b, 0, 2)? {
        b"II" => true,
        b"MM" => false,
        _ => return Err("Invalid TIFF byte order"),
    };
    let u16at = |at| -> R<u16> {
        let p = part(b, at, 2)?.try_into().unwrap();
        Ok(if le {
            u16::from_le_bytes(p)
        } else {
            u16::from_be_bytes(p)
        })
    };
    let u32at = |at| -> R<u32> {
        let p = part(b, at, 4)?.try_into().unwrap();
        Ok(if le {
            u32::from_le_bytes(p)
        } else {
            u32::from_be_bytes(p)
        })
    };
    if u16at(2)? != 42 {
        return Err("Unsupported TIFF version");
    }
    let mut todo = vec![u32at(4)? as usize];
    let mut seen = Vec::new();
    let (mut date, mut zone) = (None, None);
    while let Some(at) = todo.pop() {
        if at < 8 || seen.contains(&at) || seen.len() >= 4 {
            return Err("Invalid or cyclic EXIF directory");
        }
        seen.push(at);
        let count = u16at(at)? as usize;
        if count > 256 {
            return Err("EXIF directory entry budget exceeded");
        }
        part(b, at + 2, count * 12 + 4)?;
        for i in 0..count {
            let p = at + 2 + i * 12;
            let tag = u16at(p)?;
            let form = u16at(p + 2)?;
            let n = u32at(p + 4)? as usize;
            // Unknown fields (including GPS IFD) are never dereferenced.
            let numeric = matches!(tag, 0x100 | 0x101 | 0x112 | 0x8769 | 0xa002 | 0xa003);
            let text = matches!(tag, 0x10e | 0x10f | 0x110 | 0x9003 | 0x9011 | 0xa434);
            if numeric {
                if n != 1 || !matches!(form, 3 | 4) {
                    return Err("Invalid EXIF scalar");
                }
                let value = if form == 3 {
                    u16at(p + 8)? as u32
                } else {
                    u32at(p + 8)?
                };
                match tag {
                    0x100 | 0xa002 => out.width = Some(dimension(value)?),
                    0x101 | 0xa003 => out.height = Some(dimension(value)?),
                    0x112 => {
                        if (1..=8).contains(&value) {
                            out.orientation = Some(value as u8)
                        } else {
                            return Err("Invalid EXIF orientation");
                        }
                    }
                    0x8769 => todo.push(value as usize),
                    _ => {}
                }
            } else if text {
                if form != 2 || n == 0 || n > 257 {
                    return Err("EXIF text budget or type invalid");
                }
                let pos = if n <= 4 {
                    p + 8
                } else {
                    u32at(p + 8)? as usize
                };
                let raw = part(b, pos, n)?;
                let value = String::from_utf8_lossy(raw)
                    .trim_end_matches('\0')
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
                    .trim()
                    .to_owned();
                if value.len() > 256 {
                    return Err("EXIF text exceeds UTF-8 budget");
                }
                match tag {
                    0x10e => out.description = value,
                    0x10f => out.make = value,
                    0x110 => out.model = value,
                    0xa434 => out.lens = value,
                    0x9003 => date = Some(value),
                    0x9011 => zone = Some(value),
                    _ => {}
                }
            }
        }
    }
    if let Some(date) = date {
        let mut local = date.into_bytes();
        if local.len() == 19 && local[4] == b':' && local[7] == b':' {
            local[4] = b'-';
            local[7] = b'-';
        } else {
            return Ok(());
        }
        let zone = zone.and_then(|s| offset(&s));
        out.captured = String::from_utf8(local)
            .ok()
            .and_then(|s| capture(&s, zone));
    }
    Ok(())
}
fn offset(s: &str) -> Option<i16> {
    let b = s.as_bytes();
    if b.len() != 6
        || !matches!(b[0], b'+' | b'-')
        || b[3] != b':'
        || ![b[1], b[2], b[4], b[5]].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let hour: i16 = s[1..3].parse().ok()?;
    let minute: i16 = s[4..6].parse().ok()?;
    if hour > 14 || minute > 59 || hour == 14 && minute != 0 {
        return None;
    }
    Some((hour * 60 + minute) * if b[0] == b'-' { -1 } else { 1 })
}
