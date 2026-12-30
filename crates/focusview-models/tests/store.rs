use focusview_models::{CLIP, Manifest, Reader, Status, Writer};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Cursor, Read},
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
static ID: AtomicU64 = AtomicU64::new(0);
fn finish(
    job: &mut focusview_models::Operation,
) -> focusview_models::Result<focusview_models::Report> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = job.poll() {
            return result;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Model job did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[test]
fn verify_and_remove_missing_set_do_not_create_model_directories() {
    let s = Scratch::new();
    for action in [
        focusview_models::Action::Verify,
        focusview_models::Action::Remove,
    ] {
        let mut job =
            focusview_models::Operation::start(s.models(), vec![manifest(b"model").into()], action)
                .unwrap();
        let report = finish(&mut job).unwrap();
        assert_eq!(report.files, vec![("sample.onnx".into(), Status::Missing)]);
        assert!(!s.models().exists());
    }
}
#[test]
fn worker_import_verify_and_removal_drop_all_leases_before_reporting_done() {
    let s = Scratch::new();
    let source = s.path.join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("sample.onnx"), b"model").unwrap();
    for (action, expected) in [
        (
            focusview_models::Action::Import(source.clone()),
            Status::Verified,
        ),
        (focusview_models::Action::Verify, Status::Verified),
        (focusview_models::Action::Remove, Status::Missing),
    ] {
        let mut job =
            focusview_models::Operation::start(s.models(), vec![manifest(b"model").into()], action)
                .unwrap();
        let report = finish(&mut job).unwrap();
        assert_eq!(report.files, vec![("sample.onnx".into(), expected)]);
        assert!(Writer::open(s.models()).is_ok());
        assert_eq!(fs::read(source.join("sample.onnx")).unwrap(), b"model");
    }
}
struct Scratch {
    path: PathBuf,
    parent: PathBuf,
}
impl Scratch {
    fn new() -> Self {
        let parent =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../artifacts/m6-model-store-tests");
        fs::create_dir_all(&parent).unwrap();
        let parent = fs::canonicalize(parent).unwrap();
        let path = parent.join(format!(
            "owned-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self { path, parent }
    }
    fn models(&self) -> PathBuf {
        self.path.join("models")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        assert!(
            self.path.is_absolute()
                && self.path.parent() == Some(self.parent.as_path())
                && self
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("owned-")
        );
        fs::remove_dir_all(&self.path).unwrap();
    }
}
fn manifest(data: &[u8]) -> Manifest {
    Manifest::new(
        "sample.onnx",
        data.len() as u64,
        &format!("{:X}", Sha256::digest(data)),
        "https://example.com/pinned/sample.onnx",
    )
    .unwrap()
}
fn parts(scratch: &Scratch) -> usize {
    fs::read_dir(scratch.models())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|s| s == "part")
        })
        .count()
}
#[test]
fn pinned_catalog_is_fixed_and_paths_cannot_escape() {
    for asset in CLIP {
        let m = asset.manifest().unwrap();
        assert_eq!(m.name(), asset.name);
        assert_eq!(m.bytes(), asset.bytes);
        assert!(m.url().contains(focusview_models::CLIP_REVISION));
    }
    let hash = "00".repeat(32);
    for name in [
        "",
        "..",
        "../sample.onnx",
        "C:\\sample.onnx",
        "sample:stream",
        "sample/onnx",
        "CON",
        "lpt9.onnx",
        ".private",
        "a.",
    ] {
        assert!(
            Manifest::new(name, 1, &hash, "https://example.com/a").is_err(),
            "{name}"
        );
    }
    for url in [
        "http://example.com/a",
        "file:///a",
        "https://user:secret@example.com/a",
        "https://example.com/a#fragment",
    ] {
        assert!(Manifest::new("sample", 1, &hash, url).is_err());
    }
}
#[test]
fn lifecycle_reads_offline_reopens_and_removes_only_one_named_file() {
    let s = Scratch::new();
    let cancel = AtomicBool::new(false);
    let data = b"verified model";
    let m = manifest(data);
    let source = s.path.join("owner.onnx");
    fs::write(&source, data).unwrap();
    let mut writer = Writer::open(s.models()).unwrap();
    assert_eq!(writer.verify(&m, &cancel).unwrap(), Status::Missing);
    let mut events = vec![];
    writer
        .import(&m, &source, &cancel, |n, total| events.push((n, total)))
        .unwrap();
    assert_eq!(events.last(), Some(&(data.len() as u64, data.len() as u64)));
    assert_eq!(fs::read(&source).unwrap(), data);
    assert_eq!(writer.verify(&m, &cancel).unwrap(), Status::Verified);
    assert_eq!(parts(&s), 0);
    fs::write(s.models().join("unrelated.note"), b"keep").unwrap();
    drop(writer);
    let reader = Reader::open(s.models()).unwrap();
    assert_eq!(
        fs::read(reader.verified_path(&m, &cancel).unwrap()).unwrap(),
        data
    );
    drop(reader);
    let mut writer = Writer::open(s.models()).unwrap();
    writer.remove(&m, &cancel).unwrap();
    writer.remove(&m, &cancel).unwrap();
    assert_eq!(writer.verify(&m, &cancel).unwrap(), Status::Missing);
    assert_eq!(
        fs::read(s.models().join("unrelated.note")).unwrap(),
        b"keep"
    );
    assert_eq!(fs::read(source).unwrap(), data);
}
#[test]
fn shared_runtime_leases_exclude_replacement_until_all_readers_drop() {
    let s = Scratch::new();
    let writer = Writer::open(s.models()).unwrap();
    assert!(Writer::open(s.models()).is_err());
    assert!(Reader::open(s.models()).is_err());
    drop(writer);
    let a = Reader::open(s.models()).unwrap();
    let b = Reader::open(s.models()).unwrap();
    assert!(Writer::open(s.models()).is_err());
    drop(a);
    assert!(Writer::open(s.models()).is_err());
    drop(b);
    assert!(Writer::open(s.models()).is_ok());
}
#[test]
fn bad_hash_short_long_and_header_mismatch_keep_warm_model() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let cancel = AtomicBool::new(false);
    let m = manifest(b"verified");
    let target = s.models().join(m.name());
    fs::write(&target, b"warm previous model").unwrap();
    for data in [b"tampered".as_slice(), b"short", b"verifiedEXTRA"] {
        assert!(
            writer
                .install(&m, &mut Cursor::new(data), None, &cancel, |_, _| {})
                .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"warm previous model");
        assert_eq!(parts(&s), 0);
    }
    assert!(
        writer
            .install(
                &m,
                &mut Cursor::new(b"verified"),
                Some(99),
                &cancel,
                |_, _| {}
            )
            .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), b"warm previous model");
    assert_eq!(parts(&s), 0);
}
#[test]
fn cancel_after_last_progress_does_not_publish_even_a_valid_artifact() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let cancel = AtomicBool::new(false);
    let m = manifest(b"verified");
    let target = s.models().join(m.name());
    fs::write(&target, b"warm").unwrap();
    let err = writer
        .install(&m, &mut Cursor::new(b"verified"), None, &cancel, |_, _| {
            cancel.store(true, Ordering::Release)
        })
        .unwrap_err();
    assert!(err.contains("cancelled"));
    assert_eq!(fs::read(&target).unwrap(), b"warm");
    assert_eq!(parts(&s), 0);
    assert!(writer.remove(&m, &cancel).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"warm");
}
#[test]
fn cancellation_is_observed_between_bounded_chunks() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let cancel = AtomicBool::new(false);
    let data = vec![7; 1024 * 1024];
    let m = manifest(&data);
    let mut source = Cursor::new(data);
    let mut copied = 0;
    assert!(
        writer
            .install(&m, &mut source, None, &cancel, |n, _| {
                copied = n;
                cancel.store(true, Ordering::Release)
            })
            .is_err()
    );
    assert_eq!(copied, 128 * 1024);
    assert_eq!(source.position(), 128 * 1024);
    assert!(!s.models().join(m.name()).exists());
    assert_eq!(parts(&s), 0);
}
#[test]
fn outside_edit_during_transfer_is_preserved() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let cancel = AtomicBool::new(false);
    let m = manifest(b"verified");
    let target = s.models().join(m.name());
    fs::write(&target, b"old").unwrap();
    let err = writer
        .install(&m, &mut Cursor::new(b"verified"), None, &cancel, |_, _| {
            fs::write(&target, b"outside edit").unwrap()
        })
        .unwrap_err();
    assert!(err.contains("changed outside"));
    assert_eq!(fs::read(target).unwrap(), b"outside edit");
    assert_eq!(parts(&s), 0);
}
struct Infinite {
    read: usize,
}
impl Read for Infinite {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        buffer.fill(0);
        self.read += buffer.len();
        Ok(buffer.len())
    }
}
#[test]
fn infinite_reader_is_stopped_at_expected_length_plus_one() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let m = manifest(&[0; 19]);
    let mut source = Infinite { read: 0 };
    assert!(
        writer
            .install(&m, &mut source, None, &AtomicBool::new(false), |_, _| {})
            .is_err()
    );
    assert_eq!(source.read, 20);
    assert_eq!(parts(&s), 0);
}
struct Fault {
    first: bool,
}
impl Read for Fault {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.first {
            self.first = false;
            buffer[0] = 7;
            Ok(1)
        } else {
            Err(io::Error::other("transport failure"))
        }
    }
}
#[test]
fn transport_failure_releases_stage_and_old_file_stays_readable() {
    let s = Scratch::new();
    let mut writer = Writer::open(s.models()).unwrap();
    let m = manifest(&[7; 16]);
    fs::write(s.models().join(m.name()), b"warm").unwrap();
    assert!(
        writer
            .install(
                &m,
                &mut Fault { first: true },
                None,
                &AtomicBool::new(false),
                |_, _| {}
            )
            .is_err()
    );
    assert_eq!(fs::read(s.models().join(m.name())).unwrap(), b"warm");
    assert_eq!(parts(&s), 0);
}
