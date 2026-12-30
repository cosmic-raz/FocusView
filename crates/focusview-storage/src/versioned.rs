//! Bounded settings-style publication and last-known-good recovery.
//! The caller classifies its document; this module owns no schema or GUI types.
use crate::{AtomicFile, NONCE, Result, read};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentKind {
    Current,
    Legacy,
    Future,
    Invalid,
}
impl DocumentKind {
    fn valid(self) -> bool {
        matches!(self, Self::Current | Self::Legacy)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentSource {
    Primary,
    Backup,
    Defaults,
    Future,
}
#[derive(Debug)]
pub struct LoadRecord {
    pub bytes: Option<Vec<u8>>,
    pub source: DocumentSource,
    pub needs_repair: bool,
    pub diagnostic: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum SaveRecord {
    Unchanged,
    Saved { diagnostic: Option<String> },
}

pub struct VersionedFile {
    primary: AtomicFile,
    backup: Option<AtomicFile>,
    backup_bytes: Option<Vec<u8>>,
    backup_problem: Option<String>,
    classify: fn(&[u8]) -> DocumentKind,
    future: bool,
}
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}
impl VersionedFile {
    pub fn open(
        path: PathBuf,
        limit: usize,
        classify: fn(&[u8]) -> DocumentKind,
    ) -> Result<(Self, LoadRecord)> {
        let (primary, primary_bytes) = AtomicFile::open(path.clone(), limit, "Viewer settings")?;
        let primary_kind = primary_bytes.as_deref().map(classify);
        // A future primary is authoritative; do not fall back or touch a backup.
        if primary_kind == Some(DocumentKind::Future) {
            return Ok((
                Self {
                    primary,
                    backup: None,
                    backup_bytes: None,
                    backup_problem: None,
                    classify,
                    future: true,
                },
                LoadRecord {
                    bytes: None,
                    source: DocumentSource::Future,
                    needs_repair: false,
                    diagnostic: Some(
                        "Newer viewer settings are present; this build will not overwrite them."
                            .into(),
                    ),
                },
            ));
        }
        let (backup, backup_bytes, backup_problem) =
            match AtomicFile::open(sibling(&path, ".bak"), limit, "Viewer settings backup") {
                Ok((file, bytes)) => (Some(file), bytes, None),
                Err(error) => (None, None, Some(error)),
            };
        let backup_kind = backup_bytes.as_deref().map(classify);
        let loaded = if primary_kind.is_some_and(DocumentKind::valid) {
            LoadRecord {
                bytes: primary_bytes.clone(),
                source: DocumentSource::Primary,
                needs_repair: primary_kind == Some(DocumentKind::Legacy),
                diagnostic: None,
            }
        } else if backup_kind == Some(DocumentKind::Future) {
            LoadRecord {
                bytes: None,
                source: DocumentSource::Future,
                needs_repair: false,
                diagnostic: Some(
                    "A newer viewer settings backup is present; existing files are preserved."
                        .into(),
                ),
            }
        } else if backup_kind.is_some_and(DocumentKind::valid) {
            LoadRecord {
                bytes: backup_bytes.clone(),
                source: DocumentSource::Backup,
                needs_repair: true,
                diagnostic: Some(
                    "Saved settings were unavailable; the last known-good backup was loaded."
                        .into(),
                ),
            }
        } else {
            LoadRecord {
                bytes: None,
                source: DocumentSource::Defaults,
                needs_repair: primary_bytes.is_some() || backup_bytes.is_some(),
                diagnostic: if primary_bytes.is_some() || backup_bytes.is_some() {
                    Some("Saved settings could not be read. Defaults are in use; existing bytes are preserved.".into())
                } else {
                    backup_problem.clone()
                },
            }
        };
        let future = loaded.source == DocumentSource::Future;
        Ok((
            Self {
                primary,
                backup,
                backup_bytes,
                backup_problem,
                classify,
                future,
            },
            loaded,
        ))
    }
    pub fn writable(&self) -> bool {
        !self.future
    }
    pub fn primary_path(&self) -> &Path {
        &self.primary.path
    }
    /// Every publication validates the current primary's content identity, even
    /// for unchanged values. Outside edits cannot be hidden by restored mtimes.
    pub fn commit(&mut self, canonical: &[u8], cancel: &AtomicBool) -> Result<SaveRecord> {
        if self.future {
            return Err("Newer viewer settings are present; nothing was overwritten.".into());
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Settings save cancelled; existing files preserved.".into());
        }
        if canonical.len() > self.primary.limit
            || (self.classify)(canonical) != DocumentKind::Current
        {
            return Err(
                "Settings must be a valid current-schema document within the size budget.".into(),
            );
        }
        let current = read(&self.primary.path, self.primary.limit, "Viewer settings")?;
        if current.as_deref().map(self.classify) == Some(DocumentKind::Future) {
            self.future = true;
            return Err("A newer settings document appeared; it was preserved.".into());
        }
        self.primary.check_identity()?;
        if current.as_deref() == Some(canonical) {
            return Ok(SaveRecord::Unchanged);
        }
        let current_valid = current
            .as_deref()
            .is_some_and(|b| (self.classify)(b).valid());
        if let Some(corrupt) = current.as_deref().filter(|_| !current_valid) {
            self.preserve_corrupt(corrupt, cancel)?;
        }
        self.primary.commit(canonical, cancel)?;
        // Primary publication is the successful transaction. Failure to refresh
        // recovery data is reported separately and cannot turn success into a
        // false "not saved" result. Never rotate corrupt bytes into the backup.
        let previous = if current_valid {
            current.as_deref()
        } else {
            None
        };
        let desired = previous.unwrap_or(canonical);
        let diagnostic = self
            .refresh_backup(desired, current_valid, cancel)
            .err()
            .map(|e| {
                format!("Settings saved, but the recovery backup could not be refreshed: {e}")
            });
        Ok(SaveRecord::Saved { diagnostic })
    }
    fn preserve_corrupt(&self, bytes: &[u8], cancel: &AtomicBool) -> Result<()> {
        self.primary.check_identity()?;
        // Preserve every earlier recovery artifact. Only a new sibling is used.
        let base = sibling(&self.primary.path, ".corrupt");
        let path = if !base.try_exists().map_err(|e| e.to_string())? {
            base
        } else {
            sibling(
                &self.primary.path,
                &format!(
                    ".corrupt-{}-{}",
                    std::process::id(),
                    NONCE.fetch_add(1, Ordering::Relaxed)
                ),
            )
        };
        let (mut file, existing) = AtomicFile::open(
            path,
            self.primary.limit,
            "Preserved corrupt viewer settings",
        )?;
        if existing.is_some() {
            return Err("Recovery destination already exists; nothing overwritten.".into());
        }
        file.commit(bytes, cancel)
    }
    fn refresh_backup(
        &mut self,
        desired: &[u8],
        previous_primary_valid: bool,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let Some(backup) = &mut self.backup else {
            return Err(self
                .backup_problem
                .clone()
                .unwrap_or_else(|| "Backup unavailable.".into()));
        };
        backup.check_identity()?;
        let kind = self.backup_bytes.as_deref().map(self.classify);
        if kind == Some(DocumentKind::Future) {
            return Err("Newer backup preserved.".into());
        }
        if !previous_primary_valid && kind.is_some_and(DocumentKind::valid) {
            return Ok(());
        }
        if self.backup_bytes.as_deref() != Some(desired) {
            backup.commit(desired, cancel)?;
            self.backup_bytes = Some(desired.to_vec());
        }
        Ok(())
    }
}
