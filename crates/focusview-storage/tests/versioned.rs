use focusview_storage::{DocumentKind, DocumentSource, SaveRecord, VersionedFile};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
static FIXTURE_ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-settings-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn path(&self) -> PathBuf {
        self.0.join("app.ron")
    }
    fn backup(&self) -> PathBuf {
        self.0.join("app.ron.bak")
    }
    fn open(&self) -> (VersionedFile, focusview_storage::LoadRecord) {
        VersionedFile::open(self.path(), 1024, classify).unwrap()
    }
    fn temps(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|x| x.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().ends_with(".tmp"))
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "Preserved failed storage settings fixture: {}",
                self.0.display()
            );
            return;
        }
        let path = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            path.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-settings-test-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
fn classify(bytes: &[u8]) -> DocumentKind {
    match bytes.first() {
        Some(b'2') => DocumentKind::Current,
        Some(b'1') => DocumentKind::Legacy,
        Some(b'9') => DocumentKind::Future,
        _ => DocumentKind::Invalid,
    }
}
fn running() -> AtomicBool {
    AtomicBool::new(false)
}
#[test]
fn replaces_primary_keeps_previous_valid_backup_and_does_not_rewrite_unchanged() {
    let f = Fixture::new();
    let (mut file, loaded) = f.open();
    assert_eq!(loaded.source, DocumentSource::Defaults);
    assert_eq!(
        file.commit(b"2:nord", &running()).unwrap(),
        SaveRecord::Saved { diagnostic: None }
    );
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    file.commit(b"2:oled", &running()).unwrap();
    assert_eq!(fs::read(f.path()).unwrap(), b"2:oled");
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    let before = fs::metadata(f.path()).unwrap().modified().unwrap();
    assert_eq!(
        file.commit(b"2:oled", &running()).unwrap(),
        SaveRecord::Unchanged
    );
    assert_eq!(fs::metadata(f.path()).unwrap().modified().unwrap(), before);
    assert!(f.temps().is_empty());
}
#[test]
fn corrupt_primary_recovers_backup_and_preserves_corruption_without_rotating_it() {
    let f = Fixture::new();
    {
        let (mut file, _) = f.open();
        file.commit(b"2:nord", &running()).unwrap();
        file.commit(b"2:oled", &running()).unwrap();
    }
    fs::write(f.path(), b"broken-primary").unwrap();
    let (mut file, loaded) = f.open();
    assert_eq!(loaded.source, DocumentSource::Backup);
    assert!(loaded.needs_repair);
    assert_eq!(loaded.bytes.as_deref(), Some(b"2:nord".as_slice()));
    file.commit(loaded.bytes.as_deref().unwrap(), &running())
        .unwrap();
    assert_eq!(fs::read(f.path()).unwrap(), b"2:nord");
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    assert_eq!(
        fs::read(f.0.join("app.ron.corrupt")).unwrap(),
        b"broken-primary"
    );
    assert!(f.temps().is_empty());
}
#[test]
fn invalid_documents_are_preserved_on_load_and_earlier_corruption_is_never_deleted() {
    let f = Fixture::new();
    fs::write(f.path(), b"broken-primary").unwrap();
    fs::write(f.backup(), b"broken-backup").unwrap();
    fs::write(f.0.join("app.ron.corrupt"), b"earlier-evidence").unwrap();
    let (mut file, loaded) = f.open();
    assert_eq!(loaded.source, DocumentSource::Defaults);
    assert!(loaded.needs_repair);
    assert_eq!(fs::read(f.path()).unwrap(), b"broken-primary");
    assert_eq!(fs::read(f.backup()).unwrap(), b"broken-backup");
    file.commit(b"2:fresh", &running()).unwrap();
    assert_eq!(
        fs::read(f.0.join("app.ron.corrupt")).unwrap(),
        b"earlier-evidence"
    );
    assert!(
        fs::read_dir(&f.0)
            .unwrap()
            .map(|p| p.unwrap().path())
            .any(|p| p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("app.ron.corrupt-")
                && fs::read(p).unwrap() == b"broken-primary")
    );
}
#[test]
fn future_primary_or_authoritative_backup_blocks_saves_with_bytes_and_times_unchanged() {
    for primary in [true, false] {
        let f = Fixture::new();
        fs::write(
            f.path(),
            if primary {
                b"9:future".as_slice()
            } else {
                b"broken".as_slice()
            },
        )
        .unwrap();
        fs::write(
            f.backup(),
            if primary {
                b"2:older".as_slice()
            } else {
                b"9:future".as_slice()
            },
        )
        .unwrap();
        let originals = [f.path(), f.backup()].map(|p| {
            (
                fs::read(&p).unwrap(),
                fs::metadata(p).unwrap().modified().unwrap(),
            )
        });
        let (mut file, loaded) = f.open();
        assert_eq!(loaded.source, DocumentSource::Future);
        assert!(!file.writable());
        assert!(file.commit(b"2:defaults", &running()).is_err());
        for (path, (bytes, time)) in [f.path(), f.backup()].into_iter().zip(originals) {
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), time);
        }
    }
}
#[test]
fn outside_same_length_and_restored_timestamp_change_is_not_overwritten_even_for_unchanged_save() {
    let f = Fixture::new();
    let (mut file, _) = f.open();
    file.commit(b"2:nord", &running()).unwrap();
    let before = fs::metadata(f.path()).unwrap().modified().unwrap();
    fs::write(f.path(), b"2:oled").unwrap();
    fs::File::options()
        .write(true)
        .open(f.path())
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(before))
        .unwrap();
    assert!(file.commit(b"2:nord", &running()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"2:oled");
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    assert!(f.temps().is_empty());
}
#[test]
fn cancellation_budget_and_cooperating_writers_preserve_primary_and_sources() {
    let f = Fixture::new();
    fs::write(f.0.join("source.png"), b"owned-source").unwrap();
    let (mut file, _) = f.open();
    assert!(VersionedFile::open(f.path(), 1024, classify).is_err());
    file.commit(b"2:nord", &running()).unwrap();
    assert!(file.commit(b"2:oled", &AtomicBool::new(true)).is_err());
    assert!(file.commit(&vec![b'2'; 1025], &running()).is_err());
    assert!(file.commit(b"1:legacy-output", &running()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"2:nord");
    assert_eq!(fs::read(f.0.join("source.png")).unwrap(), b"owned-source");
    assert!(f.temps().is_empty());
    drop(file);
    assert!(VersionedFile::open(f.path(), 1024, classify).is_ok());
}
#[test]
fn unavailable_backup_is_reported_as_saved_with_a_diagnostic() {
    let f = Fixture::new();
    fs::create_dir(f.backup()).unwrap();
    let (mut file, _) = f.open();
    let SaveRecord::Saved { diagnostic } = file.commit(b"2:nord", &running()).unwrap() else {
        panic!()
    };
    assert!(diagnostic.is_some());
    assert_eq!(fs::read(f.path()).unwrap(), b"2:nord");
    assert!(f.temps().is_empty());
}
#[cfg(windows)]
#[test]
fn locked_primary_remains_readable_and_no_stage_is_left_behind() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let (mut file, _) = f.open();
    file.commit(b"2:nord", &running()).unwrap();
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(f.path())
        .unwrap();
    assert!(file.commit(b"2:oled", &running()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"2:nord");
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    assert!(f.temps().is_empty());
}

#[test]
fn newer_primary_appearing_during_session_is_preserved_and_blocks_later_writes() {
    let f = Fixture::new();
    let (mut file, _) = f.open();
    file.commit(b"2:nord", &running()).unwrap();
    fs::write(f.path(), b"9:future-session").unwrap();
    assert!(
        file.commit(b"2:oled", &running())
            .unwrap_err()
            .contains("newer")
    );
    assert!(!file.writable());
    assert!(file.commit(b"2:another", &running()).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"9:future-session");
    assert_eq!(fs::read(f.backup()).unwrap(), b"2:nord");
    assert!(f.temps().is_empty());
}
#[test]
fn legacy_normalization_and_valid_primary_with_newer_backup_preserve_recovery_data() {
    let f = Fixture::new();
    fs::write(f.path(), b"1:legacy").unwrap();
    let (mut file, loaded) = f.open();
    assert_eq!(loaded.source, DocumentSource::Primary);
    assert!(loaded.needs_repair);
    file.commit(b"2:normalized", &running()).unwrap();
    assert_eq!(fs::read(f.backup()).unwrap(), b"1:legacy");
    drop(file);
    fs::write(f.backup(), b"9:future-backup").unwrap();
    let (mut file, loaded) = f.open();
    assert_eq!(loaded.source, DocumentSource::Primary);
    let SaveRecord::Saved { diagnostic } = file.commit(b"2:changed", &running()).unwrap() else {
        panic!()
    };
    assert!(diagnostic.unwrap().contains("Newer backup preserved"));
    assert_eq!(fs::read(f.path()).unwrap(), b"2:changed");
    assert_eq!(fs::read(f.backup()).unwrap(), b"9:future-backup");
    assert!(f.temps().is_empty());
}
