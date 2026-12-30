//! Restricted package reader. Archive names are never filesystem destinations.
//! Only independently pinned, allowlisted members reach the model-store writer.
use flate2::{Crc, read::DeflateDecoder};
use focusview_models::{FilePin, Manifest, Report, Status, Writer};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Take},
    sync::atomic::{AtomicBool, Ordering},
};
pub type Result<T> = std::result::Result<T, String>;
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
const MAX_OUTPUT: u64 = 256 * 1024 * 1024;
const MAX_DIRECTORY: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
#[cfg(test)]
mod tests;

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Runtime package operation cancelled; completed verified files kept.".into())
    } else {
        Ok(())
    }
}
fn relative(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name.is_ascii()
        && !name
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == ':')
        && name
            .trim_end_matches('/')
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}
#[derive(Clone)]
pub struct Package {
    archive: Manifest,
    members: Vec<(String, FilePin)>,
}
impl Package {
    pub fn new(archive: Manifest, members: Vec<(String, FilePin)>) -> Result<Self> {
        let mut names = HashSet::new();
        let mut destinations = HashSet::new();
        let mut bytes = 0u64;
        if archive.bytes() > MAX_ARCHIVE || members.is_empty() || members.len() > 32 {
            return Err("Package exceeds archive/member limits.".into());
        }
        for (name, pin) in &members {
            if !relative(name)
                || name.ends_with('/')
                || !names.insert(name)
                || !destinations.insert(pin.name().to_ascii_lowercase())
                || pin.name().eq_ignore_ascii_case(archive.name())
            {
                return Err("Invalid or duplicate package member/destination.".into());
            }
            bytes = bytes
                .checked_add(pin.bytes())
                .ok_or("Package size overflow")?;
        }
        if bytes > MAX_OUTPUT {
            return Err("Package output exceeds its256MiB limit.".into());
        }
        Ok(Self { archive, members })
    }
    pub fn archive(&self) -> &Manifest {
        &self.archive
    }
    pub fn archive_pin(&self) -> &FilePin {
        &self.archive
    }
    pub fn pins(&self) -> impl Iterator<Item = &FilePin> {
        self.members.iter().map(|(_, pin)| pin)
    }
    /// Hashes the whole package before interpreting it, preflights every selected
    /// header, then streams each bounded member through independent length/SHA256
    /// publication. Completed members remain resumable; no directory tree expands.
    pub fn install(
        &self,
        writer: &mut Writer,
        cancel: &AtomicBool,
        mut progress: impl FnMut(usize, &FilePin, u64, u64),
    ) -> Result<Report> {
        check(cancel)?;
        let mut file = writer.verified_file(&self.archive, cancel)?;
        let entries = directory(&mut file, self.archive.bytes(), &self.members, cancel)?;
        let mut result = Vec::new();
        for (index, ((_, pin), entry)) in self.members.iter().zip(entries).enumerate() {
            check(cancel)?;
            progress(index, pin, 0, pin.bytes());
            if writer.verify(pin, cancel)? != Status::Verified {
                file.seek(SeekFrom::Start(entry.data))
                    .map_err(|e| e.to_string())?;
                let compressed = (&mut file).take(entry.compressed);
                let decoder = match entry.method {
                    0 => Decoder::Stored(compressed),
                    8 => Decoder::Deflate(DeflateDecoder::new(compressed)),
                    _ => unreachable!(),
                };
                let mut input = Payload {
                    decoder,
                    crc: Crc::new(),
                    expected: entry.crc,
                    compressed: entry.compressed,
                };
                writer.install(pin, &mut input, Some(pin.bytes()), cancel, |n, total| {
                    progress(index, pin, n, total)
                })?;
            }
            check(cancel)?;
            if writer.verify(pin, cancel)? != Status::Verified {
                return Err("Extracted runtime file failed final verification.".into());
            }
            result.push((pin.name().into(), Status::Verified));
        }
        Ok(Report { files: result })
    }
}

/// Exact Microsoft package selected by the pinned C# project; CPU sessions keep
/// their original two DLL pins. This does not enable the DirectML provider.
pub fn runtime() -> Result<Package> {
    Package::new(
        focusview_models::RUNTIME_PACKAGE.manifest()?,
        focusview_models::runtime_pins()?
            .into_iter()
            .map(|pin| (format!("runtimes/win-x64/native/{}", pin.name()), pin))
            .collect(),
    )
}

#[derive(Clone)]
struct Entry {
    data: u64,
    compressed: u64,
    method: u16,
    crc: u32,
}
fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes(b[p..p + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}
fn fixed<const N: usize>(file: &mut File) -> Result<[u8; N]> {
    let mut b = [0; N];
    file.read_exact(&mut b)
        .map_err(|e| format!("Truncated package header: {e}"))?;
    Ok(b)
}
fn name(file: &mut File, count: usize) -> Result<String> {
    if count == 0 || count > 1024 {
        return Err("Package name exceeds limits.".into());
    }
    let mut bytes = vec![0; count];
    file.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|_| "Invalid package member name")?;
    if !relative(&text) {
        return Err("Unsafe package member name.".into());
    }
    Ok(text)
}
fn directory(
    file: &mut File,
    bytes: u64,
    members: &[(String, FilePin)],
    cancel: &AtomicBool,
) -> Result<Vec<Entry>> {
    if file.metadata().map_err(|e| e.to_string())?.len() != bytes || bytes < 22 {
        return Err("Package length changed.".into());
    }
    let tail_size = bytes.min(65557) as usize;
    file.seek(SeekFrom::Start(bytes - tail_size as u64))
        .map_err(|e| e.to_string())?;
    let mut tail = vec![0; tail_size];
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;
    let end = (0..=tail.len() - 22)
        .rev()
        .find(|&p| {
            tail[p..p + 4] == [0x50, 0x4b, 5, 6]
                && p + 22 + u16_at(&tail, p + 20) as usize == tail.len()
        })
        .ok_or("Package directory is missing or truncated")?;
    let count = u16_at(&tail, end + 10) as usize;
    let size = u32_at(&tail, end + 12) as u64;
    let offset = u32_at(&tail, end + 16) as u64;
    let end_offset = bytes - tail_size as u64 + end as u64;
    if u16_at(&tail, end + 4) != 0
        || u16_at(&tail, end + 6) != 0
        || u16_at(&tail, end + 8) as usize != count
        || count == 0
        || count > MAX_ENTRIES
        || size > MAX_DIRECTORY
        || offset.checked_add(size) != Some(end_offset)
    {
        return Err("Unsupported split/ZIP64/oversized package directory.".into());
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut selected = vec![None; members.len()];
    let mut seen = HashSet::new();
    for _ in 0..count {
        check(cancel)?;
        let h = fixed::<46>(file)?;
        if h[..4] != [0x50, 0x4b, 1, 2] {
            return Err("Invalid package directory header.".into());
        }
        let flags = u16_at(&h, 8);
        let method = u16_at(&h, 10);
        let compressed = u32_at(&h, 20) as u64;
        let output = u32_at(&h, 24) as u64;
        let extra = u16_at(&h, 30) as u64;
        let comment = u16_at(&h, 32) as u64;
        let local = u32_at(&h, 42) as u64;
        if flags & !0x0808 != 0
            || ![0, 8].contains(&method)
            || extra > 4096
            || comment > 4096
            || u16_at(&h, 34) != 0
            || compressed == u32::MAX as u64
            || output == u32::MAX as u64
            || local >= offset
        {
            return Err("Unsupported encrypted/ZIP64/package entry.".into());
        }
        let member = name(file, u16_at(&h, 28) as usize)?;
        if !seen.insert(member.clone()) {
            return Err("Duplicate package member.".into());
        }
        let next = file
            .stream_position()
            .map_err(|e| e.to_string())?
            .checked_add(extra + comment)
            .ok_or("Package offset overflow")?;
        if next > end_offset {
            return Err("Package directory exceeds its boundary.".into());
        }
        if let Some((i, (_, pin))) = members.iter().enumerate().find(|(_, (n, _))| n == &member) {
            if output != pin.bytes() || (u32_at(&h, 38) >> 16) & 0xf000 == 0xa000 {
                return Err("Package member size/type differs from pin.".into());
            }
            file.seek(SeekFrom::Start(local))
                .map_err(|e| e.to_string())?;
            let l = fixed::<30>(file)?;
            if l[..4] != [0x50, 0x4b, 3, 4]
                || u16_at(&l, 6) != flags
                || u16_at(&l, 8) != method
                || u16_at(&l, 28) > 4096
                || name(file, u16_at(&l, 26) as usize)? != member
            {
                return Err("Package local and directory headers differ.".into());
            }
            if flags & 8 == 0
                && (u32_at(&l, 14) != u32_at(&h, 16)
                    || u32_at(&l, 18) as u64 != compressed
                    || u32_at(&l, 22) as u64 != output)
            {
                return Err("Package local sizes/CRC differ.".into());
            }
            let data = file
                .stream_position()
                .map_err(|e| e.to_string())?
                .checked_add(u16_at(&l, 28) as u64)
                .ok_or("Package offset overflow")?;
            if data.checked_add(compressed).is_none_or(|end| end > offset) {
                return Err("Package payload exceeds its boundary.".into());
            }
            selected[i] = Some(Entry {
                data,
                compressed,
                method,
                crc: u32_at(&h, 16),
            });
        }
        file.seek(SeekFrom::Start(next))
            .map_err(|e| e.to_string())?;
    }
    if file.stream_position().map_err(|e| e.to_string())? != end_offset {
        return Err("Package directory length mismatch.".into());
    }
    selected
        .into_iter()
        .map(|entry| entry.ok_or_else(|| "Pinned runtime member is missing from package.".into()))
        .collect()
}

enum Decoder<'a> {
    Stored(Take<&'a mut File>),
    Deflate(DeflateDecoder<Take<&'a mut File>>),
}
struct Payload<'a> {
    decoder: Decoder<'a>,
    crc: Crc,
    expected: u32,
    compressed: u64,
}
impl Read for Payload<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let (n, consumed) = match &mut self.decoder {
            Decoder::Stored(reader) => {
                let n = reader.read(buffer)?;
                (n, self.compressed - reader.limit())
            }
            Decoder::Deflate(reader) => {
                let n = reader.read(buffer)?;
                (n, reader.total_in())
            }
        };
        self.crc.update(&buffer[..n]);
        if n == 0 && (self.crc.sum() != self.expected || consumed != self.compressed) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Package payload CRC/compressed length mismatch",
            ));
        }
        Ok(n)
    }
}
