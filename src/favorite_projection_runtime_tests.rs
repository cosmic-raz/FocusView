use super::*;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn capture(name: &str) -> Capture {
    Capture {
        folders: Paths::default(),
        images: vec![PathBuf::from(format!(r"C:\owned-nonexistent\{name}.png"))].into(),
    }
}
fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "Favorite worker did not acknowledge"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn favorite_worker_coalesces_and_releases_overwritten_captures() {
    let (entered, started) = mpsc::sync_channel(1);
    let (release, blocked) = mpsc::sync_channel(1);
    let (ran, calls) = mpsc::channel();
    let mut runtime = Runtime::start_with(egui::Context::default(), move |job, latest| {
        ran.send(job.id).unwrap();
        if job.id == 1 {
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        if latest.load(Ordering::Acquire) != job.id {
            Err("Cancelled".into())
        } else {
            Ok(Projected::default())
        }
    })
    .unwrap();
    let first = capture("first");
    let first_weak = first.images.snapshot();
    let a = runtime.request(first).unwrap();
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    let skipped = capture("skipped");
    let skipped_weak = skipped.images.snapshot();
    let b = runtime.request(skipped).unwrap();
    let last = capture("last");
    let last_weak = last.images.snapshot();
    let c = runtime.request(last).unwrap();
    assert!(!skipped_weak.alive());
    release.send(()).unwrap();
    let mut events = Vec::new();
    until(|| {
        events.extend(runtime.poll().unwrap());
        events.iter().any(|e| e.id == c)
    });
    assert!(events.iter().find(|e| e.id == a).unwrap().result.is_err());
    assert!(events.iter().find(|e| e.id == c).unwrap().result.is_ok());
    assert!(!events.iter().any(|e| e.id == b));
    assert_eq!(calls.try_iter().collect::<Vec<_>>(), vec![a, c]);
    runtime.stop();
    until(|| runtime.stopped());
    assert!(!first_weak.alive());
    assert!(!last_weak.alive());
    assert!(runtime.request(capture("refused")).is_err());
}
#[test]
fn favorite_worker_stop_and_drop_join_without_a_final_gui_poll() {
    for explicit_stop in [true, false] {
        let (entered, started) = mpsc::sync_channel(1);
        let (release, blocked) = mpsc::sync_channel(1);
        let mut runtime = Runtime::start_with(egui::Context::default(), move |_, _| {
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(Projected::default())
        })
        .unwrap();
        let source = capture("retained");
        let weak = source.images.snapshot();
        runtime.request(source).unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        if explicit_stop {
            runtime.stop();
            assert!(!runtime.stopped());
        }
        release.send(()).unwrap();
        if explicit_stop {
            until(|| runtime.stopped());
        }
        drop(runtime);
        assert!(!weak.alive());
    }
}
#[test]
fn favorite_original_normalized_sections_labels_and_culture_order_match() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/favorite-projection-original.json"
    ))
    .unwrap();
    for culture in fixture["results"].as_array().unwrap() {
        let collator =
            focusview_collation::Collator::new(culture["culture"].as_str().unwrap()).unwrap();
        for section in ["folders", "files"] {
            let paths: Vec<PathBuf> = fixture[section]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| PathBuf::from(p.as_str().unwrap()))
                .collect();
            let entries: Vec<_> = paths
                .iter()
                .map(|p| focusview_collation::Entry {
                    name: crate::favorite_labels::display_name(p),
                    path: p.to_str().unwrap(),
                })
                .collect();
            let rows = focusview_collation::project(&entries, |name| collator.key(name), || false)
                .unwrap();
            let expected = culture[section].as_array().unwrap();
            assert_eq!(rows.len(), expected.len());
            for (item, expected) in rows.iter().zip(expected) {
                let path = &paths[item.source];
                let name = crate::favorite_labels::display_name(path);
                let label = if item.duplicate {
                    format!("{name} — {}", crate::favorite_labels::parent_label(path))
                } else {
                    name.to_owned()
                };
                assert_eq!(path.to_str().unwrap(), expected["path"].as_str().unwrap());
                assert_eq!(label, expected["label"].as_str().unwrap());
            }
        }
    }
}
