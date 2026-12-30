//! Explicit lossless recovery for oversized derived state. No unbounded reads.
use crate::{AtomicFile, NONCE, Result, lease};
use std::{
    fs::{self, File, Metadata},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

pub enum Opened {
    Ready {
        file: AtomicFile,
        bytes: Option<Vec<u8>>,
    },
    Oversized(Recovery),
}

#[derive(PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}
impl Stamp {
    fn read(info: Metadata) -> Result<Self> {
        if !info.is_file() {
            return Err("Private recovery requires an ordinary file.".into());
        }
        Ok(Self {
            bytes: info.len(),
            modified: info.modified().map_err(|e| e.to_string())?,
            created: info.created().ok(),
        })
    }
}

/// Holds the same exclusive cooperating-writer lease as ordinary state.
/// Ordinary commit/clear are unavailable: recovery preserves every existing byte.
pub struct Recovery {
    path: PathBuf,
    lease: File,
    stamp: Stamp,
    limit: usize,
    label: &'static str,
}
impl Recovery {
    pub fn bytes(&self) -> u64 {
        self.stamp.bytes
    }
    fn check(&self, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            return Err("Recovery cancelled; private state unchanged.".into());
        }
        if Stamp::read(fs::symlink_metadata(&self.path).map_err(|e| e.to_string())?)? != self.stamp
        {
            return Err("Oversized state changed outside this service; reopen before recovery. Nothing moved.".into());
        }
        Ok(())
    }
    /// Moves only the configured derived file into a newly created sibling
    /// directory. No data is discarded, copied into memory, or overwritten.
    pub fn preserve(&mut self, cancel: &AtomicBool) -> Result<PathBuf> {
        self.check(cancel)?;
        let name = self
            .path
            .file_name()
            .ok_or("Private state has no filename")?;
        let directory = self.path.with_file_name(format!(
            ".focusview-recovery-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        // create_dir, not create_dir_all: a pre-existing destination is refused.
        fs::create_dir(&directory).map_err(|e| format!("Cannot create recovery folder: {e}"))?;
        let destination = directory.join(name);
        let result = (|| {
            self.check(cancel)?;
            fs::rename(&self.path, &destination)
                .map_err(|e| format!("Could not preserve {} for recovery: {e}", self.label))?;
            Ok(destination)
        })();
        if result.is_err() {
            // Only the newly owned empty folder; never recursive or a source path.
            let _ = fs::remove_dir(&directory);
        }
        result
    }
    pub fn into_empty(self) -> AtomicFile {
        AtomicFile {
            path: self.path,
            _lease: self.lease,
            stamp: None,
            limit: self.limit,
            label: self.label,
        }
    }
}

impl AtomicFile {
    /// Explicit opt-in to expose oversized bytes as recoverable state. The
    /// default open still refuses them. No read beyond the normal limit occurs.
    pub fn open_recoverable(path: PathBuf, limit: usize, label: &'static str) -> Result<Opened> {
        let held = lease(&path, limit, label)?;
        match fs::symlink_metadata(&path) {
            Ok(info) if info.len() > limit as u64 => Ok(Opened::Oversized(Recovery {
                path,
                lease: held,
                stamp: Stamp::read(info)?,
                limit,
                label,
            })),
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => {
                let (file, bytes) = Self::read_leased(path, held, limit, label)?;
                Ok(Opened::Ready { file, bytes })
            }
        }
    }
}
