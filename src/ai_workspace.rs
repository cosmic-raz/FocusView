//! AI Workspace stage state: File | Folder (contact sheet + multi-select).
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StageMode {
    #[default]
    File,
    Folder,
}

impl StageMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Folder => "Folder",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderFilter {
    #[default]
    All,
    Images,
    Video,
    Audio,
    Favorites,
}

impl FolderFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Images => "Images",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Favorites => "★ Favorites",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TileSize {
    pub fn px(self) -> f32 {
        match self {
            Self::Small => 128.,
            Self::Medium => 172.,
            Self::Large => 236.,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotateTool {
    Brush,
    Box,
    Arrow,
}

#[derive(Default)]
pub struct WorkspaceState {
    pub mode: StageMode,
    pub folder_filter: FolderFilter,
    pub tile_size: TileSize,
    pub folder_selected: Vec<PathBuf>,
    pub folder_anchor: Option<usize>,
    pub last_rename_undo: Option<(PathBuf, Vec<(PathBuf, PathBuf)>)>,
    pub annotate_tool: Option<AnnotateTool>,
    pub annotation_path: Option<PathBuf>,
    pub annotations: Vec<focusview_agent::media::Annotation>,
    pub draft_annotation: Option<focusview_agent::media::Annotation>,
}

impl WorkspaceState {
    pub fn effective_mode(&self, agent_visible: bool) -> StageMode {
        if agent_visible {
            self.mode
        } else {
            StageMode::File
        }
    }

    pub fn uses_thumbnails(&self, agent_visible: bool) -> bool {
        agent_visible && self.mode != StageMode::File
    }

    pub fn is_folder_selected(&self, path: &Path) -> bool {
        self.folder_selected
            .iter()
            .any(|p| crate::live_folder::same_path(p, path))
    }

    pub fn select_single_folder(&mut self, path: &Path, index: usize) {
        self.folder_selected.clear();
        self.folder_selected.push(path.to_path_buf());
        self.folder_anchor = Some(index);
    }

    pub fn toggle_folder_select(&mut self, path: &Path, index: usize) {
        if let Some(pos) = self
            .folder_selected
            .iter()
            .position(|p| crate::live_folder::same_path(p, path))
        {
            self.folder_selected.remove(pos);
        } else {
            self.folder_selected.push(path.to_path_buf());
        }
        self.folder_anchor = Some(index);
    }

    pub fn select_range_folder(&mut self, visible: &[PathBuf], target_idx: usize) {
        if visible.is_empty() || target_idx >= visible.len() {
            return;
        }
        let anchor = self
            .folder_anchor
            .unwrap_or(target_idx)
            .min(visible.len() - 1);
        let (lo, hi) = if anchor <= target_idx {
            (anchor, target_idx)
        } else {
            (target_idx, anchor)
        };
        for path in &visible[lo..=hi] {
            if !self.is_folder_selected(path) {
                self.folder_selected.push(path.clone());
            }
        }
    }

    pub fn clear_folder_selection(&mut self) {
        self.folder_selected.clear();
        self.folder_anchor = None;
    }

    pub fn prune_folder_selection(&mut self, files: &[PathBuf]) {
        self.folder_selected
            .retain(|sel| files.iter().any(|f| crate::live_folder::same_path(f, sel)));
    }

    pub fn sync_annotation_target(&mut self, path: Option<&Path>) {
        let same = match (self.annotation_path.as_deref(), path) {
            (Some(a), Some(b)) => crate::live_folder::same_path(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.annotation_path = path.map(Path::to_path_buf);
            self.annotations.clear();
            self.draft_annotation = None;
        }
    }

    pub fn clear_annotations(&mut self) {
        self.annotations.clear();
        self.draft_annotation = None;
    }

    pub fn undo_annotation(&mut self) {
        self.draft_annotation = None;
        self.annotations.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_mode_always_reverts_to_file_when_agent_closed() {
        let mut ws = WorkspaceState::default();
        ws.mode = StageMode::Folder;
        assert_eq!(ws.effective_mode(true), StageMode::Folder);
        assert_eq!(ws.effective_mode(false), StageMode::File);
        assert!(ws.uses_thumbnails(true));
        assert!(!ws.uses_thumbnails(false));
    }

    #[test]
    fn folder_multi_select_supports_toggle_and_range() {
        let mut ws = WorkspaceState::default();
        let files = vec![
            PathBuf::from("a.png"),
            PathBuf::from("b.png"),
            PathBuf::from("c.png"),
            PathBuf::from("d.png"),
        ];
        ws.select_single_folder(&files[1], 1);
        assert_eq!(ws.folder_selected, vec![files[1].clone()]);
        ws.select_range_folder(&files, 3);
        assert_eq!(
            ws.folder_selected,
            vec![files[1].clone(), files[2].clone(), files[3].clone()]
        );
        ws.toggle_folder_select(&files[2], 2);
        assert_eq!(ws.folder_selected, vec![files[1].clone(), files[3].clone()]);
    }
}
