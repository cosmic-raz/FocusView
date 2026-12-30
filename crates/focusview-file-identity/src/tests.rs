use super::*;

#[test]
fn exact_object_matching_ignores_editable_birth_but_refuses_other_formats_volumes_and_invalid_keys()
{
    let original = FileIdentity {
        volume: 7,
        file: [1; 16],
        format: 1,
        birth_ns: 1,
    };
    let mut observed = original;
    observed.birth_ns = 2;
    assert_ne!(original, observed);
    assert!(original.same_file_object(observed));
    assert!(!original.proves_different_file(observed));
    observed.volume += 1;
    assert!(!original.same_file_object(observed));
    assert!(original.proves_different_file(observed));
    observed = original;
    observed.format = 2;
    observed.file[8..].fill(0);
    assert!(observed.valid());
    assert!(!original.same_file_object(observed));
    assert!(
        !original.proves_different_file(observed),
        "incomparable is different from a proved same object"
    );
    observed = original;
    observed.file = [0; 16];
    assert!(!observed.same_file_object(observed));
}

#[test]
fn invalid_or_unsupported_serialized_keys_are_refused() {
    let mut id = FileIdentity {
        volume: 7,
        file: [1; 16],
        format: 1,
        birth_ns: 1,
    };
    assert!(id.valid());
    id.file = [0; 16];
    assert!(!id.valid());
    id.file = [255; 16];
    assert!(!id.valid());
    id.file = [1; 16];
    id.format = 2;
    assert!(!id.valid());
    id.file[8..].fill(0);
    assert!(id.valid());
    id.volume = u64::MAX;
    assert!(!id.valid());
    id.volume = 7;
    id.format = 3;
    assert!(!id.valid());
}

#[test]
fn reparse_tag_classifier_allows_cloud_and_onedrive_but_rejects_links_and_unknown_tags() {
    // Reject symlinks, mount points/junctions, and AppExecLink aliases.
    for disallowed in [
        IO_REPARSE_TAG_SYMLINK,
        IO_REPARSE_TAG_MOUNT_POINT,
        IO_REPARSE_TAG_APPEXECLINK,
        0,
        0xA000_001D, // IO_REPARSE_TAG_LX_SYMLINK
        0x8000_0013, // IO_REPARSE_TAG_DEDUP
        0x8000_0017, // IO_REPARSE_TAG_WOF
        0x9000_001B, // Non-cloud tag near IO_REPARSE_TAG_CLOUD
        0xFFFF_FFFF,
    ] {
        assert!(
            !is_cloud_reparse_tag(disallowed),
            "tag {disallowed:#010x} must not be classified as cloud"
        );
        assert!(
            is_disallowed_reparse_tag(disallowed),
            "tag {disallowed:#010x} must be disallowed"
        );
    }

    // Allow all 16 Microsoft Cloud Files variants (IO_REPARSE_TAG_CLOUD..CLOUD_F) and OneDrive.
    for variant in 0..=0xFu32 {
        let tag = IO_REPARSE_TAG_CLOUD | (variant << 12);
        assert!(
            is_cloud_reparse_tag(tag),
            "cloud tag {tag:#010x} must be allowed"
        );
        assert!(
            !is_disallowed_reparse_tag(tag),
            "cloud tag {tag:#010x} must not be disallowed"
        );
    }
    assert!(is_cloud_reparse_tag(IO_REPARSE_TAG_ONEDRIVE));
    assert!(!is_disallowed_reparse_tag(IO_REPARSE_TAG_ONEDRIVE));
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        fs,
        io::ErrorKind,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

            let root = std::env::temp_dir();
            let pid = std::process::id();
            loop {
                let sequence = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
                let path = root.join(format!("focusview-identity-{pid}-{sequence}"));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create test fixture {}: {error}", path.display()),
                }
            }
        }
        fn id(&self, name: &str) -> FileIdentity {
            let p = self.0.join(name);
            capture(&p, &fs::symlink_metadata(&p).unwrap()).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            assert!(
                self.0.is_absolute()
                    && self.0.parent() == Some(std::env::temp_dir().as_path())
                    && self
                        .0
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("focusview-identity-")
            );
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn identity_survives_rename_hardlink_and_same_file_writes() {
        let f = Fixture::new();
        fs::write(f.0.join("before"), b"source").unwrap();
        let before = f.id("before");
        fs::rename(f.0.join("before"), f.0.join("after")).unwrap();
        assert_eq!(f.id("after"), before);
        fs::hard_link(f.0.join("after"), f.0.join("alias")).unwrap();
        assert_eq!(f.id("alias"), before);
        fs::write(f.0.join("after"), b"same file, different content").unwrap();
        assert_eq!(f.id("after"), before);
        assert_eq!(
            fs::read(f.0.join("alias")).unwrap(),
            b"same file, different content"
        );
    }
    #[test]
    fn replacement_and_stale_scan_stamp_cannot_reuse_identity() {
        let f = Fixture::new();
        let p = f.0.join("photo");
        fs::write(&p, b"source").unwrap();
        let old = fs::symlink_metadata(&p).unwrap();
        let id = f.id("photo");
        fs::write(&p, b"changed length").unwrap();
        assert!(capture(&p, &old).is_none());
        fs::rename(&p, f.0.join("moved")).unwrap();
        fs::write(&p, b"source").unwrap();
        assert_ne!(f.id("photo"), id);
        assert_eq!(f.id("moved"), id);
        assert_eq!(fs::read(&p).unwrap(), b"source");
    }
    #[test]
    fn directories_relative_paths_and_missing_sources_are_not_identities() {
        let f = Fixture::new();
        let p = f.0.join("photo");
        fs::write(&p, b"source").unwrap();
        let meta = fs::symlink_metadata(&p).unwrap();
        assert!(capture(Path::new("photo"), &meta).is_none());
        assert!(capture(&f.0, &fs::symlink_metadata(&f.0).unwrap()).is_none());
        assert!(capture(&f.0.join("missing"), &meta).is_none());
        assert_eq!(fs::read(p).unwrap(), b"source");
    }
}
