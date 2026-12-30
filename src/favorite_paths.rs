//! Ordered favorites with immutable shared snapshots and indexed lexical membership.
//! No filesystem access. The settings owner still enforces its independent 4 MiB body limit.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
pub const LIMIT: usize = 250_000;
#[derive(Clone, Debug, Default)]
pub struct Paths(Arc<Entries>);
/// Cache identity without retaining old path data or forcing a deep COW clone.
#[derive(Clone)]
pub struct Snapshot {
    weak: Weak<Entries>,
    empty: bool,
}
impl Snapshot {
    pub fn matches(&self, paths: &Paths) -> bool {
        (self.empty && paths.is_empty()) || self.weak.ptr_eq(&Arc::downgrade(&paths.0))
    }
    #[cfg(test)]
    pub fn alive(&self) -> bool {
        self.weak.strong_count() > 0
    }
}
#[derive(Clone, Debug, Default)]
struct Entries {
    paths: Vec<PathBuf>,
    keys: HashSet<String>,
}
fn admitted(path: &Path) -> Option<(PathBuf, String)> {
    let text = path.to_str()?.trim();
    let key = crate::path_identity::key(Path::new(text))?;
    Some((PathBuf::from(text), key))
}
impl PartialEq for Paths {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.paths == other.0.paths
    }
}
impl PartialEq<Vec<PathBuf>> for Paths {
    fn eq(&self, other: &Vec<PathBuf>) -> bool {
        self.0.paths == *other
    }
}
impl Serialize for Paths {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.paths.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Paths {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<PathBuf>::deserialize(deserializer).map(Self::from)
    }
}
impl From<Vec<PathBuf>> for Paths {
    fn from(paths: Vec<PathBuf>) -> Self {
        paths.into_iter().collect()
    }
}
impl FromIterator<PathBuf> for Paths {
    fn from_iter<T: IntoIterator<Item = PathBuf>>(paths: T) -> Self {
        let mut entries = Entries::default();
        for path in paths {
            if let Some((path, key)) = admitted(&path)
                && entries.keys.insert(key)
            {
                entries.paths.push(path);
                if entries.paths.len() == LIMIT {
                    break;
                }
            }
        }
        Self(Arc::new(entries))
    }
}
impl std::ops::Deref for Paths {
    type Target = [PathBuf];
    fn deref(&self) -> &Self::Target {
        &self.0.paths
    }
}
impl Paths {
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            weak: Arc::downgrade(&self.0),
            empty: self.is_empty(),
        }
    }
    pub fn same_snapshot(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (self.is_empty() && other.is_empty())
    }
    pub fn contains(&self, path: &Path) -> bool {
        crate::path_identity::key(path).is_some_and(|key| self.0.keys.contains(&key))
    }
    pub fn toggle(&mut self, path: PathBuf) -> Result<bool, String> {
        let (path, key) = admitted(&path)
            .ok_or("Favorites need a valid absolute path of at most 32,767 UTF-16 characters.")?;
        if self.0.keys.contains(&key) {
            let entries = Arc::make_mut(&mut self.0);
            entries.keys.remove(&key);
            entries
                .paths
                .retain(|path| crate::path_identity::key(path).as_ref() != Some(&key));
            return Ok(false);
        }
        if self.len() == LIMIT {
            return Err("The 250,000-favorite limit is reached.".into());
        }
        let entries = Arc::make_mut(&mut self.0);
        entries.keys.insert(key);
        entries.paths.push(path);
        Ok(true)
    }
    /// Captured removal is idempotent; stale intent must never add a favorite.
    pub fn remove(&mut self, path: &Path) -> bool {
        let Some(key) = crate::path_identity::key(path) else {
            return false;
        };
        if !self.0.keys.contains(&key) {
            return false;
        }
        let entries = Arc::make_mut(&mut self.0);
        entries.keys.remove(&key);
        entries
            .paths
            .retain(|path| crate::path_identity::key(path).as_ref() != Some(&key));
        true
    }
    pub fn merge_changes(base: &Self, active: &Self, loaded: &mut Self) {
        if base == active {
            return;
        }
        *loaded = loaded
            .iter()
            .filter(|path| !base.contains(path) || active.contains(path))
            .chain(
                active
                    .iter()
                    .filter(|path| !base.contains(path) && !loaded.contains(path)),
            )
            .cloned()
            .collect();
    }
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        let (Some(old_key), Some(_)) = (
            crate::path_identity::key(old),
            crate::path_identity::key(new),
        ) else {
            return;
        };
        let separator = if cfg!(windows) { '\\' } else { '/' };
        let prefix = format!("{old_key}{separator}");
        let depth = old.components().count();
        let mut changed = false;
        let paths = self
            .iter()
            .map(|path| {
                let key = crate::path_identity::key(path).expect("admitted favorite");
                if key == old_key {
                    changed = true;
                    new.to_path_buf()
                } else if key.starts_with(&prefix) {
                    changed = true;
                    let mut target = new.to_path_buf();
                    for part in path.components().skip(depth) {
                        target.push(part.as_os_str());
                    }
                    target
                } else {
                    path.clone()
                }
            })
            .collect::<Vec<_>>();
        if changed {
            *self = paths.into();
        }
    }
}

#[cfg(test)]
#[path = "favorite_paths_tests.rs"]
mod tests;
