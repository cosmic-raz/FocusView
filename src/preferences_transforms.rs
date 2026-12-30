//! Bounded durable viewer orientation identities. Lexical operations only;
//! decoding, filesystem checks and presentation belong to their existing owners.
use focusview_edit::Orientation;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
pub const LIMIT: usize = 25_000;
const SEPARATOR: &str = if cfg!(windows) { "\\" } else { "/" };

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "BTreeMap<String, Orientation>")]
pub struct Transforms(BTreeMap<String, Orientation>);
impl Serialize for Transforms {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

use crate::path_identity::key;
impl From<BTreeMap<String, Orientation>> for Transforms {
    fn from(value: BTreeMap<String, Orientation>) -> Self {
        let mut result = Self::default();
        for (path, orientation) in value {
            if !orientation.is_identity()
                && let Some(key) = key(Path::new(&path))
            {
                result.0.insert(key, orientation);
                if result.0.len() >= LIMIT {
                    break;
                }
            }
        }
        result
    }
}
impl Transforms {
    pub fn get(&self, path: &Path) -> Orientation {
        key(path)
            .and_then(|k| self.0.get(&k).copied())
            .unwrap_or_default()
    }
    pub fn set(&mut self, path: &Path, orientation: Orientation) -> Result<(), String> {
        let key = key(path).ok_or("Viewer orientation needs a valid absolute source path")?;
        if orientation.is_identity() {
            self.0.remove(&key);
        } else {
            if self.0.len() >= LIMIT && !self.0.contains_key(&key) {
                return Err(
                    "The saved viewer orientation limit of 25,000 images is reached.".into(),
                );
            }
            self.0.insert(key, orientation);
        }
        Ok(())
    }
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        let (Some(old), Some(new)) = (key(old), key(new)) else {
            return;
        };
        if old == new {
            return;
        }
        let prefix = format!("{old}{SEPARATOR}");
        let moved: Vec<_> = self
            .0
            .iter()
            .filter_map(|(path, value)| {
                if path == &old {
                    Some((path.clone(), new.clone(), *value))
                } else {
                    path.strip_prefix(&prefix)
                        .map(|tail| (path.clone(), format!("{new}{SEPARATOR}{tail}"), *value))
                }
            })
            .collect();
        for (old, new, value) in moved {
            self.0.remove(&old);
            self.0.insert(new, value);
        }
    }
    pub fn remove_tree(&mut self, path: &Path) {
        if let Some(key) = key(path) {
            let prefix = format!("{key}{SEPARATOR}");
            self.0
                .retain(|path, _| path != &key && !path.starts_with(&prefix));
        }
    }
    pub fn merge_changes(base: &Self, active: &Self, loaded: &mut Self) {
        for key in base.0.keys().chain(active.0.keys()) {
            if base.0.get(key) != active.0.get(key) {
                if let Some(value) = active.0.get(key) {
                    if loaded.0.len() < LIMIT || loaded.0.contains_key(key) {
                        loaded.0.insert(key.clone(), *value);
                    }
                } else {
                    loaded.0.remove(key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_map_has_eight_states_stable_aliases_identity_removal_and_rename_boundaries() {
        let root = std::env::temp_dir().join("fv-orientation-map");
        let old = root.join("Old");
        let source = old.join("বাংলা.png");
        let neighbor = root.join("Old-neighbor").join("x.png");
        let mut map = Transforms::default();
        map.set(&source, Orientation::from_parts(1, true)).unwrap();
        map.set(&neighbor, Orientation::from_parts(2, false))
            .unwrap();
        #[cfg(windows)]
        {
            let alias =
                std::path::PathBuf::from(format!(r"\\?\{}", source.display()).to_uppercase());
            assert_eq!(map.get(&alias), Orientation::from_parts(1, true));
        }
        let restored: Transforms = ron::from_str(&ron::to_string(&map).unwrap()).unwrap();
        assert_eq!(restored, map);
        let new = root.join("New");
        map.relocate(&old, &new);
        assert!(map.get(&source).is_identity());
        assert_eq!(
            map.get(&new.join("বাংলা.png")),
            Orientation::from_parts(1, true)
        );
        assert_eq!(map.get(&neighbor), Orientation::from_parts(2, false));
        map.set(&new.join("বাংলা.png"), Orientation::default())
            .unwrap();
        assert_eq!(map.0.len(), 1);
        assert!(
            map.set(Path::new("relative.png"), Orientation::from_parts(1, false))
                .is_err()
        );
    }
    #[test]
    fn full_map_refuses_only_new_entries_and_known_deletion_respects_directory_boundaries() {
        let root = std::env::temp_dir().join("fv-transform-capacity");
        let mut map = Transforms::default();
        for index in 0..LIMIT {
            map.set(
                &root.join(format!("{index}.png")),
                Orientation::from_parts(1, false),
            )
            .unwrap();
        }
        assert_eq!(map.0.len(), LIMIT);
        assert!(
            map.set(&root.join("new.png"), Orientation::from_parts(1, false))
                .is_err()
        );
        map.set(&root.join("0.png"), Orientation::from_parts(2, true))
            .unwrap();
        assert_eq!(
            map.get(&root.join("0.png")),
            Orientation::from_parts(2, true)
        );
        let neighbor = std::env::temp_dir().join("fv-transform-capacity-neighbor.png");
        map.set(&root.join("0.png"), Orientation::default())
            .unwrap();
        map.set(&neighbor, Orientation::from_parts(1, true))
            .unwrap();
        map.remove_tree(&root);
        assert_eq!(map.0.len(), 1);
        assert_eq!(map.get(&neighbor), Orientation::from_parts(1, true));
    }
}
