//! Cross-package native writes versus independent full-sample/profile facts.
use focusview_metadata_windows::{
    info,
    staged::{self, WriteValue},
};
use focusview_raster::metadata_integrity;
use image::{ImageEncoder, RgbImage, Rgba, RgbaImage};
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-native-metadata-cross-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn assert_no_leaked_stages(&self) {
        let leaked = fs::read_dir(&self.0)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".focusview-metadata-stage-")
            });
        assert!(
            !leaked,
            "failed prepare() leaked a metadata stage directory"
        );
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
                .starts_with("focusview-native-metadata-cross-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
fn author(f: &Fixture) -> Vec<PathBuf> {
    let pixels = RgbaImage::from_fn(7, 5, |x, y| {
        Rgba([
            x as u8 * 31,
            y as u8 * 43,
            (x + y) as u8 * 11,
            if x == 0 { 0 } else { 173 },
        ])
    });
    let rgb = RgbImage::from_fn(7, 5, |x, y| {
        image::Rgb([x as u8 * 31, y as u8 * 43, (x + y) as u8 * 11])
    });
    let profile = moxcms::ColorProfile::new_srgb().encode().unwrap();
    let png = f.0.join("owned.png");
    let mut encoder = image::codecs::png::PngEncoder::new(fs::File::create(&png).unwrap());
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder
        .write_image(pixels.as_raw(), 7, 5, image::ExtendedColorType::Rgba8)
        .unwrap();
    let jpeg = f.0.join("owned.jpg");
    let mut encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(fs::File::create(&jpeg).unwrap(), 90);
    encoder.set_icc_profile(profile.clone()).unwrap();
    encoder
        .encode(rgb.as_raw(), 7, 5, image::ExtendedColorType::Rgb8)
        .unwrap();
    let tiff = f.0.join("owned.tif");
    let mut encoder = image::codecs::tiff::TiffEncoder::new(fs::File::create(&tiff).unwrap());
    encoder.set_icc_profile(profile).unwrap();
    encoder
        .write_image(pixels.as_raw(), 7, 5, image::ExtendedColorType::Rgba8)
        .unwrap();
    let bmp = f.0.join("owned.bmp");
    rgb.save(&bmp).unwrap();
    vec![png, jpeg, tiff, bmp]
}
#[test]
fn staged_native_metadata_writes_keep_full_samples_icc_and_orientation_across_authored_formats() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let mut saved = 0;
    let mut refused = 0;
    for path in author(&fixture) {
        let before = info::read(&path, &cancel, ".").unwrap();
        let integrity = metadata_integrity::capture(&path, &cancel).unwrap();
        let original = fs::read(&path).unwrap();
        for value in [
            WriteValue::Title("Owned metadata · বাংলা".into()),
            WriteValue::Keywords(vec!["first".into(), "বাংলা".into()]),
            WriteValue::CameraManufacturer("Owned maker".into()),
            WriteValue::CameraModel("Owned model".into()),
            WriteValue::DateTaken(132_223_104_000_000_000),
        ] {
            match staged::prepare(&before, &value, &cancel) {
                Ok(stage) => {
                    assert_ne!(path.extension().unwrap(), "bmp");
                    assert_eq!(
                        metadata_integrity::capture(stage.path(), &cancel).unwrap(),
                        integrity,
                        "{} {value:?}",
                        path.display()
                    );
                    assert!(stage.information().source.still_matches(&cancel).unwrap());
                    stage.discard(&cancel).unwrap();
                    saved += 1;
                }
                Err(error) => {
                    assert_eq!(path.extension().unwrap(), "bmp", "{error}");
                    assert!(error.contains("80070057"), "{error}");
                    fixture.assert_no_leaked_stages();
                    refused += 1;
                }
            }
            assert!(before.source.still_matches(&cancel).unwrap());
            assert_eq!(fs::read(&path).unwrap(), original);
        }
    }
    assert_eq!((saved, refused), (15, 5));
}

#[test]
fn staged_metadata_discard_waits_for_a_delete_sharing_reader() {
    let fixture = Fixture::new();
    let source = author(&fixture).remove(0);
    let cancel = AtomicBool::new(false);
    let before = info::read(&source, &cancel, ".").unwrap();
    let stage =
        staged::prepare(&before, &WriteValue::Title("Owned stage".into()), &cancel).unwrap();
    let directory = stage.path().parent().unwrap().to_owned();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .open(stage.path())
        .unwrap();

    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(75));
            drop(reader);
        });
        stage.discard(&cancel).unwrap();
    });

    assert!(!directory.exists());
    assert!(before.source.still_matches(&cancel).unwrap());
}
