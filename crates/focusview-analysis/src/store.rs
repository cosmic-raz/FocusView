use crate::{Limits, Result, Snapshot};
use std::{path::PathBuf, sync::atomic::AtomicBool};
pub struct Store {
    file: focusview_storage::AtomicFile,
    limits: Limits,
}
impl Store {
    pub fn open(path: PathBuf, limits: Limits) -> Result<(Self, Snapshot)> {
        limits.validate()?;
        if !path.is_absolute() || path.extension().is_none_or(|s| s != "ron") {
            return Err("Analysis cache needs an absolute private .ron path.".into());
        }
        let (file, data) =
            focusview_storage::AtomicFile::open(path, limits.store_bytes, "Analysis cache")?;
        let mut snapshot = match data {
            Some(bytes) => ron::de::from_bytes::<Snapshot>(&bytes)
                .map_err(|e| format!("Analysis cache cannot be read; file preserved: {e}"))?,
            None => Snapshot::default(),
        };
        snapshot.upgrade();
        snapshot.validate(limits)?;
        Ok((Self { file, limits }, snapshot))
    }
    pub fn commit(&mut self, snapshot: &Snapshot, cancel: &AtomicBool) -> Result<()> {
        snapshot.validate(self.limits)?;
        let bytes = ron::ser::to_string(snapshot).map_err(|e| e.to_string())?;
        self.file.commit(bytes.as_bytes(), cancel)
    }
    pub fn clear(&mut self, cancel: &AtomicBool) -> Result<()> {
        self.file.clear(cancel)
    }
}
