use crate::{Result, paths};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
pub const APP_ID: &str = "FocusView";
const LEGACY_APP_ID: &str = "FocusView.Rust.Independent";
pub(crate) const MANIFEST: &str = "package.json";
const MAX_CONTROL: usize = 2 * 1024 * 1024;
#[derive(Debug)]
pub(crate) struct ProbeError {
    message: String,
    busy: bool,
}
impl From<String> for ProbeError {
    fn from(message: String) -> Self {
        Self {
            message,
            busy: false,
        }
    }
}
impl From<&str> for ProbeError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub application: String,
    pub version: String,
    pub source_commit: String,
    pub architecture: String,
    pub files: Vec<Member>,
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}
impl Manifest {
    pub fn validate(&self) -> Result<()> {
        if self.schema != 1
            || (self.application != APP_ID && self.application != LEGACY_APP_ID)
            || self.architecture != "windows-x86_64"
            || self.version.is_empty()
            || self.version.len() > 80
            || !self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            || !hex(&self.source_commit, 40)
            || self.files.is_empty()
            || self.files.len() > 8192
        {
            return Err("Unsupported or invalid independent package manifest.".into());
        }
        let mut names = BTreeSet::new();
        let mut directory_spelling = BTreeMap::new();
        let mut total = 0u64;
        for file in &self.files {
            paths::member(&file.path)?;
            let key = file.path.to_ascii_lowercase();
            if key == MANIFEST
                || !names.insert(key)
                || !hex(&file.sha256, 64)
                || file.bytes > 256 * 1024 * 1024
            {
                return Err("Duplicate, reserved, oversized or invalid package member.".into());
            }
            total = total
                .checked_add(file.bytes)
                .ok_or("Package size overflow")?;
            if total > 1024 * 1024 * 1024 {
                return Err("Package exceeds its 1 GiB size budget.".into());
            }
            let parts: Vec<_> = file.path.split('/').collect();
            let mut prefix = String::new();
            for part in &parts[..parts.len() - 1] {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                if directory_spelling
                    .insert(prefix.to_ascii_lowercase(), prefix.clone())
                    .is_some_and(|old| old != prefix)
                {
                    return Err("Package uses conflicting directory casing.".into());
                }
            }
        }
        for name in &names {
            let mut prefix = String::new();
            let parts: Vec<_> = name.split('/').collect();
            for part in &parts[..parts.len() - 1] {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                if names.contains(&prefix) {
                    return Err("Package file/directory collision.".into());
                }
            }
        }
        if !self
            .files
            .iter()
            .any(|f| f.path == "FocusView.exe" || f.path == "focusview-rust.exe")
        {
            return Err("Required package member missing: FocusView.exe".into());
        }
        for required in [
            "focusview_filmstrip_component.dll",
            "vcruntime140.dll",
            "third-party.json",
        ] {
            if !self.files.iter().any(|f| f.path == required) {
                return Err(format!("Required package member missing: {required}"));
            }
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Bundle {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub fingerprint: String,
    pub(crate) bytes: Vec<u8>,
}
impl Bundle {
    pub fn open(root: &Path) -> Result<Self> {
        paths::directory(root, false)?;
        let bytes = paths::read(&root.join(MANIFEST), MAX_CONTROL)?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        manifest.validate()?;
        let bundle = Self {
            root: root.into(),
            manifest,
            fingerprint: digest(&bytes),
            bytes,
        };
        bundle.verify(false)?;
        Ok(bundle)
    }
    pub(crate) fn control(root: &Path, expected: &str, partial: bool) -> Result<Self> {
        let bytes = paths::read(&root.join(MANIFEST), MAX_CONTROL)?;
        if digest(&bytes) != expected {
            return Err("Package manifest identity changed; files preserved.".into());
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        manifest.validate()?;
        let bundle = Self {
            root: root.into(),
            manifest,
            fingerprint: expected.into(),
            bytes,
        };
        bundle.verify(partial)?;
        Ok(bundle)
    }
    pub fn verify(&self, partial: bool) -> Result<()> {
        paths::directory(&self.root, false)?;
        if paths::read(&self.root.join(MANIFEST), MAX_CONTROL)? != self.bytes {
            return Err("Package manifest changed.".into());
        }
        let expected: BTreeMap<_, _> = self
            .manifest
            .files
            .iter()
            .map(|f| (f.path.clone(), f))
            .collect();
        let mut pending = vec![String::new()];
        let mut seen = BTreeSet::new();
        let mut directories = BTreeSet::new();
        for file in self.manifest.files.iter() {
            let mut prefix = String::new();
            let parts: Vec<_> = file.path.split('/').collect();
            for part in &parts[..parts.len() - 1] {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                directories.insert(prefix.clone());
            }
        }
        while let Some(relative) = pending.pop() {
            for entry in fs::read_dir(self.root.join(&relative)).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Nonportable file in package")?;
                let path = if relative.is_empty() {
                    name
                } else {
                    format!("{relative}/{name}")
                };
                paths::member(&path)?;
                let entry_path = entry.path();
                let m = fs::symlink_metadata(&entry_path).map_err(|e| e.to_string())?;
                if !paths::regular(&entry_path, &m) {
                    return Err("Package contains a reparse point; files preserved.".into());
                }
                if m.is_dir() {
                    if !directories.contains(&path) {
                        return Err("Unowned directory found; files preserved.".into());
                    }
                    pending.push(path);
                    continue;
                }
                if !m.is_file() {
                    return Err("Package contains a non-regular file.".into());
                }
                if path == MANIFEST {
                    continue;
                }
                let file = expected
                    .get(&path)
                    .ok_or("Unowned file found; nothing will be removed.")?;
                check_file(&entry.path(), file)?;
                seen.insert(path);
            }
        }
        if !partial && seen.len() != expected.len() {
            return Err("Package member missing; files preserved.".into());
        }
        Ok(())
    }
    /// Removal is limited to an exact verified inventory (or a verified subset
    /// left by an interrupted cleanup). No recursive wildcard deletion.
    pub(crate) fn remove(&self) -> Result<()> {
        self.verify(true)?;
        for file in &self.manifest.files {
            let path = self.root.join(paths::member(&file.path)?);
            if paths::exists(&path)? {
                check_file(&path, file)?;
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
        }
        let mut directories = BTreeSet::new();
        for f in &self.manifest.files {
            let path = paths::member(&f.path)?;
            for p in path.ancestors().skip(1) {
                if !p.as_os_str().is_empty() {
                    directories.insert(p.to_path_buf());
                }
            }
        }
        let mut directories: Vec<_> = directories.into_iter().collect();
        directories.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
        for p in directories {
            let path = self.root.join(p);
            if paths::exists(&path)? {
                fs::remove_dir(path).map_err(|e| e.to_string())?;
            }
        }
        // Keep the manifest until all payload files have been removed, so an
        // interrupted cleanup still has an exact ownership proof.
        fs::remove_file(self.root.join(MANIFEST)).map_err(|e| e.to_string())?;
        fs::remove_dir(&self.root).map_err(|e| e.to_string())
    }
    pub(crate) fn reserve(&self) -> std::result::Result<Vec<fs::File>, ProbeError> {
        self.verify(false)?;
        let mut handles = vec![];
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let control = Member {
                path: MANIFEST.into(),
                bytes: self.bytes.len() as u64,
                sha256: digest(&self.bytes),
            };
            for file in self.manifest.files.iter().chain(std::iter::once(&control)) {
                // Probe the intended READ plus DELETE access rather than
                // requesting unrelated write-data access to a native image.
                // Close these handles before directory rename on Windows.
                let mut handle = fs::OpenOptions::new()
                    .read(true)
                    .access_mode(0x0001_0001)
                    .share_mode(5)
                    .custom_flags(0x0020_0000)
                    .open(self.root.join(&file.path))
                    .map_err(|e| ProbeError {
                        busy: matches!(e.raw_os_error(), Some(32 | 33)),
                        message: format!(
                            "Close FocusView and other applications using '{}', then retry: {e}",
                            file.path
                        ),
                    })?;
                let metadata = handle.metadata().map_err(|e| e.to_string())?;
                if !paths::regular_file(&handle, &metadata) || !metadata.is_file() {
                    return Err("Installed file became a reparse point; preserved.".into());
                }
                check_open_file(&mut handle, file)?;
                handles.push(handle);
            }
        }
        Ok(handles)
    }
    pub(crate) fn unlocked(&self) -> Result<()> {
        #[cfg(not(windows))]
        return self.reserve().map(drop).map_err(|error| error.message);
        #[cfg(windows)]
        {
            // Native process exit and resource release are separate events.
            // Acquire readiness with20 bounded, read-only checks. No install
            // attempt, filesystem transition or process action is retried.
            for attempt in 0..20 {
                let busy = match crate::windows::inspect(&self.root)? {
                    Some(message) => message,
                    None => match self.reserve() {
                        Ok(handles) => {
                            drop(handles);
                            return Ok(());
                        }
                        Err(error) if error.busy => error.message,
                        Err(error) => return Err(error.message),
                    },
                };
                if attempt == 19 {
                    return Err(busy);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            unreachable!()
        }
    }
}
pub(crate) fn check_file(path: &Path, member: &Member) -> Result<()> {
    let mut f = paths::open_read(path)?;
    check_open_file(&mut f, member)
}
fn check_open_file(f: &mut fs::File, member: &Member) -> Result<()> {
    if f.metadata().map_err(|e| e.to_string())?.len() != member.bytes {
        return Err(format!("Size mismatch: {}", member.path));
    }
    let mut remaining = member.bytes;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = f.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(n as u64)
            .ok_or("Package member grew")?;
        hash.update(&buffer[..n]);
    }
    if remaining != 0 || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&member.sha256) {
        return Err(format!("Hash mismatch: {}", member.path));
    }
    Ok(())
}
