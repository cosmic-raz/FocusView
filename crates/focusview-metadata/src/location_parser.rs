//! Explicit bounded GPS extraction. The default header parser never calls this.
use crate::location::Location;
type R<T> = Result<T, &'static str>;
fn part(b: &[u8], at: usize, n: usize) -> R<&[u8]> {
    b.get(at..at.checked_add(n).ok_or("Location offset overflow")?)
        .ok_or("Truncated GPS or location exceeds header budget")
}
fn merge(current: &mut Option<Location>, next: Option<Location>) -> R<()> {
    if let Some(next) = next {
        if current.as_ref().is_some_and(|c| c != &next) {
            return Err("Conflicting embedded GPS headers");
        }
        *current = Some(next);
    }
    Ok(())
}
pub(crate) fn parse(b: &[u8]) -> R<Option<Location>> {
    if b.starts_with(b"II") || b.starts_with(b"MM") {
        return tiff(b);
    }
    let mut found = None;
    if b.starts_with(&[255, 216]) {
        let mut at = 2;
        for _ in 0..512 {
            if part(b, at, 1)?[0] != 255 {
                return Err("Invalid location JPEG marker");
            }
            while part(b, at, 1)?[0] == 255 {
                at += 1;
            }
            let marker = part(b, at, 1)?[0];
            at += 1;
            if marker == 0xda || marker == 0xd9 {
                return Ok(found);
            }
            if marker == 1 || (0xd0..=0xd7).contains(&marker) {
                continue;
            }
            let n = u16::from_be_bytes(part(b, at, 2)?.try_into().unwrap()) as usize;
            if n < 2 {
                return Err("Invalid location JPEG segment");
            }
            let body = part(b, at + 2, n - 2)?;
            if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
                merge(&mut found, tiff(&body[6..])?)?;
            }
            at += n;
        }
        return Err("Location JPEG marker budget exceeded");
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        for index in 0..512 {
            let n = u32::from_be_bytes(part(b, at, 4)?.try_into().unwrap()) as usize;
            let kind = part(b, at + 4, 4)?;
            if index == 0 && (kind != b"IHDR" || n != 13) {
                return Err("Invalid location PNG IHDR");
            }
            if kind == b"IDAT" || kind == b"IEND" {
                return Ok(found);
            }
            let data = part(b, at + 8, n)?;
            let crc = u32::from_be_bytes(part(b, at + 8 + n, 4)?.try_into().unwrap());
            if crate::parser::crc32(part(b, at + 4, n + 4)?) != crc {
                return Err("Location PNG CRC mismatch");
            }
            if kind == b"eXIf" {
                merge(&mut found, tiff(data)?)?;
            }
            at += n + 12;
        }
        return Err("Location PNG chunk budget exceeded");
    }
    Err("Unsupported location container")
}
struct Tiff<'a> {
    b: &'a [u8],
    le: bool,
}
impl<'a> Tiff<'a> {
    fn u16(&self, p: usize) -> R<u16> {
        let b = part(self.b, p, 2)?.try_into().unwrap();
        Ok(if self.le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }
    fn u32(&self, p: usize) -> R<u32> {
        let b = part(self.b, p, 4)?.try_into().unwrap();
        Ok(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
    fn entries(&self, at: usize) -> R<usize> {
        if at < 8 {
            return Err("Invalid GPS directory offset");
        }
        let n = self.u16(at)? as usize;
        if n > 256 {
            return Err("GPS directory entry budget exceeded");
        }
        part(self.b, at + 2, n * 12 + 4)?;
        Ok(n)
    }
    fn bytes(&self, p: usize, n: usize) -> R<&'a [u8]> {
        let at = if n <= 4 {
            p + 8
        } else {
            self.u32(p + 8)? as usize
        };
        part(self.b, at, n)
    }
    fn reference(&self, p: usize, form: u16, n: usize) -> R<String> {
        if form != 2 || n == 0 || n > 32 {
            return Err("Invalid GPS reference type/budget");
        }
        let b = self.bytes(p, n)?;
        let end = b.iter().position(|&v| v == 0).unwrap_or(b.len());
        if !b[..end].is_ascii() || b[end..].iter().any(|&v| v != 0) {
            return Err("Invalid ASCII GPS reference");
        }
        Ok(String::from_utf8(b[..end].to_vec()).unwrap())
    }
    fn rational(&self, p: usize, form: u16, n: usize) -> R<[f64; 3]> {
        if form != 5 || n != 3 {
            return Err("GPS DMS needs three unsigned rationals");
        }
        let at = self.u32(p + 8)? as usize;
        part(self.b, at, 24)?;
        let mut out = [0.; 3];
        for (i, v) in out.iter_mut().enumerate() {
            let denominator = self.u32(at + i * 8 + 4)?;
            if denominator == 0 {
                return Err("GPS rational denominator is zero");
            }
            *v = f64::from(self.u32(at + i * 8)?) / f64::from(denominator);
        }
        Ok(out)
    }
    fn gps(&self, at: usize) -> R<Option<Location>> {
        let n = self.entries(at)?;
        let (mut lat, mut lon, mut lr, mut or) = (None, None, None, None);
        let mut label = String::new();
        let mut seen = Vec::new();
        for i in 0..n {
            let p = at + 2 + i * 12;
            let tag = self.u16(p)?;
            if !matches!(tag, 1..=4 | 0x1c) {
                continue;
            }
            if seen.contains(&tag) {
                return Err("Duplicate GPS property");
            }
            seen.push(tag);
            let form = self.u16(p + 2)?;
            let n = self.u32(p + 4)? as usize;
            match tag {
                1 => lr = Some(self.reference(p, form, n)?),
                2 => lat = Some(self.rational(p, form, n)?),
                3 => or = Some(self.reference(p, form, n)?),
                4 => lon = Some(self.rational(p, form, n)?),
                0x1c => {
                    if form != 7 || n > 16384 {
                        return Err("GPS area information exceeds type/budget");
                    }
                    let data = self.bytes(p, n)?;
                    if let Some(data) = data.strip_prefix(b"ASCII\0\0\0") {
                        let data = data.strip_suffix(&[0]).unwrap_or(data);
                        if data.is_ascii() {
                            label = String::from_utf8(data.to_vec()).unwrap();
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        let (Some(lat), Some(lon), Some(lr), Some(or)) = (lat, lon, lr, or) else {
            return Ok(None);
        };
        Ok(Location::from_dms(lat, &lr, lon, &or, &label))
    }
}
fn tiff(b: &[u8]) -> R<Option<Location>> {
    let t = Tiff {
        b,
        le: match part(b, 0, 2)? {
            b"II" => true,
            b"MM" => false,
            _ => return Err("Invalid GPS TIFF byte order"),
        },
    };
    if t.u16(2)? != 42 {
        return Err("Unsupported GPS TIFF version");
    }
    let mut todo = vec![t.u32(4)? as usize];
    let mut seen = Vec::new();
    let mut gps = None;
    while let Some(at) = todo.pop() {
        if seen.contains(&at) || seen.len() >= 4 {
            return Err("Invalid or cyclic GPS parent directories");
        }
        seen.push(at);
        let n = t.entries(at)?;
        for i in 0..n {
            let p = at + 2 + i * 12;
            let tag = t.u16(p)?;
            if !matches!(tag, 0x8769 | 0x8825) {
                continue;
            }
            if t.u16(p + 2)? != 4 || t.u32(p + 4)? != 1 {
                return Err("Invalid GPS directory pointer");
            }
            let target = t.u32(p + 8)? as usize;
            if tag == 0x8825 {
                if seen.contains(&target) {
                    return Err("Cyclic GPS directory pointer");
                }
                merge(&mut gps, t.gps(target)?)?;
            } else {
                todo.push(target);
            }
        }
    }
    Ok(gps)
}
#[cfg(test)]
mod tests {
    use crate::{HEADER_BYTES, State, inspect, inspect_location, read_location};
    use std::{
        fs,
        io::Write,
        sync::atomic::{AtomicBool, AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };
    fn u16v(b: &mut Vec<u8>, v: u16, le: bool) {
        b.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
    }
    fn u32v(b: &mut Vec<u8>, v: u32, le: bool) {
        b.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
    }
    fn entry(b: &mut Vec<u8>, tag: u16, form: u16, n: u32, value: u32, le: bool) {
        u16v(b, tag, le);
        u16v(b, form, le);
        u32v(b, n, le);
        u32v(b, value, le);
    }
    fn fixture(le: bool) -> Vec<u8> {
        let mut b = if le { b"II".to_vec() } else { b"MM".to_vec() };
        u16v(&mut b, 42, le);
        u32v(&mut b, 8, le);
        u16v(&mut b, 1, le);
        entry(&mut b, 0x8825, 4, 1, 26, le);
        u32v(&mut b, 0, le);
        u16v(&mut b, 5, le);
        // Inline ASCII bytes are byte-order independent, unlike scalar offsets.
        u16v(&mut b, 1, le);
        u16v(&mut b, 2, le);
        u32v(&mut b, 2, le);
        b.extend_from_slice(b"N\0\0\0");
        entry(&mut b, 2, 5, 3, 92, le);
        u16v(&mut b, 3, le);
        u16v(&mut b, 2, le);
        u32v(&mut b, 2, le);
        b.extend_from_slice(b"E\0\0\0");
        entry(&mut b, 4, 5, 3, 116, le);
        let area = b"ASCII\0\0\0  Test\t Place \0";
        entry(&mut b, 0x1c, 7, area.len() as u32, 140, le);
        u32v(&mut b, 0, le);
        assert_eq!(b.len(), 92);
        for (n, d) in [(48, 1), (51, 1), (3024, 100), (2, 1), (17, 1), (402, 10)] {
            u32v(&mut b, n, le);
            u32v(&mut b, d, le);
        }
        b.extend_from_slice(area);
        b
    }
    fn jpeg(tiffs: &[&[u8]]) -> Vec<u8> {
        let mut b = vec![255, 216];
        for t in tiffs {
            b.extend([255, 225]);
            b.extend(((t.len() + 8) as u16).to_be_bytes());
            b.extend(b"Exif\0\0");
            b.extend(*t);
        }
        b.extend([255, 217]);
        b
    }
    fn chunk(b: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        b.extend((data.len() as u32).to_be_bytes());
        let at = b.len();
        b.extend(kind);
        b.extend(data);
        b.extend(crate::parser::crc32(&b[at..]).to_be_bytes());
    }
    fn png(tiff: &[u8]) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut b, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        chunk(&mut b, b"eXIf", tiff);
        chunk(&mut b, b"IDAT", &[]);
        b
    }
    #[test]
    fn explicit_both_endian_gps_read_matches_dms_and_default_read_stays_blind() {
        for le in [true, false] {
            let t = fixture(le);
            for b in [t.clone(), jpeg(&[&t]), png(&t)] {
                let ordinary = inspect(&b);
                assert_eq!(ordinary.state, State::Read);
                assert!(ordinary.note.contains("GPS excluded"));
                assert!(!ordinary.search_text().contains("Place"));
                let result = inspect_location(&b);
                assert_eq!(result.state, State::Read);
                let location = result.location.unwrap();
                assert_eq!(location.coordinate_text(), "48.858400, 2.294500");
                assert_eq!(location.label(), "Test Place");
            }
        }
        let mut unknown = fixture(true);
        unknown[140..148].copy_from_slice(b"UNICODE\0");
        assert_eq!(inspect_location(&unknown).location.unwrap().label(), "");
    }
    #[test]
    fn malformed_truncated_conflicting_and_over_budget_gps_are_bounded() {
        let original = fixture(true);
        for end in 0..original.len() {
            let _ = inspect_location(&original[..end]);
        }
        for at in 0..original.len() {
            for byte in [0, 255] {
                let mut b = original.clone();
                b[at] = byte;
                let _ = inspect_location(&b);
            }
        }
        let mut b = original.clone();
        b[96..100].fill(0);
        assert_eq!(inspect_location(&b).state, State::Invalid);
        let mut b = original.clone();
        b[42..44].copy_from_slice(&4u16.to_le_bytes());
        assert_eq!(inspect_location(&b).state, State::Invalid);
        let mut b = original.clone();
        b[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(inspect(&b).state, State::Read);
        assert_eq!(inspect_location(&b).state, State::Invalid);
        let mut b = original.clone();
        b[10..12].copy_from_slice(&0x8769u16.to_le_bytes());
        b[18..22].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(inspect_location(&b).state, State::Invalid);
        let mut b = png(&original);
        b[29] ^= 1;
        assert_eq!(inspect_location(&b).state, State::Invalid);
        let mut other = original.clone();
        other[92..96].copy_from_slice(&49u32.to_le_bytes());
        assert_eq!(
            inspect_location(&jpeg(&[&original, &other])).state,
            State::Invalid
        );
        let mut b = original.clone();
        b.resize(HEADER_BYTES + 1024, 0);
        b[18..22].copy_from_slice(&((HEADER_BYTES + 16) as u32).to_le_bytes());
        assert_eq!(inspect_location(&b).state, State::Invalid);
        assert_eq!(inspect(&b).state, State::Read);
        assert_eq!(inspect_location(b"unknown").state, State::Unsupported);
    }
    #[test]
    fn explicit_file_read_is_cancellable_and_preserves_all_source_bytes() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-location-{}-{}-{}.tif",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let data = fixture(false);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(&data).unwrap();
        drop(file);
        assert_eq!(
            read_location(&path, &AtomicBool::new(false))
                .unwrap()
                .location
                .unwrap()
                .label(),
            "Test Place"
        );
        assert!(
            read_location(&path, &AtomicBool::new(true))
                .unwrap_err()
                .contains("cancelled")
        );
        assert_eq!(fs::read(&path).unwrap(), data);
        assert!(
            path.parent() == Some(std::env::temp_dir().as_path())
                && path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-location-")
        );
        fs::remove_file(path).unwrap();
    }
}
