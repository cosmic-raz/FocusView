//! Bounded read-only native checkpoint inspection; works while the UI holds its lease.
use focusview_analysis::{Limits, Snapshot};
use std::{fs::File, io::Read, path::PathBuf};
fn main() {
    let path = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("absolute disposable OCR cache path"),
    );
    let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../artifacts/m6-ocr-20261027/state/analysis.ron");
    assert_eq!(
        std::fs::canonicalize(&path).unwrap(),
        std::fs::canonicalize(expected).unwrap(),
        "Only the owned OCR checkpoint is accepted"
    );
    let file = File::open(&path).unwrap();
    assert!(file.metadata().unwrap().len() < 2 * 1024 * 1024);
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .unwrap();
    assert!(bytes.len() <= 2 * 1024 * 1024);
    let mut snapshot: Snapshot = ron::de::from_bytes(&bytes).expect("typed analysis document");
    snapshot.upgrade();
    snapshot.validate(Limits::default()).unwrap();
    assert_eq!(snapshot.generation, 3);
    assert_eq!(snapshot.entries.len(), 133);
    let phrase = "FOCUSVIEW LOCAL OCR Receipt number 4821 Originals stay on this PC";
    for entry in snapshot.entries.values() {
        assert!(
            entry.source.current(),
            "source identity must still be current"
        );
        assert!(
            entry.average_hash.is_none(),
            "this checkpoint contains OCR only"
        );
    }
    for name in ["receipt-4821.png", "receipt-exif6.jpg", "receipt-large.png"] {
        let entry = snapshot
            .entries
            .values()
            .find(|e| {
                PathBuf::from(&e.source.path)
                    .file_name()
                    .is_some_and(|s| s == name)
            })
            .unwrap();
        assert_eq!(entry.ocr.as_deref(), Some(phrase));
    }
    let blank = snapshot
        .entries
        .values()
        .find(|e| {
            PathBuf::from(&e.source.path)
                .file_name()
                .is_some_and(|s| s == "blank.png")
        })
        .unwrap();
    assert_eq!(blank.ocr.as_deref(), Some(""));
    assert_eq!(
        bytes,
        std::fs::read(path).unwrap(),
        "readback leaves the cache unchanged"
    );
    println!(
        "Verified generation 3, 133 current OCR records, exact reference text, cached empty text and read-only inspection."
    );
}
