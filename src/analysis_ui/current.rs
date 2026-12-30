//! Immutable loaded-image ownership and worker-side source validation.
//! Dropping a prior presented surface must release these CPU pixels.
use crate::decoder::{DecodedFrame, SourceStamp};
use focusview_analysis::{Bitmap, Identity};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub fn available<'a>(
    loading: bool,
    presented: &Path,
    selected: Option<&Path>,
    bitmap: Option<&'a Arc<dyn Bitmap>>,
) -> Option<&'a Arc<dyn Bitmap>> {
    (!loading && selected.is_some_and(|p| crate::live_folder::same_path(p, presented)))
        .then_some(bitmap)
        .flatten()
}

enum Pixels {
    Preview(Arc<DecodedFrame>),
    Refined { size: [u32; 2], rgba: Vec<u8> },
}
struct Captured {
    path: PathBuf,
    stamp: SourceStamp,
    pixels: Pixels,
}
pub fn preview(path: &Path, frame: &Arc<DecodedFrame>) -> Arc<dyn Bitmap> {
    Arc::new(Captured {
        path: path.to_owned(),
        stamp: frame.stamp,
        pixels: Pixels::Preview(frame.clone()),
    })
}
pub fn refined(path: &Path, stamp: SourceStamp, size: [u32; 2], rgba: Vec<u8>) -> Arc<dyn Bitmap> {
    Arc::new(Captured {
        path: path.to_owned(),
        stamp,
        pixels: Pixels::Refined { size, rgba },
    })
}
impl Bitmap for Captured {
    fn dimensions(&self) -> [u32; 2] {
        match &self.pixels {
            Pixels::Preview(f) => [f.width as u32, f.height as u32],
            Pixels::Refined { size, .. } => *size,
        }
    }
    fn rgba(&self) -> &[u8] {
        match &self.pixels {
            Pixels::Preview(f) => &f.rgba,
            Pixels::Refined { rgba, .. } => rgba,
        }
    }
    fn is_current(&self, source: &Identity) -> bool {
        std::fs::canonicalize(&self.path).is_ok_and(|p| p == Path::new(&source.path))
            && SourceStamp::read(&self.path).is_ok_and(|s| s == self.stamp)
    }
}

/// Creating this wrapper borrows the existing frame. Pixel work occurs only
/// when the analysis worker prepares an explicit current-image request.
pub fn presented(
    base: Arc<dyn Bitmap>,
    orientation: focusview_edit::Orientation,
    epoch: Arc<AtomicU64>,
) -> Arc<dyn Bitmap> {
    let generation = epoch.load(Ordering::Acquire);
    Arc::new(Presentation {
        base,
        orientation,
        epoch,
        generation,
    })
}
struct Presentation {
    base: Arc<dyn Bitmap>,
    orientation: focusview_edit::Orientation,
    epoch: Arc<AtomicU64>,
    generation: u64,
}
struct PreparedPresentation {
    guard: Presentation,
    pixels: image::RgbaImage,
}
impl Bitmap for Presentation {
    fn dimensions(&self) -> [u32; 2] {
        self.base.dimensions()
    }
    fn rgba(&self) -> &[u8] {
        self.base.rgba()
    }
    fn is_current(&self, source: &Identity) -> bool {
        self.epoch.load(Ordering::Acquire) == self.generation && self.base.is_current(source)
    }
    fn prepare(&self, cancel: &AtomicBool) -> focusview_analysis::Result<Option<Box<dyn Bitmap>>> {
        if cancel.load(Ordering::Acquire) {
            return Err("Loaded OCR preparation cancelled".into());
        }
        if self.orientation.is_identity() {
            return Ok(None);
        }
        let pixels =
            self.orientation
                .copy_rgba(self.base.rgba(), self.base.dimensions(), || {
                    cancel.load(Ordering::Acquire)
                        || self.epoch.load(Ordering::Acquire) != self.generation
                })?;
        Ok(Some(Box::new(PreparedPresentation {
            guard: Presentation {
                base: self.base.clone(),
                orientation: self.orientation,
                epoch: self.epoch.clone(),
                generation: self.generation,
            },
            pixels,
        })))
    }
}
impl Bitmap for PreparedPresentation {
    fn dimensions(&self) -> [u32; 2] {
        [self.pixels.width(), self.pixels.height()]
    }
    fn rgba(&self) -> &[u8] {
        self.pixels.as_raw()
    }
    fn is_current(&self, source: &Identity) -> bool {
        self.guard.is_current(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, File, FileTimes},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    #[test]
    fn captured_preview_borrows_pixels_binds_source_and_rejects_changed_stamp() {
        let root = std::env::temp_dir().join(format!(
            "fv-current-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.png");
        let other = root.join("other.png");
        fs::write(&path, b"authored bytes").unwrap();
        fs::copy(&path, &other).unwrap();
        let stamp = SourceStamp::read(&path).unwrap();
        let id = Identity::capture(&path).unwrap();
        let frame = Arc::new(DecodedFrame {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 17],
            original_width: 2,
            original_height: 1,
            file_bytes: id.bytes,
            stamp,
            backend: crate::decoder::DecodeBackend::Portable,
            description: String::new(),
            editor_safe: true,
        });
        let weak = Arc::downgrade(&frame);
        let captured = preview(&path, &frame);
        assert_eq!(
            captured.rgba().as_ptr(),
            frame.rgba.as_ptr(),
            "capturing must not copy pixels on UI thread"
        );
        assert!(captured.is_current(&id));
        assert!(!captured.is_current(&Identity::capture(&other).unwrap()));
        let epoch = Arc::new(AtomicU64::new(1));
        for turns in 0..4 {
            for flip in [false, true] {
                let orientation = focusview_edit::Orientation::from_parts(turns, flip);
                let view = presented(captured.clone(), orientation, epoch.clone());
                assert_eq!(
                    view.rgba().as_ptr(),
                    frame.rgba.as_ptr(),
                    "UI capture must retain borrowed pixels"
                );
                let prepared = view.prepare(&AtomicBool::new(false)).unwrap();
                if orientation.is_identity() {
                    assert!(prepared.is_none());
                } else {
                    let prepared = prepared.unwrap();
                    assert_eq!(prepared.dimensions(), orientation.dimensions([2, 1]));
                    assert_eq!(
                        prepared.rgba(),
                        orientation
                            .copy_rgba(&frame.rgba, [2, 1], || false)
                            .unwrap()
                            .as_raw()
                    );
                    assert!(prepared.is_current(&id));
                    epoch.fetch_add(1, Ordering::AcqRel);
                    assert!(!prepared.is_current(&id));
                    assert!(!view.is_current(&id));
                }
                assert!(view.prepare(&AtomicBool::new(true)).is_err());
            }
        }
        assert!(available(false, &path, Some(&path), Some(&captured)).is_some());
        assert!(available(true, &path, Some(&path), Some(&captured)).is_none());
        assert!(available(false, &path, Some(&other), Some(&captured)).is_none());
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(5)))
            .unwrap();
        assert!(!captured.is_current(&Identity::capture(&path).unwrap()));
        drop(frame);
        assert!(weak.upgrade().is_some());
        drop(captured);
        assert!(weak.upgrade().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
