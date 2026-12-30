//! Durable intent and conservative restart inspection for a metadata transaction.
//! This module only restores a proved backup into an ABSENT original path. It
//! never overwrites a current photo or deletes retained data. Publication is a
//! separate verified operation that retains the journal and original backup.
#[path = "recovery_cleanup.rs"]
mod cleanup;
#[path = "publication.rs"]
mod publication;
use crate::{
    Result, check,
    info::{Proof, source::Guard},
    staged::StagedEdit,
};
pub use publication::Published;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

const MAX_JOURNAL: u64 = 1024 * 1024;
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    application: String,
    schema: u32,
    original: Proof,
    staged: Proof,
}
impl Record {
    fn backup(&self) -> PathBuf {
        self.staged
            .path()
            .parent()
            .expect("validated stage parent")
            .join("original.bin")
    }
    fn valid(&self) -> bool {
        let root = self.staged.path().parent();
        self.application == "focusview-rust-metadata-recovery"
            && self.schema == 1
            && self.original.valid()
            && self.staged.valid()
            && self
                .original
                .identity()
                .proves_different_file(self.staged.identity())
            && self.original.path().parent().is_some()
            && root.is_some_and(|root| {
                root.parent() == self.original.path().parent()
                    && root
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.starts_with(".focusview-metadata-stage-"))
            })
            && self
                .staged
                .path()
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("image."))
            && [self.original.path(), self.staged.path()].iter().all(|p| {
                !p.components()
                    .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
            })
    }
}
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    record: Record,
    proof: Proof,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum State {
    OriginalIntact,
    Published,
    RestoreAvailable,
    /// Never treat a foreign occupant, missing/changed backup or stage as
    /// permission to overwrite, guess, remove files or publish new content.
    NeedsAttention(String),
}
impl Journal {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn original_path(&self) -> &Path {
        self.record.original.path()
    }
    pub fn backup_path(&self) -> PathBuf {
        self.record.backup()
    }
    /// Caller supplies its private recovery directory. The synced, immutable
    /// record must exist before the host moves either media object. Power-loss
    /// durability across all filesystems has not been qualified by this API.
    pub fn prepare(stage: &StagedEdit, directory: &Path, cancel: &AtomicBool) -> Result<Self> {
        check(cancel)?;
        stage.check_publication_layout(cancel)?;
        let meta = fs::symlink_metadata(directory).map_err(|e| e.to_string())?;
        if !directory.is_absolute()
            || !meta.is_dir()
            || meta.file_attributes() & 4 != 0
            || focusview_file_identity::is_reparse_or_link(directory, &meta)
        {
            return Err(
                "Metadata recovery directory must be an ordinary private directory.".into(),
            );
        }
        let record = Record {
            application: "focusview-rust-metadata-recovery".into(),
            schema: 1,
            original: stage.original().clone(),
            staged: stage.information().source.clone(),
        };
        if !record.valid() {
            return Err("Invalid metadata recovery intent; no photo was moved.".into());
        }
        let name = stage
            .root()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Metadata stage name is unavailable.")?;
        let path = directory.join(format!("{name}.ron"));
        let bytes = ron::ser::to_string(&record)
            .map_err(|e| e.to_string())?
            .into_bytes();
        if bytes.len() as u64 > MAX_JOURNAL {
            return Err("Metadata recovery intent exceeds1MiB; no photo was moved.".into());
        }
        check(cancel)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                format!("Cannot create the metadata recovery journal; no photo was moved: {e}")
            })?;
        for chunk in bytes.chunks(64 * 1024) {
            check(cancel)?;
            file.write_all(chunk).map_err(|e| e.to_string())?;
        }
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        Self::open(&path, cancel)
    }
    pub fn open(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        check(cancel)?;
        let mut guard = Guard::open_bounded(path, MAX_JOURNAL, cancel)?;
        if guard.proof().bytes() > MAX_JOURNAL {
            return Err("Metadata recovery journal exceeds1MiB; it was preserved.".into());
        }
        let bytes = {
            let mut file = guard.file();
            file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            file.take(MAX_JOURNAL + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            bytes
        };
        if bytes.len() as u64 > MAX_JOURNAL {
            return Err("Metadata recovery journal grew beyond1MiB; it was preserved.".into());
        }
        let record: Record = ron::de::from_bytes(&bytes)
            .map_err(|e| format!("Metadata recovery journal is invalid and was preserved: {e}"))?;
        if !record.valid() {
            return Err(
                "Metadata recovery paths or object proofs are invalid; all files were preserved."
                    .into(),
            );
        }
        let proof = guard.finish(cancel)?;
        Ok(Self {
            path: path.to_path_buf(),
            record,
            proof,
        })
    }
    pub fn inspect(&self, cancel: &AtomicBool) -> Result<State> {
        if !self.proof.still_matches(cancel)? {
            return Err("Metadata recovery journal changed; nothing was moved.".into());
        }
        match observe(self.record.original.path(), cancel)? {
            Some(current) if self.record.original.matches_relocated(&current) => {
                Ok(State::OriginalIntact)
            }
            Some(current) if self.record.staged.matches_relocated(&current) => Ok(State::Published),
            Some(_) => Ok(State::NeedsAttention(
                "The original path is occupied by a different file; nothing will be overwritten."
                    .into(),
            )),
            None => match observe(&self.record.backup(), cancel)? {
                Some(backup) if self.record.original.matches_relocated(&backup) => {
                    Ok(State::RestoreAvailable)
                }
                _ => Ok(State::NeedsAttention(
                    "The original backup is missing or changed; all remaining files are retained."
                        .into(),
                )),
            },
        }
    }
    /// Explicit recovery only. The final handle move refuses a newly occupied
    /// destination, including a collision arriving after the initial inspection.
    pub fn restore_original(&self, cancel: &AtomicBool) -> Result<State> {
        let state = self.inspect(cancel)?;
        if state != State::RestoreAvailable {
            return Ok(state);
        }
        let mut backup = Guard::open_for_move(&self.record.backup(), cancel)?;
        if !self.record.original.matches_relocated(backup.proof()) {
            return Err("Metadata backup changed before recovery; all files were retained.".into());
        }
        if !self.proof.still_matches(cancel)? {
            return Err("Metadata recovery journal changed; nothing was moved.".into());
        }
        backup.rename_to(self.record.original.path(), cancel)?;
        Ok(State::OriginalIntact)
    }
}
fn observe(path: &Path, cancel: &AtomicBool) -> Result<Option<Proof>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
        Ok(_) => {
            let mut guard = Guard::open(path, cancel)?;
            Ok(Some(guard.finish(cancel)?))
        }
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
