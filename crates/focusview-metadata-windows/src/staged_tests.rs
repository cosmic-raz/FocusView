use super::*;
include!("info_png_fixture.rs");

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-staged-edit-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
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
fn remove_owned(root: &Path, prefix: &str) {
    let root = root.canonicalize().unwrap();
    assert_eq!(
        root.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(prefix)
    );
    fs::remove_dir_all(root).unwrap();
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            remove_owned(&self.0, "focusview-staged-edit-test-");
        }
    }
}
fn remove_stage(root: &Path, owner: &Fixture) {
    let root = root.canonicalize().unwrap();
    assert_eq!(
        root.parent(),
        Some(owner.0.canonicalize().unwrap().as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(".focusview-metadata-stage-")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn each_native_property_is_saved_only_to_a_new_stage_and_full_readback_preserves_the_original() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let before = info::read(&fixture.path(), &cancel, ".").unwrap();
    let original = fs::read(fixture.path()).unwrap();
    let original_metadata = fs::metadata(fixture.path()).unwrap();
    let long_title = std::iter::repeat_n("Owned বাংলা title", 40)
        .collect::<Vec<_>>()
        .join(" ");
    for value in [
        WriteValue::Title(long_title),
        WriteValue::Keywords(vec!["first".into(), "বাংলা".into()]),
        WriteValue::CameraManufacturer("Owned বাংলা maker".into()),
        WriteValue::CameraModel("Owned model".into()),
        WriteValue::DateTaken(132_223_104_000_000_000),
    ] {
        let staged = prepare(&before, &value, &cancel).unwrap();
        assert_ne!(staged.path(), fixture.path());
        assert_eq!(staged.original(), &before.source);
        assert_eq!(staged.information().created_ticks, before.created_ticks);
        assert!(staged.information().source.still_matches(&cancel).unwrap());
        staged.check_publication_layout(&cancel).unwrap();
        assert!(before.source.still_matches(&cancel).unwrap());
        assert_eq!(fs::read(fixture.path()).unwrap(), original);
        let metadata = fs::metadata(fixture.path()).unwrap();
        assert_eq!(
            metadata.created().unwrap(),
            original_metadata.created().unwrap()
        );
        assert_eq!(
            metadata.modified().unwrap(),
            original_metadata.modified().unwrap()
        );
        let root = staged.root().to_path_buf();
        staged.discard(&cancel).unwrap();
        assert!(!root.exists());
    }
}

#[test]
fn replacement_at_the_captured_path_cannot_become_a_metadata_edit_target() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let before = info::read(&fixture.path(), &cancel, ".").unwrap();
    fs::rename(fixture.path(), fixture.0.join("retained.png")).unwrap();
    fs::write(fixture.path(), PNG).unwrap();
    let error = prepare(&before, &WriteValue::Title("must not save".into()), &cancel).unwrap_err();
    assert!(error.contains("captured source changed"), "{error}");
    assert_eq!(fs::read(fixture.path()).unwrap(), PNG);
    assert_eq!(fs::read(fixture.0.join("retained.png")).unwrap(), PNG);
}

#[test]
fn cancellation_and_invalid_values_are_refused_before_staging_or_native_writes() {
    let fixture = Fixture::new();
    let before = info::read(&fixture.path(), &AtomicBool::new(false), ".").unwrap();
    fs::remove_file(fixture.path()).unwrap();
    assert!(
        prepare(
            &before,
            &WriteValue::Title("unused".into()),
            &AtomicBool::new(true)
        )
        .unwrap_err()
        .contains("cancelled")
    );
    for value in [
        WriteValue::Title("bad\0text".into()),
        WriteValue::Title("x".repeat(65_537)),
        WriteValue::Keywords(vec![String::new(); 257]),
        WriteValue::Keywords(vec!["x".repeat(40_000); 2]),
        WriteValue::DateTaken(i64::MAX),
    ] {
        assert!(
            prepare(&before, &value, &AtomicBool::new(false))
                .unwrap_err()
                .contains("safe edit limits")
        );
    }
    assert_eq!(
        WriteValue::normalized(Property::Title, "—").unwrap(),
        Some(WriteValue::Title(String::new()))
    );
    assert_eq!(
        WriteValue::normalized(Property::DateTaken, "—").unwrap(),
        None
    );
    assert!(WriteValue::normalized(Property::DateTaken, "2026-08-27 18:45").is_err());
}

#[test]
fn native_readback_must_reject_changes_to_other_editable_fields_or_geometry() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let before = info::read(&fixture.path(), &cancel, ".").unwrap();
    let mut after = info::read(&fixture.path(), &cancel, ".").unwrap();
    let value = WriteValue::Title("requested".into());
    after.title = Ok("requested".into());
    verify(&before, &after, &value).unwrap();
    after.camera_model = Ok("unexpected alteration".into());
    assert!(verify(&before, &after, &value).is_err());
    after.camera_model = before.camera_model.clone();
    after.width += 1;
    assert!(verify(&before, &after, &value).is_err());
}

#[test]
fn stage_disposal_retains_foreign_extra_changed_bytes_and_same_bytes_replacement() {
    use std::io::Write;
    for mode in 0..3 {
        let fixture = Fixture::new();
        let cancel = AtomicBool::new(false);
        let before = info::read(&fixture.path(), &cancel, ".").unwrap();
        let stage = prepare(
            &before,
            &WriteValue::Title("owned staged title".into()),
            &cancel,
        )
        .unwrap();
        let root = stage.root().to_path_buf();
        let path = stage.path().to_path_buf();
        let bytes = fs::read(&path).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        match mode {
            0 => fs::write(root.join("foreign.txt"), b"retained foreign fixture").unwrap(),
            1 => {
                let mut file = OpenOptions::new().write(true).open(&path).unwrap();
                file.write_all(b"X").unwrap();
                file.set_times(fs::FileTimes::new().set_modified(modified))
                    .unwrap();
            }
            _ => {
                fs::rename(&path, fixture.0.join("retained-owned-stage.png")).unwrap();
                fs::write(&path, &bytes).unwrap();
                OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_times(fs::FileTimes::new().set_modified(modified))
                    .unwrap();
            }
        }
        let occupant = fs::read(&path).unwrap();
        let error = stage.discard(&cancel).unwrap_err();
        assert!(error.contains("retained"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), occupant);
        assert_eq!(fs::read(fixture.path()).unwrap(), PNG);
        if mode == 0 {
            assert_eq!(
                fs::read(root.join("foreign.txt")).unwrap(),
                b"retained foreign fixture"
            );
        }
        if mode == 2 {
            assert_eq!(
                fs::read(fixture.0.join("retained-owned-stage.png")).unwrap(),
                bytes
            );
        }
        remove_stage(&root, &fixture);
    }
}

#[test]
fn stage_directory_cannot_be_retargeted_and_cancelled_disposal_keeps_its_file() {
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let before = info::read(&fixture.path(), &cancel, ".").unwrap();
    let stage = prepare(&before, &WriteValue::Title("owned stage".into()), &cancel).unwrap();
    let root = stage.root().to_path_buf();
    let path = stage.path().to_path_buf();
    let bytes = fs::read(&path).unwrap();
    assert!(fs::rename(&root, fixture.0.join("must-not-move-stage")).is_err());
    assert!(
        stage
            .discard(&AtomicBool::new(true))
            .unwrap_err()
            .contains("cancelled")
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    remove_stage(&root, &fixture);
}

#[test]
fn a_non_delete_sharing_reader_prevents_disposal_without_losing_the_stage() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new();
    let cancel = AtomicBool::new(false);
    let before = info::read(&fixture.path(), &cancel, ".").unwrap();
    let stage = prepare(&before, &WriteValue::Title("owned stage".into()), &cancel).unwrap();
    let root = stage.root().to_path_buf();
    let path = stage.path().to_path_buf();
    let bytes = fs::read(&path).unwrap();
    let reader = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(stage.discard(&cancel).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(reader);
    remove_stage(&root, &fixture);
}

#[test]
fn publication_layout_inspection_refuses_hardlinks_and_named_streams_without_changing_either_file()
{
    for named_stream in [false, true] {
        let fixture = Fixture::new();
        let cancel = AtomicBool::new(false);
        let before = info::read(&fixture.path(), &cancel, ".").unwrap();
        let stage = prepare(&before, &WriteValue::Title("owned stage".into()), &cancel).unwrap();
        if named_stream {
            let original_modified = fs::metadata(fixture.path()).unwrap().modified().unwrap();
            let mut stream = fixture.path().as_os_str().to_owned();
            stream.push(":owned-test-stream");
            fs::write(PathBuf::from(&stream), b"retained named stream").unwrap();
            // Adding an ADS can update the ordinary last-write time. Restore it
            // to isolate stream refusal from the already-covered stamp guard.
            OpenOptions::new()
                .write(true)
                .open(fixture.path())
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(original_modified))
                .unwrap();
            assert!(before.source.still_matches(&cancel).unwrap());
            let error = stage.check_publication_layout(&cancel).unwrap_err();
            assert!(error.contains("named file streams"), "{error}");
            assert_eq!(
                fs::read(PathBuf::from(stream)).unwrap(),
                b"retained named stream"
            );
        } else {
            let alias = fixture.0.join("owned-hardlink.png");
            fs::hard_link(fixture.path(), &alias).unwrap();
            let error = stage.check_publication_layout(&cancel).unwrap_err();
            assert!(error.contains("hardlinked"), "{error}");
            assert_eq!(fs::read(alias).unwrap(), PNG);
        }
        assert_eq!(fs::read(fixture.path()).unwrap(), PNG);
        stage.discard(&cancel).unwrap();
    }
}
