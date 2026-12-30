//! Borrowed immutable pixels supplied by the host's loaded image owner.
//! The worker owns the Arc for a single explicit request; no pixels are cached.
use crate::{Backend, Entry, Event, Identity, Limits, Result, Snapshot, Store};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

pub trait Bitmap: Send + Sync {
    fn dimensions(&self) -> [u32; 2];
    /// Packed, straight-alpha sRGB8 RGBA from the loaded image.
    fn rgba(&self) -> &[u8];
    /// Called only on the worker, before recognition and before publication.
    fn is_current(&self, source: &Identity) -> bool;
    /// Optional host presentation transform, materialized only on the request
    /// worker. The returned bitmap must retain the original source/lifetime
    /// guard. Ordinary captured pixels keep their existing borrowed path.
    fn prepare(&self, _cancel: &AtomicBool) -> Result<Option<Box<dyn Bitmap>>> {
        Ok(None)
    }
}

pub fn validate_bitmap(bitmap: &dyn Bitmap) -> Result<()> {
    let [w, h] = bitmap.dimensions();
    let bytes = u64::from(w)
        .checked_mul(u64::from(h))
        .and_then(|n| n.checked_mul(4));
    if w == 0
        || h == 0
        || bytes.is_none_or(|n| n > 128 * 1024 * 1024 || n != bitmap.rgba().len() as u64)
    {
        return Err("Loaded OCR bitmap is empty, malformed or exceeds 128 MiB.".into());
    }
    Ok(())
}

pub(crate) fn run<B: Backend>(
    path: PathBuf,
    bitmap: &dyn Bitmap,
    backend: &mut B,
    store: &mut Store,
    snapshot: &mut Snapshot,
    limits: Limits,
    state: (&AtomicBool, &AtomicUsize),
) -> Result<Event> {
    let (cancel, progress) = state;
    crate::service::cancelled(cancel)?;
    validate_bitmap(bitmap)?;
    let source = Identity::capture(&path)?;
    if !bitmap.is_current(&source) {
        return Err("Loaded OCR source changed; reload the image before scanning.".into());
    }
    let prepared = bitmap.prepare(cancel)?;
    crate::service::cancelled(cancel)?;
    let bitmap = prepared.as_deref().unwrap_or(bitmap);
    validate_bitmap(bitmap)?;
    if !bitmap.is_current(&source) {
        return Err("Loaded OCR presentation changed during preparation; result discarded.".into());
    }
    let revision = backend.hash_revision();
    if revision == Some(0) {
        return Err("Current-image similarity preprocessing needs a nonzero revision.".into());
    }
    // C# explicitly scans its captured bitmap, even if file OCR was cached.
    // Never let a cached file result replace recognition of the loaded pixels.
    let text = backend
        .recognize_bitmap(&source, bitmap, cancel)?
        .trim()
        .to_owned();
    crate::service::cancelled(cancel)?;
    if text.len() > 64 * 1024 {
        return Err("Recognized text exceeds 64 KiB per image.".into());
    }
    if !source.current() || !bitmap.is_current(&source) {
        return Err("Loaded OCR source changed during recognition; result discarded.".into());
    }
    let prior = snapshot.current(&source);
    // The original current-click publishes bitmap OCR and a fresh file hash
    // together. A failed/cancelled hash must not leave newly recognized text.
    let (average_hash, hash_revision) = if let Some(revision) = revision {
        let hash = backend.average_hash(&source, cancel)?;
        crate::service::cancelled(cancel)?;
        if !source.current() || !bitmap.is_current(&source) {
            return Err("Source changed during current-image hashing; result discarded.".into());
        }
        (Some(hash), revision)
    } else {
        // OCR-only adapters retain their prior behavior without inventing a
        // hashing dependency; the composed desktop backend declares a revision.
        (
            prior.and_then(|e| e.average_hash),
            prior.map_or(0, |e| e.hash_revision),
        )
    };
    let entry = Entry {
        source: source.clone(),
        ocr: Some(text.clone()),
        average_hash,
        hash_revision,
    };
    let next = snapshot.updated(vec![entry], limits)?;
    crate::service::cancelled(cancel)?;
    store.commit(&next, cancel)?;
    *snapshot = next;
    progress.store(1, Ordering::Relaxed);
    let mut event = crate::service::ready(
        snapshot,
        "OCR: current loaded image scanned. No image bytes left this PC.".into(),
        Some(text),
        Vec::new(),
    );
    if let Event::Ready { text_source, .. } = &mut event {
        *text_source = Some(PathBuf::from(source.path));
    }
    Ok(event)
}
