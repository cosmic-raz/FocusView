use super::*;
use image::{ImageBuffer, ImageEncoder, Rgba, RgbaImage};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-metadata-integrity-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-metadata-integrity-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn native_integrity_detects_changed_hidden_colors_alpha_and_sixteen_bit_low_samples() {
    let f = Fixture::new();
    let cancel = AtomicBool::new(false);
    let first = f.0.join("first.png");
    let second = f.0.join("second.png");
    let base = RgbaImage::from_pixel(3, 2, Rgba([37, 83, 129, 0]));
    base.save(&first).unwrap();
    base.save(&second).unwrap();
    let original = capture(&first, &cancel).unwrap();
    assert_eq!(original, capture(&second, &cancel).unwrap());
    for value in [Rgba([38, 83, 129, 0]), Rgba([37, 83, 129, 1])] {
        let mut changed = base.clone();
        changed.put_pixel(0, 0, value);
        changed.save(&second).unwrap();
        assert_ne!(
            original.pixels_sha256,
            capture(&second, &cancel).unwrap().pixels_sha256
        );
    }
    let mut source: ImageBuffer<Rgba<u16>, Vec<u16>> =
        ImageBuffer::from_pixel(3, 2, Rgba([12345, 23456, 34567, 45678]));
    source.save(&first).unwrap();
    let original = capture(&first, &cancel).unwrap();
    source.put_pixel(0, 0, Rgba([12346, 23456, 34567, 45678]));
    source.save(&second).unwrap();
    assert_eq!(original.stored_color, ColorType::Rgba16);
    assert_ne!(
        original.pixels_sha256,
        capture(&second, &cancel).unwrap().pixels_sha256
    );
}
#[test]
fn native_integrity_keeps_exact_profile_bytes_and_checks_cancellation_before_open() {
    let f = Fixture::new();
    let path = f.0.join("profile.png");
    let mut encoder = image::codecs::png::PngEncoder::new(fs::File::create(&path).unwrap());
    let profile = b"owned opaque profile fixture bytes".to_vec();
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder
        .write_image(&[12, 34, 56, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let result = capture(&path, &AtomicBool::new(false)).unwrap();
    assert_eq!(result.icc_sha256, Some(Sha256::digest(&profile).into()));
    assert!(
        capture(
            Path::new(r"C:\missing-metadata-integrity.png"),
            &AtomicBool::new(true)
        )
        .unwrap_err()
        .contains("cancelled")
    );
    assert!(pixel_bytes([u32::MAX, u32::MAX]).is_err());
    assert!(pixel_bytes([0, 1]).is_err());
    assert_eq!(pixel_bytes([8192, 4096]).unwrap(), MAX_PIXELS_BYTES);
}

#[test]
fn integrity_keeps_all_eight_orientation_tags_separate_from_stored_pixel_axes() {
    let f = Fixture::new();
    let path = f.0.join("oriented.png");
    let pixels = RgbaImage::from_fn(3, 2, |x, y| Rgba([x as u8 * 61, y as u8 * 79, 17, 255]));
    let mut first = None;
    for orientation in 1u8..=8 {
        let mut exif = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        exif.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
        let mut encoder = image::codecs::png::PngEncoder::new(fs::File::create(&path).unwrap());
        encoder.set_exif_metadata(exif).unwrap();
        encoder
            .write_image(pixels.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        let captured = capture(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(captured.orientation, orientation);
        assert_eq!(captured.size, [3, 2]);
        if let Some(first) = first {
            assert_eq!(captured.pixels_sha256, first);
        } else {
            first = Some(captured.pixels_sha256);
        }
    }
}
