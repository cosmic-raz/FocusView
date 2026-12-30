use crate::{Catalog, Limits, Result, path_key};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub(crate) fn enrich(
    catalog: &Catalog,
    paths: Vec<PathBuf>,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
    reader: &dyn focusview_metadata::PhotoReader,
) -> Result<Catalog> {
    if paths.is_empty() || paths.len() > 128 {
        return Err("Choose 1 to 128 items per metadata batch.".into());
    }
    let mut next = catalog.clone();
    let mut seen = HashSet::new();
    for (i, path) in paths.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Metadata cancelled; catalog unchanged.".into());
        }
        if !seen.insert(path_key(path)) {
            continue;
        }
        let item = next
            .entries
            .iter_mut()
            .find(|e| path_key(&e.path) == path_key(path))
            .ok_or("Metadata item is no longer indexed")?;
        if item.kind == crate::MediaKind::Audio {
            return Err("Photo metadata is not available for audio files.".into());
        }
        let before = std::fs::symlink_metadata(&item.path).map_err(|e| e.to_string())?;
        if crate::scan::excluded(&item.path, &before)
            || !before.is_file()
            || path_key(&item.path.canonicalize().map_err(|e| e.to_string())?)
                != path_key(&item.path)
            || before.len() != item.bytes
            || crate::scan::modified(&before) != (item.modified_ms, item.modified_subsec_ns)
        {
            return Err("Source changed or became a link; refresh before reading metadata.".into());
        }
        let identity = focusview_file_identity::capture(&item.path, &before);
        if item
            .identity
            .zip(identity)
            .is_some_and(|(saved, current)| saved.proves_different_file(current))
        {
            return Err("Source was replaced; refresh before reading metadata.".into());
        }
        let metadata = reader.read(&item.path, cancel)?;
        let after = std::fs::symlink_metadata(&item.path).map_err(|e| e.to_string())?;
        if crate::scan::excluded(&item.path, &after)
            || !after.is_file()
            || after.len() != before.len()
            || after.modified().ok() != before.modified().ok()
            || after.created().ok() != before.created().ok()
            || focusview_file_identity::capture(&item.path, &after) != identity
            || path_key(&item.path.canonicalize().map_err(|e| e.to_string())?)
                != path_key(&item.path)
        {
            return Err("Source changed during metadata read; catalog unchanged.".into());
        }
        item.metadata = metadata;
        progress.store(i + 1, Ordering::Relaxed);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Metadata cancelled; catalog unchanged.".into());
    }
    next.validate(limits)?;
    Ok(next)
}
