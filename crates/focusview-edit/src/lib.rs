//! Shared editing contract. No GUI, filesystem, workers, codecs or inference.
#![forbid(unsafe_code)]
pub mod edit_model;
pub mod edit_pixels;
pub mod markup_erase;
mod orientation;
pub use edit_model::Recipe;
pub use orientation::Orientation;

/// Editor snapshots always require their original bytes. A viewer-only input
/// can carry only a fixed D4 orientation, never an unanchored edit recipe.
/// Consumers retain their own read-only source proof through generation/export.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEdits {
    Snapshot {
        recipe: Recipe,
        source_sha256: [u8; 32],
        orientation: Orientation,
    },
    ViewerOrientation(Orientation),
}
impl InputEdits {
    pub fn source_sha256(&self) -> Option<&[u8; 32]> {
        match self {
            Self::Snapshot { source_sha256, .. } => Some(source_sha256),
            Self::ViewerOrientation(_) => None,
        }
    }
    /// Apply the durable base before the user's recipe. This preserves all 64
    /// user geometry slots and the recipe's oriented crop/markup coordinates.
    pub fn render_owned(
        &self,
        pixels: image::RgbaImage,
        cancelled: impl Fn() -> bool,
    ) -> Result<image::RgbaImage, String> {
        match self {
            Self::Snapshot {
                recipe,
                orientation,
                ..
            } => {
                edit_model::check_size([pixels.width(), pixels.height()])?;
                let pixels = orientation.apply_owned(pixels, &cancelled)?;
                edit_pixels::render(&pixels, recipe, None, cancelled)
            }
            Self::ViewerOrientation(orientation) => orientation.apply_owned(pixels, cancelled),
        }
    }
}
