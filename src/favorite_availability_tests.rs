use super::*;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn favorite_availability_checks_only_requested_kinds_without_changing_sources() {
    let root = std::env::temp_dir().join(format!(
        "focusview-favorite-availability-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let file = root.join("owned.txt");
    std::fs::write(&file, b"synthetic source proof").unwrap();
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    let probes = vec![
        Probe {
            path: file.clone(),
            folder: false,
        },
        Probe {
            path: file.clone(),
            folder: true,
        },
        Probe {
            path: root.clone(),
            folder: true,
        },
        Probe {
            path: root.clone(),
            folder: false,
        },
        Probe {
            path: root.join("missing.png"),
            folder: false,
        },
    ];
    let ctx = egui::Context::default();
    let mut owner = Owner::default();
    until(|| {
        owner.sync(&ctx, probes.clone());
        owner.cache.len() == 5
    });
    assert_eq!(
        probes
            .iter()
            .map(|p| owner.available(&p.path, p.folder).unwrap())
            .collect::<Vec<_>>(),
        vec![true, false, true, false, false]
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"synthetic source proof");
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        before
    );
    owner.hide();
    until(|| {
        owner.poll(&ctx);
        owner.task.is_none()
    });
    assert!(owner.cache.is_empty());
    let resolved = root.canonicalize().unwrap();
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
            .starts_with("focusview-favorite-availability-")
    );
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(root).unwrap();
}
#[test]
fn favorite_availability_cancels_between_calls_joins_and_discards_late_results() {
    let ctx = egui::Context::default();
    let probes: Vec<_> = (0..32)
        .map(|i| Probe {
            path: PathBuf::from(format!(r"C:\owned\{i}")),
            folder: false,
        })
        .collect();
    let (enter, entered) = mpsc::sync_channel(1);
    let (release, blocked) = mpsc::sync_channel(1);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let task = Task::start_with(probes.clone(), ctx.clone(), move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        enter.send(()).unwrap();
        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        true
    })
    .unwrap();
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut owner = Owner {
        task: Some(task),
        wanted: probes,
        active: true,
        ..Default::default()
    };
    assert_eq!(owner.guard_close(true), Some(false));
    release.send(()).unwrap();
    until(|| {
        owner.poll(&ctx);
        owner.task.is_none()
    });
    assert!(owner.cache.is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(
        Task::start(
            vec![
                Probe {
                    path: PathBuf::new(),
                    folder: false
                };
                33
            ],
            ctx
        )
        .is_err()
    );
}
#[test]
fn favorite_availability_visible_cache_is_bounded_and_failed_task_does_not_spin() {
    let ctx = egui::Context::default();
    let probes: Vec<_> = (0..100)
        .map(|i| Probe {
            path: PathBuf::from(format!(r"C:\owned\{i}")),
            folder: false,
        })
        .collect();
    let task = Task::start_with(vec![probes[0].clone()], ctx.clone(), |_| {
        panic!("Intentional isolated probe failure")
    })
    .unwrap();
    let mut owner = Owner {
        task: Some(task),
        active: true,
        ..Default::default()
    };
    until(|| {
        owner.poll(&ctx);
        owner.task.is_none()
    });
    assert!(owner.failed());
    owner.sync(&ctx, probes.clone());
    assert_eq!(owner.wanted.len(), 32);
    assert!(owner.task.is_none());
    owner.hide();
    owner.sync(&ctx, probes);
    assert!(!owner.failed());
    until(|| {
        owner.poll(&ctx);
        owner.task.is_none()
    });
    assert!(owner.cache.len() <= 32);
}
