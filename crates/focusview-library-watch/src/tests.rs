use super::*;
use notify::event::{CreateKind, ModifyKind};
use std::fs;

#[test]
fn drop_joins_the_actual_os_subscription_owner_before_returning() {
    let base = std::env::temp_dir().join(format!(
        "focusview-watch-drop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let root = base.canonicalize().unwrap();
    let monitor = Monitor::start().unwrap();
    let shared = monitor.state.clone();
    monitor.set_roots(vec![root]).unwrap();
    await_change(&monitor);
    drop(monitor);
    assert_eq!(
        Arc::strong_count(&shared),
        1,
        "subscription owner/callback still retains state after Drop"
    );
    assert_eq!(base.parent(), Some(std::env::temp_dir().as_path()));
    assert!(
        base.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-watch-drop-")
    );
    fs::remove_dir(&base).unwrap();
}

#[test]
fn an_unavailable_root_recovers_after_explicit_watch_toggle_and_receives_new_events() {
    let base = std::env::temp_dir().join(format!(
        "focusview-watch-recovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&base).unwrap();
    let base = base.canonicalize().unwrap();
    let root = base.join("offline");
    let mut monitor = Monitor::start().unwrap();
    monitor.set_roots(vec![root.clone()]).unwrap();
    let failed = await_change(&monitor);
    assert!(failed.paths.is_none());
    assert!(monitor.status().contains("could not be watched"));
    fs::create_dir(&root).unwrap();
    monitor.set_roots(vec![]).unwrap();
    monitor.set_roots(vec![root.clone()]).unwrap();
    let recovered = await_change(&monitor);
    assert!(recovered.paths.is_none());
    assert_eq!(path_key(&recovered.root), path_key(&root));
    assert!(monitor.status().starts_with("Watching folders"));
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/new.jpg"), b"owned fixture").unwrap();
    let event = await_change(&monitor);
    assert!(
        event
            .paths
            .as_ref()
            .unwrap()
            .iter()
            .any(|p| path_key(p) == path_key(&root.join("nested/new.jpg")))
    );
    stop(&mut monitor);
    assert_eq!(
        fs::read(root.join("nested/new.jpg")).unwrap(),
        b"owned fixture"
    );
    assert!(
        base.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-watch-recovery-")
    );
    assert_eq!(
        base.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    fs::remove_dir_all(base).unwrap();
}
fn root() -> PathBuf {
    std::env::temp_dir()
        .join("focusview-watch-unit")
        .join("media")
}
fn event(path: PathBuf) -> notify::Result<Event> {
    Ok(Event::new(EventKind::Create(CreateKind::File)).add_path(path))
}
#[test]
fn debounce_burst_bound_stale_epoch_internal_exclusions_and_root_identity() {
    let r = root();
    let now = Instant::now();
    let mut s = State {
        epoch: 7,
        roots: vec![r.clone()],
        ..Default::default()
    };
    absorb(&mut s, 6, event(r.join("stale.jpg")), now);
    assert!(s.pending.is_empty());
    absorb(
        &mut s,
        7,
        event(r.with_file_name("media-other").join("outside.jpg")),
        now,
    );
    assert!(s.pending.is_empty());
    absorb(&mut s, 7, event(r.join(".focusview-work/temp.jpg")), now);
    assert!(s.pending.is_empty());
    for i in 0..10_000 {
        absorb(&mut s, 7, event(r.join(format!("photo{i}.jpg"))), now);
    }
    assert_eq!(s.pending.len(), 1);
    let p = s.pending.values().next().unwrap();
    assert_eq!(p.change.epoch, 7);
    assert_eq!(p.first, now);
    absorb(&mut s, 7, Err(notify::Error::generic("overflow")), now);
    assert_eq!(s.pending.len(), 1);
}
#[test]
fn settle_deadline_retry_budget_and_removed_root_hints_are_bounded() {
    let r = root();
    // Pure scheduling test: no OS registration thread racing the fake clock.
    let (wake, _rx) = mpsc::sync_channel(1);
    let mut m = Monitor {
        state: Arc::new(Mutex::new(State::default())),
        stop: Arc::new(AtomicBool::new(false)),
        wake,
        handle: None,
    };
    m.set_roots(vec![r.clone()]).unwrap();
    {
        let mut s = m.state.lock().unwrap();
        s.pending.clear();
        let past = Instant::now() - MAX_SETTLE;
        queue(&mut s, r.clone(), past);
        s.pending.values_mut().next().unwrap().last = Instant::now();
    }
    let mut change = m.take_due().unwrap();
    assert!(m.take_due().is_none());
    for attempt in 0..3 {
        change.attempt = attempt;
        m.retry(change.clone());
        let mut s = m.state.lock().unwrap();
        assert_eq!(s.pending.len(), 1);
        s.pending.clear();
    }
    change.attempt = 3;
    m.retry(change.clone());
    assert!(m.state.lock().unwrap().pending.is_empty());
    assert!(m.status().contains("paused"));
    m.set_roots(vec![]).unwrap();
    m.retry(change);
    assert!(m.state.lock().unwrap().pending.is_empty());
    stop(&mut m);
}
fn stop(m: &mut Monitor) {
    m.begin_shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !m.finish() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn await_change(m: &Monitor) -> Change {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(c) = m.take_due() {
            return c;
        }
        assert!(Instant::now() < deadline, "No OS folder notification");
        std::thread::sleep(Duration::from_millis(20));
    }
}
#[test]
fn actual_recursive_os_watch_tracks_create_rename_modify_delete_and_releases_root() {
    let base = std::env::temp_dir().join(format!(
        "focusview-watch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let r = base.join("media");
    fs::create_dir_all(r.join("nested")).unwrap();
    let r = r.canonicalize().unwrap();
    let mut m = Monitor::start().unwrap();
    m.set_roots(vec![r.clone()]).unwrap();
    assert_eq!(path_key(&await_change(&m).root), path_key(&r));
    let p = r.join("nested/created.jpg");
    fs::write(&p, b"one").unwrap();
    let created = await_change(&m);
    assert!(
        created
            .paths
            .as_ref()
            .unwrap()
            .iter()
            .any(|path| path_key(path) == path_key(&p))
    );
    let q = r.join("nested/renamed.jpg");
    fs::rename(&p, &q).unwrap();
    let renamed = await_change(&m);
    for expected in [&p, &q] {
        assert!(
            renamed
                .paths
                .as_ref()
                .unwrap()
                .iter()
                .any(|path| path_key(path) == path_key(expected))
        );
    }
    fs::write(&q, b"modified").unwrap();
    assert!(await_change(&m).paths.is_some());
    fs::remove_file(&q).unwrap();
    assert!(
        await_change(&m)
            .paths
            .as_ref()
            .unwrap()
            .iter()
            .any(|path| path_key(path) == path_key(&q))
    );
    stop(&mut m);
    assert!(m.handle.is_none());
    // Explicitly scoped, generated temporary tree only.
    assert!(
        base.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("focusview-watch-")
    );
    assert!(base.is_absolute());
    assert_eq!(
        base.canonicalize().unwrap().parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn access_events_do_not_trigger_self_refresh() {
    let r = root();
    let mut s = State {
        epoch: 1,
        roots: vec![r.clone()],
        ..Default::default()
    };
    let e = Event::new(EventKind::Access(notify::event::AccessKind::Read))
        .add_path(r.join("photo.jpg"));
    absorb(&mut s, 1, Ok(e), Instant::now());
    assert!(s.pending.is_empty());
    absorb(
        &mut s,
        1,
        Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(r.join("photo.jpg"))),
        Instant::now(),
    );
    assert_eq!(s.pending.len(), 1);
}
#[test]
fn notification_paths_coalesce_until_overflow_then_retain_full_recovery() {
    let r = root();
    let now = Instant::now();
    let mut s = State {
        epoch: 1,
        roots: vec![r.clone()],
        ..Default::default()
    };
    for _ in 0..10 {
        absorb(&mut s, 1, event(r.join("same.jpg")), now);
    }
    assert_eq!(
        s.pending
            .values()
            .next()
            .unwrap()
            .change
            .paths
            .as_ref()
            .unwrap(),
        &[r.join("same.jpg")]
    );
    for i in 0..255 {
        absorb(&mut s, 1, event(r.join(format!("new{i}.jpg"))), now);
    }
    assert_eq!(
        s.pending
            .values()
            .next()
            .unwrap()
            .change
            .paths
            .as_ref()
            .unwrap()
            .len(),
        256
    );
    absorb(&mut s, 1, event(r.join("overflow.jpg")), now);
    assert!(s.pending.values().next().unwrap().change.paths.is_none());
    absorb(&mut s, 1, event(r.join("later.jpg")), now);
    assert!(s.pending.values().next().unwrap().change.paths.is_none());
}

#[test]
fn oversized_hint_text_falls_back_without_retaining_the_unbounded_paths() {
    let r = root();
    let mut s = State {
        epoch: 1,
        roots: vec![r.clone()],
        ..Default::default()
    };
    let long = r.join("x".repeat(MAX_HINT_UNITS + 1));
    queue_paths(&mut s, r, Some(vec![long]), Instant::now());
    assert!(s.pending.values().next().unwrap().change.paths.is_none());
}

#[test]
fn failed_path_retry_and_new_events_are_not_lost_during_coalescing() {
    let (wake, _rx) = mpsc::sync_channel(1);
    let mut m = Monitor {
        state: Arc::new(Mutex::new(State::default())),
        stop: Arc::new(AtomicBool::new(false)),
        wake,
        handle: None,
    };
    let r = root();
    m.set_roots(vec![r.clone()]).unwrap();
    let change = Change {
        root: r.clone(),
        paths: Some(vec![r.join("failed.jpg")]),
        epoch: m.state.lock().unwrap().epoch,
        attempt: 0,
    };
    {
        let mut s = m.state.lock().unwrap();
        queue_paths(
            &mut s,
            r.clone(),
            Some(vec![r.join("newer.jpg")]),
            Instant::now() - MAX_SETTLE,
        );
    }
    m.retry(change);
    assert!(m.take_due().unwrap().paths.is_none());
    stop(&mut m);
}
#[test]
fn oldest_pending_root_is_fair_and_stopped_monitor_rejects_work() {
    let (wake, _rx) = mpsc::sync_channel(1);
    let mut m = Monitor {
        state: Arc::new(Mutex::new(State::default())),
        stop: Arc::new(AtomicBool::new(false)),
        wake,
        handle: None,
    };
    let a = root().join("a");
    let z = root().join("z");
    m.set_roots(vec![a.clone(), z.clone()]).unwrap();
    {
        let mut s = m.state.lock().unwrap();
        let past = Instant::now() - MAX_SETTLE - Duration::from_secs(2);
        queue(&mut s, z.clone(), past);
        queue(&mut s, a, past + Duration::from_secs(1));
    }
    assert_eq!(m.take_due().unwrap().root, z);
    stop(&mut m);
    assert!(m.take_due().is_none());
    assert!(m.set_roots(vec![root()]).is_err());
}
