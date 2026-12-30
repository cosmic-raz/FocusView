use super::*;
struct Fixture {
    root: PathBuf,
    source: PathBuf,
    pixels: image::RgbaImage,
    bytes: Vec<u8>,
}
impl Fixture {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "focusview-view-handoff-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("owned বাংলা.png");
        let pixels = image::RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([
                (x * 55 + 11) as u8,
                (y * 70 + 9) as u8,
                (x * 11 + y * 7) as u8,
                if x == 0 && y == 1 {
                    0
                } else {
                    (x * 33 + y * 25 + 87) as u8
                },
            ])
        });
        pixels.save(&source).unwrap();
        let bytes = fs::read(&source).unwrap();
        Self {
            root,
            source,
            pixels,
            bytes,
        }
    }
    fn cache(&self) -> PathBuf {
        self.root.join("copies")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let root = self.root.canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-view-handoff-")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn view_handoff_no_operations_passes_the_original_and_cancel_creates_no_output() {
    let f = Fixture::new();
    let input = ModelInput::original(f.source.clone());
    for kind in [Handoff::Print, Handoff::CopyDisplayed] {
        let result = materialize(&input, kind, &f.cache(), &AtomicBool::new(false)).unwrap();
        assert!(!result.generated);
        assert_eq!(result.path, f.source);
    }
    assert!(!f.cache().exists());
    assert!(
        materialize(
            &input,
            Handoff::Wallpaper,
            &f.cache(),
            &AtomicBool::new(true)
        )
        .is_err()
    );
    assert!(!f.cache().exists());
    assert_eq!(fs::read(&f.source).unwrap(), f.bytes);
}
#[test]
fn view_handoff_exports_full_rgba_viewer_then_editor_operations_to_unique_lossless_png() {
    let f = Fixture::new();
    let mut recipe = focusview_edit::Recipe::default();
    recipe
        .geometry
        .push(crate::edit_model::Geometry::FlipHorizontal);
    let sha256 = crate::edit_worker::fingerprint(&f.source, &|| false).unwrap();
    let input = ModelInput {
        path: f.source.clone(),
        edits: Some(focusview_edit::InputEdits::Snapshot {
            recipe,
            source_sha256: sha256,
            orientation: focusview_edit::Orientation::from_parts(1, false),
        }),
    };
    let first = materialize(
        &input,
        Handoff::CopyDisplayed,
        &f.cache(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let second = materialize(&input, Handoff::Print, &f.cache(), &AtomicBool::new(false)).unwrap();
    assert!(first.generated && second.generated);
    assert_ne!(first.path, second.path);
    let expected = image::RgbaImage::from_fn(2, 3, |x, y| *f.pixels.get_pixel(y, x));
    for result in [first, second] {
        assert_eq!(image::open(result.path).unwrap().into_rgba8(), expected);
    }
    assert_eq!(fs::read(&f.source).unwrap(), f.bytes);
}
#[test]
fn view_handoff_personalization_always_prepares_a_jpeg_and_snapshot_hash_refuses_restored_stamp_changes()
 {
    let f = Fixture::new();
    let input = ModelInput::original(f.source.clone());
    for kind in [Handoff::Wallpaper, Handoff::LockScreen] {
        let result = materialize(&input, kind, &f.cache(), &AtomicBool::new(false)).unwrap();
        assert!(result.generated);
        assert_eq!(result.path.extension().unwrap(), "jpg");
        assert_eq!(image::image_dimensions(result.path).unwrap(), (3, 2));
    }
    assert_eq!(fs::read(&f.source).unwrap(), f.bytes);
    let original = fs::metadata(&f.source).unwrap();
    let hash = crate::edit_worker::fingerprint(&f.source, &|| false).unwrap();
    let input = ModelInput {
        path: f.source.clone(),
        edits: Some(focusview_edit::InputEdits::Snapshot {
            recipe: Default::default(),
            source_sha256: hash,
            orientation: Default::default(),
        }),
    };
    let mut changed = f.bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&f.source, changed).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&f.source)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(original.modified().unwrap()))
        .unwrap();
    let before = fs::read_dir(f.cache()).unwrap().count();
    let error = materialize(
        &input,
        Handoff::CopyDisplayed,
        &f.cache(),
        &AtomicBool::new(false),
    )
    .err()
    .unwrap();
    assert!(error.contains("source changed"));
    assert_eq!(fs::read_dir(f.cache()).unwrap().count(), before);
}
