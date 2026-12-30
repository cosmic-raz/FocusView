//! Read-only, size-first SHA256 duplicate discovery. Results are session-only;
//! source reconciliation invalidates them. No worker ever deletes/moves media.
use crate::{Catalog, Entry, Result, path_key};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct DuplicateOptions {
    pub max_bytes: u64,
}
impl Default for DuplicateOptions {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct DuplicateSummary {
    pub groups: usize,
    pub matching_files: usize,
    pub candidates: usize,
    pub hashed: usize,
    pub skipped: usize,
    pub bytes_read: u64,
}
pub(crate) struct Index {
    pub summary: DuplicateSummary,
    marks: HashMap<String, (usize, [u8; 32])>,
}
impl Index {
    pub fn contains(&self, key: &str) -> bool {
        self.marks.contains_key(key)
    }
    pub fn label(&self, key: &str) -> Option<String> {
        self.marks.get(key).map(|(count, sha)| {
            format!(
                "{count} exact · SHA256 {}",
                sha.iter().map(|b| format!("{b:02X}")).collect::<String>()
            )
        })
    }
}
fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Duplicate scan cancelled; previous results retained.".into())
    } else {
        Ok(())
    }
}
fn hash_reader(
    reader: &mut impl Read,
    bytes: u64,
    cancel: &AtomicBool,
    total: &mut u64,
) -> Result<[u8; 32]> {
    let mut remaining = bytes;
    let mut buffer = [0u8; 64 * 1024];
    let mut hash = Sha256::new();
    while remaining > 0 {
        cancelled(cancel)?;
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let n = reader
            .read(&mut buffer[..wanted])
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Source became shorter during hashing.".into());
        }
        remaining -= n as u64;
        *total += n as u64;
        hash.update(&buffer[..n]);
    }
    cancelled(cancel)?;
    Ok(hash.finalize().into())
}
fn unchanged(entry: &Entry, meta: &fs::Metadata) -> bool {
    meta.is_file()
        && !crate::scan::excluded(&entry.path, meta)
        && meta.len() == entry.bytes
        && crate::scan::modified(meta) == (entry.modified_ms, entry.modified_subsec_ns)
}
fn hash_file(entry: &Entry, cancel: &AtomicBool, total: &mut u64) -> Result<[u8; 32]> {
    let ordinary = || -> Result<()> {
        let meta = fs::symlink_metadata(&entry.path).map_err(|e| e.to_string())?;
        if !unchanged(entry, &meta)
            || path_key(&entry.path.canonicalize().map_err(|e| e.to_string())?)
                != path_key(&entry.path)
        {
            return Err("Duplicate source changed or became a link.".into());
        }
        Ok(())
    };
    ordinary()?;
    let mut file = File::open(&entry.path).map_err(|e| e.to_string())?;
    if !unchanged(entry, &file.metadata().map_err(|e| e.to_string())?) {
        return Err("Opened source changed.".into());
    }
    let hash = hash_reader(&mut file, entry.bytes, cancel, total)?;
    if !unchanged(entry, &file.metadata().map_err(|e| e.to_string())?) {
        return Err("Source changed during hashing.".into());
    }
    ordinary()?;
    Ok(hash)
}
pub(crate) fn find(
    catalog: &Catalog,
    options: DuplicateOptions,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Index> {
    cancelled(cancel)?;
    if options.max_bytes == 0 || options.max_bytes > 1024 * 1024 * 1024 * 1024 {
        return Err("Duplicate read budget must be 1 byte to 1 TiB.".into());
    }
    let mut sizes: BTreeMap<u64, Vec<&Entry>> = BTreeMap::new();
    for (i, entry) in catalog.entries.iter().enumerate() {
        if i % 128 == 0 {
            cancelled(cancel)?;
        }
        if entry.bytes > 0 {
            sizes.entry(entry.bytes).or_default().push(entry);
        }
    }
    sizes.retain(|_, entries| entries.len() > 1);
    let planned: u128 = sizes
        .iter()
        .map(|(size, entries)| u128::from(*size) * entries.len() as u128)
        .sum();
    if planned > u128::from(options.max_bytes) {
        return Err(format!(
            "Duplicate candidates need {planned} bytes; read budget is {}. Increase the budget explicitly before scanning.",
            options.max_bytes
        ));
    }
    let mut summary = DuplicateSummary {
        candidates: sizes.values().map(Vec::len).sum(),
        ..Default::default()
    };
    let mut groups: BTreeMap<(u64, [u8; 32]), Vec<&Entry>> = BTreeMap::new();
    for (bytes, mut entries) in sizes.into_iter().rev() {
        entries.sort_by_cached_key(|e| path_key(&e.path));
        for entry in entries {
            cancelled(cancel)?;
            match hash_file(entry, cancel, &mut summary.bytes_read) {
                Ok(sha) => {
                    groups.entry((bytes, sha)).or_default().push(entry);
                    summary.hashed += 1;
                }
                Err(_) => {
                    cancelled(cancel)?;
                    summary.skipped += 1;
                }
            }
            progress.store(summary.hashed + summary.skipped, Ordering::Relaxed);
        }
    }
    let mut marks = HashMap::new();
    for ((_, sha), entries) in groups {
        if entries.len() > 1 {
            summary.groups += 1;
            summary.matching_files += entries.len();
            for entry in &entries {
                marks.insert(path_key(&entry.path), (entries.len(), sha));
            }
        }
    }
    cancelled(cancel)?;
    Ok(Index { summary, marks })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn streamed_hash_has_independent_known_answer_bounds_short_reads_and_cancellation() {
        struct Short {
            bytes: std::io::Cursor<Vec<u8>>,
            cancel: Option<std::sync::Arc<AtomicBool>>,
        }
        impl Read for Short {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let n = self.bytes.read(&mut out[..1])?;
                if let Some(c) = &self.cancel {
                    c.store(true, Ordering::Release);
                }
                Ok(n)
            }
        }
        let c = std::sync::Arc::new(AtomicBool::new(false));
        let mut read = Short {
            bytes: std::io::Cursor::new(b"abc-extra".to_vec()),
            cancel: None,
        };
        let mut total = 0;
        let sha = hash_reader(&mut read, 3, &c, &mut total).unwrap();
        assert_eq!(
            sha.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(total, 3);
        assert_eq!(read.bytes.position(), 3);
        let mut read = Short {
            bytes: std::io::Cursor::new(vec![1; 100]),
            cancel: Some(c.clone()),
        };
        let mut total = 0;
        assert!(hash_reader(&mut read, 100, &c, &mut total).is_err());
        assert_eq!(total, 1);
    }
}
