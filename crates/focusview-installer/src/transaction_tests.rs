use super::*;
use crate::{APP_ID, Manifest, Member, manifest::digest};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static ID: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "focusview-installer-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn root(&self) -> PathBuf {
        self.0.join("owned-install")
    }
    fn package(&self, version: u8) -> PathBuf {
        self.package_exe(version, &[b'M', b'Z', version, 0, 255], &[version, 0, 28])
    }
    fn package_exe(&self, version: u8, exe: &[u8], runtime: &[u8]) -> PathBuf {
        let root = self.0.join(format!("payload-{version}"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("licenses")).unwrap();
        let payload = [
            ("focusview-rust.exe", exe.to_vec()),
            ("focusview_filmstrip_component.dll", vec![version, 12, 51]),
            ("vcruntime140.dll", runtime.to_vec()),
            ("third-party.json", b"{\"packages\":[]}".to_vec()),
            (
                "licenses/example.txt",
                b"Owned synthetic license fixture".to_vec(),
            ),
        ];
        let files = payload
            .into_iter()
            .map(|(path, bytes)| {
                fs::write(root.join(path), &bytes).unwrap();
                Member {
                    path: path.into(),
                    bytes: bytes.len() as u64,
                    sha256: digest(&bytes),
                }
            })
            .collect();
        let manifest = Manifest {
            schema: 1,
            application: APP_ID.into(),
            version: format!("0.1.{version}"),
            source_commit: "a".repeat(40),
            architecture: "windows-x86_64".into(),
            files,
        };
        fs::write(root.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        root
    }
    fn install(&self) -> Installation {
        Installation::open(self.root()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved failed installer fixture: {}", self.0.display());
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
                .starts_with("focusview-installer-test-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
fn version(root: &Path, name: &str) -> Option<String> {
    if root.join(name).exists() {
        Some(Bundle::open(&root.join(name)).unwrap().manifest.version)
    } else {
        None
    }
}
fn tree(root: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
    fn walk(base: &Path, path: &Path, result: &mut Vec<(String, Vec<u8>, std::time::SystemTime)>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                walk(base, &entry.path(), result);
            } else {
                let bytes = if entry.file_name() == LEASE {
                    // The validated ownership record is deliberately locked
                    // against other handles on Windows. Compare size/time here;
                    // dedicated closed-lease tests read back every actual byte.
                    assert_eq!(entry.metadata().unwrap().len(), OWNER_BYTES.len() as u64);
                    OWNER_BYTES.to_vec()
                } else {
                    fs::read(entry.path()).unwrap()
                };
                result.push((
                    entry
                        .path()
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into(),
                    bytes,
                    entry.metadata().unwrap().modified().unwrap(),
                ));
            }
        }
    }
    let mut result = vec![];
    walk(root, root, &mut result);
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result
}
#[test]
fn install_update_unchanged_rollback_and_uninstall_preserve_payload_bytes_and_times() {
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let sources = [tree(&a), tree(&b)];
    let mut i = f.install();
    assert_eq!(i.install(&a).unwrap(), Outcome::Installed);
    assert_eq!(version(i.root(), "current").as_deref(), Some("0.1.1"));
    let unchanged = tree(&i.root().join("current"));
    assert_eq!(i.install(&a).unwrap(), Outcome::Unchanged);
    assert_eq!(tree(&i.root().join("current")), unchanged);
    assert_eq!(i.install(&b).unwrap(), Outcome::Updated);
    assert_eq!(version(i.root(), "previous").as_deref(), Some("0.1.1"));
    assert_eq!(i.rollback().unwrap(), Outcome::RolledBack);
    assert_eq!(version(i.root(), "current").as_deref(), Some("0.1.1"));
    assert_eq!(version(i.root(), "previous").as_deref(), Some("0.1.2"));
    assert_eq!(i.uninstall().unwrap(), Outcome::Uninstalled);
    assert!(!f.root().exists());
    assert_eq!([tree(&a), tree(&b)], sources);
}
#[test]
fn each_failed_transition_restores_both_prior_versions_without_source_changes() {
    for failure in ["staged", "validated", "retired", "previous"] {
        let f = Fixture::new();
        let a = f.package(1);
        let b = f.package(2);
        let c = f.package(3);
        let source = tree(&c);
        let mut i = f.install();
        i.install(&a).unwrap();
        i.install(&b).unwrap();
        let current = tree(&i.root().join("current"));
        let previous = tree(&i.root().join("previous"));
        let error = i
            .install_with(&c, |point| {
                if point == failure {
                    Err(format!("injected {point}"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert!(error.contains("prior version restored"), "{error}");
        assert_eq!(tree(&i.root().join("current")), current);
        assert_eq!(tree(&i.root().join("previous")), previous);
        assert_eq!(tree(&c), source);
        assert!(!i.root().join(JOURNAL).exists());
        assert!(!i.root().join("stage").exists());
        assert!(!i.root().join("retired").exists());
    }
}
#[test]
fn interrupted_update_at_every_directory_phase_recovers_and_then_accepts_a_new_update() {
    for phase in 0..=3 {
        let f = Fixture::new();
        let a = f.package(1);
        let b = f.package(2);
        let c = f.package(3);
        let mut i = f.install();
        i.install(&a).unwrap();
        i.install(&b).unwrap();
        let j = Journal {
            schema: 1,
            remove: false,
            old: Some(Bundle::open(&i.root().join("current")).unwrap().fingerprint),
            previous: Some(
                Bundle::open(&i.root().join("previous"))
                    .unwrap()
                    .fingerprint,
            ),
            new: Some(Bundle::open(&c).unwrap().fingerprint),
        };
        i.write_journal(&j).unwrap();
        fs::create_dir(i.root().join("stage")).unwrap();
        for entry in tree(&c) {
            let dest = i.root().join("stage").join(entry.0);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(dest, entry.1).unwrap();
        }
        if phase >= 1 {
            fs::rename(i.root().join("previous"), i.root().join("retired")).unwrap();
        }
        if phase >= 2 {
            fs::rename(i.root().join("current"), i.root().join("previous")).unwrap();
        }
        if phase >= 3 {
            fs::rename(i.root().join("stage"), i.root().join("current")).unwrap();
        }
        drop(i);
        let mut i = f.install();
        assert_eq!(i.recover().unwrap(), Some(Outcome::Recovered));
        assert_eq!(
            version(i.root(), "current").as_deref(),
            Some(if phase == 3 { "0.1.3" } else { "0.1.2" })
        );
        assert_eq!(
            version(i.root(), "previous").as_deref(),
            Some(if phase == 3 { "0.1.2" } else { "0.1.1" })
        );
        assert!(matches!(
            i.install(&c).unwrap(),
            Outcome::Updated | Outcome::Unchanged
        ));
    }
}
#[test]
fn incomplete_stage_is_removed_only_with_its_matching_manifest() {
    for empty in [true, false] {
        let f = Fixture::new();
        let a = f.package(1);
        let b = f.package(2);
        let mut i = f.install();
        i.install(&a).unwrap();
        let source = Bundle::open(&b).unwrap();
        let j = Journal {
            schema: 1,
            remove: false,
            old: Some(Bundle::open(&i.root().join("current")).unwrap().fingerprint),
            previous: None,
            new: Some(source.fingerprint),
        };
        i.write_journal(&j).unwrap();
        fs::create_dir(i.root().join("stage")).unwrap();
        if !empty {
            fs::copy(b.join(MANIFEST), i.root().join("stage").join(MANIFEST)).unwrap();
            fs::copy(
                b.join("vcruntime140.dll"),
                i.root().join("stage/vcruntime140.dll"),
            )
            .unwrap();
        }
        assert_eq!(i.recover().unwrap(), Some(Outcome::Recovered));
        assert!(!i.root().join("stage").exists());
        assert_eq!(version(i.root(), "current").as_deref(), Some("0.1.1"));
    }
}
#[test]
fn corrupt_payload_never_changes_an_existing_installation() {
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let mut i = f.install();
    i.install(&a).unwrap();
    let before = tree(&i.root().join("current"));
    fs::write(b.join("focusview-rust.exe"), b"bad bytes").unwrap();
    assert!(i.install(&b).is_err());
    assert_eq!(tree(&i.root().join("current")), before);
    assert!(!i.root().join(JOURNAL).exists());
}
#[test]
fn modified_and_foreign_installed_files_block_update_and_uninstall_without_deleting_them() {
    for extra in [true, false] {
        let f = Fixture::new();
        let a = f.package(1);
        let b = f.package(2);
        let mut i = f.install();
        i.install(&a).unwrap();
        let changed = i.root().join("current").join(if extra {
            "owner-photo.png"
        } else {
            "focusview-rust.exe"
        });
        fs::write(&changed, b"foreign bytes must survive").unwrap();
        let before = tree(&i.root().join("current"));
        assert!(i.install(&b).is_err());
        assert_eq!(tree(&i.root().join("current")), before);
        assert!(i.uninstall().is_err());
        assert_eq!(tree(&f.root().join("current")), before);
        assert_eq!(fs::read(changed).unwrap(), b"foreign bytes must survive");
    }
}
#[test]
fn foreign_roots_markers_and_newer_journals_are_preserved() {
    let f = Fixture::new();
    fs::create_dir(f.root()).unwrap();
    fs::write(f.root().join("owner.txt"), b"keep").unwrap();
    let before = tree(&f.root());
    assert!(Installation::open(f.root()).is_err());
    assert_eq!(tree(&f.root()), before);
    let other = f.0.join("newer");
    fs::create_dir(&other).unwrap();
    fs::write(other.join(OWNER), b"{\"schema\":99}").unwrap();
    let before = tree(&other);
    assert!(Installation::open(other.clone()).is_err());
    assert_eq!(tree(&other), before);
    let mut i = Installation::open(f.0.join("future-journal")).unwrap();
    fs::write(i.root().join(JOURNAL), b"{\"schema\":99}").unwrap();
    let before = tree(i.root());
    assert!(i.recover().is_err());
    assert_eq!(tree(i.root()), before);
}
#[test]
fn two_installers_cannot_own_the_same_destination() {
    let f = Fixture::new();
    let i = f.install();
    assert!(Installation::open(f.root()).is_err());
    drop(i);
    assert!(Installation::open(f.root()).is_ok());
}
#[test]
fn manifest_rejects_traversal_ads_reserved_case_and_file_directory_collisions() {
    let f = Fixture::new();
    let a = f.package(1);
    let original = Bundle::open(&a).unwrap().manifest;
    for name in [
        "../outside.exe",
        "C:/a.exe",
        "/a.exe",
        "a\\b.exe",
        "a:stream",
        "con.txt",
        "a/LPT1",
        "a./b",
        "a /b",
        "a//b",
        "a/../b",
    ] {
        let mut m = original.clone();
        m.files[0].path = name.into();
        assert!(m.validate().is_err(), "{name}");
    }
    let mut m = original.clone();
    let mut duplicate = m.files[0].clone();
    duplicate.path = duplicate.path.to_ascii_uppercase();
    m.files.push(duplicate);
    assert!(m.validate().is_err());
    let mut m = original.clone();
    m.files.push(Member {
        path: "licenses".into(),
        bytes: 0,
        sha256: digest(b""),
    });
    assert!(m.validate().is_err());
    let mut m = original;
    m.schema = 2;
    assert!(m.validate().is_err());
}
#[test]
fn unknown_or_mutated_staging_files_are_retained_with_the_recovery_journal() {
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let mut i = f.install();
    i.install(&a).unwrap();
    let before = tree(&i.root().join("current"));
    let root = i.root().to_owned();
    let error = i
        .install_with(&b, |point| {
            if point == "staged" {
                fs::write(
                    root.join("stage/foreign.png"),
                    b"preserve staged foreign file",
                )
                .unwrap();
                Err("outside stage change".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert!(error.contains("Recovery evidence retained"));
    assert_eq!(tree(&i.root().join("current")), before);
    assert!(i.root().join(JOURNAL).exists());
    assert_eq!(
        fs::read(i.root().join("stage/foreign.png")).unwrap(),
        b"preserve staged foreign file"
    );
    assert!(i.recover().is_err());
}
#[test]
fn interrupted_uninstall_before_commit_restores_both_versions() {
    for phase in 0..=2 {
        let f = Fixture::new();
        let a = f.package(1);
        let b = f.package(2);
        let mut i = f.install();
        i.install(&a).unwrap();
        i.install(&b).unwrap();
        let j = Journal {
            schema: 1,
            remove: true,
            old: Some(Bundle::open(&i.root().join("current")).unwrap().fingerprint),
            previous: Some(
                Bundle::open(&i.root().join("previous"))
                    .unwrap()
                    .fingerprint,
            ),
            new: None,
        };
        i.write_journal(&j).unwrap();
        if phase >= 1 {
            fs::rename(i.root().join("current"), i.root().join("stage")).unwrap();
        }
        if phase >= 2 {
            fs::rename(i.root().join("previous"), i.root().join("retired")).unwrap();
        }
        // A partially written commit marker is not permission to delete.
        if phase == 2 {
            let expected = digest(&serde_json::to_vec(&j).unwrap());
            fs::write(i.root().join(REMOVE_COMMITTED), &expected.as_bytes()[..11]).unwrap();
        }
        drop(i);
        let mut i = f.install();
        assert_eq!(i.recover().unwrap(), Some(Outcome::Recovered));
        assert_eq!(version(i.root(), "current").as_deref(), Some("0.1.2"));
        assert_eq!(version(i.root(), "previous").as_deref(), Some("0.1.1"));
    }
}
#[test]
fn interrupted_committed_uninstall_finishes_only_the_verified_remaining_inventory() {
    let f = Fixture::new();
    let a = f.package(1);
    let mut i = f.install();
    i.install(&a).unwrap();
    let j = Journal {
        schema: 1,
        remove: true,
        old: Some(Bundle::open(&i.root().join("current")).unwrap().fingerprint),
        previous: None,
        new: None,
    };
    i.write_journal(&j).unwrap();
    fs::rename(i.root().join("current"), i.root().join("stage")).unwrap();
    fs::write(
        i.root().join(REMOVE_COMMITTED),
        digest(&serde_json::to_vec(&j).unwrap()),
    )
    .unwrap();
    fs::remove_file(i.root().join("stage/vcruntime140.dll")).unwrap();
    drop(i);
    let mut i = f.install();
    assert_eq!(i.recover().unwrap(), Some(Outcome::Uninstalled));
    assert!(!i.root().join("stage").exists());
    assert_eq!(i.uninstall().unwrap(), Outcome::Uninstalled);
    assert!(!f.root().exists());
}
#[cfg(windows)]
#[test]
fn locked_primary_binary_refuses_update_and_uninstall_with_previous_bytes_intact() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let mut i = f.install();
    i.install(&a).unwrap();
    let before = tree(&i.root().join("current"));
    let locked = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(i.root().join("current/focusview-rust.exe"))
        .unwrap();
    assert!(i.install(&b).is_err());
    assert_eq!(tree(&i.root().join("current")), before);
    assert!(i.uninstall().is_err());
    assert_eq!(tree(&f.root().join("current")), before);
    drop(locked);
    assert!(f.install().install(&b).is_ok());
}
#[cfg(windows)]
#[test]
fn reparse_payload_descendant_and_install_ancestor_are_not_followed() {
    use std::os::windows::process::CommandExt;
    fn junction(target: &Path, link: &Path) {
        let output=std::process::Command::new("powershell.exe")
            .args(["-NoProfile","-NonInteractive","-Command","$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:FOCUSVIEW_TEST_JUNCTION_LINK -Target $env:FOCUSVIEW_TEST_JUNCTION_TARGET | Out-Null"])
            .env("FOCUSVIEW_TEST_JUNCTION_LINK",link)
            .env("FOCUSVIEW_TEST_JUNCTION_TARGET",target)
            .creation_flags(0x08000000).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let f = Fixture::new();
    let a = f.package(1);
    let outside = f.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("owner.txt"), b"keep").unwrap();
    let before = tree(&outside);
    // Real directory junctions exercise Windows reparse points without changing
    // Developer Mode or requiring elevation. Both destinations are owned here.
    junction(&outside, &a.join("linked"));
    assert!(Bundle::open(&a).is_err());
    fs::remove_dir(a.join("linked")).unwrap();
    let linked = f.0.join("linked-root");
    junction(&outside, &linked);
    assert!(Installation::open(linked.join("application")).is_err());
    assert!(!outside.join("application").exists());
    assert_eq!(tree(&outside), before);
    fs::remove_dir(linked).unwrap();
}
#[test]
#[ignore = "Child-process helper; executed explicitly by the running-image acceptance test"]
fn child_holds_installed_executable() {
    let Some(root) = std::env::var_os("FOCUSVIEW_INSTALLER_OWNED_CHILD") else {
        return;
    };
    let root = PathBuf::from(root);
    let canonical = fs::canonicalize(&root).unwrap();
    assert_eq!(
        canonical.parent(),
        Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
    );
    assert!(
        canonical
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-installer-test-")
    );
    fs::write(root.join("child-ready"), b"ready").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !root.join("child-release").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[cfg(windows)]
#[test]
fn actually_running_installed_executable_blocks_update_without_terminating_it() {
    use std::os::windows::process::CommandExt;
    let f = Fixture::new();
    let exe = fs::read(std::env::current_exe().unwrap()).unwrap();
    // A real native executable needs a real app-local CRT, rather than the
    // deliberately tiny bytes used by pure filesystem package fixtures.
    let runtime_path =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/vcruntime140.dll");
    let runtime = fs::read(&runtime_path).unwrap();
    let runtime_time = fs::metadata(&runtime_path).unwrap().modified().unwrap();
    let a = f.package_exe(1, &exe, &runtime);
    let b = f.package(2);
    let mut i = f.install();
    i.install(&a).unwrap();
    let mut child = std::process::Command::new(i.root().join("current/focusview-rust.exe"))
        .args([
            "--exact",
            "transaction::tests::child_holds_installed_executable",
            "--ignored",
            "--nocapture",
        ])
        .env("FOCUSVIEW_INSTALLER_OWNED_CHILD", &f.0)
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f.0.join("child-ready").exists() {
        assert!(Instant::now() < deadline);
        if let Some(status) = child.try_wait().unwrap() {
            let output = child.wait_with_output().unwrap();
            fs::write(f.0.join("child-stdout.log"), &output.stdout).unwrap();
            fs::write(f.0.join("child-stderr.log"), &output.stderr).unwrap();
            panic!(
                "Owned child exited before readiness: {status}; stdout/stderr preserved in fixture"
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let before = tree(&i.root().join("current"));
    assert!(i.install(&b).is_err());
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(tree(&i.root().join("current")), before);
    fs::write(f.0.join("child-release"), b"release").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(i.install(&b).unwrap(), Outcome::Updated);
    assert_eq!(fs::read(&runtime_path).unwrap(), runtime);
    assert_eq!(
        fs::metadata(&runtime_path).unwrap().modified().unwrap(),
        runtime_time
    );
}
#[test]
fn verification_and_existing_only_commands_do_not_create_a_missing_destination() {
    let f = Fixture::new();
    let root = f.0.join("not-installed");
    assert!(Installation::verify_existing(&root).is_err());
    assert!(!root.exists());
    assert!(Installation::open_existing(root.clone()).is_err());
    assert!(!root.exists());
}
#[cfg(windows)]
#[test]
fn package_overlap_checks_use_actual_windows_case_aliases_before_creating_anything() {
    let f = Fixture::new();
    let a = f.package(1);
    let before = tree(&a);
    let alias = PathBuf::from(a.to_str().unwrap().to_uppercase()).join("NewInstall");
    assert!(crate::validate_separate(&a, &alias).is_err());
    assert!(!alias.exists());
    let verbatim = PathBuf::from(format!(r"\\?\{}", a.display())).join("NewInstall");
    assert!(crate::validate_separate(&a, &verbatim).is_err());
    assert!(!verbatim.exists());
    assert_eq!(tree(&a), before);
    assert!(crate::validate_separate(&a, &f.root()).is_ok());
    assert!(!f.root().exists());
}
#[cfg(windows)]
#[test]
fn preflight_checks_rename_access_and_releases_handles_before_publication() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let c = f.package(3);
    let mut i = f.install();
    i.install(&a).unwrap();
    i.install(&b).unwrap();
    let root = i.root().to_owned();
    for version in ["current", "previous"] {
        let bundle = Bundle::open(&root.join(version)).unwrap();
        let probe = bundle.reserve().unwrap();
        for name in ["focusview-rust.exe", MANIFEST] {
            let path = root.join(version).join(name);
            assert!(
                OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(&path)
                    .is_err()
            );
            assert!(
                OpenOptions::new()
                    .write(true)
                    .share_mode(7)
                    .open(&path)
                    .is_err()
            );
            assert!(
                OpenOptions::new()
                    .read(true)
                    .share_mode(5)
                    .open(&path)
                    .is_ok()
            );
        }
        drop(probe);
    }
    let outcome = i.install(&c).unwrap();
    assert_eq!(outcome, Outcome::Updated);
    assert_eq!(version(&root, "current").as_deref(), Some("0.1.3"));
    assert_eq!(version(&root, "previous").as_deref(), Some("0.1.2"));
    assert!(!root.join(JOURNAL).exists());
}
#[cfg(windows)]
#[test]
fn a_reader_arriving_after_preflight_preserves_both_versions_through_rollback() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let c = f.package(3);
    let mut i = f.install();
    i.install(&a).unwrap();
    i.install(&b).unwrap();
    let root = i.root().to_owned();
    let current = tree(&root.join("current"));
    let previous = tree(&root.join("previous"));
    let mut reader = None;
    let error = i
        .install_with(&c, |point| {
            if point == "validated" {
                reader = Some(
                    OpenOptions::new()
                        .read(true)
                        .share_mode(1)
                        .open(root.join("current/focusview-rust.exe"))
                        .unwrap(),
                );
            }
            Ok(())
        })
        .unwrap_err();
    assert!(reader.is_some());
    assert!(error.contains("prior version restored"), "{error}");
    assert_eq!(tree(&root.join("current")), current);
    assert_eq!(tree(&root.join("previous")), previous);
    assert!(!root.join(JOURNAL).exists());
    drop(reader);
    assert_eq!(i.install(&c).unwrap(), Outcome::Updated);
}
#[test]
fn interrupted_final_control_removal_recovers_only_from_the_exact_redundant_owner_record() {
    let f = Fixture::new();
    let a = f.package(1);
    let mut i = f.install();
    i.install(&a).unwrap();
    Bundle::open(&i.root().join("current"))
        .unwrap()
        .remove()
        .unwrap();
    fs::remove_file(i.root().join(OWNER)).unwrap();
    drop(i);
    assert_eq!(fs::read(f.root().join(LEASE)).unwrap(), OWNER_BYTES);
    let before = fs::metadata(f.root().join(LEASE))
        .unwrap()
        .modified()
        .unwrap();
    assert!(Installation::verify_existing(&f.root()).is_err());
    assert!(!f.root().join(OWNER).exists());
    let mut recovered = Installation::open_existing(f.root()).unwrap();
    assert_eq!(recovered.inspect().unwrap(), None);
    assert_eq!(
        fs::metadata(recovered.root().join(LEASE))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    assert_eq!(recovered.uninstall().unwrap(), Outcome::Uninstalled);
    assert!(!f.root().exists());
}
#[test]
fn legacy_empty_owned_lease_is_upgraded_without_rewriting_installed_payload() {
    let f = Fixture::new();
    let a = f.package(1);
    let mut i = f.install();
    i.install(&a).unwrap();
    let before = tree(&i.root().join("current"));
    drop(i);
    fs::write(f.root().join(LEASE), b"").unwrap();
    let i = f.install();
    assert_eq!(tree(&i.root().join("current")), before);
    drop(i);
    assert_eq!(fs::read(f.root().join(LEASE)).unwrap(), OWNER_BYTES);
    assert!(f.install().uninstall().is_ok());
}
#[test]
fn a_lease_filename_without_valid_ownership_or_with_foreign_neighbors_is_not_adopted() {
    let f = Fixture::new();
    fs::create_dir(f.root()).unwrap();
    let lease = f.root().join(LEASE);
    fs::write(&lease, b"foreign lease bytes").unwrap();
    let time = fs::metadata(&lease).unwrap().modified().unwrap();
    assert!(Installation::open(f.root()).is_err());
    assert_eq!(fs::read(&lease).unwrap(), b"foreign lease bytes");
    assert_eq!(fs::metadata(&lease).unwrap().modified().unwrap(), time);
    assert!(!f.root().join(OWNER).exists());
    fs::write(&lease, OWNER_BYTES).unwrap();
    let neighbor = f.root().join("owner-photo.png");
    fs::write(&neighbor, b"owned foreign-neighbor probe").unwrap();
    assert!(Installation::open_existing(f.root()).is_err());
    assert!(!f.root().join(OWNER).exists());
    assert_eq!(
        fs::read(&neighbor).unwrap(),
        b"owned foreign-neighbor probe"
    );
    assert_eq!(fs::read(&lease).unwrap(), OWNER_BYTES);
}
#[cfg(windows)]
#[test]
fn a_brief_real_resource_user_releases_before_the_single_update_attempt_publishes() {
    use std::{os::windows::fs::OpenOptionsExt, sync::mpsc};
    let f = Fixture::new();
    let a = f.package(1);
    let b = f.package(2);
    let mut i = f.install();
    i.install(&a).unwrap();
    let file = i.root().join("current/focusview-rust.exe");
    let (ready, waiting) = mpsc::sync_channel(1);
    let user = std::thread::spawn(move || {
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(file)
            .unwrap();
        ready.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        drop(handle);
    });
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    let result = i.install(&b);
    user.join().unwrap();
    assert_eq!(result.unwrap(), Outcome::Updated);
    assert_eq!(version(i.root(), "current").as_deref(), Some("0.1.2"));
    assert_eq!(version(i.root(), "previous").as_deref(), Some("0.1.1"));
}
