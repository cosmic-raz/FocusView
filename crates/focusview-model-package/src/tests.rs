use super::*;
use flate2::{Compression, write::DeflateEncoder};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf, sync::atomic::AtomicU64};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Case(PathBuf);
impl Case {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-package-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn writer(&self) -> Writer {
        Writer::open(self.0.clone()).unwrap()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let temp = std::env::temp_dir();
        assert!(
            self.0.is_absolute()
                && self.0.starts_with(temp)
                && self
                    .0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("focusview-package-test-")
        );
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn pin(name: &str, bytes: &[u8]) -> FilePin {
    FilePin::new(name, bytes.len() as u64, &hash(bytes)).unwrap()
}
fn p16(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}
fn p32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}
// Authored tiny ZIPs, not external/vendor binary fixtures.
fn zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes, method) in entries {
        let compressed = if *method == 8 {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap()
        } else {
            bytes.to_vec()
        };
        let mut crc = Crc::new();
        crc.update(bytes);
        let offset = out.len() as u32;
        p32(&mut out, 0x04034b50);
        p16(&mut out, 20);
        p16(&mut out, 0);
        p16(&mut out, *method);
        p32(&mut out, 0);
        p32(&mut out, crc.sum());
        p32(&mut out, compressed.len() as u32);
        p32(&mut out, bytes.len() as u32);
        p16(&mut out, name.len() as u16);
        p16(&mut out, 0);
        out.extend(name.as_bytes());
        out.extend(&compressed);
        p32(&mut directory, 0x02014b50);
        p16(&mut directory, 20);
        p16(&mut directory, 20);
        p16(&mut directory, 0);
        p16(&mut directory, *method);
        p32(&mut directory, 0);
        p32(&mut directory, crc.sum());
        p32(&mut directory, compressed.len() as u32);
        p32(&mut directory, bytes.len() as u32);
        p16(&mut directory, name.len() as u16);
        p16(&mut directory, 0);
        p16(&mut directory, 0);
        p16(&mut directory, 0);
        p16(&mut directory, 0);
        p32(&mut directory, 0);
        p32(&mut directory, offset);
        directory.extend(name.as_bytes());
    }
    let offset = out.len() as u32;
    let size = directory.len() as u32;
    out.extend(directory);
    p32(&mut out, 0x06054b50);
    p16(&mut out, 0);
    p16(&mut out, 0);
    p16(&mut out, entries.len() as u16);
    p16(&mut out, entries.len() as u16);
    p32(&mut out, size);
    p32(&mut out, offset);
    p16(&mut out, 0);
    out
}
fn package(bytes: &[u8], members: &[(&str, &str, &[u8])]) -> Package {
    Package::new(
        Manifest::new(
            "runtime.nupkg",
            bytes.len() as u64,
            &hash(bytes),
            "https://example.com/runtime.nupkg",
        )
        .unwrap(),
        members
            .iter()
            .map(|(path, name, body)| ((*path).into(), pin(name, body)))
            .collect(),
    )
    .unwrap()
}
fn stage(writer: &mut Writer, package: &Package, bytes: &[u8]) {
    writer
        .install(
            package.archive(),
            &mut &bytes[..],
            Some(bytes.len() as u64),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
}
#[test]
fn stored_deflated_and_ignored_members_publish_only_allowlist() {
    let case = Case::new();
    let mut w = case.writer();
    let b = zip(&[
        ("lib/a.dll", b"original-A", 8),
        ("lib/b.dll", b"B", 0),
        ("ignored.txt", b"never extracted", 8),
    ]);
    let pkg = package(
        &b,
        &[
            ("lib/a.dll", "a.dll", b"original-A"),
            ("lib/b.dll", "b.dll", b"B"),
        ],
    );
    stage(&mut w, &pkg, &b);
    let result = pkg
        .install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
        .unwrap();
    assert_eq!(result.files.len(), 2);
    assert_eq!(fs::read(case.0.join("a.dll")).unwrap(), b"original-A");
    assert_eq!(fs::read(case.0.join("b.dll")).unwrap(), b"B");
    assert!(!case.0.join("ignored.txt").exists());
    assert!(!case.0.join("lib").exists());
}
#[test]
fn bad_archive_pin_refuses_before_header_or_publication() {
    let case = Case::new();
    let mut w = case.writer();
    let b = zip(&[("a", b"A", 8)]);
    let pkg = package(&b, &[("a", "a.dll", b"A")]);
    fs::write(case.0.join("runtime.nupkg"), vec![0; b.len()]).unwrap();
    assert!(
        pkg.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
            .is_err()
    );
    assert!(!case.0.join("a.dll").exists());
}
#[test]
fn malformed_headers_and_unsafe_paths_never_publish() {
    let valid = zip(&[("a", b"A", 8)]);
    let central = valid
        .windows(4)
        .position(|b| b == [0x50, 0x4b, 1, 2])
        .unwrap();
    let end = valid.len() - 22;
    let mut cases = vec![
        zip(&[("../a", b"A", 8)]),
        zip(&[("a", b"A", 8), ("a", b"A", 8)]),
        zip(&[("missing", b"A", 8)]),
    ];
    for (offset, bytes) in [
        (central + 8, vec![1, 0]),
        (central + 10, vec![99, 0]),
        (end + 4, vec![1, 0]),
        (end + 10, vec![255, 255]),
        (end + 12, u32::MAX.to_le_bytes().to_vec()),
        (central + 24, u32::MAX.to_le_bytes().to_vec()),
        (central + 42, u32::MAX.to_le_bytes().to_vec()),
        (30, vec![b'b']),
    ] {
        let mut b = valid.clone();
        b[offset..offset + bytes.len()].copy_from_slice(&bytes);
        cases.push(b);
    }
    cases.push(valid[..valid.len() - 1].to_vec());
    for b in cases {
        let case = Case::new();
        let mut w = case.writer();
        let pkg = package(&b, &[("a", "a.dll", b"A")]);
        stage(&mut w, &pkg, &b);
        assert!(
            pkg.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
                .is_err()
        );
        assert!(!case.0.join("a.dll").exists());
    }
}
#[test]
fn crc_failure_preserves_existing_destination_and_cleans_stage() {
    let case = Case::new();
    let mut w = case.writer();
    let mut b = zip(&[("a", b"A", 8)]);
    let central = b.windows(4).position(|b| b == [0x50, 0x4b, 1, 2]).unwrap();
    b[14..18].fill(0);
    b[central + 16..central + 20].fill(0);
    let pkg = package(&b, &[("a", "a.dll", b"A")]);
    stage(&mut w, &pkg, &b);
    fs::write(case.0.join("a.dll"), b"previous").unwrap();
    assert!(
        pkg.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
            .is_err()
    );
    assert_eq!(fs::read(case.0.join("a.dll")).unwrap(), b"previous");
    assert!(
        fs::read_dir(&case.0).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part"))
    );
}
#[test]
fn wrong_member_hash_preserves_completed_first_member_for_resume() {
    let case = Case::new();
    let mut w = case.writer();
    let b = zip(&[("a", b"A", 8), ("b", b"B", 8)]);
    let bad = package(&b, &[("a", "a.dll", b"A"), ("b", "b.dll", b"C")]);
    stage(&mut w, &bad, &b);
    assert!(
        bad.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
            .is_err()
    );
    assert_eq!(fs::read(case.0.join("a.dll")).unwrap(), b"A");
    assert!(!case.0.join("b.dll").exists());
    let before = fs::metadata(case.0.join("a.dll"))
        .unwrap()
        .modified()
        .unwrap();
    let good = package(&b, &[("a", "a.dll", b"A"), ("b", "b.dll", b"B")]);
    good.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
        .unwrap();
    assert_eq!(
        fs::metadata(case.0.join("a.dll"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
}
#[test]
fn cancellation_keeps_verified_archive_and_original_destination() {
    let case = Case::new();
    let mut w = case.writer();
    let payload = vec![7; 400000];
    let b = zip(&[("a", &payload, 8)]);
    let pkg = package(&b, &[("a", "a.dll", &payload)]);
    stage(&mut w, &pkg, &b);
    fs::write(case.0.join("a.dll"), b"previous").unwrap();
    let cancel = AtomicBool::new(false);
    let result = pkg.install(&mut w, &cancel, |_, _, n, _| {
        if n > 0 {
            cancel.store(true, Ordering::Release)
        }
    });
    assert!(result.is_err());
    assert_eq!(fs::read(case.0.join("a.dll")).unwrap(), b"previous");
    assert_eq!(
        w.verify(pkg.archive(), &AtomicBool::new(false)).unwrap(),
        Status::Verified
    );
    pkg.install(&mut w, &AtomicBool::new(false), |_, _, _, _| {})
        .unwrap();
    assert_eq!(fs::read(case.0.join("a.dll")).unwrap(), payload);
}
#[test]
fn descriptor_refuses_destination_collisions_traversal_and_limits() {
    let b = zip(&[("a", b"A", 0)]);
    let manifest = package(&b, &[("a", "a.dll", b"A")]).archive;
    assert!(Package::new(manifest.clone(), vec![("../a".into(), pin("a.dll", b"A"))]).is_err());
    assert!(
        Package::new(
            manifest.clone(),
            vec![
                ("a".into(), pin("a.dll", b"A")),
                ("b".into(), pin("A.dll", b"A"))
            ]
        )
        .is_err()
    );
    assert!(
        Package::new(
            manifest.clone(),
            vec![("a".into(), pin("runtime.nupkg", b"A"))]
        )
        .is_err()
    );
    assert!(
        Package::new(
            manifest,
            vec![(
                "a".into(),
                FilePin::new("a.dll", MAX_OUTPUT + 1, &hash(b"A")).unwrap()
            )]
        )
        .is_err()
    );
}
#[test]
fn runtime_descriptor_constructs_without_io_or_network() {
    let package = runtime().unwrap();
    assert_eq!(package.archive().bytes(), 12_458_649);
    let pins: Vec<_> = package.pins().map(|p| (p.name(), p.bytes())).collect();
    assert_eq!(
        pins,
        vec![
            ("onnxruntime.dll", 17_328_152),
            ("onnxruntime_providers_shared.dll", 22_040)
        ]
    );
}
