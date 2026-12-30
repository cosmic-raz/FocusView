use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    pub text_bytes: usize,
    pub store_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            entries: 250_000,
            text_bytes: 64 * 1024 * 1024,
            store_bytes: 128 * 1024 * 1024,
        }
    }
}
impl Limits {
    pub fn validate(self) -> Result<()> {
        if self.entries == 0
            || self.entries > 250_000
            || self.text_bytes == 0
            || self.text_bytes > 64 * 1024 * 1024
            || self.store_bytes == 0
            || self.store_bytes > 256 * 1024 * 1024
        {
            return Err("Analysis resource limits are outside the supported budget.".into());
        }
        Ok(())
    }
}

/// Exact source identity; timestamps retain sub-millisecond precision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub path: String,
    pub bytes: u64,
    pub modified_seconds: i64,
    pub modified_nanos: u32,
}
impl Identity {
    pub fn capture(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err("Analysis needs an absolute image path.".into());
        }
        // Reject links/reparse points at every level before resolving the path.
        for ancestor in path.ancestors() {
            let m = fs::symlink_metadata(ancestor).map_err(|e| e.to_string())?;
            if m.file_type().is_symlink() {
                return Err("Analysis does not follow source links.".into());
            }
            if focusview_file_identity::is_reparse_or_link(ancestor, &m) {
                return Err("Analysis does not follow reparse points.".into());
            }
        }
        #[cfg(windows)]
        for part in path.components() {
            if let std::path::Component::Normal(s) = part
                && s.to_string_lossy().contains(':')
            {
                return Err("Analysis does not open alternate data streams.".into());
            }
        }
        let resolved = fs::canonicalize(path).map_err(|e| e.to_string())?;
        let m = fs::metadata(&resolved).map_err(|e| e.to_string())?;
        if !m.is_file() || m.len() == 0 || m.len() > 128 * 1024 * 1024 {
            return Err("Analysis needs an ordinary image of 1 byte–128 MiB.".into());
        }
        let path = resolved
            .to_str()
            .ok_or("Analysis source path is not Unicode")?
            .to_owned();
        if path.len() > 32768 {
            return Err("Analysis source path exceeds its budget.".into());
        }
        let time = m.modified().map_err(|e| e.to_string())?;
        let nanos = match time.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        Ok(Self {
            path,
            bytes: m.len(),
            modified_seconds: i64::try_from(nanos.div_euclid(1_000_000_000))
                .map_err(|_| "Source timestamp is outside range")?,
            modified_nanos: nanos.rem_euclid(1_000_000_000) as u32,
        })
    }
    pub fn key(&self) -> String {
        path_key(&self.path)
    }
    pub fn current(&self) -> bool {
        Self::capture(Path::new(&self.path)).is_ok_and(|now| now == *self)
    }
}
pub(crate) fn path_key(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub source: Identity,
    pub ocr: Option<String>,
    pub average_hash: Option<u64>,
    /// Zero marks a legacy/unversioned hash and is never reused by a versioned backend.
    #[serde(default)]
    pub hash_revision: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema: u32,
    pub generation: u64,
    pub entries: BTreeMap<String, Entry>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            schema: 2,
            generation: 0,
            entries: BTreeMap::new(),
        }
    }
}
impl Snapshot {
    /// Read-only migration: opening a v1 document must not rewrite it.
    pub fn upgrade(&mut self) {
        if self.schema == 1 {
            self.schema = 2;
            for entry in self.entries.values_mut() {
                entry.hash_revision = 0;
            }
        }
    }
    pub fn validate(&self, limits: Limits) -> Result<()> {
        limits.validate()?;
        if self.schema != 2 {
            return Err("Unknown analysis cache schema; existing file preserved.".into());
        }
        if self.entries.len() > limits.entries {
            return Err("Analysis entry budget exceeded; existing cache preserved.".into());
        }
        let mut text = 0usize;
        for (key, entry) in &self.entries {
            let s = &entry.source;
            if key != &s.key()
                || !Path::new(&s.path).is_absolute()
                || s.path.len() > 32768
                || s.bytes == 0
                || s.bytes > 128 * 1024 * 1024
                || s.modified_nanos >= 1_000_000_000
                || entry.ocr.as_ref().is_some_and(|s| s.len() > 64 * 1024)
                || (entry.average_hash.is_none() && entry.hash_revision != 0)
            {
                return Err("Invalid analysis entry; existing cache preserved.".into());
            }
            text = text
                .checked_add(s.path.len() + entry.ocr.as_ref().map_or(0, String::len))
                .ok_or("Analysis text budget overflow")?;
            if text > limits.text_bytes {
                return Err("Analysis text budget exceeded; existing cache preserved.".into());
            }
        }
        Ok(())
    }
    pub fn current(&self, source: &Identity) -> Option<&Entry> {
        self.entries
            .get(&source.key())
            .filter(|entry| entry.source == *source)
    }
    pub fn updated(&self, updates: Vec<Entry>, limits: Limits) -> Result<Self> {
        let mut next = self.clone();
        for entry in updates {
            next.entries.insert(entry.source.key(), entry);
        }
        next.generation = next
            .generation
            .checked_add(1)
            .ok_or("Analysis generation exhausted")?;
        next.validate(limits)?;
        Ok(next)
    }
}
/// The C# 64-sample mean threshold, index 0 in the least significant bit.
pub fn average_hash(samples: &[u8]) -> Result<u64> {
    if samples.len() != 64 {
        return Err("Average hash needs exactly 64 grayscale samples.".into());
    }
    let sum = samples.iter().map(|&v| u32::from(v)).sum::<u32>();
    Ok(samples.iter().enumerate().fold(0, |bits, (i, &v)| {
        bits | ((u64::from(u32::from(v) * 64 >= sum)) << i)
    }))
}
pub fn hash_distance(left: u64, right: u64) -> u32 {
    (left ^ right).count_ones()
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub path: PathBuf,
    pub excerpt: String,
    pub distance: Option<u32>,
}
