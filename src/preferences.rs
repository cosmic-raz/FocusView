//! Versioned, bounded viewer-only preferences in the independent Rust store.
//! The settings worker owns disk I/O; no C# settings or credentials are read.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const KEY: &str = "focusview.viewer.preferences.v1";

pub const SCHEMA: u32 = 5;
pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
pub const MAX_BOOKMARK_FILES: usize = 256;
pub const MAX_BOOKMARKS_PER_FILE: usize = 64;
pub const MAX_BOOKMARK_POSITION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct MediaBookmark {
    pub position_ms: u64,
    pub label: String,
}

impl MediaBookmark {
    pub fn sanitized(self) -> Self {
        let label: String = self
            .label
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect();
        Self {
            position_ms: self.position_ms.min(MAX_BOOKMARK_POSITION_MS),
            label,
        }
    }
}

/// Explicit test/portable isolation within the independent Rust namespace.
/// Resolves a path only; the settings worker validates and opens it.
pub fn isolated_path() -> std::io::Result<Option<PathBuf>> {
    std::env::var_os("FOCUSVIEW_PROFILE_DIR")
        .map(|value| {
            let path = PathBuf::from(value);
            if !path.is_absolute() || path.as_os_str().len() > 32767 {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "FOCUSVIEW_PROFILE_DIR requires an absolute directory",
                ))
            } else {
                Ok(path.join("app.ron"))
            }
        })
        .transpose()
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub schema: u32,
    pub agent: crate::agent_ui::Settings,
    pub external_apps: focusview_external_apps::Config,
    pub component_enabled: std::collections::BTreeMap<String, bool>,
    pub explorer: bool,
    pub filmstrip: bool,
    pub info: bool,
    pub histogram: bool,
    pub color_picker: bool,
    pub explorer_width: f32,
    pub info_width: f32,
    #[serde(default = "default_agent_width")]
    pub agent_width: f32,
    pub filmstrip_height: f32,
    pub thumbnail_width: f32,
    pub tiles: bool,
    pub compact_explorer: bool,
    pub descending: bool,
    #[serde(deserialize_with = "crate::preferences_value::sort")]
    pub sort_field: crate::browser::SortField,
    pub wheel_navigates: bool,
    pub smooth_zoom: bool,
    #[serde(default = "default_true")]
    pub compare_active_frame: bool,
    #[serde(default = "default_true")]
    pub media_arrows_seek: bool,
    #[serde(default)]
    pub media_auto_next_video: bool,
    #[serde(default = "default_true")]
    pub media_playback_enabled: bool,
    #[serde(default)]
    pub quicklook_enabled: bool,
    #[serde(default)]
    pub quickview_hold_space: bool,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default)]
    pub high_performance_gpu: bool,
    #[serde(default)]
    pub media_bookmarks: BTreeMap<String, Vec<MediaBookmark>>,
    pub favorite_folders: crate::favorite_paths::Paths,
    pub favorite_images: crate::favorite_paths::Paths,
    pub last_directory: Option<PathBuf>,
    pub audio_sessions: crate::audio_sessions::Sessions,
    pub viewer_transforms: crate::preferences_transforms::Transforms,
}
fn default_true() -> bool {
    true
}

fn default_agent_width() -> f32 {
    crate::ui_chrome::AGENT_DOCK_DEFAULT_WIDTH
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            agent: crate::agent_ui::Settings::default(),
            external_apps: Default::default(),
            component_enabled: focusview_components::catalog::normalize_preferences(
                &Default::default(),
            ),
            explorer: false,
            filmstrip: false,
            info: false,
            histogram: false,
            color_picker: false,
            explorer_width: 260.0,
            info_width: crate::ui_chrome::RIGHT_DOCK_DEFAULT_WIDTH,
            agent_width: crate::ui_chrome::AGENT_DOCK_DEFAULT_WIDTH,
            filmstrip_height: 146.0,
            thumbnail_width: 112.0,
            tiles: false,
            compact_explorer: false,
            descending: false,
            sort_field: crate::browser::SortField::Name,
            wheel_navigates: false,
            smooth_zoom: true,
            compare_active_frame: true,
            media_arrows_seek: true,
            media_auto_next_video: false,
            media_playback_enabled: true,
            quicklook_enabled: false,
            quickview_hold_space: false,
            start_with_windows: false,
            high_performance_gpu: false,
            media_bookmarks: BTreeMap::new(),
            favorite_folders: Default::default(),
            favorite_images: Default::default(),
            last_directory: None,
            audio_sessions: Default::default(),
            viewer_transforms: Default::default(),
        }
    }
}
fn bounded(value: f32, default: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        default
    }
}
impl Preferences {
    pub fn sanitize(mut self) -> Self {
        if self.schema == 1 {
            // Existing Rust M6 installs already had these features. As in the
            // reference's monolith migration, preserve their access explicitly.
            self.component_enabled = focusview_components::catalog::official()
                .into_iter()
                .map(|d| (d.id.to_string(), true))
                .collect();
            self.schema = 2;
        }
        if matches!(self.schema, 2..=4) {
            self.schema = SCHEMA;
        }
        if self.schema != SCHEMA {
            return Self::default();
        }
        self.component_enabled =
            focusview_components::catalog::normalize_preferences(&self.component_enabled);
        self.audio_sessions.sanitize();
        self.sanitize_media_bookmarks();
        self.agent = self.agent.sanitize();
        self.external_apps = self.external_apps.normalized();
        self.explorer_width = bounded(self.explorer_width, 260.0, 200.0, 520.0);
        self.info_width = bounded(
            self.info_width,
            crate::ui_chrome::RIGHT_DOCK_DEFAULT_WIDTH,
            crate::ui_chrome::RIGHT_DOCK_MIN_WIDTH,
            crate::ui_chrome::RIGHT_DOCK_MAX_WIDTH,
        );
        self.agent_width = bounded(
            self.agent_width,
            crate::ui_chrome::AGENT_DOCK_DEFAULT_WIDTH,
            crate::ui_chrome::RIGHT_DOCK_MIN_WIDTH,
            crate::ui_chrome::RIGHT_DOCK_MAX_WIDTH,
        );
        self.filmstrip_height = bounded(self.filmstrip_height, 146.0, 108.0, 220.0);
        self.thumbnail_width = bounded(self.thumbnail_width, 112.0, 88.0, 176.0);
        if self
            .last_directory
            .as_ref()
            .is_some_and(|p| !p.is_absolute() || p.as_os_str().len() > 32767)
        {
            self.last_directory = None;
        }
        self
    }
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        storage
            .and_then(|s| s.get_string(KEY))
            .filter(|s| s.len() <= BODY_LIMIT)
            .and_then(|s| ron::from_str::<Self>(&s).ok())
            .unwrap_or_default()
            .sanitize()
    }
    #[cfg(test)]
    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        // Compatibility API for an in-memory legacy store. Native persistence
        // is owned by the joined settings worker, never eframe's direct writer.
        if let Some(previous) = storage.get_string(KEY) {
            if previous.len() > BODY_LIMIT || ron::from_str::<Self>(&previous).is_err() {
                return;
            }
            if ron::from_str::<Self>(&previous).is_ok_and(|p| p.schema > SCHEMA) {
                return;
            }
        }
        if let Ok(text) = ron::to_string(&self.clone().sanitize()) {
            storage.set_string(KEY, text);
        }
    }
    pub(super) fn merge_changes(base: &Self, active: &Self, mut loaded: Self) -> Self {
        macro_rules! changed { ($($field:ident),*) => { $(if active.$field!=base.$field {loaded.$field=active.$field.clone();})* }; }
        changed!(
            agent,
            external_apps,
            explorer,
            filmstrip,
            info,
            histogram,
            color_picker,
            explorer_width,
            info_width,
            agent_width,
            filmstrip_height,
            thumbnail_width,
            tiles,
            compact_explorer,
            descending,
            sort_field,
            wheel_navigates,
            smooth_zoom,
            compare_active_frame,
            media_arrows_seek,
            media_auto_next_video,
            media_playback_enabled,
            quicklook_enabled,
            quickview_hold_space,
            start_with_windows,
            high_performance_gpu,
            last_directory,
            audio_sessions
        );
        for key in base
            .media_bookmarks
            .keys()
            .chain(active.media_bookmarks.keys())
        {
            if base.media_bookmarks.get(key) != active.media_bookmarks.get(key) {
                if let Some(list) = active.media_bookmarks.get(key)
                    && !list.is_empty()
                {
                    if loaded.media_bookmarks.len() < MAX_BOOKMARK_FILES
                        || loaded.media_bookmarks.contains_key(key)
                    {
                        loaded.media_bookmarks.insert(key.clone(), list.clone());
                    }
                } else {
                    loaded.media_bookmarks.remove(key);
                }
            }
        }
        for key in base
            .component_enabled
            .keys()
            .chain(active.component_enabled.keys())
        {
            if base.component_enabled.get(key) != active.component_enabled.get(key) {
                if let Some(value) = active.component_enabled.get(key) {
                    loaded.component_enabled.insert(key.clone(), *value);
                } else {
                    loaded.component_enabled.remove(key);
                }
            }
        }
        crate::favorite_paths::Paths::merge_changes(
            &base.favorite_folders,
            &active.favorite_folders,
            &mut loaded.favorite_folders,
        );
        crate::favorite_paths::Paths::merge_changes(
            &base.favorite_images,
            &active.favorite_images,
            &mut loaded.favorite_images,
        );
        crate::preferences_transforms::Transforms::merge_changes(
            &base.viewer_transforms,
            &active.viewer_transforms,
            &mut loaded.viewer_transforms,
        );
        loaded.sanitize()
    }
    pub fn relocate(&mut self, old: &std::path::Path, new: &std::path::Path) {
        self.viewer_transforms.relocate(old, new);
        self.favorite_folders.relocate(old, new);
        self.favorite_images.relocate(old, new);
        self.audio_sessions.relocate(old, new);
        self.relocate_media_bookmarks(old, new);
    }

    fn sanitize_media_bookmarks(&mut self) {
        let raw = std::mem::take(&mut self.media_bookmarks);
        for (raw_key, items) in raw {
            if self.media_bookmarks.len() >= MAX_BOOKMARK_FILES {
                break;
            }
            let Some(norm_key) = crate::path_identity::key(Path::new(&raw_key)) else {
                continue;
            };
            let mut cleaned: Vec<MediaBookmark> = items
                .into_iter()
                .map(MediaBookmark::sanitized)
                .take(MAX_BOOKMARKS_PER_FILE)
                .collect();
            cleaned.sort_by_key(|b| b.position_ms);
            cleaned.dedup_by(|a, b| a.position_ms.abs_diff(b.position_ms) < 250);
            if !cleaned.is_empty() {
                self.media_bookmarks.insert(norm_key, cleaned);
            }
        }
    }

    pub fn bookmarks_for(&self, path: &Path) -> &[MediaBookmark] {
        let Some(k) = crate::path_identity::key(path) else {
            return &[];
        };
        self.media_bookmarks.get(&k).map_or(&[], Vec::as_slice)
    }

    pub fn add_media_bookmark(
        &mut self,
        path: &Path,
        bookmark: MediaBookmark,
    ) -> Result<(), String> {
        let k = crate::path_identity::key(path)
            .ok_or_else(|| "Media bookmark requires an absolute file path.".to_owned())?;
        if self.media_bookmarks.len() >= MAX_BOOKMARK_FILES
            && !self.media_bookmarks.contains_key(&k)
        {
            // Evict oldest lexicographic entry only when full so fresh Ctrl+B bookmarks always succeed.
            if let Some(first_key) = self.media_bookmarks.keys().next().cloned() {
                self.media_bookmarks.remove(&first_key);
            }
        }
        let entry = self.media_bookmarks.entry(k).or_default();
        let clean = bookmark.sanitized();
        if let Some(existing) = entry
            .iter_mut()
            .find(|b| b.position_ms.abs_diff(clean.position_ms) < 500)
        {
            *existing = clean;
        } else {
            if entry.len() >= MAX_BOOKMARKS_PER_FILE {
                entry.remove(0);
            }
            entry.push(clean);
            entry.sort_by_key(|b| b.position_ms);
        }
        Ok(())
    }

    pub fn clear_media_bookmarks(&mut self, path: &Path) -> bool {
        let Some(k) = crate::path_identity::key(path) else {
            return false;
        };
        self.media_bookmarks.remove(&k).is_some()
    }

    fn relocate_media_bookmarks(&mut self, old: &Path, new: &Path) {
        let (Some(old_k), Some(new_k)) = (
            crate::path_identity::key(old),
            crate::path_identity::key(new),
        ) else {
            return;
        };
        if old_k == new_k {
            return;
        }
        let sep = if cfg!(windows) { "\\" } else { "/" };
        let prefix = format!("{old_k}{sep}");
        let moved: Vec<(String, String, Vec<MediaBookmark>)> = self
            .media_bookmarks
            .iter()
            .filter_map(|(path_k, list)| {
                if path_k == &old_k {
                    Some((path_k.clone(), new_k.clone(), list.clone()))
                } else {
                    path_k
                        .strip_prefix(&prefix)
                        .map(|tail| (path_k.clone(), format!("{new_k}{sep}{tail}"), list.clone()))
                }
            })
            .collect();
        for (old_entry, new_entry, list) in moved {
            self.media_bookmarks.remove(&old_entry);
            self.media_bookmarks.insert(new_entry, list);
        }
    }
    pub fn toggle_image_favorite(&mut self, path: PathBuf) -> Result<bool, String> {
        self.favorite_images.toggle(path)
    }
    pub fn toggle_favorite(&mut self, path: PathBuf) -> Result<bool, String> {
        self.favorite_folders.toggle(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::Storage;
    #[derive(Default)]
    struct Memory(std::collections::HashMap<String, String>);
    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_string(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }
    #[test]
    fn component_defaults_and_v1_upgrade_preserve_existing_access() {
        let fresh = Preferences::default().sanitize();
        assert_eq!(fresh.schema, SCHEMA);
        assert!(!fresh.component_enabled[focusview_components::catalog::LIBRARY]);
        let legacy = Preferences {
            schema: 1,
            ..Preferences::default()
        }
        .sanitize();
        assert_eq!(legacy.schema, SCHEMA);
        assert!(legacy.component_enabled.values().all(|v| *v));
        let mut store = Memory::default();
        legacy.save(&mut store);
        assert_eq!(
            Preferences::load(Some(&store)).component_enabled,
            legacy.component_enabled
        );
    }
    #[test]
    fn layout_visibility_and_sort_survive_roundtrip() {
        let p = Preferences {
            explorer: true,
            filmstrip: true,
            tiles: true,
            descending: true,
            explorer_width: 334.0,
            filmstrip_height: 162.0,
            ..Preferences::default()
        };
        let mut store = Memory::default();
        p.save(&mut store);
        let loaded = Preferences::load(Some(&store));
        assert!(loaded.explorer && loaded.filmstrip && loaded.tiles && loaded.descending);
        assert_eq!(loaded.explorer_width, 334.0);
        assert_eq!(loaded.filmstrip_height, 162.0);
    }
    #[test]
    fn corrupt_unknown_or_nonfinite_settings_recover_safely() {
        let mut store = Memory::default();
        store.set_string(KEY, "garbage".into());
        assert_eq!(Preferences::load(Some(&store)).explorer_width, 260.0);
        let bad = Preferences {
            schema: 999,
            explorer: true,
            ..Preferences::default()
        };
        assert!(!bad.sanitize().explorer);
        let bad = Preferences {
            explorer_width: f32::NAN,
            info_width: 99999.0,
            thumbnail_width: 0.0,
            ..Preferences::default()
        }
        .sanitize();
        assert_eq!(bad.explorer_width, 260.0);
        assert_eq!(bad.info_width, 520.0);
        assert_eq!(bad.thumbnail_width, 88.0);
    }
    #[test]
    fn metadata_sort_and_image_favorites_survive_restart_and_rename() {
        let root = std::env::temp_dir();
        let mut p = Preferences {
            sort_field: crate::browser::SortField::Size,
            ..Preferences::default()
        };
        let before = root.join("fixture-before.png");
        let after = root.join("fixture-after.png");
        p.toggle_image_favorite(before.clone()).unwrap();
        p.relocate(&before, &after);
        let mut store = Memory::default();
        p.save(&mut store);
        let mut restored = Preferences::load(Some(&store));
        assert_eq!(restored.sort_field, crate::browser::SortField::Size);
        assert_eq!(restored.favorite_images, vec![after.clone()]);
        restored.toggle_image_favorite(after).unwrap();
        assert!(restored.favorite_images.is_empty());
    }
    #[test]
    fn only_bounded_absolute_favorites_are_retained() {
        let root = std::env::temp_dir();
        let mut p = Preferences {
            favorite_folders: std::iter::once(PathBuf::from("relative"))
                .chain((0..100).map(|i| root.join(format!("favorite{i}"))))
                .collect(),
            ..Preferences::default()
        }
        .sanitize();
        assert_eq!(p.favorite_folders.len(), 100);
        let first = p.favorite_folders[0].clone();
        p.toggle_favorite(first.clone()).unwrap();
        assert!(!p.favorite_folders.contains(&first));
        p.toggle_favorite(first.clone()).unwrap();
        assert!(p.favorite_folders.contains(&first));
    }
    #[test]
    fn compare_active_frame_defaults_true_for_legacy_ron_and_persists_false() {
        let legacy: Preferences = ron::from_str("(schema: 5, smooth_zoom: false)").unwrap();
        let legacy = legacy.sanitize();
        assert!(legacy.compare_active_frame);
        assert!(!legacy.smooth_zoom);
        assert_eq!(
            legacy.agent_width,
            crate::ui_chrome::AGENT_DOCK_DEFAULT_WIDTH
        );

        let updated = Preferences {
            compare_active_frame: false,
            agent_width: 340.0,
            ..Preferences::default()
        };
        let mut store = Memory::default();
        updated.save(&mut store);
        let restored = Preferences::load(Some(&store));
        assert!(!restored.compare_active_frame);
        assert_eq!(restored.agent_width, 340.0);
    }

    #[test]
    fn media_preferences_and_bookmarks_default_cleanly_persist_and_relocate() {
        let legacy: Preferences = ron::from_str("(schema: 5, smooth_zoom: true)").unwrap();
        let legacy = legacy.sanitize();
        assert!(legacy.media_arrows_seek);
        assert!(!legacy.media_auto_next_video);
        assert!(legacy.media_bookmarks.is_empty());

        let root = std::env::temp_dir().join("fv-media-bookmarks");
        let clip = root.join("scene.mkv");
        let renamed = root.join("scene-final.mkv");
        let mut prefs = Preferences {
            media_arrows_seek: false,
            media_auto_next_video: true,
            ..Preferences::default()
        };
        prefs
            .add_media_bookmark(
                &clip,
                MediaBookmark {
                    position_ms: 84_000,
                    label: "Chapter climax".into(),
                },
            )
            .unwrap();
        prefs
            .add_media_bookmark(
                &clip,
                MediaBookmark {
                    position_ms: 12_000,
                    label: "Opening".into(),
                },
            )
            .unwrap();
        assert_eq!(prefs.bookmarks_for(&clip).len(), 2);
        assert_eq!(prefs.bookmarks_for(&clip)[0].position_ms, 12_000);
        assert_eq!(prefs.bookmarks_for(&clip)[1].position_ms, 84_000);

        prefs.relocate(&clip, &renamed);
        assert!(prefs.bookmarks_for(&clip).is_empty());
        assert_eq!(prefs.bookmarks_for(&renamed).len(), 2);

        let mut store = Memory::default();
        prefs.save(&mut store);
        let mut loaded = Preferences::load(Some(&store));
        assert!(!loaded.media_arrows_seek);
        assert!(loaded.media_auto_next_video);
        assert_eq!(loaded.bookmarks_for(&renamed).len(), 2);
        assert!(loaded.clear_media_bookmarks(&renamed));
        assert!(loaded.bookmarks_for(&renamed).is_empty());
    }
}
