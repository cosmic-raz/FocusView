use crate::{Result, UNIX_EPOCH_TICKS};
use focusview_semantic::{
    index::{Entry, FileIdentity, MAX_INDEX_BYTES, Snapshot},
    index_codec,
};
use focusview_storage::{AtomicFile, Opened, Recovery};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
/// Explicitly opened, typed index. Unreadable bytes are retained until an
/// explicit successful mutation or clear; competing/outside writes are refused.
pub struct Store {
    file: Option<AtomicFile>,
    recovery: Option<Recovery>,
    path: PathBuf,
    snapshot: Snapshot,
    last_error: Option<String>,
}
impl Store {
    pub fn open(path: PathBuf, revision: &str, cancel: &AtomicBool) -> Result<Self> {
        if cancel.load(Ordering::Acquire) {
            return Err("Semantic index open cancelled.".into());
        }
        if path.extension().is_none_or(|e| e != "bin") {
            return Err("Semantic index needs a private .bin path.".into());
        }
        let empty = Snapshot::new(revision, 0, UNIX_EPOCH_TICKS, Vec::new())?;
        let (file, recovery, snapshot, last_error) = match AtomicFile::open_recoverable(
            path.clone(),
            MAX_INDEX_BYTES,
            "Semantic index",
        )? {
            Opened::Oversized(recovery) => {
                let message = format!(
                    "Meaning index is too large ({} bytes). It is preserved; use explicit recovery to keep a backup before rebuilding.",
                    recovery.bytes()
                );
                (None, Some(recovery), empty, Some(message))
            }
            Opened::Ready { file, bytes } => {
                let (snapshot, error) = match bytes {
                    None => (empty, None),
                    Some(bytes) => match index_codec::decode(&bytes, revision, cancel) {
                        Ok(snapshot) => (snapshot, None),
                        Err(error) => (empty, Some(error)),
                    },
                };
                (Some(file), None, snapshot, error)
            }
        };
        if cancel.load(Ordering::Acquire) {
            return Err("Semantic index open cancelled.".into());
        }
        Ok(Self {
            file,
            recovery,
            path,
            snapshot,
            last_error,
        })
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
    pub fn stored_bytes(&self) -> u64 {
        std::fs::metadata(&self.path).map_or(0, |m| m.len())
    }
    pub fn recovery_required(&self) -> bool {
        self.recovery.is_some()
    }
    fn writable(&mut self) -> Result<&mut AtomicFile> {
        self.file.as_mut().ok_or_else(|| "Preserve the oversized index using explicit recovery before rebuilding or clearing it.".into())
    }
    fn publish(&mut self, next: Snapshot, cancel: &AtomicBool) -> Result<()> {
        if next.generation() == self.snapshot.generation() {
            return Ok(());
        }
        let bytes = index_codec::encode(&next, cancel)?;
        self.writable()?.commit(&bytes, cancel)?;
        self.snapshot = next;
        self.last_error = None;
        Ok(())
    }
    pub fn checkpoint(
        &mut self,
        updates: Vec<Entry>,
        updated_ticks: i64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.writable()?;
        let next = self.snapshot.with_updates(updates, updated_ticks)?;
        self.publish(next, cancel)
    }
    pub fn apply(
        &mut self,
        updates: Vec<Entry>,
        current: &[FileIdentity],
        updated_ticks: i64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.writable()?;
        let next = self
            .snapshot
            .with_updates(updates, updated_ticks)?
            .reconcile(current, updated_ticks)?;
        self.publish(next, cancel)
    }
    /// Only the explicitly configured private index; never model/OCR/catalog/media.
    pub fn clear(&mut self, cancel: &AtomicBool) -> Result<()> {
        self.writable()?.clear(cancel)?;
        self.snapshot = Snapshot::new(self.snapshot.revision(), 0, UNIX_EPOCH_TICKS, Vec::new())?;
        self.last_error = None;
        Ok(())
    }
    /// Lossless recovery only. The previous oversized file survives in a newly
    /// owned sibling folder; the same writer lease then guards a fresh index.
    pub fn recover(&mut self, cancel: &AtomicBool) -> Result<PathBuf> {
        let backup = self
            .recovery
            .as_mut()
            .ok_or("This index does not require oversized-file recovery.")?
            .preserve(cancel)?;
        self.file = Some(self.recovery.take().expect("recovery held").into_empty());
        self.last_error = None;
        Ok(backup)
    }
}
