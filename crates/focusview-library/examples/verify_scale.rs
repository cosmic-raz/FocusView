//! Explicit finite synthetic catalog acceptance, never a default scan or a soak.
//! Creates a NEW owned artifacts/m6-library-scale-* root; never removes anything.
use focusview_library::{
    Catalog, Command, Entry, Event, Limits, MediaKind, MediaPolicy, Query, Service, Store,
};
use sha2::{Digest, Sha256};
use std::io::Read;
fn digest(path: &std::path::Path) -> [u8; 32] {
    let mut file = fs::File::open(path).unwrap();
    let mut hash = Sha256::new();
    let mut block = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut block).unwrap();
        if count == 0 {
            break;
        }
        hash.update(&block[..count]);
    }
    hash.finalize().into()
}
use std::{
    fs,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

fn wait(service: &Service) -> Event {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(event) = service.poll() {
            return event;
        }
        assert!(
            Instant::now() < deadline,
            "Catalog acceptance response timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn ready(service: &Service) -> focusview_library::View {
    match wait(service) {
        Event::Ready(view) => view,
        Event::Error { message, .. } => panic!("{message}"),
        _ => panic!("Unexpected acceptance response"),
    }
}
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    assert_eq!(
        args.len(),
        2,
        "Pass a NEW absolute artifacts/m6-library-scale-* root and a disposable JPEG source"
    );
    let base = PathBuf::from(&args[0]);
    let source = PathBuf::from(&args[1]);
    assert!(base.is_absolute() && source.is_absolute());
    assert!(
        base.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("m6-library-scale-")
    );
    assert_eq!(base.parent().unwrap().file_name().unwrap(), "artifacts");
    fs::create_dir(&base).unwrap();
    for count in [50_000usize, 250_000] {
        let case = base.join(count.to_string());
        let media = case.join("media");
        fs::create_dir_all(&media).unwrap();
        let root = media.canonicalize().unwrap();
        let photo = root.join("photo000000.jpg");
        fs::copy(&source, &photo).unwrap();
        let meta = fs::metadata(&photo).unwrap();
        let modified = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let prototype = Entry {
            path: photo.clone(),
            root: root.clone(),
            bytes: meta.len(),
            modified_ms: modified.as_millis() as u64,
            modified_subsec_ns: modified.subsec_nanos(),
            created_ms: 0,
            metadata: Default::default(),
            identity: None,
            rating: 4,
            tags: vec!["scale".into()],
            kind: MediaKind::Photo,
        };
        let mut catalog = Catalog {
            roots: vec![root.clone()],
            generation: 1,
            ..Catalog::default()
        };
        catalog.entries = (0..count)
            .map(|i| Entry {
                path: root.join(format!("photo{i:06}.jpg")),
                ..prototype.clone()
            })
            .collect();
        let path = case.join("catalog.ron");
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let (mut store, _) = Store::open(path.clone(), Limits::default()).unwrap();
        store.commit(&catalog, &cancel).unwrap();
        let write_ms = started.elapsed().as_secs_f64() * 1000.;
        drop(store);
        drop(catalog);
        let policy = MediaPolicy {
            extensions: vec!["jpg".into()],
            video: vec![],
            audio: vec![],
        };
        let started = Instant::now();
        let mut service = Service::start(path.clone(), policy, Limits::default()).unwrap();
        let first = ready(&service);
        assert_eq!(first.total, count);
        assert_eq!(first.entries.len(), 500);
        let load_query_ms = started.elapsed().as_secs_f64() * 1000.;
        service
            .submit(Command::Query(Query {
                text: format!("photo{:06}", count - 1),
                ..Query::default()
            }))
            .unwrap();
        let last = ready(&service);
        assert_eq!(last.matches, 1);
        assert_eq!(
            last.entries[0].path.file_name().unwrap(),
            format!("photo{:06}.jpg", count - 1).as_str()
        );
        service.submit(Command::PhotoStamps(None)).unwrap();
        match wait(&service) {
            Event::PhotoStamps { stamps, .. } => assert_eq!(stamps.len(), count),
            _ => panic!("Full saved selection failed"),
        }
        let mut changed = fs::read(&photo).unwrap();
        changed.push(0);
        fs::write(&photo, &changed).unwrap();
        let started = Instant::now();
        service
            .submit(Command::ReconcilePaths {
                root: root.clone(),
                paths: vec![photo.clone()],
            })
            .unwrap();
        let refreshed = ready(&service);
        let refresh_ms = started.elapsed().as_secs_f64() * 1000.;
        assert_eq!(refreshed.total, count);
        assert_eq!(service.inspected(), 1);
        service
            .submit(Command::Query(Query {
                text: "photo000000".into(),
                ..Query::default()
            }))
            .unwrap();
        let selected = ready(&service);
        assert_eq!(selected.entries[0].bytes, meta.len() + 1);
        assert_eq!(selected.entries[0].rating, 4);
        assert_eq!(selected.entries[0].tags, ["scale"]);
        service.begin_shutdown();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !service.finish() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(service);
        let (mut store, mut readback) = Store::open(path.clone(), Limits::default()).unwrap();
        assert_eq!(readback.entries.len(), count);
        assert_eq!(readback.generation, 2);
        if count == Limits::default().items {
            let before = digest(&path);
            readback.entries.push(Entry {
                path: root.join("over-limit.jpg"),
                ..prototype.clone()
            });
            assert!(
                store
                    .commit(&readback, &cancel)
                    .unwrap_err()
                    .contains("count limit")
            );
            assert_eq!(digest(&path), before);
        }
        let metrics = format!(
            "{{\"synthetic_entries\":{count},\"real_photos\":1,\"catalog_bytes\":{},\"write_ms\":{write_ms},\"load_and_first_query_ms\":{load_query_ms},\"single_path_transaction_ms\":{refresh_ms},\"inspected_paths\":1,\"generation\":2}}\n",
            fs::metadata(&path).unwrap().len()
        );
        fs::write(case.join("result.json"), &metrics).unwrap();
        print!("{metrics}");
    }
}
