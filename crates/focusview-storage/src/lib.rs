//! Opaque private state only. Callers own schema validation and opt-in activation.
//! Cooperating-writer lease + bounded identity recheck + same-directory publication.
#![forbid(unsafe_code)]
mod recovery;
mod versioned;
pub use recovery::{Opened, Recovery};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
pub use versioned::{DocumentKind, DocumentSource, LoadRecord, SaveRecord, VersionedFile};
pub type Result<T> = std::result::Result<T, String>;
static NONCE: AtomicU64 = AtomicU64::new(0);
pub struct AtomicFile {
    path: PathBuf,
    _lease: File,
    stamp: Option<[u8; 32]>,
    limit: usize,
    label: &'static str,
}
fn fingerprint(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}
fn ensure_not_link(path: &Path, label: &str) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_symlink_or_reparse(&meta) => {
            Err(format!("{label} cannot use a symlink or reparse point."))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
fn read(path: &Path, limit: usize, label: &str) -> Result<Option<Vec<u8>>> {
    ensure_not_link(path, label)?;
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if is_symlink_or_reparse(&meta) {
        return Err(format!("{label} cannot use a symlink or reparse point."));
    }
    if meta.len() > limit as u64 {
        return Err(format!("{label} is too large; existing file preserved."));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("{label} grew beyond its limit; file preserved."));
    }
    Ok(Some(bytes))
}
/// Read-only bounded read used when another FocusView window holds the write lease.
pub fn read_unleased(path: &Path, limit: usize, label: &str) -> Result<Option<Vec<u8>>> {
    read(path, limit, label)
}
fn lease(path: &Path, limit: usize, label: &str) -> Result<File> {
    if !path.is_absolute() || path.file_name().is_none() || limit == 0 || limit > 1024 * 1024 * 1024
    {
        return Err("Private state needs an absolute file path and a 1 byte–1 GiB budget.".into());
    }
    let parent = path.parent().ok_or("Private state has no parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    ensure_not_link(parent, label)?;
    ensure_not_link(path, label)?;
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let lock_path = PathBuf::from(lock);
    ensure_not_link(&lock_path, label)?;
    let lease = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|e| e.to_string())?;
    lease
        .try_lock()
        .map_err(|e| format!("{label} is in use by another window/process: {e}"))?;
    Ok(lease)
}
impl AtomicFile {
    pub fn open(
        path: PathBuf,
        limit: usize,
        label: &'static str,
    ) -> Result<(Self, Option<Vec<u8>>)> {
        let lease = lease(&path, limit, label)?;
        Self::read_leased(path, lease, limit, label)
    }
    fn read_leased(
        path: PathBuf,
        lease: File,
        limit: usize,
        label: &'static str,
    ) -> Result<(Self, Option<Vec<u8>>)> {
        let data = read(&path, limit, label)?;
        let stamp = data.as_deref().map(fingerprint);
        Ok((
            Self {
                path,
                _lease: lease,
                stamp,
                limit,
                label,
            },
            data,
        ))
    }
    fn check_identity(&self) -> Result<()> {
        if read(&self.path, self.limit, self.label)?
            .as_deref()
            .map(fingerprint)
            != self.stamp
        {
            return Err(format!(
                "{} changed outside this service; deactivate and reopen. Nothing overwritten.",
                self.label
            ));
        }
        Ok(())
    }
    pub fn commit(&mut self, bytes: &[u8], cancel: &AtomicBool) -> Result<()> {
        if bytes.len() > self.limit {
            return Err(format!(
                "{} size budget exceeded; no changes saved.",
                self.label
            ));
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; private state unchanged.".into());
        }
        let stage = self.path.with_file_name(format!(
            ".focusview-state-{}-{}.tmp",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)
            .map_err(|e| e.to_string())?;
        let result = (|| {
            let mut file = file;
            for chunk in bytes.chunks(32 * 1024) {
                if cancel.load(Ordering::Acquire) {
                    return Err("Cancelled; private state unchanged.".into());
                }
                file.write_all(chunk).map_err(|e| e.to_string())?;
            }
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            self.check_identity()?;
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled; private state unchanged.".into());
            }
            fs::rename(&stage, &self.path)
                .map_err(|e| format!("Could not publish {}: {e}", self.label))?;
            self.stamp = Some(fingerprint(bytes));
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&stage);
        }
        result
    }
    /// Explicit caller-confirmed removal of derived state. Never used for media.
    pub fn clear(&mut self, cancel: &AtomicBool) -> Result<()> {
        self.check_identity()?;
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; private state unchanged.".into());
        }
        if self.stamp.is_some() {
            fs::remove_file(&self.path).map_err(|e| e.to_string())?;
        }
        self.stamp = None;
        Ok(())
    }
}
