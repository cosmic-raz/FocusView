//! Versioned average-hash orchestration. Image preprocessing remains an adapter.
use crate::service::{cancelled, ready};
use crate::{Backend, Entry, Event, Hit, Identity, Limits, Result, Snapshot, Store, hash_distance};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
struct Work<'a, B> {
    backend: &'a mut B,
    snapshot: &'a Snapshot,
    cancel: &'a AtomicBool,
    revision: u32,
    pending: BTreeMap<String, Entry>,
    cached: usize,
    computed: usize,
}
impl<B: Backend> Work<'_, B> {
    fn hash(&mut self, path: &Path) -> Result<(Identity, u64)> {
        cancelled(self.cancel)?;
        let source = Identity::capture(path)?;
        let key = source.key();
        let existing = self
            .pending
            .get(&key)
            .filter(|e| e.source == source)
            .or_else(|| self.snapshot.current(&source));
        if let Some(entry) = existing
            && entry.hash_revision == self.revision
            && let Some(hash) = entry.average_hash
        {
            self.cached += 1;
            return Ok((source, hash));
        }
        let ocr = existing.and_then(|e| e.ocr.clone());
        let hash = self.backend.average_hash(&source, self.cancel)?;
        cancelled(self.cancel)?;
        if !source.current() {
            return Err("Source changed during similarity preprocessing; result discarded.".into());
        }
        self.pending.insert(
            key,
            Entry {
                source: source.clone(),
                ocr,
                average_hash: Some(hash),
                hash_revision: self.revision,
            },
        );
        self.computed += 1;
        Ok((source, hash))
    }
}
pub(crate) fn run<B: Backend>(
    source: PathBuf,
    candidates: Vec<PathBuf>,
    backend: &mut B,
    store: &mut Store,
    snapshot: &mut Snapshot,
    limits: Limits,
    state: (&AtomicBool, &AtomicUsize),
) -> Result<Event> {
    let (cancel, progress) = state;
    cancelled(cancel)?;
    if candidates.is_empty() || candidates.len() > 2000 {
        return Err("Compare 1–2000 saved photos per similarity batch.".into());
    }
    let revision = backend
        .hash_revision()
        .filter(|r| *r > 0)
        .ok_or("Image similarity preprocessing is unavailable in this backend.")?;
    let mut work = Work {
        backend,
        snapshot,
        cancel,
        revision,
        pending: BTreeMap::new(),
        cached: 0,
        computed: 0,
    };
    let (reference, hash) = work.hash(&source)?;
    let mut seen = BTreeSet::from([reference.key()]);
    let mut rows = Vec::new();
    let mut skipped = 0;
    let mut first_error = None;
    for (index, path) in candidates.iter().enumerate() {
        cancelled(cancel)?;
        match Identity::capture(path) {
            Ok(identity) => {
                let key = identity.key();
                if seen.insert(key.clone()) {
                    match work.hash(path) {
                        Ok((current, bits)) => rows.push((hash_distance(hash, bits), key, current)),
                        Err(error) => {
                            skipped += 1;
                            if first_error.is_none() {
                                first_error = Some(error.chars().take(512).collect::<String>());
                            }
                        }
                    }
                }
            }
            Err(error) => {
                skipped += 1;
                if first_error.is_none() {
                    first_error = Some(error.chars().take(512).collect::<String>());
                }
            }
        }
        cancelled(cancel)?;
        progress.store(index + 1, Ordering::Relaxed);
    }
    if !reference.current() {
        return Err("Reference image changed during comparison; cache unchanged.".into());
    }
    let mut current_rows = Vec::new();
    for row in rows {
        cancelled(cancel)?;
        if row.2.current() {
            current_rows.push(row);
        } else {
            skipped += 1;
        }
    }
    let ranked = current_rows.len();
    current_rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let hits = current_rows
        .into_iter()
        .take(50)
        .map(|(distance, _, source)| Hit {
            path: PathBuf::from(source.path),
            distance: Some(distance),
            excerpt: format!(
                "Distance {distance} / 64{}",
                if distance <= 8 { " · near match" } else { "" }
            ),
        })
        .collect();
    let (computed, cached) = (work.computed, work.cached);
    let mut updates = Vec::new();
    for entry in work.pending.into_values() {
        cancelled(cancel)?;
        if entry.source.current() {
            updates.push(entry);
        }
    }
    cancelled(cancel)?;
    if !reference.current() {
        return Err("Reference image changed during comparison; cache unchanged.".into());
    }
    if !updates.is_empty() {
        let next = snapshot.updated(updates, limits)?;
        cancelled(cancel)?;
        store.commit(&next, cancel)?;
        *snapshot = next;
    }
    let detail = first_error.map_or(String::new(), |error| {
        format!(" First skipped image: {error}")
    });
    Ok(ready(
        snapshot,
        format!(
            "Ranked {ranked} images locally: {computed} hashes computed, {cached} cached, {skipped} skipped. Distance 0 matches at 8×8 resolution; 8 or less is near.{detail}"
        ),
        None,
        hits,
    ))
}
