//! Worker-only adapter: paths/configuration in, verified lazy CLIP calls out.
use focusview_analysis::Identity;
use focusview_semantic_index::{Backend, Result};
use std::{path::PathBuf, sync::atomic::AtomicBool};
pub struct ClipBackend {
    encoder: focusview_clip::Encoder,
    revision: String,
    verified: bool,
}
impl ClipBackend {
    pub fn new(models: PathBuf, runtime: PathBuf) -> Self {
        Self {
            encoder: focusview_clip::Encoder::new(models, runtime),
            revision: format!(
                "clip-{}-ort1.24.4-cpu-rust-input{}",
                focusview_models::CLIP_REVISION,
                focusview_clip::IMAGE_PREPROCESSING_REVISION
            ),
            verified: false,
        }
    }
}
impl Backend for ClipBackend {
    fn revision(&self) -> &str {
        &self.revision
    }
    fn verify(&mut self, cancel: &AtomicBool) -> Result<()> {
        if !self.verified {
            self.encoder.verify(cancel)?;
            self.verified = true;
        }
        Ok(())
    }
    fn image(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<[f32; 512]> {
        self.encoder.encode_image(source, cancel)
    }
    fn text(&mut self, query: &str, cancel: &AtomicBool) -> Result<[f32; 512]> {
        self.encoder.encode_text(query, cancel)
    }
    fn unload(&mut self) {
        self.encoder.unload();
        self.verified = false;
    }
}
