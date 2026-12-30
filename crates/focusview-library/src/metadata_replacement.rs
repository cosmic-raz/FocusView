//! A persisted, exact-object authorization for a host-owned metadata transaction.
//! This does not write media or authorize an arbitrary same-path replacement.
use crate::{Catalog, Result, path_key};
use focusview_file_identity::FileIdentity;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataReplacement {
    path: PathBuf,
    original: FileIdentity,
    staged: FileIdentity,
}
impl MetadataReplacement {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn admits(&self, prior: FileIdentity, observed: FileIdentity) -> bool {
        self.original == prior && self.staged.same_file_object(observed)
    }
}

pub(crate) fn validate(catalog: &Catalog) -> Result<()> {
    if catalog.metadata_replacements.is_empty() {
        return Ok(());
    }
    if catalog.schema < 5 || catalog.metadata_replacements.len() > 16 {
        return Err(
            "Invalid metadata replacement authorization count/schema; catalog preserved.".into(),
        );
    }
    let mut paths = HashSet::new();
    let mut staged_objects: Vec<FileIdentity> = Vec::new();
    for replacement in &catalog.metadata_replacements {
        let key = path_key(&replacement.path);
        let matching = catalog
            .entries
            .iter()
            .filter(|e| path_key(&e.path) == key)
            .collect::<Vec<_>>();
        if !crate::model::valid_path(&replacement.path)
            || !paths.insert(key)
            || staged_objects
                .iter()
                .any(|id| id.same_file_object(replacement.staged))
            || !replacement.original.valid()
            || !replacement.staged.valid()
            || !replacement
                .original
                .proves_different_file(replacement.staged)
            || matching.len() != 1
            || matching[0].identity != Some(replacement.original)
            || catalog
                .entries
                .iter()
                .filter(|e| {
                    e.identity
                        .is_some_and(|id| id.same_file_object(replacement.original))
                })
                .count()
                != 1
            || catalog.entries.iter().any(|e| {
                e.identity
                    .is_some_and(|id| id.same_file_object(replacement.staged))
            })
        {
            return Err("Invalid metadata replacement authorization; catalog preserved.".into());
        }
        staged_objects.push(replacement.staged);
    }
    Ok(())
}

pub(crate) fn prepare(
    catalog: &Catalog,
    path: &Path,
    original: FileIdentity,
    staged: FileIdentity,
) -> Result<Catalog> {
    let key = path_key(path);
    let mut next = catalog.clone();
    if next
        .metadata_replacements
        .iter()
        .any(|r| path_key(&r.path) == key)
    {
        return Err("Recover the pending metadata edit before editing this image again.".into());
    }
    let entry = next
        .entries
        .iter()
        .find(|e| path_key(&e.path) == key)
        .ok_or("Metadata image is not indexed in this catalog.")?;
    if entry.identity != Some(original) {
        return Err("The catalog no longer identifies the captured metadata source.".into());
    }
    next.schema = 5;
    next.metadata_replacements.push(MetadataReplacement {
        path: entry.path.clone(),
        original,
        staged,
    });
    validate(&next)?;
    next.generation = catalog
        .generation
        .checked_add(1)
        .ok_or("Library generation exhausted")?;
    Ok(next)
}

/// Before changing the saved snapshot, prove every affected pending path is
/// either its original or its authorized stage. A missing/foreign path may be
/// an interrupted two-move commit; preserve annotations until host recovery.
pub(crate) fn observe(
    catalog: &Catalog,
    affected: impl Fn(&Path) -> bool,
    cancel: &AtomicBool,
) -> Result<HashMap<String, MetadataReplacement>> {
    let mut known = HashMap::new();
    for replacement in &catalog.metadata_replacements {
        if !affected(&replacement.path) {
            continue;
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        let observed = std::fs::symlink_metadata(&replacement.path)
            .ok()
            .and_then(|m| focusview_file_identity::capture(&replacement.path, &m));
        if !observed.is_some_and(|id| {
            id.same_file_object(replacement.original) || id.same_file_object(replacement.staged)
        }) {
            return Err("A metadata edit needs recovery before this folder can be refreshed; catalog annotations are preserved.".into());
        }
        known.insert(path_key(&replacement.path), replacement.clone());
    }
    Ok(known)
}

pub(crate) fn consume(
    catalog: &mut Catalog,
    known: &HashMap<String, MetadataReplacement>,
) -> Result<()> {
    for (path, replacement) in known {
        let observed = catalog
            .entries
            .iter()
            .find(|e| path_key(&e.path) == *path)
            .and_then(|e| e.identity);
        if !observed.is_some_and(|id| {
            id.same_file_object(replacement.original) || id.same_file_object(replacement.staged)
        }) {
            return Err("The pending metadata source changed during refresh; catalog annotations are preserved for recovery.".into());
        }
    }
    catalog
        .metadata_replacements
        .retain(|r| !known.contains_key(&path_key(r.path())));
    Ok(())
}

/// Bounded single-path acknowledgement under the existing store lease. Both a
/// successful known replacement and a safely restored original consume intent;
/// a foreign object leaves the persisted authorization available for recovery.
pub(crate) fn finish(catalog: &Catalog, path: &Path, cancel: &AtomicBool) -> Result<Catalog> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled; catalog unchanged.".into());
    }
    let key = path_key(path);
    let grant = catalog
        .metadata_replacements
        .iter()
        .find(|r| path_key(&r.path) == key)
        .ok_or("No pending metadata replacement for this image.")?;
    let meta = std::fs::symlink_metadata(&grant.path).map_err(|e| e.to_string())?;
    if !meta.is_file() || crate::scan::excluded(&grant.path, &meta) {
        return Err(
            "Metadata result is not an ordinary image; catalog intent was preserved.".into(),
        );
    }
    let identity = focusview_file_identity::capture(&grant.path, &meta)
        .ok_or("Metadata result identity is unavailable; catalog intent was preserved.")?;
    if !identity.same_file_object(grant.original) && !identity.same_file_object(grant.staged) {
        return Err("The metadata path has a foreign object; catalog annotations were preserved for recovery.".into());
    }
    let mut next = catalog.clone();
    let entry = next
        .entries
        .iter_mut()
        .find(|e| path_key(&e.path) == key)
        .ok_or("Metadata catalog entry is unavailable.")?;
    entry.bytes = meta.len();
    (entry.modified_ms, entry.modified_subsec_ns) = crate::scan::modified(&meta);
    entry.created_ms = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64);
    entry.identity = Some(identity);
    entry.metadata = Default::default();
    next.places.remove(&key);
    next.metadata_replacements
        .retain(|r| path_key(&r.path) != key);
    next.generation = catalog
        .generation
        .checked_add(1)
        .ok_or("Library generation exhausted")?;
    Ok(next)
}
