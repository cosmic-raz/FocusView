use crate::{Catalog, Limits, Result};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
pub struct Store {
    file: focusview_storage::AtomicFile,
    limits: Limits,
}
impl Store {
    /// Only call after explicit activation. No media files are opened by this store.
    pub fn open(path: PathBuf, limits: Limits) -> Result<(Self, Catalog)> {
        if !path.is_absolute() || path.extension().is_none_or(|s| s != "ron") {
            return Err("Library catalog must use an absolute .ron path.".into());
        }
        let (file, data) =
            focusview_storage::AtomicFile::open(path, limits.catalog_bytes, "Library catalog")?;
        let mut catalog = match data {
            Some(bytes) => ron::de::from_bytes::<Catalog>(&bytes).map_err(|e| {
                format!("Library catalog cannot be read; existing file preserved: {e}")
            })?,
            None => Catalog::default(),
        };
        // Migration is in memory only; opening never rewrites the existing file.
        if catalog.schema == 1 {
            catalog.schema = 2;
        }
        catalog.validate(limits)?;
        Ok((Self { file, limits }, catalog))
    }
    pub fn commit(&mut self, catalog: &Catalog, cancel: &AtomicBool) -> Result<()> {
        catalog.validate(self.limits)?;
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        let bytes = ron::ser::to_string(catalog).map_err(|e| e.to_string())?;
        self.file.commit(bytes.as_bytes(), cancel)
    }
    /// Explicit metadata-edit intent only. The host must hold this store lease
    /// and its own strong media guards through commit/recovery, and persist this
    /// authorization BEFORE moving either media file. No photo is written here.
    /// A crash leaves an authorization that a later scan can consume for exactly
    /// these two objects; an absent/foreign path blocks refresh until recovery.
    pub fn prepare_metadata_replacement(
        &mut self,
        catalog: &Catalog,
        path: &std::path::Path,
        original: focusview_file_identity::FileIdentity,
        staged: focusview_file_identity::FileIdentity,
        cancel: &AtomicBool,
    ) -> Result<Catalog> {
        let next = crate::metadata_replacement::prepare(catalog, path, original, staged)?;
        self.commit(&next, cancel)?;
        Ok(next)
    }
    /// Finish catalog bookkeeping after a known metadata publication or safe
    /// rollback, without rescanning a root. After media publication the host
    /// must drain this step independently of late UI cancellation. A failed
    /// private-state write leaves the durable pending intent for restart scan.
    pub fn finish_metadata_replacement(
        &mut self,
        catalog: &Catalog,
        path: &std::path::Path,
        cancel: &AtomicBool,
    ) -> Result<Catalog> {
        let next = crate::metadata_replacement::finish(catalog, path, cancel)?;
        self.commit(&next, cancel)?;
        Ok(next)
    }
}
