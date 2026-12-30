use focusview_semantic::index::{Entry, FileIdentity};
use focusview_semantic_index::{Store, UNIX_EPOCH_TICKS};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
static NONCE: AtomicUsize = AtomicUsize::new(0);
#[path = "support/sparse.rs"]
mod sparse;
#[test]
fn oversized_real_budget_is_preserved_then_explicitly_recovered_without_loading_it() {
    use std::io::{Read, Seek, SeekFrom, Write};
    let f = Fixture::new();
    let mut previous = fs::File::create(f.index()).unwrap();
    let length = focusview_semantic::index::MAX_INDEX_BYTES as u64 + 17;
    sparse::set_len(&previous, length).unwrap();
    previous.seek(SeekFrom::End(-8)).unwrap();
    previous.write_all(b"old-tail").unwrap();
    drop(previous);
    let cancel = AtomicBool::new(false);
    let mut store = Store::open(f.index(), "rev1", &cancel).unwrap();
    assert!(store.recovery_required());
    assert!(store.last_error().unwrap().contains("too large"));
    assert!(store.snapshot().entries().is_empty());
    assert!(store.clear(&cancel).is_err());
    assert!(
        store
            .checkpoint(vec![f.entry("one.png", 0)], UNIX_EPOCH_TICKS, &cancel)
            .is_err()
    );
    assert!(store.recover(&AtomicBool::new(true)).is_err());
    assert_eq!(fs::metadata(f.index()).unwrap().len(), length);
    let backup = store.recover(&cancel).unwrap();
    assert!(!store.recovery_required());
    assert!(!f.index().exists());
    assert_eq!(fs::metadata(&backup).unwrap().len(), length);
    let mut file = fs::File::open(&backup).unwrap();
    file.seek(SeekFrom::End(-8)).unwrap();
    let mut tail = [0; 8];
    file.read_exact(&mut tail).unwrap();
    assert_eq!(&tail, b"old-tail");
    drop(file);
    store
        .checkpoint(vec![f.entry("one.png", 0)], UNIX_EPOCH_TICKS, &cancel)
        .unwrap();
    assert_eq!(store.snapshot().entries().len(), 1);
    assert_eq!(fs::metadata(backup).unwrap().len(), length);
}
#[test]
fn cancelled_open_does_not_create_optional_state() {
    let f = Fixture::new();
    let directory = f.0.join("not-created");
    assert!(
        Store::open(
            directory.join("semantic-index.bin"),
            "rev1",
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert!(!directory.exists());
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-semantic-index-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn index(&self) -> PathBuf {
        self.0.join("semantic-index.bin")
    }
    fn entry(&self, name: &str, axis: usize) -> Entry {
        let mut vector = [0; 512];
        vector[axis] = 127;
        Entry::new(
            self.0.join(name).to_str().unwrap(),
            17,
            UNIX_EPOCH_TICKS,
            &vector,
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let resolved = fs::canonicalize(&self.0).unwrap();
        assert_eq!(
            resolved.parent(),
            Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
        );
        assert!(
            resolved
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-semantic-index-test-")
        );
        let _ = fs::remove_dir_all(resolved);
    }
}
#[test]
fn explicit_checkpoints_reload_reconcile_and_clear_preserve_unrelated_data() {
    let f = Fixture::new();
    let cancel = AtomicBool::new(false);
    for name in ["owner.png", "models.note", "ocr.ron", "catalog.ron"] {
        fs::write(f.0.join(name), b"unrelated intact").unwrap();
    }
    {
        let mut store = Store::open(f.index(), "rev1", &cancel).unwrap();
        assert!(!f.index().exists());
        assert!(Store::open(f.index(), "rev1", &cancel).is_err());
        store
            .checkpoint(vec![f.entry("one.png", 0)], UNIX_EPOCH_TICKS + 1, &cancel)
            .unwrap();
        assert_eq!(store.snapshot().generation(), 1);
        assert!(store.stored_bytes() > 512);
        store
            .checkpoint(vec![f.entry("two.png", 1)], UNIX_EPOCH_TICKS + 2, &cancel)
            .unwrap();
        assert_eq!(store.snapshot().entries().len(), 2);
    }
    {
        let mut store = Store::open(f.index(), "rev1", &cancel).unwrap();
        assert!(store.last_error().is_none());
        assert_eq!(store.snapshot().generation(), 2);
        let file =
            FileIdentity::new(f.0.join("two.png").to_str().unwrap(), 17, UNIX_EPOCH_TICKS).unwrap();
        store
            .apply(Vec::new(), &[file], UNIX_EPOCH_TICKS + 3, &cancel)
            .unwrap();
        assert_eq!(store.snapshot().entries().len(), 1);
        assert_eq!(store.snapshot().generation(), 3);
        store.clear(&cancel).unwrap();
        assert!(!f.index().exists());
        assert_eq!(store.snapshot().generation(), 0);
    }
    for name in ["owner.png", "models.note", "ocr.ron", "catalog.ron"] {
        assert_eq!(fs::read(f.0.join(name)).unwrap(), b"unrelated intact");
    }
}
#[test]
fn corrupt_wrong_revision_cancel_and_outside_edits_preserve_previous_bytes() {
    let f = Fixture::new();
    let cancel = AtomicBool::new(false);
    fs::write(f.index(), b"corrupt previous bytes").unwrap();
    {
        let store = Store::open(f.index(), "rev1", &cancel).unwrap();
        assert!(store.last_error().is_some());
        assert!(store.snapshot().entries().is_empty());
        assert_eq!(fs::read(f.index()).unwrap(), b"corrupt previous bytes");
    }
    let mut store = Store::open(f.index(), "rev1", &cancel).unwrap();
    store
        .checkpoint(vec![f.entry("one.png", 0)], UNIX_EPOCH_TICKS, &cancel)
        .unwrap();
    let previous = fs::read(f.index()).unwrap();
    assert!(
        store
            .checkpoint(
                vec![f.entry("two.png", 1)],
                UNIX_EPOCH_TICKS + 1,
                &AtomicBool::new(true)
            )
            .is_err()
    );
    assert_eq!(fs::read(f.index()).unwrap(), previous);
    assert_eq!(store.snapshot().entries().len(), 1);
    drop(store);
    {
        let store = Store::open(f.index(), "rev2", &cancel).unwrap();
        assert!(store.last_error().is_some());
        assert_eq!(fs::read(f.index()).unwrap(), previous);
    }
    let mut store = Store::open(f.index(), "rev1", &cancel).unwrap();
    fs::write(f.index(), b"outside edit").unwrap();
    assert!(
        store
            .checkpoint(vec![f.entry("two.png", 1)], UNIX_EPOCH_TICKS + 2, &cancel)
            .is_err()
    );
    assert!(store.clear(&cancel).is_err());
    assert_eq!(fs::read(f.index()).unwrap(), b"outside edit");
    assert_eq!(store.snapshot().entries().len(), 1);
    assert!(
        !fs::read_dir(&f.0).unwrap().any(|p| p
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}
