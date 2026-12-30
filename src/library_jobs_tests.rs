use super::*;
use std::{
    sync::atomic::AtomicU64,
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "focusview-library-jobs-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("copies")).unwrap();
        Self(path)
    }
    fn image(&self, name: &str, size: [u32; 2]) -> PathBuf {
        let path = self.0.join(name);
        image::RgbaImage::from_fn(size[0], size[1], |x, y| {
            image::Rgba([
                (x % 251) as u8,
                (y % 241) as u8,
                37,
                if x == 0 { 0 } else { 173 },
            ])
        })
        .save(&path)
        .unwrap();
        path
    }
    fn selected(&self, paths: Vec<PathBuf>, kind: Kind) -> Request {
        Request::Selected {
            paths: paths
                .into_iter()
                .map(|path| Captured::capture(path).unwrap())
                .collect(),
            kind,
            destination: (kind != Kind::Recycle).then(|| self.0.join("copies")),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Retained {}", self.0.display());
            return;
        }
        let path = self.0.canonicalize().unwrap();
        assert_eq!(
            path.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("focusview-library-jobs-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}
#[test]
fn captured_copy_and_move_use_existing_no_replace_publication_and_report_actual_renames() {
    let f = Fixture::new();
    let path = f.image("owned বাংলা.png", [7, 5]);
    let original = fs::read(&path).unwrap();
    fs::write(f.0.join("copies/owned বাংলা.png"), b"foreign existing output").unwrap();
    let cancel = AtomicBool::new(false);
    let report = run(
        f.selected(vec![path.clone()], Kind::Copy),
        &cancel,
        &Progress::default(),
    );
    assert_eq!(
        (report.completed, report.failed),
        (1, 0),
        "{}",
        report.effect.message
    );
    assert_eq!(
        fs::read(f.0.join("copies/owned বাংলা.png")).unwrap(),
        b"foreign existing output"
    );
    assert_eq!(fs::read(&report.effect.changed[0]).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), original);
    let report = run(
        f.selected(vec![path.clone()], Kind::Move),
        &cancel,
        &Progress::default(),
    );
    assert_eq!(
        (report.completed, report.failed),
        (1, 0),
        "{}",
        report.effect.message
    );
    assert!(!path.exists());
    assert_eq!(report.effect.renames.len(), 1);
    assert_eq!(report.effect.renames[0].0, path);
    assert_eq!(fs::read(&report.effect.renames[0].1).unwrap(), original);
    let moved = report.effect.renames[0].1.clone();
    let report = run(
        Request::Selected {
            paths: vec![Captured::capture(moved.clone()).unwrap()],
            kind: Kind::Move,
            destination: Some(f.0.join("copies")),
        },
        &cancel,
        &Progress::default(),
    );
    assert_eq!((report.completed, report.skipped, report.failed), (0, 1, 0));
    assert!(moved.exists());
}
#[test]
fn recursive_import_excludes_the_destination_subtree_and_preserves_existing_and_source_bytes() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("nested")).unwrap();
    let a = f.image("a.png", [4, 3]);
    let b = f.image("nested/a.png", [3, 4]);
    fs::write(f.0.join("not-media.txt"), b"not media").unwrap();
    fs::write(f.0.join("copies/a.png"), b"foreign existing image").unwrap();
    let bytes = [fs::read(&a).unwrap(), fs::read(&b).unwrap()];
    let report = run(
        Request::Import {
            source: f.0.clone(),
            destination: f.0.join("copies"),
        },
        &AtomicBool::new(false),
        &Progress::default(),
    );
    assert_eq!(
        (report.completed, report.failed),
        (2, 0),
        "{}",
        report.effect.message
    );
    assert_eq!(
        fs::read(f.0.join("copies/a.png")).unwrap(),
        b"foreign existing image"
    );
    assert_eq!(fs::read(&a).unwrap(), bytes[0]);
    assert_eq!(fs::read(&b).unwrap(), bytes[1]);
    assert!(f.0.join("copies/a_2.png").is_file() && f.0.join("copies/a_3.png").is_file());
    assert_eq!(fs::read_dir(f.0.join("copies")).unwrap().count(), 3);
    assert!(!f.0.join("copies/not-media.txt").exists());
}
#[test]
fn derived_copies_rotate_full_rgba_normalize_formats_and_skip_motion_without_touching_originals() {
    let f = Fixture::new();
    let path = f.image("owned.png", [7, 5]);
    let bytes = fs::read(&path).unwrap();
    let original = image::open(&path).unwrap().into_rgba8();
    let cancel = AtomicBool::new(false);
    fs::write(f.0.join("motion.gif"), b"motion skip marker").unwrap();
    let report = run(
        f.selected(vec![path.clone(), f.0.join("motion.gif")], Kind::Rotate),
        &cancel,
        &Progress::default(),
    );
    assert_eq!(
        (report.completed, report.skipped, report.failed),
        (1, 1, 0),
        "{}",
        report.effect.message
    );
    let rotated = image::open(f.0.join("copies/owned_rotated.png"))
        .unwrap()
        .into_rgba8();
    assert_eq!(rotated, image::imageops::rotate90(&original));
    let report = run(
        f.selected(vec![path.clone()], Kind::Resize1920),
        &cancel,
        &Progress::default(),
    );
    assert_eq!(report.completed, 1);
    assert_eq!(
        image::image_dimensions(f.0.join("copies/owned_1920px.png")).unwrap(),
        (7, 5)
    );
    for format in ExportFormat::ALL {
        let report = run(
            f.selected(vec![path.clone()], Kind::Convert(format)),
            &cancel,
            &Progress::default(),
        );
        assert_eq!(
            (report.completed, report.failed),
            (1, 0),
            "{}",
            report.effect.message
        );
        assert_eq!(
            image::image_dimensions(&report.effect.changed[0]).unwrap(),
            (7, 5)
        );
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        fs::read(f.0.join("motion.gif")).unwrap(),
        b"motion skip marker"
    );
    assert_eq!(long_edge([3840, 2001]), [1920, 1000]);
    assert_eq!(long_edge([3840, 2003]), [1920, 1002]);
    assert_eq!(long_edge([1000, 2000]), [960, 1920]);
}
#[test]
fn cancellation_keeps_committed_outputs_and_never_starts_the_next_item() {
    let f = Fixture::new();
    let a = f.image("a.png", [7, 5]);
    let b = f.image("b.png", [7, 5]);
    let bytes = [fs::read(&a).unwrap(), fs::read(&b).unwrap()];
    let cancel = AtomicBool::new(false);
    let report = run_with_commit(
        f.selected(vec![a.clone(), b.clone()], Kind::Copy),
        &cancel,
        &Progress::default(),
        |_| cancel.store(true, Ordering::Release),
    );
    assert!(report.cancelled);
    assert_eq!((report.completed, report.failed), (1, 0));
    assert_eq!(fs::read(f.0.join("copies/a.png")).unwrap(), bytes[0]);
    assert!(!f.0.join("copies/b.png").exists());
    assert_eq!(fs::read(a).unwrap(), bytes[0]);
    assert_eq!(fs::read(b).unwrap(), bytes[1]);
    let report = run(
        f.selected(vec![f.0.join("a.png")], Kind::Recycle),
        &AtomicBool::new(true),
        &Progress::default(),
    );
    assert_eq!(report.completed, 0);
    assert!(f.0.join("a.png").exists());
}

#[test]
fn captured_file_identity_refuses_a_replacement_even_with_identical_bytes_and_restored_mtime() {
    let f = Fixture::new();
    let path = f.image("selected.png", [7, 5]);
    let captured = Captured::capture(path.clone()).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let bytes = fs::read(&path).unwrap();
    let preserved = f.0.join("previous.bin");
    fs::rename(&path, &preserved).unwrap();
    fs::write(&path, &bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(
        stamp(&fs::metadata(&path).unwrap()),
        (captured.modified_ms, captured.modified_ns)
    );
    #[cfg(windows)]
    {
        assert!(captured.identity.is_some());
        let report = run(
            Request::Selected {
                paths: vec![captured],
                kind: Kind::Move,
                destination: Some(f.0.join("copies")),
            },
            &AtomicBool::new(false),
            &Progress::default(),
        );
        assert_eq!((report.completed, report.failed), (0, 1));
        assert!(report.effect.message.contains("source changed"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(preserved).unwrap(), bytes);
        assert_eq!(fs::read_dir(f.0.join("copies")).unwrap().count(), 0);
    }
}
