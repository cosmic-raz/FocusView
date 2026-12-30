//! Worker-local adapter composition. Neither implementation depends on the GUI.
use focusview_analysis::{Backend, Identity, Result};
use std::sync::atomic::AtomicBool;
#[derive(Default)]
pub(super) struct Local {
    ocr: focusview_ocr_windows::NativeOcr,
}
impl Backend for Local {
    fn recognize_bitmap(
        &mut self,
        source: &Identity,
        bitmap: &dyn focusview_analysis::Bitmap,
        cancel: &AtomicBool,
    ) -> Result<String> {
        self.ocr.recognize_bitmap(source, bitmap, cancel)
    }
    fn recognize(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<String> {
        self.ocr.recognize(source, cancel)
    }
    fn hash_revision(&self) -> Option<u32> {
        Some(focusview_similarity::PREPROCESSING_REVISION)
    }
    fn average_hash(&mut self, source: &Identity, cancel: &AtomicBool) -> Result<u64> {
        focusview_similarity::hash_file(source, cancel)
    }
}
