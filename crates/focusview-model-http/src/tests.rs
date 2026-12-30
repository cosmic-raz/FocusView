use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Cursor},
    sync::atomic::{AtomicU64, AtomicUsize},
    thread,
};
static NEXT: AtomicU64 = AtomicU64::new(0);
#[test]
fn package_cold_warm_offline_resume_lease_and_bad_download_preserve_files() {
    // Authored single stored ZIP member with a known CRC32, no vendor fixture.
    let body = b"123456789";
    let name = b"a";
    let mut bytes = Vec::new();
    let mut h = vec![0u8; 30];
    h[..4].copy_from_slice(&0x04034b50u32.to_le_bytes());
    h[4..6].copy_from_slice(&20u16.to_le_bytes());
    h[14..18].copy_from_slice(&0xcbf43926u32.to_le_bytes());
    h[18..22].copy_from_slice(&9u32.to_le_bytes());
    h[22..26].copy_from_slice(&9u32.to_le_bytes());
    h[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes.extend(h);
    bytes.extend(name);
    bytes.extend(body);
    let offset = bytes.len() as u32;
    let mut h = vec![0u8; 46];
    h[..4].copy_from_slice(&0x02014b50u32.to_le_bytes());
    h[4..6].copy_from_slice(&20u16.to_le_bytes());
    h[6..8].copy_from_slice(&20u16.to_le_bytes());
    h[16..20].copy_from_slice(&0xcbf43926u32.to_le_bytes());
    h[20..24].copy_from_slice(&9u32.to_le_bytes());
    h[24..28].copy_from_slice(&9u32.to_le_bytes());
    h[28..30].copy_from_slice(&1u16.to_le_bytes());
    bytes.extend(h);
    bytes.extend(name);
    let mut h = vec![0u8; 22];
    h[..4].copy_from_slice(&0x06054b50u32.to_le_bytes());
    h[8..10].copy_from_slice(&1u16.to_le_bytes());
    h[10..12].copy_from_slice(&1u16.to_le_bytes());
    h[12..16].copy_from_slice(&47u32.to_le_bytes());
    h[16..20].copy_from_slice(&offset.to_le_bytes());
    bytes.extend(h);
    let pkg = focusview_model_package::Package::new(
        manifest("runtime.nupkg", &bytes),
        vec![(
            "a".into(),
            focusview_models::FilePin::new("a.dll", 9, &format!("{:x}", Sha256::digest(body)))
                .unwrap(),
        )],
    )
    .unwrap();
    let root = Fixture::new();
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Mutex::new(Progress::default());
    let mut network = Fake::new(vec![(bytes.clone(), Some(bytes.len() as u64))]);
    assert_eq!(
        run_package(root.0.clone(), &pkg, &mut network, &cancel, &progress)
            .unwrap()
            .files
            .len(),
        1
    );
    assert_eq!(network.calls.load(Ordering::Relaxed), 1);
    assert!(!root.0.join("runtime.nupkg").exists());
    assert_eq!(fs::read(root.0.join("a.dll")).unwrap(), body);
    let before = fs::metadata(root.0.join("a.dll"))
        .unwrap()
        .modified()
        .unwrap();
    let mut offline = Fake::new(vec![]);
    run_package(root.0.clone(), &pkg, &mut offline, &cancel, &progress).unwrap();
    assert_eq!(offline.calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        fs::metadata(root.0.join("a.dll"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    {
        let lease = focusview_models::Reader::open(root.0.clone()).unwrap();
        assert!(run_package(root.0.clone(), &pkg, &mut offline, &cancel, &progress).is_err());
        drop(lease);
    }
    fs::write(root.0.join("a.dll"), b"old").unwrap();
    {
        let mut writer = Writer::open(root.0.clone()).unwrap();
        writer
            .install(
                pkg.archive(),
                &mut &bytes[..],
                Some(bytes.len() as u64),
                &cancel,
                |_, _| {},
            )
            .unwrap();
    }
    run_package(root.0.clone(), &pkg, &mut offline, &cancel, &progress).unwrap();
    assert_eq!(offline.calls.load(Ordering::Relaxed), 0);
    assert_eq!(fs::read(root.0.join("a.dll")).unwrap(), body);
    assert!(!root.0.join("runtime.nupkg").exists());
    fs::write(root.0.join("a.dll"), b"previous").unwrap();
    let mut corrupt = Fake::new(vec![(vec![0; bytes.len()], Some(bytes.len() as u64))]);
    assert!(run_package(root.0.clone(), &pkg, &mut corrupt, &cancel, &progress).is_err());
    assert_eq!(fs::read(root.0.join("a.dll")).unwrap(), b"previous");
    no_parts(&root);
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "focusview-http-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = std::env::temp_dir();
        assert!(
            self.0.is_absolute()
                && self.0.parent() == Some(base.as_path())
                && self
                    .0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-http-test-")
        );
        if self.0.exists() {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}
fn manifest(name: &str, bytes: &[u8]) -> Manifest {
    Manifest::new(
        name,
        bytes.len() as u64,
        &format!("{:x}", Sha256::digest(bytes)),
        "https://example.org/model",
    )
    .unwrap()
}
struct Fake {
    responses: VecDeque<(Vec<u8>, Option<u64>)>,
    calls: Arc<AtomicUsize>,
}
impl Fake {
    fn new(responses: Vec<(Vec<u8>, Option<u64>)>) -> Self {
        Self {
            responses: responses.into(),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}
impl Transport for Fake {
    fn open(&mut self, _: &url::Url, _: Arc<AtomicBool>, _: Instant) -> Result<Response> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let (data, declared) = self
            .responses
            .pop_front()
            .ok_or("Unexpected HTTP request")?;
        Ok(Response {
            body: Box::new(Cursor::new(data)),
            declared,
        })
    }
}
fn execute(root: &Fixture, files: &[Manifest], transport: &mut impl Transport) -> Result<Report> {
    validate(&root.0, files)?;
    run(
        root.0.clone(),
        files,
        transport,
        &Arc::new(AtomicBool::new(false)),
        &Mutex::new(Progress::default()),
    )
}
fn no_parts(root: &Fixture) {
    for entry in fs::read_dir(&root.0).unwrap() {
        assert!(
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")
        );
    }
}
#[test]
fn verified_files_skip_network_and_resume_only_failed_artifact() {
    let root = Fixture::new();
    let pins = vec![
        manifest("first.bin", b"first"),
        manifest("second.bin", b"second"),
    ];
    let mut first = Fake::new(vec![(b"first".to_vec(), None), (b"failed".to_vec(), None)]);
    assert!(execute(&root, &pins, &mut first).is_err());
    assert_eq!(fs::read(root.0.join("first.bin")).unwrap(), b"first");
    assert!(!root.0.join("second.bin").exists());
    no_parts(&root);
    let mut retry = Fake::new(vec![(b"second".to_vec(), Some(6))]);
    assert_eq!(execute(&root, &pins, &mut retry).unwrap().files.len(), 2);
    assert_eq!(retry.calls.load(Ordering::Relaxed), 1);
    no_parts(&root);
    let mut warm = Fake::new(vec![]);
    assert!(execute(&root, &pins, &mut warm).is_ok());
    assert_eq!(warm.calls.load(Ordering::Relaxed), 0);
    drop(Writer::open(root.0.clone()).unwrap());
}
#[test]
fn failed_length_hash_and_oversize_preserve_existing_bytes() {
    let root = Fixture::new();
    fs::create_dir_all(&root.0).unwrap();
    let pin = manifest("keep.bin", b"correct");
    fs::write(root.0.join("keep.bin"), b"previous").unwrap();
    for (data, declared) in [
        (b"correct".to_vec(), Some(8)),
        (b"bad".to_vec(), None),
        (b"incorrect".to_vec(), None),
        (b"changed".to_vec(), None),
    ] {
        assert!(
            execute(
                &root,
                std::slice::from_ref(&pin),
                &mut Fake::new(vec![(data, declared)])
            )
            .is_err()
        );
        assert_eq!(fs::read(root.0.join("keep.bin")).unwrap(), b"previous");
        no_parts(&root);
    }
}
#[test]
fn bounded_https_policy_rejects_downgrades_credentials_fragments_and_controls() {
    let first = url("https://example.org/path/file?key=redacted").unwrap();
    assert_eq!(
        redirect(&first, "../other").unwrap().as_str(),
        "https://example.org/other"
    );
    for bad in [
        "http://example.org/file",
        "file:///C:/local",
        "https://user:secret@example.org/",
        "https://example.org/#secret",
        "https://example.org/\r\n",
    ] {
        assert!(redirect(&first, bad).is_err());
    }
    assert!(url(&format!("https://example.org/{}", "a".repeat(16385))).is_err());
    let root = Fixture::new();
    let pin = manifest("a.bin", b"a");
    assert!(validate(&root.0, &[]).is_err());
    assert!(validate(std::path::Path::new("relative"), std::slice::from_ref(&pin)).is_err());
    assert!(validate(&root.0, &vec![pin.clone(); 33]).is_err());
    assert!(validate(&root.0, &[pin.clone(), pin]).is_err());
    assert!(!root.0.exists());
}
struct Waiting {
    entered: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}
struct WaitingBody {
    cancel: Arc<AtomicBool>,
    entered: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
}
impl Read for WaitingBody {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        self.entered.store(true, Ordering::Release);
        while !self.cancel.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(1));
        }
        Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"))
    }
}
impl Drop for WaitingBody {
    fn drop(&mut self) {
        self.released.store(true, Ordering::Release);
    }
}
impl Transport for Waiting {
    fn open(&mut self, _: &url::Url, cancel: Arc<AtomicBool>, _: Instant) -> Result<Response> {
        Ok(Response {
            body: Box::new(WaitingBody {
                cancel,
                entered: self.entered.clone(),
                released: self.released.clone(),
            }),
            declared: None,
        })
    }
}
fn until(predicate: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        assert!(
            Instant::now() < limit,
            "worker did not reach expected state"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn active_drop_cancels_joins_closes_body_and_releases_writer_lease() {
    let root = Fixture::new();
    let entered = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (a, b) = (entered.clone(), released.clone());
    let job = Download::start_with(
        root.0.clone(),
        vec![manifest("cancel.bin", b"data")],
        move || Waiting {
            entered: a,
            released: b,
        },
    )
    .unwrap();
    until(|| entered.load(Ordering::Acquire));
    drop(job);
    assert!(released.load(Ordering::Acquire));
    no_parts(&root);
    assert!(!root.0.join("cancel.bin").exists());
    drop(Writer::open(root.0.clone()).unwrap());
}
#[test]
fn explicit_cancel_result_waits_for_cleanup_and_releases_writer_lease() {
    let root = Fixture::new();
    let entered = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (a, b) = (entered.clone(), released.clone());
    let mut job = Download::start_with(
        root.0.clone(),
        vec![manifest("cancel.bin", b"data")],
        move || Waiting {
            entered: a,
            released: b,
        },
    )
    .unwrap();
    until(|| entered.load(Ordering::Acquire));
    job.cancel();
    let limit = Instant::now() + Duration::from_secs(3);
    let result = loop {
        if let Some(result) = job.poll() {
            break result;
        }
        assert!(Instant::now() < limit);
        thread::sleep(Duration::from_millis(1));
    };
    assert!(result.is_err());
    assert!(released.load(Ordering::Acquire));
    assert!(job.poll().is_none());
    no_parts(&root);
    drop(Writer::open(root.0.clone()).unwrap());
}
#[test]
fn panic_and_pre_cancel_deadline_leave_no_published_or_staged_artifact() {
    struct Panic;
    impl Transport for Panic {
        fn open(&mut self, _: &url::Url, _: Arc<AtomicBool>, _: Instant) -> Result<Response> {
            panic!("injected transport failure")
        }
    }
    let root = Fixture::new();
    let mut job =
        Download::start_with(root.0.clone(), vec![manifest("panic.bin", b"data")], || {
            Panic
        })
        .unwrap();
    let limit = Instant::now() + Duration::from_secs(3);
    let result = loop {
        if let Some(result) = job.poll() {
            break result;
        }
        assert!(Instant::now() < limit);
        thread::sleep(Duration::from_millis(1));
    };
    assert!(matches!(result,Err(e) if e.contains("panicked")));
    no_parts(&root);
    assert!(!root.0.join("panic.bin").exists());
    drop(Writer::open(root.0.clone()).unwrap());
    assert!(
        check(
            &AtomicBool::new(true),
            Instant::now() + Duration::from_secs(1)
        )
        .is_err()
    );
    assert!(
        check(
            &AtomicBool::new(false),
            Instant::now() - Duration::from_secs(1)
        )
        .is_err()
    );
}
