//! Explicit typed readback for the disposable native acceptance fixture only.
//! Not a regular test and not included in passing-test totals.
use focusview_library::{
    Command, DuplicateOptions, Event, Limits, MediaPolicy, Query, Service, Store, UtcDateRange,
};
use std::{
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
fn ready(s: &Service) -> focusview_library::View {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(event) = s.poll() {
            return match event {
                Event::Ready(v) => v,
                Event::Error { message, .. } => panic!("{message}"),
                Event::PhotoPaths { .. } | Event::PhotoStamps { .. } => {
                    panic!("Unexpected photo selection")
                }
            };
        }
        assert!(Instant::now() < deadline, "readback worker timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(
        args.len(),
        4,
        "catalog, independent candidate count and byte total required"
    );
    let path = PathBuf::from(&args[1]);
    assert!(path.is_absolute());
    let fixture = path.parent().unwrap().parent().unwrap();
    assert_eq!(fixture.file_name().unwrap(), "m6-organization-20261026");
    assert_eq!(path, fixture.join("state-final/catalog.ron"));
    let before = std::fs::read(&path).unwrap();
    let (store, c) = Store::open(path.clone(), Limits::default()).unwrap();
    assert_eq!(c.roots, [fixture.join("media").canonicalize().unwrap()]);
    assert_eq!(c.entries.len(), 503);
    assert_eq!(c.generation, 3);
    assert_eq!(
        c.entries
            .iter()
            .filter(|e| e.metadata.captured.is_some())
            .count(),
        4
    );
    for e in c
        .entries
        .iter()
        .filter(|e| e.path.extension().is_some_and(|s| s == "jpg"))
    {
        assert_eq!(e.metadata.make, "Nikon");
        assert_eq!(e.metadata.model, "Z8");
        assert_eq!(
            e.metadata.captured.as_ref().unwrap().utc_ms,
            Some(1787185800000)
        );
    }
    for (name, utc) in [
        ("photo0000.png", 1788199199000),
        ("photo0001.png", 1788199200000),
    ] {
        let e = c.entries.iter().find(|e| e.name() == name).unwrap();
        assert_eq!(e.metadata.make, "Calendar");
        assert_eq!(e.metadata.captured.as_ref().unwrap().utc_ms, Some(utc));
    }
    let all = Query {
        offset: 500,
        ..Default::default()
    }
    .run(&c, &AtomicBool::new(false))
    .unwrap();
    assert_eq!(
        all.entries.iter().map(|e| e.name()).collect::<Vec<_>>(),
        ["photo0498.png", "photo0499.png", "photo0500.png"]
    );
    let dates = UtcDateRange::from_calendar(
        chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
        chrono::NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(),
        |d| Ok(d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis() - 6 * 3600000),
    )
    .unwrap();
    assert_eq!(
        Query {
            dates: Some(dates),
            ..Default::default()
        }
        .run(&c, &AtomicBool::new(false))
        .unwrap()
        .matches,
        3
    );
    drop(store);
    let mut s = Service::start(
        path.clone(),
        MediaPolicy {
            extensions: vec!["jpg".into(), "png".into()],
            video: vec![],
            audio: vec![],
        },
        Limits::default(),
    )
    .unwrap();
    ready(&s);
    s.submit(Command::FindDuplicates(
        Query::default(),
        DuplicateOptions::default(),
    ))
    .unwrap();
    let view = ready(&s);
    assert_eq!(view.matches, 2);
    let summary = view.duplicates.unwrap();
    assert_eq!(
        (summary.groups, summary.matching_files, summary.skipped),
        (1, 2, 0)
    );
    assert_eq!(summary.candidates, args[2].parse::<usize>().unwrap());
    assert_eq!(summary.bytes_read, args[3].parse::<u64>().unwrap());
    s.begin_shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !s.finish() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    println!(
        "NATIVE_ORGANIZATION=503 entries; generation 3; final page 3; capture range 3 with exclusive local-midnight boundary; duplicate {:?}; catalog bytes unchanged",
        summary
    );
}
