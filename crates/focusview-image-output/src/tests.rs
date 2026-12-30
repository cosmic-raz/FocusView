use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::AtomicU64,
    time::{SystemTime, UNIX_EPOCH},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    source: Source,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-image-output-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.dat");
        fs::write(&path, b"original image source").unwrap();
        let source = Source::capture(&path, &AtomicBool::new(false)).unwrap();
        Self { root, source }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(
            self.root.is_absolute()
                && self.root.parent() == Some(std::env::temp_dir().as_path())
                && self
                    .root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-image-output-test-")
        );
        fs::remove_dir_all(&self.root).unwrap();
    }
}
#[test]
fn complete_png_reopens_and_existing_or_late_targets_are_preserved() {
    let f = Fixture::new();
    let c = AtomicBool::new(false);
    let path = f.root.join("copy-山.png");
    let pixels = [12, 34, 56, 78, 90, 123, 234, 255];
    assert_eq!(
        f.source
            .publish_png(Destination::new(&path).unwrap(), [2, 1], &pixels, &c)
            .unwrap(),
        [2, 1]
    );
    let mut reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(&path).unwrap()))
        .read_info()
        .unwrap();
    let mut out = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut out).unwrap();
    assert_eq!(&out[..info.buffer_size()], pixels);
    let before = fs::read(&path).unwrap();
    assert!(Destination::new(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    let late = f.root.join("late.png");
    let admitted = Destination::new(&late).unwrap();
    fs::write(&late, b"independent later writer").unwrap();
    assert!(f.source.publish_png(admitted, [2, 1], &pixels, &c).is_err());
    assert_eq!(fs::read(&late).unwrap(), b"independent later writer");
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 3);
    assert_eq!(
        fs::read(&f.source.identity.path).unwrap(),
        b"original image source"
    );
}
#[test]
fn restored_timestamp_cannot_hide_changed_source_bytes() {
    let f = Fixture::new();
    let c = AtomicBool::new(false);
    let path = PathBuf::from(&f.source.identity.path);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, b"modified image source").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert!(f.source.identity.current());
    assert!(f.source.verify(&c).is_err());
    let output = f.root.join("stale.png");
    assert!(
        f.source
            .publish_png(Destination::new(&output).unwrap(), [1, 1], &[0; 4], &c)
            .is_err()
    );
    assert!(!output.exists());
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
}
#[test]
fn invalid_names_geometry_and_cancel_leave_no_stage_or_output() {
    let f = Fixture::new();
    for name in [
        "bad.jpg",
        "CON.png",
        "aux.PNG",
        "nul.foo.png",
        "LPT1.png",
        "a:stream.png",
        "bad?.png",
    ] {
        assert!(Destination::new(&f.root.join(name)).is_err(), "{name}");
    }
    let path = f.root.join("new.png");
    for (size, bytes, cancel) in [
        ([0, 1], &[0u8; 4][..], false),
        ([100000, 100000], &[0u8; 4][..], false),
        ([1, 1], &[0u8; 3][..], false),
        ([1, 1], &[0u8; 4][..], true),
    ] {
        assert!(
            f.source
                .publish_png(
                    Destination::new(&path).unwrap(),
                    size,
                    bytes,
                    &AtomicBool::new(cancel)
                )
                .is_err()
        );
        assert!(!path.exists());
    }
    assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
}
