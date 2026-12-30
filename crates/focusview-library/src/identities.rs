//! Conservative annotation relinking within one explicitly refreshed saved root.
//! OS keys identify files, not contents; derived metadata/Places are never moved.
use crate::{Catalog, Result, path_key};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) fn relink(
    old: &Catalog,
    next: &mut Catalog,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    let root_key = path_key(root);
    let mut prior = HashMap::new();
    for e in old.entries.iter().filter(|e| path_key(&e.root) == root_key) {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        if let Some(id) = e.identity {
            prior
                .entry(id)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(e));
        }
    }
    let mut counts = HashMap::new();
    for e in &next.entries {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        if let Some(id) = e.identity {
            *counts.entry(id).or_insert(0usize) += 1;
        }
    }
    let mut renamed = HashMap::new();
    for e in next
        .entries
        .iter_mut()
        .filter(|e| path_key(&e.root) == root_key)
    {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        let Some(id) = e.identity else {
            continue;
        };
        // Hardlink aliases and duplicate/stale observations are ambiguous.
        if counts.get(&id) != Some(&1) {
            continue;
        }
        let Some(Some(source)) = prior.get(&id) else {
            continue;
        };
        if path_key(&source.path) == path_key(&e.path) {
            continue;
        }
        e.rating = source.rating;
        e.tags = source.tags.clone();
        e.metadata = Default::default();
        renamed.insert(path_key(&source.path), e.path.clone());
    }
    if !renamed.is_empty() {
        for album in &mut next.albums {
            let mut unique = HashSet::new();
            for path in &mut album.paths {
                if let Some(new) = renamed.get(&path_key(path)) {
                    *path = new.clone();
                }
            }
            album.paths.retain(|p| unique.insert(path_key(p)));
        }
    }
    Ok(())
}
