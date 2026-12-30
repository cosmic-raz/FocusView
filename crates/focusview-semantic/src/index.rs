//! Immutable bounded semantic snapshots and deterministic top-K. No filesystem I/O.
use crate::{DIMENSION, Result, normalize, ordinal};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering as AtomicOrdering},
    },
};
pub const MAX_ENTRIES: usize = 250_000;
pub const MAX_INDEX_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_TICKS: i64 = 3_155_378_975_999_999_999;
pub(crate) fn tick(value: i64) -> Result<()> {
    if !(0..=MAX_TICKS).contains(&value) {
        Err("Semantic timestamp is outside the DateTime range.".into())
    } else {
        Ok(())
    }
}
pub fn compare_paths(left: &str, right: &str) -> Ordering {
    ordinal::compare(left, right)
}
pub fn path_key(value: &str) -> Vec<u16> {
    ordinal::key(value)
}
pub(crate) fn path(value: &str) -> Result<String> {
    if value.trim().is_empty() || value.contains('\0') || value.encode_utf16().count() > 32767 {
        return Err("Invalid semantic path.".into());
    }
    let path = std::path::absolute(Path::new(value)).map_err(|e| e.to_string())?;
    let result = path
        .to_str()
        .ok_or("Semantic paths must be Unicode.")?
        .to_owned();
    if result.encode_utf16().count() > 32767 {
        return Err("Semantic path exceeds its length limit.".into());
    }
    Ok(result)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    pub path: String,
    pub size: i64,
    pub modified_ticks: i64,
}
impl FileIdentity {
    pub fn new(value: &str, size: i64, modified_ticks: i64) -> Result<Self> {
        tick(modified_ticks)?;
        Ok(Self {
            path: path(value)?,
            size: size.max(0),
            modified_ticks,
        })
    }
}
#[derive(Debug)]
pub struct Entry {
    file: FileIdentity,
    /// Immutable .NET ordinal key, shared with construction/update ordering.
    key: Arc<[u16]>,
    embedding: Box<[i8; DIMENSION]>,
    length: f64,
}
impl Entry {
    pub fn new(value: &str, size: i64, modified_ticks: i64, embedding: &[i8]) -> Result<Self> {
        let vector: Box<[i8; DIMENSION]> = embedding
            .to_vec()
            .into_boxed_slice()
            .try_into()
            .map_err(|_| "Semantic embeddings need 512 values.")?;
        let squared = vector
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>();
        if squared == 0. {
            return Err("Semantic embedding has no length.".into());
        }
        let file = FileIdentity::new(value, size, modified_ticks)?;
        let key = path_key(&file.path).into();
        Ok(Self {
            file,
            key,
            embedding: vector,
            length: squared.sqrt(),
        })
    }
    pub fn file(&self) -> &FileIdentity {
        &self.file
    }
    pub fn embedding(&self) -> &[i8; DIMENSION] {
        &self.embedding
    }
    fn score(&self, query: &[f32; DIMENSION]) -> f64 {
        let mut sum = 0f64;
        for (v, q) in self.embedding.iter().zip(query) {
            sum += f64::from(f32::from(*v) * q);
        }
        sum / self.length
    }
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    revision: Arc<str>,
    generation: u64,
    updated_ticks: i64,
    entries: Arc<[Arc<Entry>]>,
}
fn unique(entries: Vec<Entry>) -> Result<Vec<Arc<Entry>>> {
    if entries.len() > MAX_ENTRIES {
        return Err("Semantic index exceeds 250,000 entries.".into());
    }
    let mut sorted = BTreeMap::new();
    for entry in entries {
        sorted.insert(Arc::clone(&entry.key), Arc::new(entry));
    }
    Ok(sorted.into_values().collect())
}
impl Snapshot {
    pub fn new(
        revision: &str,
        generation: u64,
        updated_ticks: i64,
        entries: Vec<Entry>,
    ) -> Result<Self> {
        let revision = revision.trim();
        if revision.is_empty() || revision.len() > 1024 || generation > i64::MAX as u64 {
            return Err("Invalid semantic revision/generation.".into());
        }
        tick(updated_ticks)?;
        Ok(Self {
            revision: revision.into(),
            generation,
            updated_ticks,
            entries: unique(entries)?.into(),
        })
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn updated_ticks(&self) -> i64 {
        self.updated_ticks
    }
    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.entries
    }
    pub fn find_current(
        &self,
        value: &str,
        size: i64,
        modified_ticks: i64,
    ) -> Result<Option<&Entry>> {
        let key = path_key(&path(value)?);
        Ok(self
            .entries
            .binary_search_by(|e| e.key.as_ref().cmp(&key))
            .ok()
            .and_then(|i| {
                let e = self.entries[i].as_ref();
                (e.file.size == size && e.file.modified_ticks == modified_ticks).then_some(e)
            }))
    }
    fn advance(&self, entries: Vec<Arc<Entry>>, updated_ticks: i64) -> Result<Self> {
        tick(updated_ticks)?;
        let generation = self
            .generation
            .checked_add(1)
            .filter(|&g| g <= i64::MAX as u64)
            .ok_or("Semantic generation exhausted; previous index preserved.")?;
        Ok(Self {
            revision: Arc::clone(&self.revision),
            generation,
            updated_ticks,
            entries: entries.into(),
        })
    }
    pub fn with_updates(&self, updates: Vec<Entry>, updated_ticks: i64) -> Result<Self> {
        if updates.is_empty() {
            return Ok(self.clone());
        }
        let updates = unique(updates)?;
        let mut result = Vec::with_capacity(
            self.entries
                .len()
                .saturating_add(updates.len())
                .min(MAX_ENTRIES),
        );
        let (mut old, mut new) = (0, 0);
        while old < self.entries.len() && new < updates.len() {
            match self.entries[old].key.cmp(&updates[new].key) {
                Ordering::Less => {
                    result.push(Arc::clone(&self.entries[old]));
                    old += 1;
                }
                Ordering::Greater => {
                    result.push(Arc::clone(&updates[new]));
                    new += 1;
                }
                Ordering::Equal => {
                    result.push(Arc::clone(&updates[new]));
                    new += 1;
                    old += 1;
                }
            }
        }
        result.extend(self.entries[old..].iter().map(Arc::clone));
        result.extend(updates[new..].iter().map(Arc::clone));
        if result.len() > MAX_ENTRIES {
            return Err("Semantic index exceeds 250,000 entries.".into());
        }
        self.advance(result, updated_ticks)
    }
    pub fn reconcile(&self, current: &[FileIdentity], updated_ticks: i64) -> Result<Self> {
        if current.len() > MAX_ENTRIES {
            return Err("Semantic reconciliation exceeds 250,000 entries.".into());
        }
        let mut by_path = BTreeMap::new();
        for file in current {
            let normalized = FileIdentity::new(&file.path, file.size, file.modified_ticks)?;
            by_path.insert(path_key(&normalized.path), normalized);
        }
        let retained: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| {
                by_path.get(entry.key.as_ref()).is_some_and(|f| {
                    f.size == entry.file.size && f.modified_ticks == entry.file.modified_ticks
                })
            })
            .map(Arc::clone)
            .collect();
        if retained.len() == self.entries.len() {
            Ok(self.clone())
        } else {
            self.advance(retained, updated_ticks)
        }
    }
    pub fn search(
        &self,
        query: &[f32],
        eligible: Option<&BTreeSet<Vec<u16>>>,
        maximum: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<Hit>> {
        if maximum == 0 || maximum > MAX_ENTRIES {
            return Err("Semantic result limit must be 1–250,000.".into());
        }
        let query = normalize(query)?;
        let capacity = maximum.min(self.entries.len());
        if capacity == 0 {
            return Ok(Vec::new());
        }
        let mut best = BinaryHeap::<Ranked>::with_capacity(capacity);
        // Both sets are ordinal-sorted: merge eligibility without a key/query
        // allocation for every indexed photo.
        let mut allowed = eligible.map(|paths| paths.iter().peekable());
        'entries: for (i, entry) in self.entries.iter().enumerate() {
            if i & 255 == 0 && cancel.load(AtomicOrdering::Acquire) {
                return Err("Semantic search cancelled; results discarded.".into());
            }
            if let Some(paths) = allowed.as_mut() {
                loop {
                    let Some(key) = paths.peek() else {
                        break 'entries;
                    };
                    match key.as_slice().cmp(entry.key.as_ref()) {
                        Ordering::Less => {
                            paths.next();
                        }
                        // Snapshot identities are unique: consume a matched key
                        // now instead of comparing it again for the next photo.
                        Ordering::Equal => {
                            paths.next();
                            break;
                        }
                        Ordering::Greater => continue 'entries,
                    }
                }
            }
            let score = entry.score(&query);
            if best.len() < capacity {
                best.push(Ranked {
                    entry: Arc::clone(entry),
                    score,
                });
            } else if best.peek().is_some_and(|worst| {
                score > worst.score
                    || (score == worst.score
                        && compare_paths(&entry.file.path, &worst.entry.file.path)
                            == Ordering::Less)
            }) {
                best.pop();
                best.push(Ranked {
                    entry: Arc::clone(entry),
                    score,
                });
            }
        }
        if cancel.load(AtomicOrdering::Acquire) {
            return Err("Semantic search cancelled; results discarded.".into());
        }
        let mut result: Vec<_> = best
            .into_iter()
            .map(|h| Hit {
                path: h.entry.file.path.clone(),
                score: h.score,
            })
            .collect();
        result.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap()
                .then_with(|| compare_paths(&a.path, &b.path))
        });
        Ok(result)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub score: f64,
}
struct Ranked {
    entry: Arc<Entry>,
    score: f64,
}
impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Ranked {}
impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .score
            .partial_cmp(&self.score)
            .unwrap()
            .then_with(|| compare_paths(&self.entry.file.path, &other.entry.file.path))
    }
}
