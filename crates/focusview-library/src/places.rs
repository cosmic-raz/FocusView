//! Explicit local GPS enrichment. Ordinary metadata and scans never call it.
use crate::{Catalog, Entry, Limits, Result, path_key};
use focusview_metadata::{LocationMetadata, State, location::Location};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceRecord {
    bytes: u64,
    modified_ms: u64,
    modified_subsec_ns: u32,
    pub location: Option<Location>,
    pub state: State,
    pub note: String,
}
impl PlaceRecord {
    pub(crate) fn matches(&self, e: &Entry) -> bool {
        self.bytes == e.bytes
            && self.modified_ms == e.modified_ms
            && self.modified_subsec_ns == e.modified_subsec_ns
    }
    pub(crate) fn valid(&self) -> bool {
        self.modified_subsec_ns < 1_000_000_000
            && self.state != State::Unread
            && self.note.len() <= 256
            && !self.note.chars().any(char::is_control)
            && self
                .location
                .as_ref()
                .is_none_or(|p| p.valid() && self.state == State::Read)
    }
    pub(crate) fn text_bytes(&self) -> usize {
        self.note.len() + self.location.as_ref().map_or(0, |p| p.label().len())
    }
}
fn current(e: &Entry) -> Result<std::fs::Metadata> {
    let m = std::fs::symlink_metadata(&e.path).map_err(|e| e.to_string())?;
    if crate::scan::excluded(&e.path, &m)
        || !m.is_file()
        || m.len() != e.bytes
        || crate::scan::modified(&m) != (e.modified_ms, e.modified_subsec_ns)
        || path_key(&e.path.canonicalize().map_err(|e| e.to_string())?) != path_key(&e.path)
    {
        return Err("Source changed or became a link; refresh before reading Places.".into());
    }
    Ok(m)
}
pub(crate) fn enrich(
    catalog: &Catalog,
    paths: Vec<PathBuf>,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Catalog> {
    if !catalog.places_enabled {
        return Err("Places is off. Explicitly enable it before reading GPS.".into());
    }
    if paths.is_empty() || paths.len() > 128 {
        return Err("Choose1–128 indexed sources per Places batch.".into());
    }
    let mut wanted: HashSet<_> = paths.iter().map(|p| path_key(p)).collect();
    let mut indices = Vec::with_capacity(wanted.len());
    for (index, e) in catalog.entries.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Places cancelled; catalog unchanged.".into());
        }
        if wanted.remove(&path_key(&e.path)) {
            if e.kind == crate::MediaKind::Audio {
                return Err("Places is not available for audio files.".into());
            }
            indices.push(index);
        }
    }
    if !wanted.is_empty() {
        return Err("Places source is no longer indexed".into());
    }
    enrich_indices(catalog, indices, limits, cancel, progress)
}
pub(crate) fn enrich_all(
    catalog: &Catalog,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Catalog> {
    if !catalog.places_enabled {
        return Err("Places is off. Explicitly enable it before reading GPS.".into());
    }
    let mut indices = Vec::new();
    for (i, e) in catalog.entries.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Places cancelled; catalog unchanged.".into());
        }
        if e.kind.is_photo() {
            indices.push(i);
        }
    }
    enrich_indices(catalog, indices, limits, cancel, progress)
}
fn enrich_indices(
    catalog: &Catalog,
    indices: Vec<usize>,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Catalog> {
    let mut next = catalog.clone();
    for (i, index) in indices.into_iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Places cancelled; catalog unchanged.".into());
        }
        let e = &next.entries[index];
        let key = path_key(&e.path);
        let before = current(e)?;
        let facts = focusview_metadata::read_location(&e.path, cancel)?;
        // Compare the bounded GPS facts again as well as ordinary file stamps.
        // A same-size/restored-time edit of the GPS itself must not be applied.
        let again = focusview_metadata::read_location(&e.path, cancel)?;
        let after = current(e)?;
        if before.len() != after.len()
            || before.modified().ok() != after.modified().ok()
            || facts != again
        {
            return Err("Source/GPS changed during read; catalog unchanged.".into());
        }
        let LocationMetadata {
            location,
            state,
            note,
        } = facts;
        next.places.insert(
            key,
            PlaceRecord {
                bytes: e.bytes,
                modified_ms: e.modified_ms,
                modified_subsec_ns: e.modified_subsec_ns,
                location,
                state,
                note,
            },
        );
        progress.store(i + 1, Ordering::Relaxed);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Places cancelled; catalog unchanged.".into());
    }
    next.validate(limits)?;
    Ok(next)
}
