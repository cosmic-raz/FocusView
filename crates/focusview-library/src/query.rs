use crate::{Album, Catalog, DuplicateSummary, Entry, MediaKind, Result, UtcDateRange, path_key};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaFilter {
    #[default]
    All,
    Photos,
    Videos,
    Audio,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortField {
    #[default]
    Name,
    Modified,
    Created,
    Captured,
    Size,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    Timeline,
    Folders,
    Favorites,
    Albums,
    Duplicates,
    Places,
}
#[derive(Clone, Debug, Default)]
pub struct Query {
    pub text: String,
    pub root: Option<PathBuf>,
    pub album: Option<u64>,
    pub media: MediaFilter,
    pub view_mode: ViewMode,
    pub favorite_keys: Option<Arc<HashSet<String>>>,
    pub minimum_rating: u8,
    pub sort: SortField,
    pub descending: bool,
    pub dates: Option<UtcDateRange>,
    pub minimum_bytes: Option<u64>,
    pub maximum_bytes: Option<u64>,
    pub duplicates_only: bool,
    pub places_only: bool,
    pub offset: usize,
}
pub const PAGE_SIZE: usize = 500;
#[derive(Debug)]
pub struct View {
    pub generation: u64,
    pub total: usize,
    pub matches: usize,
    pub roots: Vec<PathBuf>,
    pub albums: Vec<(u64, String, usize)>,
    pub entries: Vec<Entry>,
    pub offset: usize,
    pub duplicates_only: bool,
    pub duplicates: Option<DuplicateSummary>,
    pub duplicate_labels: HashMap<String, String>,
    /// None means Places is off and carries no location payload.
    pub places: Option<Box<PlacesView>>,
}
#[derive(Debug)]
pub struct PlacesView {
    pub checked: usize,
    pub locations: HashMap<String, focusview_metadata::location::Location>,
}
use focusview_ordering::{natural_compare as natural, ordinal_compare};

impl Query {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.text.len() > 256 {
            return Err("Search is limited to 256 bytes.".into());
        }
        if self.dates.is_some_and(|r| r.from_ms >= r.exclusive_end_ms)
            || self
                .minimum_bytes
                .zip(self.maximum_bytes)
                .is_some_and(|(a, b)| a > b)
        {
            return Err("Choose ordered date and size bounds.".into());
        }
        Ok(())
    }
    pub fn run(&self, catalog: &Catalog, cancel: &AtomicBool) -> Result<View> {
        self.run_with_duplicates(catalog, cancel, None)
    }
    fn matching<'a>(
        &self,
        catalog: &'a Catalog,
        cancel: &AtomicBool,
        duplicates: Option<&crate::duplicates::Index>,
    ) -> Result<Vec<&'a Entry>> {
        self.validate()?;
        let search = self.text.trim().to_lowercase();
        if self.duplicates_only && duplicates.is_none() {
            return Err("Run an exact duplicate scan first.".into());
        }
        if self.view_mode == ViewMode::Albums && self.album.is_none() {
            return Ok(Vec::new());
        }
        let only_duplicates = self.duplicates_only || self.view_mode == ViewMode::Duplicates;
        let only_places = self.places_only || self.view_mode == ViewMode::Places;
        let favorites = match self.view_mode {
            ViewMode::Favorites => {
                let Some(favorites) = self.favorite_keys.as_ref().filter(|keys| !keys.is_empty())
                else {
                    return Ok(Vec::new());
                };
                Some(favorites)
            }
            _ => None,
        };
        let album: Option<HashSet<_>> = self.album.map(|id| {
            catalog
                .albums
                .iter()
                .find(|a| a.id == id)
                .map(|Album { paths, .. }| paths.iter().map(|p| path_key(p)).collect())
                .unwrap_or_default()
        });
        let mut found = Vec::new();
        for (i, e) in catalog.entries.iter().enumerate() {
            if i % 128 == 0 && cancel.load(Ordering::Acquire) {
                return Err("Cancelled; catalog unchanged.".into());
            }
            if self
                .root
                .as_ref()
                .is_some_and(|r| path_key(r) != path_key(&e.root))
                || album
                    .as_ref()
                    .is_some_and(|a| !a.contains(&path_key(&e.path)))
                || favorites.is_some_and(|keys| !keys.contains(&path_key(&e.path)))
                || e.rating < self.minimum_rating.min(5)
                || matches!(self.media, MediaFilter::Photos) && !e.kind.is_photo()
                || matches!(self.media, MediaFilter::Videos) && e.kind != MediaKind::Video
                || matches!(self.media, MediaFilter::Audio) && e.kind != MediaKind::Audio
                || self
                    .dates
                    .is_some_and(|r| !r.contains(e.effective_date_ms()))
                || self.minimum_bytes.is_some_and(|min| e.bytes < min)
                || self.maximum_bytes.is_some_and(|max| e.bytes > max)
                || only_duplicates && !duplicates.is_some_and(|d| d.contains(&path_key(&e.path)))
                || only_places
                    && (!catalog.places_enabled
                        || catalog
                            .places
                            .get(&path_key(&e.path))
                            .is_none_or(|p| p.location.is_none()))
            {
                continue;
            }
            if !search.is_empty()
                && !e.path.to_string_lossy().to_lowercase().contains(&search)
                && !e
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&search))
                && !e.metadata.search_text().to_lowercase().contains(&search)
                && !(catalog.places_enabled
                    && catalog
                        .places
                        .get(&path_key(&e.path))
                        .and_then(|p| p.location.as_ref())
                        .is_some_and(|p| {
                            p.display_text().to_lowercase().contains(&search)
                                || p.coordinate_text().contains(&search)
                        }))
            {
                continue;
            }
            found.push(e);
        }
        Ok(found)
    }
    pub(crate) fn photo_stamps(
        &self,
        catalog: &Catalog,
        cancel: &AtomicBool,
        duplicates: Option<&crate::duplicates::Index>,
    ) -> Result<Vec<crate::PhotoStamp>> {
        let mut filter = self.clone();
        filter.text.clear();
        filter.offset = 0;
        Ok(filter
            .matching(catalog, cancel, duplicates)?
            .into_iter()
            .filter(|e| e.kind.is_photo())
            .map(crate::PhotoStamp::from)
            .collect())
    }
    pub(crate) fn run_with_duplicates(
        &self,
        catalog: &Catalog,
        cancel: &AtomicBool,
        duplicates: Option<&crate::duplicates::Index>,
    ) -> Result<View> {
        let folders_first = self.view_mode == ViewMode::Folders;
        let mut found: Vec<_> = self
            .matching(catalog, cancel, duplicates)?
            .into_iter()
            .map(|entry| {
                let folder = if folders_first {
                    entry.path.parent().map(crate::model::normalized_path)
                } else {
                    None
                };
                (
                    entry,
                    entry.name(),
                    crate::model::normalized_path(&entry.path),
                    folder,
                )
            })
            .collect();
        found.sort_by(|a, b| {
            let ((a, aname, apath, afolder), (b, bname, bpath, bfolder)) = (a, b);
            if folders_first {
                let folder_order = ordinal_compare(
                    afolder.as_deref().unwrap_or_default(),
                    bfolder.as_deref().unwrap_or_default(),
                );
                if !folder_order.is_eq() {
                    return folder_order;
                }
            }
            let key = match self.sort {
                SortField::Name => natural(aname, bname),
                SortField::Modified => a.modified_ms.cmp(&b.modified_ms),
                SortField::Created => a.created_ms.cmp(&b.created_ms),
                SortField::Captured => a.effective_date_ms().cmp(&b.effective_date_ms()),
                SortField::Size => a.bytes.cmp(&b.bytes),
            };
            let key = if self.descending { key.reverse() } else { key };
            key.then_with(|| natural(aname, bname))
                .then_with(|| ordinal_compare(apath, bpath))
                .then_with(|| apath.encode_utf16().cmp(bpath.encode_utf16()))
        });
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        let offset = self
            .offset
            .min(found.len().saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
        let entries: Vec<_> = found
            .iter()
            .skip(offset)
            .take(PAGE_SIZE)
            .map(|(e, _, _, _)| (*e).clone())
            .collect();
        let duplicate_labels = entries
            .iter()
            .filter_map(|e| {
                let key = path_key(&e.path);
                duplicates
                    .and_then(|d| d.label(&key))
                    .map(|label| (key, label))
            })
            .collect();
        let places = if catalog.places_enabled {
            Some(Box::new(PlacesView {
                checked: catalog.places.len(),
                locations: entries
                    .iter()
                    .filter_map(|e| {
                        let key = path_key(&e.path);
                        catalog.places.get(&key)?.location.clone().map(|p| (key, p))
                    })
                    .collect(),
            }))
        } else {
            None
        };
        Ok(View {
            generation: catalog.generation,
            total: catalog.entries.len(),
            matches: found.len(),
            roots: catalog.roots.clone(),
            albums: catalog
                .albums
                .iter()
                .map(|a| (a.id, a.name.clone(), a.paths.len()))
                .collect(),
            entries,
            offset,
            duplicates_only: self.duplicates_only,
            duplicates: duplicates.map(|d| d.summary.clone()),
            duplicate_labels,
            places,
        })
    }
}
