use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub items: usize,
    pub visited: usize,
    pub depth: usize,
    pub catalog_bytes: usize,
    pub text_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            items: 250_000,
            visited: 1_000_000,
            depth: 64,
            catalog_bytes: 256 * 1024 * 1024,
            text_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Host-provided extension inventory. Recognition does not promise codec support.
#[derive(Clone)]
pub struct MediaPolicy {
    pub extensions: Vec<String>,
    pub video: Vec<String>,
    pub audio: Vec<String>,
}
impl MediaPolicy {
    pub fn classify(&self, path: &Path) -> Option<MediaKind> {
        let name = path.file_name()?.to_str()?;
        if name.to_ascii_lowercase().starts_with(".focusview-") {
            return None;
        }
        let ext = path.extension()?.to_str()?;
        if !self.extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            return None;
        }
        Some(if self.video.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            MediaKind::Video
        } else if self.audio.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            MediaKind::Audio
        } else if ext.eq_ignore_ascii_case("gif") || ext.eq_ignore_ascii_case("webp") {
            MediaKind::Motion
        } else {
            MediaKind::Photo
        })
    }
}

pub(crate) fn normalized_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        let text = text.replace('/', "\\");
        let text = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
        };
        text.trim_end_matches('\\').to_owned()
    }
    #[cfg(not(windows))]
    {
        text.trim_end_matches('/').to_owned()
    }
}
pub fn path_key(path: &Path) -> String {
    let text = normalized_path(path);
    #[cfg(windows)]
    {
        text.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

pub(crate) fn within(path: &Path, root: &Path) -> bool {
    let p = path_key(path);
    let r = path_key(root);
    let sep = if cfg!(windows) { '\\' } else { '/' };
    p == r || p.strip_prefix(&r).is_some_and(|tail| tail.starts_with(sep))
}
pub(crate) fn valid_path(p: &Path) -> bool {
    p.is_absolute()
        && p.to_str()
            .is_some_and(|s| s.len() <= 32767 && !s.contains('\0'))
        && !p.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Photo,
    Motion,
    Video,
    Audio,
}
impl MediaKind {
    pub fn is_photo(self) -> bool {
        matches!(self, Self::Photo | Self::Motion)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: PathBuf,
    pub root: PathBuf,
    pub bytes: u64,
    pub modified_ms: u64,
    #[serde(default)]
    pub modified_subsec_ns: u32,
    #[serde(default)]
    pub created_ms: u64,
    #[serde(default)]
    pub metadata: focusview_metadata::PhotoMetadata,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<focusview_file_identity::FileIdentity>,
    pub rating: u8,
    pub tags: Vec<String>,
    pub kind: MediaKind,
}
/// Frozen saved-catalog metadata for optional consumers; no codec/model dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhotoStamp {
    pub path: PathBuf,
    pub bytes: u64,
    pub modified_ms: u64,
    pub modified_subsec_ns: u32,
}
impl From<&Entry> for PhotoStamp {
    fn from(entry: &Entry) -> Self {
        Self {
            path: entry.path.clone(),
            bytes: entry.bytes,
            modified_ms: entry.modified_ms,
            modified_subsec_ns: entry.modified_subsec_ns,
        }
    }
}
impl Entry {
    pub fn effective_date_ms(&self) -> i64 {
        self.metadata
            .captured
            .as_ref()
            .and_then(|d| d.utc_ms)
            .unwrap_or(self.modified_ms.min(i64::MAX as u64) as i64)
    }
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Album {
    pub id: u64,
    pub name: String,
    pub paths: Vec<PathBuf>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub application: String,
    pub schema: u32,
    pub generation: u64,
    pub roots: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub albums: Vec<Album>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub places_enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, crate::PlaceRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub metadata_replacements: Vec<crate::MetadataReplacement>,
}
fn is_false(value: &bool) -> bool {
    !*value
}
impl Default for Catalog {
    fn default() -> Self {
        Self {
            application: "focusview-rust-library".into(),
            schema: 2,
            generation: 0,
            roots: vec![],
            entries: vec![],
            albums: vec![],
            places_enabled: false,
            places: BTreeMap::new(),
            metadata_replacements: Vec::new(),
        }
    }
}
impl Catalog {
    pub fn validate(&self, limits: Limits) -> Result<()> {
        if self.application != "focusview-rust-library" || !matches!(self.schema, 2..=5) {
            return Err("Unsupported library catalog; existing file is preserved.".into());
        }
        if self.places.len() > self.entries.len()
            || (!self.places_enabled && !self.places.is_empty())
            || (self.schema < 3 && (self.places_enabled || !self.places.is_empty()))
        {
            return Err("Invalid Places opt-in/catalog state; existing file preserved.".into());
        }
        if self.roots.len() > 64 || self.entries.len() > limits.items || self.albums.len() > 128 {
            return Err("Library count limit exceeded; no changes saved.".into());
        }
        let mut roots = HashSet::new();
        let mut text = 0usize;
        for root in &self.roots {
            if !valid_path(root) || !roots.insert(path_key(root)) {
                return Err("Invalid or duplicate library root.".into());
            }
            text = text.saturating_add(root.as_os_str().len() * 2);
        }
        for (i, r) in self.roots.iter().enumerate() {
            if self.roots[..i].iter().any(|a| within(r, a) || within(a, r)) {
                return Err("Library roots overlap. Remove the existing root first.".into());
            }
        }
        let mut paths = HashSet::new();
        for e in &self.entries {
            if !valid_path(&e.path)
                || !roots.contains(&path_key(&e.root))
                || !within(&e.path, &e.root)
                || !paths.insert(path_key(&e.path))
                || e.rating > 5
                || e.modified_subsec_ns >= 1_000_000_000
                || !e.metadata.valid()
                || e.identity.is_some_and(|id| self.schema < 4 || !id.valid())
                || e.tags.len() > 32
                || e.tags
                    .iter()
                    .any(|s| s.is_empty() || s.len() > 64 || s.chars().any(char::is_control))
            {
                return Err("Invalid library entry; existing catalog is preserved.".into());
            }
            text = text.saturating_add(
                (e.path.as_os_str().len() + e.root.as_os_str().len()) * 2
                    + e.tags.iter().map(String::len).sum::<usize>()
                    + e.metadata.text_bytes(),
            );
            if !self.places.is_empty() {
                let key = path_key(&e.path);
                if let Some(place) = self.places.get(&key) {
                    if !place.matches(e) || !place.valid() {
                        return Err("Invalid or stale Places record; catalog preserved.".into());
                    }
                    text = text.saturating_add(key.len() + place.text_bytes());
                }
            }
        }
        if self.places.keys().any(|key| !paths.contains(key)) {
            return Err("Orphan Places record; catalog preserved.".into());
        }
        crate::metadata_replacement::validate(self)?;
        text = text.saturating_add(
            self.metadata_replacements
                .iter()
                .map(|r| r.path().as_os_str().len() * 2)
                .sum::<usize>(),
        );
        let mut ids = HashSet::new();
        let mut members = 0usize;
        for a in &self.albums {
            if a.id == 0
                || !ids.insert(a.id)
                || a.name.trim().is_empty()
                || a.name.len() > 128
                || a.name.chars().any(char::is_control)
            {
                return Err("Invalid album.".into());
            }
            let mut unique = HashSet::new();
            for p in &a.paths {
                if !paths.contains(&path_key(p)) || !unique.insert(path_key(p)) {
                    return Err("Invalid album membership.".into());
                }
                text = text.saturating_add(p.as_os_str().len() * 2);
                members += 1;
            }
        }
        if text > limits.text_bytes || members > limits.items {
            return Err("Library text/membership budget exceeded; no changes saved.".into());
        }
        Ok(())
    }
    pub(crate) fn prune_albums(&mut self) {
        let paths: HashSet<_> = self.entries.iter().map(|e| path_key(&e.path)).collect();
        for a in &mut self.albums {
            a.paths.retain(|p| paths.contains(&path_key(p)));
        }
        self.metadata_replacements
            .retain(|r| paths.contains(&path_key(r.path())));
        if !self.places.is_empty() {
            let entries: std::collections::HashMap<_, _> = self
                .entries
                .iter()
                .map(|e| (path_key(&e.path), e))
                .collect();
            self.places
                .retain(|key, p| entries.get(key).is_some_and(|e| p.matches(e)));
        }
    }
}
