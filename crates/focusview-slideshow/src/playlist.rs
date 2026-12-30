//! Bounded immutable selection; paths are never opened here.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub const MAX_ITEMS: usize = 250_000;
const MAX_UNITS: usize = 16 * 1024 * 1024;
pub fn path_key(path: &Path) -> Vec<u16> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        focusview_ordering::windows_path_key(&path.as_os_str().encode_wide().collect::<Vec<_>>())
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().encode_utf16().collect()
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}
#[derive(Debug)]
pub struct Playlist {
    paths: Vec<PathBuf>,
}
impl Playlist {
    pub fn new(paths: Vec<PathBuf>) -> Result<Self, String> {
        if paths.len() > MAX_ITEMS {
            return Err("The selected slideshow exceeds the item limit.".into());
        }
        let (mut keys, mut output, mut units) = (BTreeSet::new(), Vec::new(), 0usize);
        for path in paths {
            if !path.is_absolute() || path.file_name().is_none() {
                return Err("Selected slideshow items must be absolute file paths.".into());
            }
            let key = path_key(&path);
            units = units
                .checked_add(key.len())
                .ok_or("Selected paths exceed the slideshow limit.")?;
            if key.len() > 32767 || units > MAX_UNITS {
                return Err("Selected paths exceed the slideshow limit.".into());
            }
            if keys.insert(key) {
                output.push(path);
            }
        }
        if output.len() < 2 {
            return Err("Select at least two available media items for a slideshow.".into());
        }
        Ok(Self { paths: output })
    }
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
    pub fn len(&self) -> usize {
        self.paths.len()
    }
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
    pub fn get(&self, index: usize) -> Option<&Path> {
        self.paths.get(index).map(PathBuf::as_path)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_preserves_order_deduplicates_and_bounds_paths() {
        let root = std::env::temp_dir();
        let a = root.join("slide-a.png");
        let b = root.join("slide-b.png");
        let list = Playlist::new(vec![b.clone(), a.clone(), b.clone()]).unwrap();
        assert_eq!(list.paths(), [b.clone(), a.clone()]);
        assert!(Playlist::new(vec![a.clone(), a]).is_err());
        assert!(Playlist::new(vec![PathBuf::from("relative.png"), b]).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn ordinal_identity_handles_case_without_unicode_lowercase_aliases() {
        assert!(same_path(
            Path::new("C:/Synthetic/Slide.PNG"),
            Path::new(r"\\?\C:\synthetic\SLIDE.png")
        ));
        assert!(!same_path(
            Path::new("C:/Synthetic/K.png"),
            Path::new("C:/Synthetic/K.png")
        ));
    }
    #[cfg(windows)]
    #[test]
    fn native_utf16_selected_paths_retain_distinct_items_and_deduplicate_their_exact_copy() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        let path = |unit| {
            let mut units = r"C:\Synthetic\".encode_utf16().collect::<Vec<_>>();
            units.push(unit);
            units.extend(".png".encode_utf16());
            PathBuf::from(OsString::from_wide(&units))
        };
        let left = path(0xd800);
        let right = path(0xd801);
        let list = Playlist::new(vec![left.clone(), right.clone(), left.clone()]).unwrap();
        assert_eq!(list.paths(), [left, right]);
    }
}
