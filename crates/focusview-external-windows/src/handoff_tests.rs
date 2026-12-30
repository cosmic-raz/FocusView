use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::AtomicU64,
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-native-handoff-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("owned বাংলা.png"),
            b"Owned file for StorageFile metadata; never decoded or shared.",
        )
        .unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = self.0.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-native-handoff-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn view_handoff_clipboard_packet_rejects_missing_owner_window_without_mutating_source() {
    let f = Fixture::new();
    let path = f.0.join("owned বাংলা.png");
    let original = fs::read(&path).unwrap();
    let packet = prepare_clipboard_image(&path, &AtomicBool::new(false)).unwrap();
    assert!(copy_clipboard_image(0, packet, &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
}
#[test]
fn view_handoff_native_cancellation_and_missing_sources_stop_before_external_effects() {
    let fixture = Fixture::new();
    let path = fixture.0.join("proved-absent.png");
    assert!(!path.exists());
    for kind in Handoff::ALL {
        assert!(execute(kind, &path, None, &AtomicBool::new(true)).is_err());
        assert!(execute(kind, &path, None, &AtomicBool::new(false)).is_err());
    }
    let supported = personalization_supported().unwrap();
    eprintln!("read-only personalization supported={supported}; no setting changed");
}
