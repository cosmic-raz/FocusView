//! Frozen user intent; navigation cannot silently replace a reference/selection.
use focusview_analysis::Command;
use std::path::PathBuf;
#[derive(Clone)]
pub(super) enum Action {
    Ocr,
    Similar(PathBuf),
}
impl Action {
    pub(super) fn limit(&self) -> usize {
        match self {
            Self::Ocr => 1000,
            Self::Similar(_) => 2000,
        }
    }
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Ocr => "INDEX LOCALLY",
            Self::Similar(_) => "COMPARE LOCALLY",
        }
    }
    pub(super) fn prompt(&self, count: usize) -> String {
        match self {
            Self::Ocr => format!(
                "Run Windows OCR on {count} selected images? Results stay in the local cache."
            ),
            Self::Similar(path) => format!(
                "Compare {count} selected images with {} locally? Unsupported images are skipped. Distance 0 matches at 8×8 resolution; it does not prove an exact duplicate.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
        }
    }
    pub(super) fn command(self, paths: Vec<PathBuf>) -> Command {
        match self {
            Self::Ocr => Command::Recognize(paths),
            Self::Similar(source) => Command::Similar {
                source,
                candidates: paths,
            },
        }
    }
}
pub(super) struct Proposal {
    pub(super) action: Action,
    pub(super) paths: Vec<PathBuf>,
}
