//! Explicit bounded real-filesystem/watch/catalog soak on a NEW owned directory.
//! All generated media and catalogs are retained. No personal media or models.
use focusview_library::{Command, Entry, Event, Limits, MediaPolicy, Query, Service, Store, View};
use focusview_library_watch::Monitor;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn ready(service: &Service) -> Result<View> {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(event) = service.poll() {
            return match event {
                Event::Ready(view) => Ok(view),
                Event::Error { message, .. } => Err(message.into()),
                _ => Err("Unexpected selection reply".into()),
            };
        }
        if Instant::now() > end {
            return Err("Catalog response exceeded 30 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn run(service: &Service, command: Command) -> Result<View> {
    service.submit(command)?;
    ready(service)
}
fn settle(service: &Service, monitor: &Monitor) -> Result<usize> {
    let end = Instant::now() + Duration::from_secs(30);
    let mut quiet = Instant::now();
    let mut full = 0;
    loop {
        if let Some(change) = monitor.take_due() {
            let command = if let Some(paths) = change.paths {
                Command::ReconcilePaths {
                    root: change.root,
                    paths,
                }
            } else {
                full += 1;
                Command::ReconcileRoot(change.root)
            };
            run(service, command)?;
            quiet = Instant::now();
        }
        if quiet.elapsed() >= Duration::from_millis(1100) {
            return Ok(full);
        }
        if Instant::now() > end {
            return Err("Watch did not settle within 30 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn entries(service: &Service) -> Result<BTreeMap<PathBuf, Entry>> {
    let mut offset = 0;
    let mut all = BTreeMap::new();
    loop {
        let view = run(
            service,
            Command::Query(Query {
                offset,
                ..Default::default()
            }),
        )?;
        let total = view.matches;
        for entry in view.entries {
            all.insert(entry.path.clone(), entry);
        }
        if all.len() == total {
            return Ok(all);
        }
        offset += focusview_library::PAGE_SIZE;
        if offset > 2000 {
            return Err("Unexpected catalog growth".into());
        }
    }
}
fn actual(root: &Path, bytes: &[u8], all: &mut BTreeMap<PathBuf, u64>) -> Result<()> {
    for item in fs::read_dir(root)? {
        let item = item?;
        let meta = fs::symlink_metadata(item.path())?;
        if meta.file_type().is_symlink() {
            return Err("Unexpected link in owned fixture".into());
        }
        if meta.is_dir() {
            actual(&item.path(), bytes, all)?;
        } else {
            if fs::read(item.path())? != bytes {
                return Err("Generated fixture bytes changed".into());
            }
            all.insert(item.path().canonicalize()?, meta.len());
        }
    }
    Ok(())
}
fn shutdown(service: &mut Service) -> Result<()> {
    service.begin_shutdown();
    let end = Instant::now() + Duration::from_secs(30);
    while !service.finish() {
        if Instant::now() > end {
            return Err("Catalog shutdown exceeded 30 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 3 {
        return Err(
            "NEW owned run directory, disposable input PNG, duration seconds (60..3600)".into(),
        );
    }
    let target = PathBuf::from(&args[0]);
    let source = PathBuf::from(&args[1]);
    let seconds: u64 = args[2].to_str().ok_or("Invalid seconds")?.parse()?;
    if !(60..=3600).contains(&seconds) || !target.is_absolute() || !source.is_absolute() {
        return Err("Invalid bounded absolute inputs".into());
    }
    let parent = target
        .parent()
        .ok_or("Missing owned parent")?
        .canonicalize()?;
    if parent.file_name().unwrap() != "m6-watch-recovery-20261030"
        || parent.parent().unwrap().file_name().unwrap() != "artifacts"
    {
        return Err("Owned artifact parent required".into());
    }
    let bytes = fs::read(&source)?;
    if bytes.is_empty() || bytes.len() > 1024 * 1024 {
        return Err("Small disposable fixture required".into());
    }
    fs::create_dir(&target)?;
    let target = target.canonicalize()?;
    let a = target.join("a");
    let b = target.join("b");
    let offline = target.join("offline-b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    fs::create_dir(a.join("nested"))?;
    let sentinel = a.join("sentinel.png");
    fs::write(&sentinel, &bytes)?;
    let sentinel = sentinel.canonicalize()?;
    let store = target.join("catalog.ron");
    let policy = MediaPolicy {
        extensions: vec!["png".into()],
        video: vec![],
        audio: vec![],
    };
    let mut service = Service::start(store.clone(), policy.clone(), Limits::default())?;
    ready(&service)?;
    run(&service, Command::RebuildRoot(a.clone()))?;
    run(&service, Command::RebuildRoot(b.clone()))?;
    run(&service, Command::SetRating(sentinel.clone(), 5))?;
    run(
        &service,
        Command::SetTags(sentinel.clone(), vec!["soak sentinel".into()]),
    )?;
    let mut monitor = Some(Monitor::start()?);
    monitor
        .as_ref()
        .unwrap()
        .set_roots(vec![a.clone(), b.clone()])?;
    let mut full = settle(&service, monitor.as_ref().unwrap())?;
    let mut log = fs::File::create_new(target.join("cycles.jsonl"))?;
    let started = Instant::now();
    let mut cycles = 0;
    let mut toggles = 0;
    let mut offline_checks = 0;
    let mut queries = 0;
    while started.elapsed() < Duration::from_secs(seconds) {
        let first = a.join("nested").join(format!("cycle-{cycles:06}.png"));
        let moved = b.join(format!("moved-{cycles:06}.png"));
        fs::write(&first, &bytes)?;
        full += settle(&service, monitor.as_ref().unwrap())?;
        if cycles % 10 == 0 {
            run(&service, Command::SetRating(first.canonicalize()?, 3))?;
        }
        assert_eq!(first.parent().unwrap(), a.join("nested"));
        assert_eq!(moved.parent(), Some(b.as_path()));
        fs::rename(&first, &moved)?;
        if cycles % 20 == 0 {
            for n in 0..300 {
                let path = a.join(format!("burst-{n:03}.png"));
                fs::write(path, &bytes)?;
            }
        }
        full += settle(&service, monitor.as_ref().unwrap())?;
        let saved = entries(&service)?;
        queries += saved.len().div_ceil(focusview_library::PAGE_SIZE);
        let mut expected = BTreeMap::new();
        actual(&a, &bytes, &mut expected)?;
        actual(&b, &bytes, &mut expected)?;
        assert_eq!(saved.len(), expected.len());
        for (path, len) in &expected {
            assert_eq!(saved[path].bytes, *len);
        }
        assert_eq!(saved[&sentinel].rating, 5);
        assert_eq!(saved[&sentinel].tags, ["soak sentinel"]);
        assert_eq!(
            saved[&moved.canonicalize()?].rating,
            0,
            "Cross-root annotations must not be guessed"
        );
        if cycles % 25 == 0 {
            drop(monitor.take());
            toggles += 1;
            let prior = fs::read(&store)?;
            assert_eq!(b.parent(), Some(target.as_path()));
            assert_eq!(offline.parent(), Some(target.as_path()));
            assert!(!offline.exists());
            fs::rename(&b, &offline)?;
            service.submit(Command::ReconcileRoot(b.clone()))?;
            assert!(ready(&service).is_err());
            assert_eq!(fs::read(&store)?, prior);
            assert!(!b.exists());
            fs::rename(&offline, &b)?;
            offline_checks += 1;
            monitor = Some(Monitor::start()?);
            monitor
                .as_ref()
                .unwrap()
                .set_roots(vec![a.clone(), b.clone()])?;
            full += settle(&service, monitor.as_ref().unwrap())?;
        }
        cycles += 1;
        writeln!(
            log,
            "{}",
            serde_json::json!({"cycle":cycles,"seconds":started.elapsed().as_secs_f64(),"files":saved.len(),"full_reconciliations":full,"toggles":toggles,"offline_preservation":offline_checks})
        )?;
        log.flush()?;
    }
    drop(monitor.take());
    shutdown(&mut service)?;
    drop(service);
    let stored = fs::read(&store)?;
    let (lease, catalog) = Store::open(store.clone(), Limits::default())?;
    assert_eq!(
        catalog
            .entries
            .iter()
            .find(|e| e.path == sentinel)
            .unwrap()
            .rating,
        5
    );
    drop(lease);
    assert_eq!(fs::read(&store)?, stored);
    let mut service = Service::start(store.clone(), policy, Limits::default())?;
    let reopened = ready(&service)?;
    assert_eq!(reopened.total, catalog.entries.len());
    assert_eq!(reopened.generation, catalog.generation);
    assert_eq!(fs::read(&store)?, stored);
    shutdown(&mut service)?;
    assert_eq!(fs::read(source)?, bytes);
    let proof = serde_json::json!({"duration_requested_seconds":seconds,"actual_seconds":started.elapsed().as_secs_f64(),"cycles":cycles,"files":catalog.entries.len(),"query_pages":queries,"full_reconciliations":full,"toggle_and_unavailable_root_checks":offline_checks,"generation":catalog.generation,"restart_catalog_exact":true,"all_generated_media_exact":true,"source_exact":true});
    fs::File::create_new(target.join("proof.json"))?
        .write_all(serde_json::to_string_pretty(&proof)?.as_bytes())?;
    println!("{proof}");
    Ok(())
}
