use focusview_storage::{AtomicFile, Opened};
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-storage-recovery-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("derived.bin")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let target = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            target.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-storage-recovery-")
        );
        fs::remove_dir_all(target).unwrap();
    }
}

#[test]
fn oversized_state_requires_explicit_lossless_recovery_then_normal_identity_guard() {
    let f = Fixture::new();
    let cancel = AtomicBool::new(false);
    let previous = vec![0xA5; 65];
    fs::write(f.path(), &previous).unwrap();
    fs::write(f.0.join("owner.png"), b"untouched source").unwrap();
    assert!(AtomicFile::open(f.path(), 64, "Derived").is_err());
    let Opened::Oversized(mut recovery) =
        AtomicFile::open_recoverable(f.path(), 64, "Derived").unwrap()
    else {
        panic!("Expected oversized state")
    };
    assert_eq!(recovery.bytes(), 65);
    assert_eq!(fs::read(f.path()).unwrap(), previous);
    assert!(AtomicFile::open_recoverable(f.path(), 64, "Derived").is_err());
    let backup = recovery.preserve(&cancel).unwrap();
    assert_eq!(backup.file_name(), f.path().file_name());
    assert_eq!(backup.parent().unwrap().parent(), Some(f.0.as_path()));
    assert!(!f.path().exists());
    assert_eq!(fs::read(&backup).unwrap(), previous);
    let mut file = recovery.into_empty();
    assert!(AtomicFile::open(f.path(), 64, "Derived").is_err());
    file.commit(b"fresh derived state", &cancel).unwrap();
    fs::write(f.path(), b"outside edit").unwrap();
    assert!(file.commit(b"replacement", &cancel).is_err());
    assert!(file.clear(&cancel).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"outside edit");
    assert_eq!(fs::read(backup).unwrap(), previous);
    assert_eq!(
        fs::read(f.0.join("owner.png")).unwrap(),
        b"untouched source"
    );
}

#[test]
fn cancellation_and_outside_changes_do_not_move_oversized_state() {
    let f = Fixture::new();
    fs::write(f.path(), [1; 65]).unwrap();
    let Opened::Oversized(mut recovery) =
        AtomicFile::open_recoverable(f.path(), 64, "Derived").unwrap()
    else {
        panic!("Expected recovery")
    };
    assert!(recovery.preserve(&AtomicBool::new(true)).is_err());
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 2); // Source and writer lease only.
    fs::write(f.path(), [2; 80]).unwrap();
    assert!(recovery.preserve(&AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), [2; 80]);
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 2);
    drop(recovery);
    let Opened::Oversized(mut recovery) =
        AtomicFile::open_recoverable(f.path(), 64, "Derived").unwrap()
    else {
        panic!("Expected fresh recovery")
    };
    let backup = recovery.preserve(&AtomicBool::new(false)).unwrap();
    assert_eq!(fs::read(backup).unwrap(), [2; 80]);
}

#[test]
fn bounded_normal_state_keeps_original_commit_clear_and_cancel_contract() {
    let f = Fixture::new();
    let Opened::Ready { mut file, bytes } =
        AtomicFile::open_recoverable(f.path(), 64, "Derived").unwrap()
    else {
        panic!("Expected normal state")
    };
    assert!(bytes.is_none());
    file.commit(b"previous", &AtomicBool::new(false)).unwrap();
    assert!(file.commit(b"cancelled", &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(f.path()).unwrap(), b"previous");
    assert!(file.commit(&[0; 65], &AtomicBool::new(false)).is_err());
    file.clear(&AtomicBool::new(false)).unwrap();
    assert!(!f.path().exists());
    drop(file);
    let (_, bytes) = AtomicFile::open(f.path(), 64, "Derived").unwrap();
    assert!(bytes.is_none());
}
