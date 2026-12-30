//! Explicit disposable-file metadata probe. No library/profile setup or writes.
use focusview_metadata::{HeaderReader, PhotoReader};
use focusview_metadata_windows::NativeMetadata;
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().expect("absolute authored fixture"));
    assert!(path.is_absolute() && args.next().is_none());
    let cancel = AtomicBool::new(false);
    let header = HeaderReader.read(&path, &cancel).unwrap();
    let enriched = NativeMetadata.read(&path, &cancel);
    println!(
        "{}",
        serde_json::json!({"header":header,"enriched":enriched})
    );
    if enriched.is_err() {
        std::process::exit(2)
    }
}
