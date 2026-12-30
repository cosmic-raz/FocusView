use crate::{
    Bundle, Result,
    manifest::{self, MANIFEST},
    paths,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
const OWNER: &str = ".focusview-rust-owner.json";
const LEASE: &str = ".focusview-rust-install.lock";
const JOURNAL: &str = ".focusview-rust-transaction.json";
const REMOVE_COMMITTED: &str = ".focusview-rust-removal-committed";
const OWNER_BYTES: &[u8] = b"{\"schema\":1,\"application\":\"FocusView.Rust.Independent\"}\n";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    Updated,
    Unchanged,
    RolledBack,
    Uninstalled,
    Recovered,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    remove: bool,
    old: Option<String>,
    previous: Option<String>,
    new: Option<String>,
}
pub struct Installation {
    root: PathBuf,
    lease: Option<File>,
}
fn owned_lease_only(root: &Path) -> Result<bool> {
    let entries: Vec<_> = fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .take(2)
        .collect::<std::io::Result<_>>()
        .map_err(|e| e.to_string())?;
    if entries.len() != 1 || entries[0].file_name() != LEASE {
        return Ok(false);
    }
    Ok(paths::read(&root.join(LEASE), 4096)? == OWNER_BYTES)
}
impl Installation {
    pub fn open_existing(root: PathBuf) -> Result<Self> {
        paths::directory(&root, false)?;
        if !paths::exists(&root.join(OWNER))? && !owned_lease_only(&root)? {
            return Err("No independent FocusView installation at this destination.".into());
        }
        Self::open(root)
    }
    /// Read-only verification does not create a destination, lease or journal.
    pub fn verify_existing(root: &Path) -> Result<crate::Manifest> {
        let installation = Self {
            root: root.into(),
            lease: None,
        };
        installation.root_inventory()?;
        if paths::exists(&root.join(JOURNAL))? {
            return Err(
                "An interrupted transaction needs explicit recovery before verification.".into(),
            );
        }
        installation
            .bundle("current")?
            .map(|b| b.manifest)
            .ok_or_else(|| "No current independent FocusView installation.".into())
    }
    /// Empty roots can be adopted only by first creating the exact ownership
    /// marker. A nonempty foreign directory is never used as an installation.
    pub fn open(root: PathBuf) -> Result<Self> {
        paths::directory(&root, true)?;
        if !paths::exists(&root)? {
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        }
        paths::directory(&root, false)?;
        let orphan = !paths::exists(&root.join(OWNER))? && owned_lease_only(&root)?;
        if !paths::exists(&root.join(OWNER))? && !orphan {
            if fs::read_dir(&root)
                .map_err(|e| e.to_string())?
                .next()
                .is_some()
            {
                return Err(
                    "Installation destination contains foreign files; nothing changed.".into(),
                );
            }
            paths::create(&root.join(OWNER), OWNER_BYTES)?;
        }
        if !orphan && paths::read(&root.join(OWNER), 4096)? != OWNER_BYTES {
            return Err("Foreign or newer installation marker; files preserved.".into());
        }
        if paths::exists(&root.join(LEASE))? {
            let _ = paths::open_read(&root.join(LEASE))?;
        }
        let mut lease = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(LEASE))
            .map_err(|e| e.to_string())?;
        lease
            .try_lock()
            .map_err(|e| format!("Another installer owns this destination: {e}"))?;
        let mut proof = vec![];
        (&mut lease)
            .take(4097)
            .read_to_end(&mut proof)
            .map_err(|e| e.to_string())?;
        if proof.is_empty() {
            // Migrate the old empty lease only while the primary owner marker
            // is already validated and this process holds the exclusive lease.
            lease
                .write_all(OWNER_BYTES)
                .and_then(|()| lease.sync_all())
                .map_err(|e| e.to_string())?;
        } else if proof != OWNER_BYTES {
            return Err("Foreign or newer lease ownership record; files preserved.".into());
        }
        if orphan {
            // Only this exact redundant ownership proof, with no other files,
            // can recover the final-control interruption. Never infer ownership
            // from a familiar filename or adopt a nonempty foreign directory.
            let entries: Vec<_> = fs::read_dir(&root)
                .map_err(|e| e.to_string())?
                .take(2)
                .collect::<std::io::Result<_>>()
                .map_err(|e| e.to_string())?;
            if entries.len() != 1 || entries[0].file_name() != LEASE {
                return Err("Destination changed during control recovery; files preserved.".into());
            }
            paths::create(&root.join(OWNER), OWNER_BYTES)?;
        }
        let installation = Self {
            root,
            lease: Some(lease),
        };
        installation.root_inventory()?;
        Ok(installation)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn root_inventory(&self) -> Result<()> {
        paths::directory(&self.root, false)?;
        if paths::read(&self.root.join(OWNER), 4096)? != OWNER_BYTES {
            return Err("Installation ownership changed; files preserved.".into());
        }
        let journal = paths::exists(&self.root.join(JOURNAL))?;
        for entry in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or("Foreign nonportable installation member")?;
            let entry_path = entry.path();
            let metadata = fs::symlink_metadata(&entry_path).map_err(|e| e.to_string())?;
            if !paths::regular(&entry_path, &metadata) {
                return Err("Installation contains a reparse point; files preserved.".into());
            }
            let allowed = match name {
                OWNER | LEASE | JOURNAL => metadata.is_file(),
                REMOVE_COMMITTED => journal && metadata.is_file(),
                "current" | "previous" => metadata.is_dir(),
                "stage" | "retired" => journal && metadata.is_dir(),
                _ => false,
            };
            if !allowed {
                return Err(format!(
                    "Foreign installation member '{name}'; nothing will be removed."
                ));
            }
        }
        Ok(())
    }
    fn bundle(&self, name: &str) -> Result<Option<Bundle>> {
        let root = self.root.join(name);
        if paths::exists(&root)? {
            Bundle::open(&root).map(Some)
        } else {
            Ok(None)
        }
    }
    fn expected(&self, name: &str, id: &Option<String>, partial: bool) -> Result<Option<Bundle>> {
        let root = self.root.join(name);
        match (paths::exists(&root)?, id) {
            (false, _) => Ok(None),
            (true, Some(id)) => Bundle::control(&root, id, partial).map(Some),
            (true, None) => Err(format!("Unexpected {name} directory; files preserved.")),
        }
    }
    fn write_journal(&self, journal: &Journal) -> Result<()> {
        let bytes = serde_json::to_vec(journal).map_err(|e| e.to_string())?;
        paths::create(&self.root.join(JOURNAL), &bytes)
    }
    fn remove_staged(&self, name: &str, id: &Option<String>) -> Result<()> {
        let root = self.root.join(name);
        if !paths::exists(&root)? {
            return Ok(());
        }
        // An interruption can leave a newly created empty stage, or an empty
        // directory after the manifest was removed last during cleanup.
        paths::directory(&root, false)?;
        if fs::read_dir(&root)
            .map_err(|e| e.to_string())?
            .next()
            .is_none()
        {
            return fs::remove_dir(root).map_err(|e| e.to_string());
        }
        self.expected(name, id, true)?
            .ok_or("Staged bundle disappeared")?
            .remove()
    }
    /// Recover only identities named by the durable journal. Unknown or changed
    /// directories stop recovery and remain available for inspection.
    pub fn recover(&mut self) -> Result<Option<Outcome>> {
        self.root_inventory()?;
        if !paths::exists(&self.root.join(JOURNAL))? {
            return Ok(None);
        }
        let j: Journal = serde_json::from_slice(&paths::read(&self.root.join(JOURNAL), 4096)?)
            .map_err(|e| e.to_string())?;
        if j.schema != 1
            || j.old
                .iter()
                .chain(j.previous.iter())
                .chain(j.new.iter())
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
            || (!j.remove && j.new.is_none())
            || (j.remove && j.new.is_some())
        {
            return Err("Unsupported installer journal; files preserved.".into());
        }
        if !j.remove && paths::exists(&self.root.join(REMOVE_COMMITTED))? {
            return Err("An unrelated removal marker is present; files preserved.".into());
        }
        if j.remove {
            let commit_path = self.root.join(REMOVE_COMMITTED);
            let expected_commit =
                manifest::digest(&serde_json::to_vec(&j).map_err(|e| e.to_string())?);
            let marker = if paths::exists(&commit_path)? {
                Some(paths::read(&commit_path, 64)?)
            } else {
                None
            };
            if marker.as_deref() == Some(expected_commit.as_bytes()) {
                if self.bundle("current")?.is_some() || self.bundle("previous")?.is_some() {
                    return Err("Removal state is ambiguous; files preserved.".into());
                }
                self.remove_staged("stage", &j.old)?;
                self.remove_staged("retired", &j.previous)?;
                fs::remove_file(commit_path).map_err(|e| e.to_string())?;
                fs::remove_file(self.root.join(JOURNAL)).map_err(|e| e.to_string())?;
                return Ok(Some(Outcome::Uninstalled));
            }
            if marker
                .as_ref()
                .is_some_and(|bytes| !expected_commit.as_bytes().starts_with(bytes))
            {
                return Err("Removal commit marker changed; files preserved.".into());
            }
            if ["current", "previous", "stage", "retired"]
                .iter()
                .all(|p| matches!(paths::exists(&self.root.join(p)), Ok(false)))
            {
                if marker.is_some() {
                    fs::remove_file(commit_path).map_err(|e| e.to_string())?;
                }
                fs::remove_file(self.root.join(JOURNAL)).map_err(|e| e.to_string())?;
                return Ok(Some(Outcome::Uninstalled));
            }
            if let Some(stage) = self.expected("stage", &j.old, false)? {
                if paths::exists(&self.root.join("current"))? {
                    return Err("Both current and removal stage exist; preserved.".into());
                }
                fs::rename(stage.root, self.root.join("current")).map_err(|e| e.to_string())?;
            }
            if let Some(retired) = self.expected("retired", &j.previous, false)? {
                if paths::exists(&self.root.join("previous"))? {
                    return Err("Both previous and removal stage exist; preserved.".into());
                }
                fs::rename(retired.root, self.root.join("previous")).map_err(|e| e.to_string())?;
            }
            let current = self.bundle("current")?.map(|b| b.fingerprint);
            let previous = self.bundle("previous")?.map(|b| b.fingerprint);
            if current != j.old || previous != j.previous {
                return Err("Removal recovery identities differ; preserved.".into());
            }
            if marker.is_some() {
                fs::remove_file(commit_path).map_err(|e| e.to_string())?;
            }
        } else {
            let current = self.bundle("current")?;
            if current.as_ref().map(|b| &b.fingerprint) == j.new.as_ref() {
                let previous = self.bundle("previous")?.map(|b| b.fingerprint);
                if previous != j.old {
                    return Err(
                        "Published update has an unexpected previous version; preserved.".into(),
                    );
                }
                self.remove_staged("retired", &j.previous)?;
                self.remove_staged("stage", &j.new)?;
            } else {
                let current_id = current.as_ref().map(|b| b.fingerprint.clone());
                if current_id.is_none() && j.old.is_some() {
                    let previous = self
                        .expected("previous", &j.old, false)?
                        .ok_or("Previous version needed for recovery is missing")?;
                    fs::rename(previous.root, self.root.join("current"))
                        .map_err(|e| e.to_string())?;
                } else if current_id != j.old {
                    return Err("Current installation changed during recovery; preserved.".into());
                }
                if let Some(retired) = self.expected("retired", &j.previous, false)? {
                    if paths::exists(&self.root.join("previous"))? {
                        return Err("Previous/retired recovery is ambiguous; preserved.".into());
                    }
                    fs::rename(retired.root, self.root.join("previous"))
                        .map_err(|e| e.to_string())?;
                }
                if self.bundle("previous")?.map(|b| b.fingerprint) != j.previous {
                    return Err("Previous recovery identity differs; preserved.".into());
                }
                self.remove_staged("stage", &j.new)?;
            }
        }
        fs::remove_file(self.root.join(JOURNAL)).map_err(|e| e.to_string())?;
        Ok(Some(Outcome::Recovered))
    }
    pub fn install(&mut self, payload: &Path) -> Result<Outcome> {
        self.install_with(payload, |_| Ok(()))
    }
    fn install_with(
        &mut self,
        payload: &Path,
        mut checkpoint: impl FnMut(&str) -> Result<()>,
    ) -> Result<Outcome> {
        self.recover()?;
        self.root_inventory()?;
        let source = Bundle::open(payload)?;
        if source.root == self.root.join("current") {
            return Err("The active installation cannot be its own update payload.".into());
        }
        let old = self.bundle("current")?;
        let previous = self.bundle("previous")?;
        if old
            .as_ref()
            .is_some_and(|b| b.fingerprint == source.fingerprint)
        {
            return Ok(Outcome::Unchanged);
        }
        if let Some(b) = &old {
            b.unlocked()?;
        }
        if let Some(b) = &previous {
            b.unlocked()?;
        }
        let j = Journal {
            schema: 1,
            remove: false,
            old: old.as_ref().map(|b| b.fingerprint.clone()),
            previous: previous.as_ref().map(|b| b.fingerprint.clone()),
            new: Some(source.fingerprint.clone()),
        };
        self.write_journal(&j)?;
        let result: Result<()> = (|| {
            fs::create_dir(self.root.join("stage")).map_err(|e| e.to_string())?;
            paths::create(&self.root.join("stage").join(MANIFEST), &source.bytes)?;
            for member in &source.manifest.files {
                let relative = paths::member(&member.path)?;
                let destination = self.root.join("stage").join(&relative);
                paths::directory(
                    destination.parent().ok_or("Staged file has no parent")?,
                    true,
                )?;
                fs::create_dir_all(destination.parent().unwrap()).map_err(|e| e.to_string())?;
                let mut input = paths::open_read(&source.root.join(&relative))?;
                let mut output = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&destination)
                    .map_err(|e| e.to_string())?;
                let mut remaining = member.bytes;
                let mut buffer = [0u8; 65536];
                loop {
                    let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    remaining = remaining
                        .checked_sub(n as u64)
                        .ok_or("Payload grew during staging")?;
                    output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
                }
                output.sync_all().map_err(|e| e.to_string())?;
                drop(output);
                manifest::check_file(&destination, member)?;
            }
            self.expected("stage", &j.new, false)?
                .ok_or("Stage missing")?;
            source.verify(false)?;
            checkpoint("staged")?;
            self.root_inventory()?;
            previous
                .as_ref()
                .map(|b| Bundle::control(&b.root, &b.fingerprint, false)?.unlocked())
                .transpose()?;
            old.as_ref()
                .map(|b| Bundle::control(&b.root, &b.fingerprint, false)?.unlocked())
                .transpose()?;
            checkpoint("validated")?;
            if let Some(b) = &previous {
                fs::rename(&b.root, self.root.join("retired")).map_err(|e| e.to_string())?;
            }
            checkpoint("retired")?;
            if let Some(b) = &old {
                fs::rename(&b.root, self.root.join("previous")).map_err(|e| e.to_string())?;
            }
            checkpoint("previous")?;
            self.expected("stage", &j.new, false)?
                .ok_or("Stage missing before publish")?;
            fs::rename(self.root.join("stage"), self.root.join("current"))
                .map_err(|e| e.to_string())?;
            // Publication is the commit point. Remaining cleanup is recoverable.
            Ok(())
        })();
        if let Err(error) = result {
            let recovery = self.recover();
            return Err(match recovery {
                Ok(_) => format!("Installation failed; prior version restored: {error}"),
                Err(e) => format!("Installation stopped: {error}. Recovery evidence retained: {e}"),
            });
        }
        self.recover().map_err(|e|format!("The new version is installed; previous-version cleanup is pending. Run recover after closing applications using those files: {e}"))?;
        Ok(if old.is_some() {
            Outcome::Updated
        } else {
            Outcome::Installed
        })
    }
    pub fn rollback(&mut self) -> Result<Outcome> {
        self.recover()?;
        let previous = self
            .bundle("previous")?
            .ok_or("No verified rollback version is installed")?;
        self.install(&previous.root)?;
        Ok(Outcome::RolledBack)
    }
    pub fn inspect(&mut self) -> Result<Option<crate::Manifest>> {
        self.recover()?;
        self.bundle("current").map(|b| b.map(|b| b.manifest))
    }
    pub fn uninstall(mut self) -> Result<Outcome> {
        self.recover()?;
        self.root_inventory()?;
        let old = self.bundle("current")?;
        let previous = self.bundle("previous")?;
        old.as_ref().map(Bundle::unlocked).transpose()?;
        previous.as_ref().map(Bundle::unlocked).transpose()?;
        let j = Journal {
            schema: 1,
            remove: true,
            old: old.as_ref().map(|b| b.fingerprint.clone()),
            previous: previous.as_ref().map(|b| b.fingerprint.clone()),
            new: None,
        };
        self.write_journal(&j)?;
        let moved: Result<()> = (|| {
            if let Some(b) = &old {
                fs::rename(&b.root, self.root.join("stage")).map_err(|e| e.to_string())?;
            }
            if let Some(b) = &previous {
                fs::rename(&b.root, self.root.join("retired")).map_err(|e| e.to_string())?;
            }
            let commit = manifest::digest(&serde_json::to_vec(&j).map_err(|e| e.to_string())?);
            paths::create(&self.root.join(REMOVE_COMMITTED), commit.as_bytes())
        })();
        if let Err(error) = moved {
            let _ = self.recover();
            return Err(format!(
                "Uninstall stopped; recoverable files retained: {error}"
            ));
        }
        self.recover()?;
        self.root_inventory()?;
        // No payload/unknown files can remain at this point. Remove only the
        // exact control files, then remove the empty root (never recursively).
        if fs::read_dir(&self.root).map_err(|e| e.to_string())?.count() != 2 {
            return Err("Unexpected files appeared; installation controls preserved.".into());
        }
        fs::remove_file(self.root.join(OWNER)).map_err(|e| e.to_string())?;
        drop(self.lease.take());
        fs::remove_file(self.root.join(LEASE)).map_err(|e| e.to_string())?;
        fs::remove_dir(&self.root).map_err(|e| e.to_string())?;
        Ok(Outcome::Uninstalled)
    }
}

#[cfg(test)]
#[path = "transaction_tests.rs"]
mod tests;
