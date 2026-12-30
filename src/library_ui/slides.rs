//! Ephemeral ordered selection. No media or catalog I/O and no persisted paths.
use super::*;
use std::collections::BTreeMap;
#[derive(Default)]
pub(super) struct Selection {
    generation: Option<u64>,
    paths: BTreeMap<usize, PathBuf>,
    keys: BTreeMap<Vec<u16>, usize>,
    proofs: BTreeMap<Vec<u16>, crate::library_jobs::Captured>,
    anchor: Option<PathBuf>,
    range: Option<Range>,
}
struct Range {
    offset: usize,
    paths: Vec<PathBuf>,
    base: Vec<bool>,
    anchor: usize,
}
impl Selection {
    pub fn clear(&mut self) {
        self.paths.clear();
        self.keys.clear();
        self.proofs.clear();
        self.anchor = None;
        self.range = None;
    }
    pub fn observe(&mut self, generation: u64) -> bool {
        let changed =
            self.generation.is_some_and(|old| old != generation) && !self.paths.is_empty();
        if self.generation != Some(generation) {
            self.clear();
            self.generation = Some(generation);
        }
        changed
    }
    pub fn contains(&self, path: &std::path::Path) -> bool {
        self.keys.contains_key(&focusview_slideshow::path_key(path))
    }
    fn include(&mut self, rank: usize, path: PathBuf) -> Result<(), String> {
        if rank >= focusview_slideshow::MAX_ITEMS {
            return Err("The library selection exceeds the item limit.".into());
        }
        let key = focusview_slideshow::path_key(&path);
        self.proofs.remove(&key);
        if let Some(old) = self.keys.remove(&key) {
            self.paths.remove(&old);
        }
        if let Some(old) = self.paths.insert(rank, path) {
            let key = focusview_slideshow::path_key(&old);
            self.keys.remove(&key);
            self.proofs.remove(&key);
        }
        self.keys.insert(key, rank);
        Ok(())
    }
    pub fn toggle(&mut self, rank: usize, path: PathBuf) -> Result<(), String> {
        let key = focusview_slideshow::path_key(&path);
        if let Some(old) = self.keys.remove(&key) {
            self.proofs.remove(&key);
            self.paths.remove(&old);
            Ok(())
        } else {
            self.include(rank, path)
        }
    }
    pub fn page(&mut self, view: &View) -> Result<(), String> {
        self.anchor = None;
        self.range = None;
        for (i, entry) in view.entries.iter().enumerate() {
            self.include_entry(view.offset.saturating_add(i), entry)?;
        }
        Ok(())
    }
    fn include_entry(
        &mut self,
        rank: usize,
        entry: &focusview_library::Entry,
    ) -> Result<(), String> {
        self.include(rank, entry.path.clone())?;
        self.proofs.insert(
            focusview_slideshow::path_key(&entry.path),
            crate::library_jobs::Captured::from_entry(entry),
        );
        Ok(())
    }
    pub fn toggle_entry(
        &mut self,
        rank: usize,
        entry: &focusview_library::Entry,
    ) -> Result<(), String> {
        self.focus(&entry.path);
        if self.contains(&entry.path) {
            self.toggle(rank, entry.path.clone())
        } else {
            self.include_entry(rank, entry)
        }
    }
    /// Focus moves independently of selection in the original Multiple mode.
    pub fn focus(&mut self, path: &std::path::Path) {
        self.anchor = Some(path.to_owned());
        self.range = None;
    }
    pub fn release_range(&mut self) {
        self.range = None;
    }
    /// Only the bounded visible page participates in one Shift gesture. Keep
    /// prior selections (including other pages); shrinking removes only items
    /// added by this gesture. No filesystem or whole-catalog query is needed.
    pub fn shift_range(&mut self, view: &View, from: usize, to: usize) -> Result<(), String> {
        if from >= view.entries.len()
            || to >= view.entries.len()
            || view.entries.len() > focusview_library::PAGE_SIZE
            || view
                .offset
                .checked_add(view.entries.len())
                .is_none_or(|end| end > focusview_slideshow::MAX_ITEMS)
        {
            return Err("The selected range is outside the current result page.".into());
        }
        let same_page = self.range.as_ref().is_some_and(|r| {
            r.offset == view.offset && r.paths.iter().eq(view.entries.iter().map(|e| &e.path))
        });
        if !same_page {
            let anchor = self
                .anchor
                .as_ref()
                .and_then(|p| {
                    view.entries.iter().position(|e| {
                        focusview_slideshow::path_key(&e.path) == focusview_slideshow::path_key(p)
                    })
                })
                .unwrap_or(from);
            self.range = Some(Range {
                offset: view.offset,
                paths: view.entries.iter().map(|e| e.path.clone()).collect(),
                base: view
                    .entries
                    .iter()
                    .map(|e| self.contains(&e.path))
                    .collect(),
                anchor,
            });
        }
        let r = self.range.as_ref().expect("range initialized above");
        let (start, end) = (r.anchor.min(to), r.anchor.max(to));
        let base = r.base.clone();
        for (i, entry) in view.entries.iter().enumerate() {
            if base[i] || (start..=end).contains(&i) {
                self.include_entry(view.offset.saturating_add(i), entry)?;
            } else {
                let key = focusview_slideshow::path_key(&entry.path);
                if let Some(rank) = self.keys.remove(&key) {
                    self.paths.remove(&rank);
                }
                self.proofs.remove(&key);
            }
        }
        Ok(())
    }
    pub fn file_snapshot(&self) -> Result<Vec<crate::library_jobs::Captured>, String> {
        self.paths
            .values()
            .map(|path| {
                self.proofs
                    .get(&focusview_slideshow::path_key(path))
                    .cloned()
                    .ok_or_else(|| {
                        "Refresh and reselect the library items before a file job.".into()
                    })
            })
            .collect()
    }
    pub fn snapshot(&self) -> Vec<PathBuf> {
        self.paths.values().cloned().collect()
    }
    pub fn len(&self) -> usize {
        self.paths.len()
    }
    pub fn first(&self) -> Option<&std::path::Path> {
        self.paths.first_key_value().map(|(_, path)| path.as_path())
    }
}
impl LibraryPanel {
    pub(super) fn slide_controls(&mut self, ui: &mut Ui) -> Option<Intent> {
        let mut intent = None;
        ui.add_enabled_ui(self.query_at.is_none(), |ui| {
            control_group(ui, |ui| {
                if ui.button("SELECT PAGE").clicked()
                    && let Some(view) = &self.view
                    && let Err(error) = self.slide_selection.page(view)
                {
                    self.status = error;
                }
                if ui.button("CLEAR SELECTION").clicked() {
                    self.slide_selection.clear();
                }
                if ui
                    .add_enabled(
                        self.slide_selection.len() >= 2,
                        egui::Button::new(format!(
                            "SLIDESHOW SELECTED ({})",
                            self.slide_selection.len()
                        )),
                    )
                    .clicked()
                {
                    intent = Some(Intent::Slideshow(self.slide_selection.snapshot()));
                }
            });
        });
        ui.small("Click or press Space to toggle an item. Shift+click or Shift+arrow selects a range; arrows move focus. Selected actions and slideshow share query order across pages. Filters or catalog changes clear the selection.");
        intent
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_file_proofs_are_query_ordered_frozen_and_required() {
        let root = std::env::temp_dir().join("selection-proof-no-io");
        let entry = |name: &str, bytes| focusview_library::Entry {
            path: root.join(name),
            root: root.clone(),
            bytes,
            modified_ms: 1234567,
            modified_subsec_ns: 567890123,
            created_ms: 0,
            metadata: Default::default(),
            identity: None,
            rating: 0,
            tags: Vec::new(),
            kind: focusview_library::MediaKind::Photo,
        };
        let mut selection = Selection::default();
        selection.observe(9);
        let mut first = entry("first.png", 73);
        let second = entry("second.png", 29);
        selection.toggle_entry(501, &second).unwrap();
        selection.toggle_entry(0, &first).unwrap();
        let captured = selection.file_snapshot().unwrap();
        assert_eq!(
            captured,
            [
                crate::library_jobs::Captured::from_entry(&first),
                crate::library_jobs::Captured::from_entry(&second),
            ]
        );
        first.bytes += 1;
        assert_ne!(
            captured[0],
            crate::library_jobs::Captured::from_entry(&first)
        );
        selection.toggle_entry(0, &first).unwrap();
        assert_eq!(selection.file_snapshot().unwrap(), [captured[1].clone()]);
        selection.include(0, first.path.clone()).unwrap();
        assert!(selection.file_snapshot().is_err());
        assert!(selection.observe(10));
        assert!(selection.file_snapshot().unwrap().is_empty());
        assert_eq!(captured.len(), 2);
    }
    #[test]
    fn selection_keeps_query_order_across_pages_and_snapshot_is_frozen() {
        let mut state = Selection::default();
        state.observe(7);
        let root = std::env::temp_dir();
        let a = root.join("a.png");
        let b = root.join("b.png");
        let c = root.join("c.png");
        state.toggle(501, c.clone()).unwrap();
        state.toggle(4, b.clone()).unwrap();
        state.toggle(0, a.clone()).unwrap();
        let captured = state.snapshot();
        assert_eq!(captured, [a.clone(), b.clone(), c.clone()]);
        state.toggle(4, b).unwrap();
        assert_eq!(state.snapshot(), [a, c]);
        assert_eq!(captured.len(), 3);
        assert!(!state.observe(7));
        assert!(state.observe(8));
        assert_eq!(state.len(), 0);
    }
    #[test]
    fn duplicate_paths_are_one_item_and_invalid_rank_does_not_mutate_selection() {
        let mut state = Selection::default();
        let p = std::env::temp_dir().join("slide.png");
        state.include(0, p.clone()).unwrap();
        state.include(500, p.clone()).unwrap();
        assert_eq!(state.len(), 1);
        assert!(state.contains(&p));
        let before = state.snapshot();
        assert!(state.include(focusview_slideshow::MAX_ITEMS, p).is_err());
        assert_eq!(state.snapshot(), before);
    }
}
