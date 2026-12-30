use super::*;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "focusview-external-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self { root }
    }
    fn file(&self, relative: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"synthetic non-executable proof").unwrap();
        path
    }
    fn roots(&self) -> Roots {
        Roots {
            program_files: Some(self.root.join("ProgramFiles")),
            local_app_data: Some(self.root.join("Local")),
            system: Some(self.root.join("System")),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Preserved external fixture:{}", self.root.display());
            return;
        }
        let resolved = self.root.canonicalize().unwrap();
        assert_eq!(
            resolved.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            resolved
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-external-")
        );
        fs::remove_dir_all(resolved).unwrap();
    }
}
#[test]
fn external_app_discovery_keeps_original_precedence_aliases_and_source_bytes() {
    let f = Fixture::new();
    let registered = f.file("Registered/photoshop.exe");
    f.file("ProgramFiles/Adobe/Adobe Photoshop 2026/Photoshop.exe");
    let illustrator = f.file(
        "ProgramFiles/Adobe/Adobe Illustrator 2027/Support Files/Contents/Windows/Illustrator.exe",
    );
    let paint = f.file("System/mspaint.exe");
    let capcut = f.file("Local/CapCut/Apps/2.0/CapCut/CapCut.exe");
    f.file("Local/CapCut/Apps/1.0/CapCut.exe");
    let affinity = f.file("ProgramFiles/Affinity/Photo 2/AffinityPhoto2.exe");
    let gimp = f.file("ProgramFiles/GIMP 3/bin/gimp-3.0.exe");
    let before = fs::metadata(&registered).unwrap().modified().unwrap();
    let mut requests = Vec::new();
    let found = detect(&f.roots(), &AtomicBool::new(false), |names, _| {
        requests.push(
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        );
        Ok((names[0] == "Photoshop.exe").then(|| registered.clone()))
    })
    .unwrap();
    assert_eq!(
        found
            .apps
            .iter()
            .map(|a| a.executable.clone())
            .collect::<Vec<_>>(),
        vec![
            registered.clone(),
            illustrator,
            paint,
            capcut,
            affinity,
            gimp
        ]
    );
    assert!(!found.limited);
    assert_eq!(requests.len(), 6);
    assert_eq!(
        found.apps.iter().map(|a| a.order).collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        fs::read(&registered).unwrap(),
        b"synthetic non-executable proof"
    );
    assert_eq!(
        fs::metadata(&registered).unwrap().modified().unwrap(),
        before
    );
}
#[test]
fn directory_budget_is_explicit_and_cancel_refuses_before_discovery() {
    let f = Fixture::new();
    let base = f.root.join("many");
    fs::create_dir(&base).unwrap();
    for i in 0..513 {
        fs::create_dir(base.join(format!("folder-{i}"))).unwrap();
    }
    let mut limited = false;
    let dirs = directories(&base, "", true, true, &AtomicBool::new(false), &mut limited).unwrap();
    assert_eq!(dirs.len(), 512);
    assert!(limited);
    let stopped = AtomicBool::new(true);
    assert!(
        detect(&f.roots(), &stopped, |_, _| panic!(
            "Cancelled discovery must not inspect registration"
        ))
        .is_err()
    );
}
#[test]
fn cancelled_disabled_missing_and_wrong_extension_handoffs_never_launch_a_process() {
    let f = Fixture::new();
    let source = f.file("source.png");
    let executable = f.file("app.exe");
    let app = App {
        display_name: "Owned dummy".into(),
        executable,
        enabled: true,
        order: 0,
    };
    assert!(
        crate::launch(&app, &source, &AtomicBool::new(true))
            .unwrap_err()
            .contains("cancelled")
    );
    let disabled = App {
        enabled: false,
        ..app.clone()
    };
    assert!(
        crate::launch(&disabled, &source, &AtomicBool::new(false))
            .unwrap_err()
            .contains("disabled")
    );
    assert!(
        crate::launch(&app, &f.root.join("missing.png"), &AtomicBool::new(false))
            .unwrap_err()
            .contains("source file")
    );
    let missing = App {
        executable: f.root.join("missing.exe"),
        ..app.clone()
    };
    assert!(
        crate::launch(&missing, &source, &AtomicBool::new(false))
            .unwrap_err()
            .contains("unavailable")
    );
    let invalid = App {
        executable: source.clone(),
        ..app
    };
    assert!(crate::launch(&invalid, &source, &AtomicBool::new(false)).is_err());
    assert!(crate::choose(0, &source, &AtomicBool::new(true)).is_err());
    assert!(crate::choose(0, &f.root.join("missing.png"), &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(source).unwrap(), b"synthetic non-executable proof");
}
