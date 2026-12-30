use crate::{FilePin, Result, cancelled};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::SystemTime,
};
static NONCE: AtomicU64 = AtomicU64::new(0);
const CHUNK: usize = 128 * 1024;
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Missing,
    Invalid(String),
    Verified,
}
fn no_links(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err("Model paths must be absolute.".into());
    }
    for part in path.ancestors() {
        match fs::symlink_metadata(part) {
            Ok(info) => {
                if info.file_type().is_symlink() {
                    return Err("Model operations do not follow links.".into());
                }
                if focusview_file_identity::is_reparse_or_link(part, &info) {
                    return Err("Model operations do not follow reparse points.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    #[cfg(windows)]
    for part in path.components() {
        if let std::path::Component::Normal(value) = part
            && value.to_string_lossy().contains(':')
        {
            return Err("Model operations do not open alternate streams.".into());
        }
    }
    Ok(())
}
#[derive(PartialEq, Eq)]
struct Stamp {
    bytes: u64,
    modified: SystemTime,
}
impl Stamp {
    fn from(info: Metadata) -> Result<Self> {
        if !info.is_file() {
            return Err("Model artifact is not an ordinary file.".into());
        }
        Ok(Self {
            bytes: info.len(),
            modified: info.modified().map_err(|e| e.to_string())?,
        })
    }
}
fn stamp(path: &Path) -> Result<Option<Stamp>> {
    no_links(path)?;
    match fs::metadata(path) {
        Ok(info) => Stamp::from(info).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
struct Directory {
    root: PathBuf,
    _lease: File,
}
impl Directory {
    fn open(root: PathBuf, write: bool) -> Result<Self> {
        no_links(&root)?;
        if write {
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        } else if !root.is_dir() {
            return Err("Private model directory is missing.".into());
        }
        no_links(&root)?;
        let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
        let lock = root.join(".focusview-models.lock");
        no_links(&lock)?;
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|e| e.to_string())?;
        if write {
            lease.try_lock()
        } else {
            lease.try_lock_shared()
        }
        .map_err(|e| {
            format!("Model files are in use; wait for operations/sessions to stop: {e}")
        })?;
        Ok(Self {
            root,
            _lease: lease,
        })
    }
    fn path(&self, manifest: &FilePin) -> Result<PathBuf> {
        let path = self.root.join(manifest.name());
        no_links(&path)?;
        Ok(path)
    }
    fn verify(&self, manifest: &FilePin, cancel: &AtomicBool) -> Result<Status> {
        cancelled(cancel)?;
        let path = self.path(manifest)?;
        let before = stamp(&path)?;
        let Some(before) = before else {
            return Ok(Status::Missing);
        };
        if before.bytes != manifest.bytes() {
            return Ok(Status::Invalid("Pinned artifact length mismatch.".into()));
        }
        let mut file = File::open(&path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut read = 0u64;
        let mut buffer = vec![0; CHUNK];
        loop {
            cancelled(cancel)?;
            let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            read = read
                .checked_add(n as u64)
                .ok_or("Model byte count overflow")?;
            if read > manifest.bytes() {
                return Ok(Status::Invalid("Artifact grew during verification.".into()));
            }
            hash.update(&buffer[..n]);
        }
        cancelled(cancel)?;
        let actual: [u8; 32] = hash.finalize().into();
        if stamp(&path)? != Some(before) {
            return Err("Model artifact changed during verification.".into());
        }
        Ok(if read == manifest.bytes() && actual == manifest.sha256() {
            Status::Verified
        } else {
            Status::Invalid("Pinned artifact SHA256 mismatch.".into())
        })
    }
}
/// Exclusive lease for explicit imports/download publication/removal.
pub struct Writer(Directory);
/// Shared lease retained for the entire lifetime of model sessions using this set.
/// It prevents a cooperating writer from replacing/removing loaded assets.
pub struct Reader(Directory);
impl Reader {
    pub fn open(root: PathBuf) -> Result<Self> {
        Directory::open(root, false).map(Self)
    }
    pub fn verify(&self, manifest: &FilePin, cancel: &AtomicBool) -> Result<Status> {
        self.0.verify(manifest, cancel)
    }
    pub fn verified_path(&self, manifest: &FilePin, cancel: &AtomicBool) -> Result<PathBuf> {
        if self.verify(manifest, cancel)? != Status::Verified {
            return Err(format!(
                "{} has not passed pinned verification.",
                manifest.name()
            ));
        }
        self.0.path(manifest)
    }
}
impl Writer {
    /// Opens an already pinned archive under the exclusive private-store lease.
    /// Package readers receive a file handle, never a caller-provided source path.
    pub fn verified_file(&self, manifest: &FilePin, cancel: &AtomicBool) -> Result<File> {
        if self.verify(manifest, cancel)? != Status::Verified {
            return Err("Package has not passed pinned verification.".into());
        }
        cancelled(cancel)?;
        File::open(self.0.path(manifest)?).map_err(|e| e.to_string())
    }
    /// Explicit activation only. Ordinary viewing/metadata construction never calls this.
    pub fn open(root: PathBuf) -> Result<Self> {
        Directory::open(root, true).map(Self)
    }
    pub fn verify(&self, manifest: &FilePin, cancel: &AtomicBool) -> Result<Status> {
        self.0.verify(manifest, cancel)
    }
    pub fn import(
        &mut self,
        manifest: &FilePin,
        source: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        cancelled(cancel)?;
        no_links(source)?;
        let info = fs::metadata(source).map_err(|e| e.to_string())?;
        if !info.is_file() || info.len() != manifest.bytes() {
            return Err("Import source does not match the pinned artifact size.".into());
        }
        let mut file = File::open(source).map_err(|e| e.to_string())?;
        self.install(manifest, &mut file, Some(info.len()), cancel, progress)
    }
    /// Caller supplies a bounded/cancellable transport reader. No HTTP is owned here.
    /// Publication is per artifact, matching the reference's resumable bundle install.
    pub fn install(
        &mut self,
        manifest: &FilePin,
        source: &mut dyn Read,
        declared: Option<u64>,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        cancelled(cancel)?;
        if declared.is_some_and(|n| n != manifest.bytes()) {
            return Err("Server length differs from the pinned artifact size.".into());
        }
        let target = self.0.path(manifest)?;
        let before = stamp(&target)?;
        let path = self.0.root.join(format!(
            ".focusview-model-{}-{}.part",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        let mut stage = Stage {
            path,
            file: Some(file),
            published: false,
        };
        let mut hash = Sha256::new();
        let mut total = 0u64;
        let mut buffer = vec![0; CHUNK];
        loop {
            cancelled(cancel)?;
            let limit = CHUNK.min((manifest.bytes() - total + 1) as usize);
            let n = match source.read(&mut buffer[..limit]) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => other.map_err(|e| e.to_string())?,
            };
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > manifest.bytes() {
                return Err("Artifact exceeded its pinned byte count.".into());
            }
            hash.update(&buffer[..n]);
            stage
                .file
                .as_mut()
                .unwrap()
                .write_all(&buffer[..n])
                .map_err(|e| e.to_string())?;
            progress(total, manifest.bytes());
        }
        buffer.fill(0);
        cancelled(cancel)?;
        let actual: [u8; 32] = hash.finalize().into();
        if total != manifest.bytes() || actual != manifest.sha256() {
            return Err(
                "Artifact failed pinned length/SHA256 verification; existing file preserved."
                    .into(),
            );
        }
        stage
            .file
            .as_mut()
            .unwrap()
            .sync_all()
            .map_err(|e| e.to_string())?;
        drop(stage.file.take());
        if stamp(&target)? != before {
            return Err(
                "Artifact destination changed outside this operation; existing file preserved."
                    .into(),
            );
        }
        cancelled(cancel)?;
        fs::rename(&stage.path, &target).map_err(|e| e.to_string())?;
        stage.published = true;
        Ok(())
    }
    pub fn remove(&mut self, manifest: &FilePin, cancel: &AtomicBool) -> Result<()> {
        cancelled(cancel)?;
        let path = self.0.path(manifest)?;
        if stamp(&path)?.is_some() {
            cancelled(cancel)?;
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}
struct Stage {
    path: PathBuf,
    file: Option<File>,
    published: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.published && no_links(&self.path).is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}
