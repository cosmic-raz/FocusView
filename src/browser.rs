//! Folder browsing without owning or reordering the viewer's image identity.
//! Name sorting/filtering rebuilds index maps only when the catalogue or query
//! changes. Visible rows and filmstrip slots are virtualized in the UI.
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const HISTORY_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SortField {
    #[default]
    Name,
    Modified,
    Created,
    Size,
}
impl SortField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Modified => "Date modified",
            Self::Created => "Date created",
            Self::Size => "File size",
        }
    }
}

#[derive(Default, Debug)]
pub struct History {
    entries: Vec<PathBuf>,
    cursor: Option<usize>,
}
impl History {
    pub fn relocate(&mut self, old: &Path, new: &Path) {
        for path in &mut self.entries {
            if crate::live_folder::same_path(path, old) {
                *path = new.to_path_buf();
            } else if let Ok(suffix) = path.strip_prefix(old) {
                *path = new.join(suffix);
            }
        }
    }
    pub fn back(&self) -> Option<(usize, PathBuf)> {
        let index = self.cursor?.checked_sub(1)?;
        Some((index, self.entries[index].clone()))
    }
    pub fn forward(&self) -> Option<(usize, PathBuf)> {
        let index = self.cursor? + 1;
        self.entries.get(index).cloned().map(|path| (index, path))
    }
    /// Call only after a successful directory commit. A failed navigation must
    /// not move history or destroy the forward branch.
    pub fn commit(&mut self, directory: &Path, intent: Option<usize>) {
        if let Some(index) = intent
            && self
                .entries
                .get(index)
                .is_some_and(|path| path == directory)
        {
            self.cursor = Some(index);
            return;
        }
        if self
            .cursor
            .and_then(|i| self.entries.get(i))
            .is_some_and(|p| p == directory)
        {
            return;
        }
        if let Some(cursor) = self.cursor {
            self.entries.truncate(cursor + 1);
        }
        self.entries.push(directory.to_path_buf());
        if self.entries.len() > HISTORY_LIMIT {
            self.entries.remove(0);
        }
        self.cursor = Some(self.entries.len() - 1);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaFilter {
    #[default]
    All,
    Images,
    Video,
    Audio,
}

impl MediaFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Images, Self::Video, Self::Audio];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Images => "Images",
            Self::Video => "Video",
            Self::Audio => "Audio",
        }
    }

    pub const fn matches(self, kind: MediaKindTag) -> bool {
        match self {
            Self::All => true,
            Self::Images => matches!(kind, MediaKindTag::Image),
            Self::Video => matches!(kind, MediaKindTag::Video),
            Self::Audio => matches!(kind, MediaKindTag::Audio),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaKindTag {
    #[default]
    Image,
    Video,
    Audio,
}

impl MediaKindTag {
    fn from_path(path: &Path) -> Self {
        match crate::m5_formats::classify(path) {
            Some(crate::m5_formats::Route::Video) => Self::Video,
            Some(crate::m5_formats::Route::Audio) => Self::Audio,
            _ => Self::Image,
        }
    }
}

struct ExplorerFilter {
    indices: Vec<usize>,
    positions: Vec<Option<usize>>,
}

struct StarredFilmstrip {
    favorites: crate::favorite_paths::Snapshot,
    scanned: usize,
    // Positions in the current folder sort, so selection lookup is logarithmic.
    positions: Vec<usize>,
}

#[derive(Default)]
pub struct Browser {
    pub directory: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
    folded_folders: Vec<String>,
    filtered_folders: Vec<usize>,
    pub drive_space: Option<crate::folder_index::DriveSpace>,
    pub query: String,
    pub media_filter: MediaFilter,
    pub favorites_only: bool,
    pub allow_media: bool,
    pub descending: bool,
    pub sort_field: SortField,
    facts: Vec<crate::folder_index::FileFacts>,
    media_kinds: Vec<MediaKindTag>,
    applied_sort: SortField,
    pub history: History,
    pub history_intent: Option<usize>,
    pub path_text: String,
    pub names: Vec<String>,
    folded: Vec<String>,
    order: Vec<usize>,
    inverse: Vec<Option<usize>>,
    explorer_filter: Option<ExplorerFilter>,
    applied_query: String,
    applied_media_filter: MediaFilter,
    applied_favorites_only: bool,
    applied_favorites: Option<crate::favorite_paths::Snapshot>,
    applied_allow_media: bool,
    applied_descending: bool,
    pub editing: bool,
    pub explorer_bounds: Option<eframe::egui::Rect>,
    pub focus_path: bool,
    pub address_open: bool,
    pub focused_file: Option<(eframe::egui::Id, PathBuf)>,
    pub favorites: crate::favorites_ui::Menu,
    pub reveal_explorer: bool,
    pub reveal_filmstrip: bool,
    pub filmstrip_starred_only: bool,
    starred_filmstrip: Option<StarredFilmstrip>,
}
impl Browser {
    pub fn new(descending: bool) -> Self {
        Self {
            descending,
            allow_media: true,
            applied_allow_media: true,
            ..Self::default()
        }
    }
    pub fn clear_session(&mut self) {
        self.directory = None;
        self.folders.clear();
        self.folded_folders.clear();
        self.filtered_folders.clear();
        self.drive_space = None;
        self.names.clear();
        self.media_kinds.clear();
        self.folded.clear();
        self.facts.clear();
        self.order.clear();
        self.inverse.clear();
        self.explorer_filter = None;
        self.query.clear();
        self.applied_query.clear();
        self.media_filter = MediaFilter::All;
        self.applied_media_filter = MediaFilter::All;
        self.favorites_only = false;
        self.applied_favorites_only = false;
        self.applied_favorites = None;
        self.path_text.clear();
        self.address_open = false;
        self.focus_path = false;
        self.editing = false;
        self.focused_file = None;
        self.filmstrip_starred_only = false;
        self.starred_filmstrip = None;
    }
    pub fn has_non_image_media(&self) -> bool {
        self.media_kinds
            .iter()
            .any(|k| !matches!(k, MediaKindTag::Image))
    }
    pub fn cancel_address_edit(&mut self) {
        if std::mem::take(&mut self.address_open)
            && let Some(directory) = &self.directory
        {
            self.path_text = display_path(directory);
        }
        self.focus_path = false;
        self.editing = false;
    }
    pub fn commit(&mut self, directory: PathBuf, folders: Vec<PathBuf>, files: &[PathBuf]) {
        self.focused_file = None;
        self.address_open = false;
        if self.directory.as_ref() != Some(&directory) {
            self.query.clear();
            self.media_filter = MediaFilter::All;
            self.favorites_only = false;
            self.filmstrip_starred_only = false;
        }
        self.history.commit(&directory, self.history_intent.take());
        self.path_text = display_path(&directory);
        self.directory = Some(directory);
        self.folded_folders = folders
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .to_lowercase()
            })
            .collect();
        self.folders = folders;
        self.drive_space = None;
        self.names = files
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        self.media_kinds = files.iter().map(|p| MediaKindTag::from_path(p)).collect();
        self.folded = self.names.iter().map(|name| name.to_lowercase()).collect();
        self.facts = vec![crate::folder_index::FileFacts::default(); self.names.len()];
        self.rebuild();
    }
    /// A same-folder notification must never overwrite a partially entered
    /// address, including an accessibility SetValue that does not take focus.
    pub fn refresh(&mut self, directory: PathBuf, folders: Vec<PathBuf>, files: &[PathBuf]) {
        let same_directory = self
            .directory
            .as_ref()
            .is_some_and(|old| crate::live_folder::same_path(old, &directory));
        let address = same_directory.then(|| self.path_text.clone());
        let editing_address = same_directory && self.address_open;
        self.commit(directory, folders, files);
        if let Some(address) = address {
            self.path_text = address;
            self.address_open = editing_address;
        }
    }
    pub fn set_facts(&mut self, facts: Vec<crate::folder_index::FileFacts>) {
        if facts.len() == self.names.len() {
            self.facts = facts;
            self.rebuild();
        }
    }
    pub fn file_facts(&self, index: usize) -> crate::folder_index::FileFacts {
        self.facts.get(index).copied().unwrap_or_default()
    }
    pub fn rebuild_if_changed(&mut self) -> bool {
        if !self.allow_media && self.media_filter != MediaFilter::All {
            self.media_filter = MediaFilter::All;
        }
        if self.applied_query == self.query
            && self.applied_media_filter == self.media_filter
            && self.applied_favorites_only == self.favorites_only
            && self.applied_allow_media == self.allow_media
            && self.applied_descending == self.descending
            && self.applied_sort == self.sort_field
        {
            return false;
        }
        if self.applied_descending == self.descending
            && self.applied_sort == self.sort_field
            && self.applied_allow_media == self.allow_media
        {
            self.rebuild_filter_with(None, None);
        } else {
            self.rebuild();
        }
        true
    }
    pub fn rebuild_if_changed_with(
        &mut self,
        files: &[PathBuf],
        favorites: &crate::favorite_paths::Paths,
    ) -> bool {
        if !self.allow_media && self.media_filter != MediaFilter::All {
            self.media_filter = MediaFilter::All;
        }
        let favorites_stale = self.favorites_only
            && self
                .applied_favorites
                .as_ref()
                .is_none_or(|snap| !snap.matches(favorites));
        if !favorites_stale
            && self.applied_query == self.query
            && self.applied_media_filter == self.media_filter
            && self.applied_favorites_only == self.favorites_only
            && self.applied_allow_media == self.allow_media
            && self.applied_descending == self.descending
            && self.applied_sort == self.sort_field
        {
            return false;
        }
        if self.applied_descending == self.descending
            && self.applied_sort == self.sort_field
            && self.applied_allow_media == self.allow_media
        {
            self.rebuild_filter_with(Some(files), Some(favorites));
        } else {
            self.rebuild_with(Some(files), Some(favorites));
        }
        true
    }
    fn rebuild(&mut self) {
        self.rebuild_with(None, None);
    }
    fn rebuild_with(
        &mut self,
        files: Option<&[PathBuf]>,
        favorites: Option<&crate::favorite_paths::Paths>,
    ) {
        self.starred_filmstrip = None;
        self.order = (0..self.names.len())
            .filter(|&i| {
                self.allow_media
                    || matches!(
                        self.media_kinds
                            .get(i)
                            .copied()
                            .unwrap_or(MediaKindTag::Image),
                        MediaKindTag::Image
                    )
            })
            .collect();
        if self.sort_field != SortField::Name {
            self.order.sort_by(|&a, &b| {
                let x = self.facts.get(a).copied().unwrap_or_default();
                let y = self.facts.get(b).copied().unwrap_or_default();
                let order = match self.sort_field {
                    SortField::Name => a.cmp(&b),
                    SortField::Modified => x.modified.cmp(&y.modified),
                    SortField::Created => x.created.cmp(&y.created),
                    SortField::Size => x.bytes.cmp(&y.bytes),
                };
                order.then_with(|| a.cmp(&b))
            });
        }
        if self.descending {
            self.order.reverse();
        }
        self.inverse = vec![None; self.names.len()];
        for (visible, &index) in self.order.iter().enumerate() {
            self.inverse[index] = Some(visible);
        }
        self.applied_descending = self.descending;
        self.applied_sort = self.sort_field;
        self.reveal_filmstrip = true;
        self.rebuild_filter_with(files, favorites);
    }
    fn rebuild_filter_with(
        &mut self,
        files: Option<&[PathBuf]>,
        favorites: Option<&crate::favorite_paths::Paths>,
    ) {
        let query = self.query.trim().to_lowercase();
        self.filtered_folders = if self.favorites_only {
            Vec::new()
        } else if query.is_empty() {
            (0..self.folders.len()).collect()
        } else {
            self.folded_folders
                .iter()
                .enumerate()
                .filter_map(|(i, name)| name.contains(&query).then_some(i))
                .collect()
        };
        let effective_filter = if self.allow_media {
            self.media_filter
        } else {
            MediaFilter::Images
        };
        let needs_filter =
            !query.is_empty() || effective_filter != MediaFilter::All || self.favorites_only;
        self.explorer_filter = needs_filter.then(|| {
            let mut indices = Vec::new();
            let mut positions = vec![None; self.names.len()];
            for &index in &self.order {
                let kind = self
                    .media_kinds
                    .get(index)
                    .copied()
                    .unwrap_or(MediaKindTag::Image);
                let fav_ok = !self.favorites_only
                    || match (files, favorites) {
                        (Some(f), Some(favs)) => f.get(index).is_some_and(|p| favs.contains(p)),
                        _ => true,
                    };
                if fav_ok
                    && effective_filter.matches(kind)
                    && (query.is_empty() || self.folded[index].contains(&query))
                {
                    positions[index] = Some(indices.len());
                    indices.push(index);
                }
            }
            ExplorerFilter { indices, positions }
        });
        self.applied_query.clone_from(&self.query);
        self.applied_media_filter = self.media_filter;
        self.applied_favorites_only = self.favorites_only;
        self.applied_favorites = favorites.map(crate::favorite_paths::Paths::snapshot);
        self.applied_allow_media = self.allow_media;
        self.reveal_explorer = true;
    }
    pub fn explorer_folder_indices(&self) -> &[usize] {
        &self.filtered_folders
    }
    pub fn has_active_filter(&self) -> bool {
        !self.query.trim().is_empty()
            || self.favorites_only
            || (self.allow_media && self.media_filter != MediaFilter::All)
    }
    pub fn clear_filters(&mut self) {
        self.query.clear();
        self.media_filter = MediaFilter::All;
        self.favorites_only = false;
    }
    pub fn explorer_indices(&self) -> &[usize] {
        self.explorer_filter
            .as_ref()
            .map_or(&self.order, |filter| &filter.indices)
    }
    pub fn explorer_position(&self, selected: Option<usize>) -> Option<usize> {
        self.explorer_filter
            .as_ref()
            .map_or(&self.inverse, |filter| &filter.positions)
            .get(selected?)
            .copied()
            .flatten()
    }
    /// Build the independent filmstrip list in bounded batches between paints.
    /// The Explorer and viewer navigation continue to use their own projections.
    pub fn prepare_filmstrip(
        &mut self,
        files: &[PathBuf],
        favorites: &crate::favorite_paths::Paths,
    ) -> bool {
        if !self.filmstrip_starred_only {
            self.starred_filmstrip = None;
            return true;
        }
        if self
            .starred_filmstrip
            .as_ref()
            .is_none_or(|list| !list.favorites.matches(favorites))
        {
            self.starred_filmstrip = Some(StarredFilmstrip {
                favorites: favorites.snapshot(),
                scanned: if favorites.is_empty() {
                    self.order.len()
                } else {
                    0
                },
                positions: Vec::new(),
            });
            self.reveal_filmstrip = true;
        }
        let list = self.starred_filmstrip.as_mut().unwrap();
        let end = list.scanned.saturating_add(512).min(self.order.len());
        for pos in list.scanned..end {
            if files
                .get(self.order[pos])
                .is_some_and(|path| favorites.contains(path))
            {
                list.positions.push(pos);
            }
        }
        list.scanned = end;
        end == self.order.len()
    }
    pub fn filmstrip_len(&self) -> usize {
        self.starred_filmstrip
            .as_ref()
            .map_or(self.len(), |list| list.positions.len())
    }
    pub fn filmstrip_index(&self, position: usize) -> Option<usize> {
        let position = match &self.starred_filmstrip {
            Some(list) => *list.positions.get(position)?,
            None => position,
        };
        self.index(position)
    }
    pub fn filmstrip_position(&self, selected: Option<usize>) -> Option<usize> {
        let pos = self.position(selected)?;
        match &self.starred_filmstrip {
            Some(list) => list.positions.binary_search(&pos).ok(),
            None => Some(pos),
        }
    }
    pub fn reveal(&mut self) {
        self.reveal_explorer = true;
        self.reveal_filmstrip = true;
    }
    pub fn len(&self) -> usize {
        self.order.len()
    }
    pub fn index(&self, visible: usize) -> Option<usize> {
        self.order.get(visible).copied()
    }
    pub fn position(&self, selected: Option<usize>) -> Option<usize> {
        self.inverse.get(selected?).copied().flatten()
    }
    pub fn adjacent(&self, selected: Option<usize>, direction: isize) -> Option<usize> {
        if self.order.is_empty() {
            return None;
        }
        let position = if let Some(position) = self.position(selected) {
            (position as isize + direction).rem_euclid(self.order.len() as isize) as usize
        } else if direction < 0 {
            self.order.len() - 1
        } else {
            0
        };
        self.index(position)
    }
}

/// Presentation-only spelling. Never use this to access or compare files.
pub fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(tail) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{tail}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
    }
}

/// At most the visible slots plus one overscan slot on each side.
pub fn visible_slots(offset: f32, extent: f32, slot: f32, count: usize) -> Range<usize> {
    if count == 0
        || !offset.is_finite()
        || !extent.is_finite()
        || !slot.is_finite()
        || slot <= 0.0
        || extent <= 0.0
    {
        return 0..0;
    }
    let first = ((offset.max(0.0) / slot).floor() as usize)
        .saturating_sub(1)
        .min(count);
    let last = (((offset.max(0.0) + extent) / slot).ceil() as usize)
        .saturating_add(1)
        .min(count);
    first..last.max(first)
}
pub fn centered_offset(index: usize, extent: f32, slot: f32, count: usize) -> f32 {
    if !extent.is_finite() || !slot.is_finite() || slot <= 0.0 || count == 0 {
        return 0.0;
    }
    let maximum = (count as f32 * slot - extent).max(0.0);
    ((index.min(count - 1) as f32 + 0.5) * slot - extent * 0.5).clamp(0.0, maximum)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starred_filmstrip_tracks_edits_and_sort_without_changing_navigation() {
        let dir = std::env::temp_dir().join("filmstrip-starred-test");
        let files: Vec<_> = (0..530).map(|i| dir.join(format!("{i}.jpg"))).collect();
        let mut stars = crate::favorite_paths::Paths::from(vec![
            files[17].clone(),
            files[525].clone(),
            dir.join("other/outside.jpg"),
        ]);
        let mut browser = Browser::default();
        browser.commit(dir.clone(), vec![], &files);
        browser.filmstrip_starred_only = true;
        assert!(!browser.prepare_filmstrip(&files, &stars));
        assert!(browser.prepare_filmstrip(&files, &stars));
        assert_eq!(browser.filmstrip_len(), 2);
        assert_eq!(browser.filmstrip_index(0), Some(17));
        assert_eq!(browser.filmstrip_position(Some(525)), Some(1));
        assert_eq!(browser.filmstrip_position(Some(3)), None);
        assert_eq!(browser.adjacent(Some(17), 1), Some(18));
        assert_eq!(browser.explorer_indices().len(), 530);

        stars.remove(&files[525]);
        browser.descending = true;
        browser.rebuild_if_changed();
        assert!(!browser.prepare_filmstrip(&files, &stars));
        assert!(browser.prepare_filmstrip(&files, &stars));
        assert_eq!(browser.filmstrip_len(), 1);
        assert_eq!(browser.filmstrip_index(0), Some(17));
        stars.toggle(files[527].clone()).unwrap();
        assert!(!browser.prepare_filmstrip(&files, &stars));
        assert!(browser.prepare_filmstrip(&files, &stars));
        assert_eq!(browser.filmstrip_index(0), Some(527));
        assert_eq!(browser.filmstrip_position(Some(17)), Some(1));

        browser.refresh(dir.clone(), vec![], &files[528..]);
        assert!(browser.prepare_filmstrip(&files[528..], &stars));
        assert_eq!(browser.filmstrip_len(), 0);
        browser.commit(dir.join("other"), vec![], &files[..5]);
        assert!(!browser.filmstrip_starred_only);
        assert!(browser.prepare_filmstrip(&files[..5], &stars));
        assert_eq!(browser.filmstrip_len(), 5);
    }

    #[test]
    fn live_refresh_preserves_unfocused_accessible_address_edit() {
        let mut browser = Browser::default();
        let directory = PathBuf::from("folder");
        browser.commit(directory.clone(), vec![], &[directory.join("a.png")]);
        browser.path_text = "other-folder/pending.png".into();
        browser.editing = false;
        browser.refresh(
            directory.clone(),
            vec![],
            &[directory.join("a.png"), directory.join("b.png")],
        );
        assert_eq!(browser.path_text, "other-folder/pending.png");
        assert_eq!(browser.len(), 2);
        browser.commit(PathBuf::from("new-folder"), vec![], &[]);
        assert_eq!(browser.path_text, "new-folder");
    }
    fn browser() -> Browser {
        let mut browser = Browser::default();
        browser.commit(
            "photos".into(),
            vec![],
            &[
                "image1.png".into(),
                "Image2.JPG".into(),
                "image10.png".into(),
            ],
        );
        browser
    }
    #[test]
    fn explorer_filter_preserves_full_folder_order_and_wrap() {
        let mut b = browser();
        b.query = ".PNG".into();
        b.descending = true;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), [2, 0]);
        assert_eq!(b.explorer_position(Some(1)), None);
        assert_eq!(b.position(Some(1)), Some(1));
        assert_eq!(b.adjacent(Some(2), 1), Some(1));
        assert_eq!(b.adjacent(Some(0), 1), Some(2));
        assert_eq!(b.adjacent(Some(1), 1), Some(0));
        assert!(!b.rebuild_if_changed());
        assert_eq!(b.names[1], "Image2.JPG");
        b.reveal_filmstrip = false;
        b.query = "no matches".into();
        assert!(b.rebuild_if_changed());
        assert!(b.explorer_indices().is_empty());
        assert_eq!(b.len(), 3);
        assert!(!b.reveal_filmstrip);
    }
    #[test]
    fn metadata_sort_keeps_catalogue_identity_and_uses_stable_name_ties() {
        use crate::folder_index::FileFacts;
        let mut b = browser();
        let t = std::time::UNIX_EPOCH;
        b.set_facts(vec![
            FileFacts {
                bytes: 30,
                modified: Some(t),
                created: Some(t + std::time::Duration::from_secs(3)),
            },
            FileFacts {
                bytes: 10,
                modified: Some(t + std::time::Duration::from_secs(2)),
                created: Some(t),
            },
            FileFacts {
                bytes: 10,
                modified: Some(t + std::time::Duration::from_secs(1)),
                created: Some(t + std::time::Duration::from_secs(1)),
            },
        ]);
        b.sort_field = SortField::Size;
        b.rebuild_if_changed();
        assert_eq!(b.order, [1, 2, 0]);
        assert_eq!(b.position(Some(0)), Some(2));
        b.sort_field = SortField::Modified;
        b.rebuild_if_changed();
        assert_eq!(b.order, [0, 2, 1]);
        b.sort_field = SortField::Created;
        b.rebuild_if_changed();
        assert_eq!(b.order, [1, 2, 0]);
        b.query = ".png".into();
        b.descending = true;
        b.rebuild_if_changed();
        assert_eq!(b.explorer_indices(), [0, 2]);
    }
    #[test]
    fn renamed_history_location_preserves_cursor_and_forward_navigation() {
        let mut h = History::default();
        h.commit(Path::new("a"), None);
        h.commit(Path::new("b"), None);
        h.relocate(Path::new("a"), Path::new("new-a"));
        let (i, p) = h.back().unwrap();
        assert_eq!(p, PathBuf::from("new-a"));
        h.commit(&p, Some(i));
        assert_eq!(h.forward().unwrap().1, PathBuf::from("b"));
    }
    #[test]
    fn empty_folder_has_no_navigation() {
        let mut b = browser();
        b.commit("empty".into(), vec![], &[]);
        assert_eq!(b.adjacent(Some(0), 1), None);
        assert_eq!(b.len(), 0);
        assert!(b.explorer_indices().is_empty());
    }
    #[test]
    fn history_commits_only_success_and_preserves_branch_until_new_visit() {
        let mut h = History::default();
        for p in ["a", "b", "c"] {
            h.commit(Path::new(p), None);
        }
        let (index, p) = h.back().unwrap();
        assert_eq!(p, PathBuf::from("b"));
        assert_eq!(h.cursor, Some(2)); // candidate query is not a mutation
        h.commit(&p, Some(index));
        assert_eq!(h.forward().unwrap().1, PathBuf::from("c"));
        h.commit(Path::new("d"), None);
        assert!(h.forward().is_none());
        assert_eq!(
            h.entries,
            vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("d")]
        );
    }
    #[test]
    fn history_is_bounded_and_duplicate_commits_are_noops() {
        let mut h = History::default();
        for i in 0..100 {
            h.commit(Path::new(&format!("dir{i}")), None);
        }
        h.commit(Path::new("dir99"), None);
        assert_eq!(h.entries.len(), HISTORY_LIMIT);
        assert_eq!(h.back().unwrap().1, PathBuf::from("dir98"));
    }
    #[test]
    fn virtualized_range_stays_small_at_250000_images() {
        let range = visible_slots(200000.0 * 120.0, 1200.0, 120.0, 250000);
        assert!(range.len() <= 12);
        assert!(range.contains(&200005));
        assert_eq!(visible_slots(0.0, 100.0, 120.0, 0), 0..0);
        assert_eq!(visible_slots(f32::NAN, 100.0, 120.0, 10), 0..0);
        assert_eq!(centered_offset(0, 1200.0, 120.0, 100), 0.0);
        assert_eq!(centered_offset(99, 1200.0, 120.0, 100), 10800.0);
    }

    #[test]
    fn media_filter_and_allow_media_gate_explorer_items() {
        let mut b = browser();
        let files: Vec<PathBuf> = ["a.jpg", "b.mp4", "c.flac", "d.png"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        b.allow_media = true;
        b.commit("mixed".into(), vec![], &files);
        assert!(b.has_non_image_media());
        assert_eq!(b.explorer_indices(), &[0, 1, 2, 3]);

        b.media_filter = MediaFilter::Images;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), &[0, 3]);

        b.media_filter = MediaFilter::Video;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), &[1]);

        b.media_filter = MediaFilter::Audio;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), &[2]);

        b.media_filter = MediaFilter::All;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), &[0, 1, 2, 3]);

        // Turning off Media Playback hides video/audio from Explorer, Filmstrip, and adjacent navigation.
        b.allow_media = false;
        assert!(b.rebuild_if_changed());
        assert_eq!(b.explorer_indices(), &[0, 3]);
        assert_eq!(b.filmstrip_len(), 2);
        assert_eq!(b.filmstrip_index(0), Some(0));
        assert_eq!(b.filmstrip_index(1), Some(3));
        assert_eq!(b.adjacent(Some(0), 1), Some(3));
    }
}
