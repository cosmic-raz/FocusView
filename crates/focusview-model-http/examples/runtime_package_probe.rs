//! Explicit disposable-root acquisition probe; never called by normal viewing.
use focusview_model_http::Download;
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("absolute disposable runtime directory"));
    let cancel_mode = match args.next().as_deref() {
        None | Some("complete") => false,
        Some("cancel") => true,
        _ => panic!("mode must be complete or cancel"),
    };
    assert!(root.is_absolute() && args.next().is_none());
    let started = Instant::now();
    let mut job = Download::package(root, focusview_model_package::runtime().unwrap()).unwrap();
    let mut requested = false;
    let mut last = String::new();
    loop {
        let p = job.progress();
        if p.name != last {
            eprintln!("{} / {}: {}", p.index + 1, p.files, p.name);
            last = p.name.clone();
        }
        if cancel_mode && !requested && p.copied >= 65536 {
            job.cancel();
            requested = true;
        }
        if started.elapsed() > Duration::from_secs(180) {
            job.cancel();
            requested = true;
        }
        if let Some(result) = job.poll() {
            let (ok, error, files) = match result {
                Ok(report) => (
                    true,
                    None,
                    report
                        .files
                        .into_iter()
                        .map(|(n, s)| (n, format!("{s:?}")))
                        .collect::<Vec<_>>(),
                ),
                Err(e) => (false, Some(e), Vec::new()),
            };
            println!(
                "{}",
                serde_json::json!({"ok":ok,"cancel_requested":requested,"elapsed_ms":started.elapsed().as_secs_f64()*1000.,"error":error,"files":files})
            );
            if !ok {
                std::process::exit(2)
            }
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
}
