use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows_future::{AsyncStatus, IAsyncAction};
include!("info_png_fixture.rs");

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-full-info-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("owned.png"), PNG).unwrap();
        Self(root)
    }
    fn path(&self) -> PathBuf {
        self.0.join("owned.png")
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
                .to_string_lossy()
                .starts_with("focusview-full-info-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
fn action(operation: IAsyncAction) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut cancelled = false;
    while operation.Status().unwrap() == AsyncStatus::Started {
        if !cancelled && Instant::now() + Duration::from_secs(10) >= deadline {
            operation.Cancel().unwrap();
            cancelled = true;
        }
        assert!(
            Instant::now() < deadline,
            "owned fixture metadata writer did not drain; fixture retained"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let result = operation.GetResults();
    let _ = operation.Close();
    result.unwrap();
    assert!(
        !cancelled,
        "owned fixture metadata writer exceeded its timeout"
    );
}

#[test]
fn full_info_reads_untruncated_native_fields_and_preserves_exact_source_bytes_and_times() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let cancel = AtomicBool::new(false);
    let title = std::iter::repeat_n("Owned বাংলা metadata title", 30)
        .collect::<Vec<_>>()
        .join(" ");
    let before_save_identity =
        focusview_file_identity::capture(&path, &fs::metadata(&path).unwrap()).unwrap();
    {
        let _apartment = native::Apartment::enter().unwrap();
        let identity =
            focusview_file_identity::capture(&path, &fs::metadata(&path).unwrap()).unwrap();
        let file = native::open(&path, identity, &cancel).unwrap();
        let image = native::wait(
            file.Properties()
                .unwrap()
                .GetImagePropertiesAsync()
                .unwrap(),
            &cancel,
        )
        .unwrap();
        image.SetTitle(&HSTRING::from(&title)).unwrap();
        image
            .SetCameraManufacturer(&HSTRING::from("Owned বাংলা maker"))
            .unwrap();
        image.SetCameraModel(&HSTRING::from("Owned model")).unwrap();
        image
            .SetDateTaken(windows::Foundation::DateTime {
                UniversalTime: 132_223_104_000_000_000,
            })
            .unwrap();
        let keywords = image.Keywords().unwrap();
        keywords.Clear().unwrap();
        keywords.Append(&HSTRING::from("keyword-one")).unwrap();
        keywords.Append(&HSTRING::from("বাংলা")).unwrap();
        action(image.SavePropertiesAsyncOverloadDefault().unwrap());
    }
    let bytes = fs::read(&path).unwrap();
    let after_save_identity =
        focusview_file_identity::capture(&path, &fs::metadata(&path).unwrap()).unwrap();
    println!(
        "OWNED_NATIVE_METADATA_SAVE_REPLACED_OBJECT={}",
        before_save_identity.proves_different_file(after_save_identity)
    );
    let metadata = fs::metadata(&path).unwrap();
    let result = read(&path, &cancel, ".").unwrap();
    assert_eq!((result.width, result.height), (2, 1));
    assert_eq!(result.title.as_ref().unwrap(), &title);
    assert!(result.title.as_ref().unwrap().len() > 256);
    assert_eq!(result.keywords.as_ref().unwrap(), &["keyword-one", "বাংলা"]);
    assert_eq!(
        result.camera_manufacturer.as_ref().unwrap(),
        "Owned বাংলা maker"
    );
    assert_eq!(result.camera_model.as_ref().unwrap(), "Owned model");
    assert_eq!(result.date_taken_ticks, 132_223_104_000_000_000);
    assert!(result.source.still_matches(&cancel).unwrap());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        metadata.modified().unwrap()
    );
    assert_eq!(
        fs::metadata(&path).unwrap().created().unwrap(),
        metadata.created().unwrap()
    );
    let catalog =
        focusview_metadata::PhotoReader::read(&crate::NativeMetadata, &path, &cancel).unwrap();
    assert!(catalog.description.len() <= 256 && catalog.valid());
}

#[test]
fn source_proof_refuses_changed_bytes_with_restored_time_and_same_bytes_in_a_replaced_object() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let cancel = AtomicBool::new(false);
    let proof = read(&path, &cancel, ".").unwrap().source;
    let metadata = fs::metadata(&path).unwrap();
    let original = fs::read(&path).unwrap();
    let mut changed = original.clone();
    changed[40] ^= 1;
    fs::write(&path, &changed).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    assert!(
        !proof.still_matches(&cancel).unwrap(),
        "a restored timestamp cannot conceal changed bytes"
    );
    fs::rename(&path, fixture.0.join("retained-old.png")).unwrap();
    fs::write(&path, &original).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    assert!(
        !proof.still_matches(&cancel).unwrap(),
        "a replacement object cannot inherit the captured target"
    );
}

#[test]
fn read_side_source_guard_allows_rename_but_refuses_to_publish_a_replacement_snapshot() {
    let fixture = Fixture::new();
    let path = fixture.path();
    let cancel = AtomicBool::new(false);
    let mut guard = source::Guard::open(&path, &cancel).unwrap();
    let moved = fixture.0.join("retained-renamed.png");
    fs::rename(&path, &moved).unwrap();
    fs::write(&path, PNG).unwrap();
    assert!(
        guard.finish(&cancel).is_err(),
        "the old reader cannot publish against the replacement path"
    );
    assert_eq!(fs::read(&moved).unwrap(), PNG);
    assert_eq!(fs::read(&path).unwrap(), PNG);
}

#[test]
fn pre_cancelled_full_info_never_opens_the_missing_source() {
    let error = read(
        Path::new(r"C:\missing-full-info-must-not-be-opened.png"),
        &AtomicBool::new(true),
        ".",
    )
    .unwrap_err();
    assert!(error.contains("cancelled"));
}
