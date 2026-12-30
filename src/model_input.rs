//! Captured input shared by optional image-tool presentation adapters.
use focusview_edit::InputEdits;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct ModelInput {
    pub path: PathBuf,
    pub edits: Option<InputEdits>,
}
impl ModelInput {
    pub fn original(path: PathBuf) -> Self {
        Self { path, edits: None }
    }
}
