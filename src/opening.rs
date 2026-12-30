//! M2-C open-transaction contract for preview-first image loading.
//!
//! Folder indexing and the selected image decode are independently scheduled.
//! A token binds both completions to one user open action; neither can replace
//! the pixels of a newer open action.

use crate::model::Pane;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct PreviewFirst {
    pub folder_generation: u64,
    pub decode_generation: u64,
    pub requested_path: PathBuf,
    pub preview_finished: bool,
    pub preview_success: bool,
    pub scan_finished: bool,
    pub deferred_arrow: Option<isize>,
}

impl PreviewFirst {
    pub fn new(folder_generation: u64, decode_generation: u64, requested_path: PathBuf) -> Self {
        Self {
            folder_generation,
            decode_generation,
            requested_path,
            preview_finished: false,
            preview_success: false,
            scan_finished: false,
            deferred_arrow: None,
        }
    }

    pub fn accepts(
        &self,
        current_folder_generation: u64,
        pane: Pane,
        generation: u64,
        path: &Path,
    ) -> bool {
        self.folder_generation == current_folder_generation
            && pane == Pane::Primary
            && self.decode_generation == generation
            && self.requested_path.as_path() == path
            && !self.preview_finished
    }

    pub fn record_preview(&mut self, succeeded: bool) {
        self.preview_finished = true;
        self.preview_success = succeeded;
    }

    pub fn record_scan(&mut self) {
        self.scan_finished = true;
    }

    pub fn complete(&self) -> bool {
        self.preview_finished && self.scan_finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_image_can_complete_before_folder() {
        let path = PathBuf::from("C:/fixtures/image8.png");
        let mut opening = PreviewFirst::new(5, 19, path.clone());
        assert!(opening.accepts(5, Pane::Primary, 19, &path));
        opening.record_preview(true);
        assert!(opening.preview_success);
        assert!(!opening.complete());
        opening.record_scan();
        assert!(opening.complete());
    }

    #[test]
    fn folder_can_finish_before_image() {
        let path = PathBuf::from("image10.png");
        let mut opening = PreviewFirst::new(8, 23, path.clone());
        opening.record_scan();
        assert!(!opening.complete());
        assert!(opening.accepts(8, Pane::Primary, 23, &path));
        opening.record_preview(true);
        assert!(opening.complete());
    }

    #[test]
    fn old_folder_or_wrong_pane_or_path_cannot_commit() {
        let path = PathBuf::from("image1.png");
        let opening = PreviewFirst::new(4, 9, path.clone());
        assert!(!opening.accepts(5, Pane::Primary, 9, &path));
        assert!(!opening.accepts(4, Pane::Compare, 9, &path));
        assert!(!opening.accepts(4, Pane::Primary, 10, &path));
        assert!(!opening.accepts(4, Pane::Primary, 9, Path::new("other.png")));
        assert!(opening.accepts(4, Pane::Primary, 9, &path));
    }

    #[test]
    fn duplicate_decode_completion_is_rejected() {
        let path = PathBuf::from("image4.png");
        let mut opening = PreviewFirst::new(5, 11, path.clone());
        opening.record_preview(false);
        assert!(!opening.accepts(5, Pane::Primary, 11, &path));
        opening.record_scan();
        assert!(opening.complete());
        assert!(!opening.preview_success);
    }
}
