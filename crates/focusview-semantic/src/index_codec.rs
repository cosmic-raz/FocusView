//! Bounded FVSIDX01 wire format, verified against the original C# codec.
//! Operates on caller-supplied bytes; owns no file or implicit activation.
use crate::{
    DIMENSION, Result,
    index::{Entry, MAX_ENTRIES, MAX_INDEX_BYTES, Snapshot, compare_paths, tick},
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
const MAGIC: &[u8; 8] = b"FVSIDX01";
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Semantic codec cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.bytes.len())
            .ok_or("Semantic index is truncated.")?;
        let data = &self.bytes[self.at..end];
        self.at = end;
        Ok(data)
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self, limit: usize) -> Result<String> {
        let mut size = 0u32;
        let mut done = false;
        for shift in (0..35).step_by(7) {
            let byte = self.take(1)?[0];
            if shift == 28 && byte > 7 {
                return Err("Invalid semantic string length.".into());
            }
            size |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                done = true;
                break;
            }
        }
        if !done || size as usize > limit {
            return Err("Semantic string exceeds its budget.".into());
        }
        std::str::from_utf8(self.take(size as usize)?)
            .map(str::to_owned)
            .map_err(|_| "Semantic index contains invalid UTF-8.".into())
    }
}
pub fn decode(bytes: &[u8], expected_revision: &str, cancel: &AtomicBool) -> Result<Snapshot> {
    check(cancel)?;
    if bytes.len() > MAX_INDEX_BYTES
        || expected_revision.trim().is_empty()
        || expected_revision.len() > 1024
    {
        return Err("Invalid semantic input/revision budget.".into());
    }
    let mut reader = Reader { bytes, at: 0 };
    if reader.take(8)? != MAGIC || reader.i32()? != 1 || reader.i32()? != DIMENSION as i32 {
        return Err("Invalid semantic index header/version/dimension.".into());
    }
    let revision = reader.string(1024)?;
    if revision != expected_revision {
        return Err(
            "Semantic index belongs to a different model/input revision; existing bytes preserved."
                .into(),
        );
    }
    let generation = reader.i64()?;
    let updated = reader.i64()?;
    tick(updated)?;
    let count = reader.i32()?;
    if generation < 0
        || count < 0
        || count as usize > MAX_ENTRIES
        || count as usize > (bytes.len() - reader.at) / 534
    {
        return Err("Invalid semantic index counts.".into());
    }
    let mut entries = Vec::new();
    entries
        .try_reserve(count as usize)
        .map_err(|_| "Cannot allocate bounded semantic entries.")?;
    for i in 0..count {
        if i & 255 == 0 {
            check(cancel)?;
        }
        let value = reader.string(32767 * 4)?;
        if !Path::new(&value).is_absolute() {
            return Err("Semantic index path must be fully qualified.".into());
        }
        let normalized = crate::index::path(&value)?;
        if compare_paths(&normalized, &value) != std::cmp::Ordering::Equal {
            return Err("Semantic index path is not normalized.".into());
        }
        let size = reader.i64()?;
        let modified = reader.i64()?;
        tick(modified)?;
        if size < 0 || reader.i32()? != DIMENSION as i32 {
            return Err("Invalid semantic file metadata/dimension.".into());
        }
        let vector: Vec<i8> = reader.take(DIMENSION)?.iter().map(|&v| v as i8).collect();
        entries.push(Entry::new(&value, size, modified, &vector)?);
    }
    if reader.at != bytes.len() {
        return Err("Semantic index contains trailing data.".into());
    }
    check(cancel)?;
    Snapshot::new(&revision, generation as u64, updated, entries)
}
fn string(bytes: &mut Vec<u8>, value: &str) {
    let mut n = value.len() as u32;
    while n >= 128 {
        bytes.push((n as u8) | 0x80);
        n >>= 7;
    }
    bytes.push(n as u8);
    bytes.extend_from_slice(value.as_bytes());
}
fn string_size(value: &str) -> usize {
    let mut length = value.len();
    let mut prefix = 1;
    while length >= 128 {
        length >>= 7;
        prefix += 1;
    }
    prefix + value.len()
}
pub fn encode(snapshot: &Snapshot, cancel: &AtomicBool) -> Result<Vec<u8>> {
    check(cancel)?;
    let mut size = 8 + 4 + 4 + string_size(snapshot.revision()) + 8 + 8 + 4;
    for entry in snapshot.entries() {
        size = size
            .checked_add(string_size(&entry.file().path) + 8 + 8 + 4 + DIMENSION)
            .filter(|&s| s <= MAX_INDEX_BYTES)
            .ok_or("Semantic index exceeds 512 MiB; previous bytes preserved.")?;
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve(size)
        .map_err(|_| "Cannot allocate bounded semantic output.")?;
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&1i32.to_le_bytes());
    bytes.extend_from_slice(&(DIMENSION as i32).to_le_bytes());
    string(&mut bytes, snapshot.revision());
    bytes.extend_from_slice(&(snapshot.generation() as i64).to_le_bytes());
    bytes.extend_from_slice(&snapshot.updated_ticks().to_le_bytes());
    bytes.extend_from_slice(&(snapshot.entries().len() as i32).to_le_bytes());
    for (i, entry) in snapshot.entries().iter().enumerate() {
        if i & 255 == 0 {
            check(cancel)?;
        }
        string(&mut bytes, &entry.file().path);
        bytes.extend_from_slice(&entry.file().size.to_le_bytes());
        bytes.extend_from_slice(&entry.file().modified_ticks.to_le_bytes());
        bytes.extend_from_slice(&(DIMENSION as i32).to_le_bytes());
        bytes.extend(entry.embedding().iter().map(|&v| v as u8));
    }
    check(cancel)?;
    Ok(bytes)
}
