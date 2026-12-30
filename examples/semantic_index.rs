//! Explicit owned-fixture acceptance using the same adapter as the native UI.
#[path = "../src/semantic_ui/backend.rs"]
mod backend;
use focusview_semantic_index::{Backend, Command, Event, Outcome, Service, Store, capture_file};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
fn event(service: &mut Service) -> Result<Event, String> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if let Some(event) = service.poll() {
            return match event.outcome {
                Outcome::Failed(ref message) => Err(message.clone()),
                Outcome::Cancelled => Err("Unexpected acceptance cancellation".into()),
                _ => Ok(event),
            };
        }
        if Instant::now() >= deadline {
            return Err("Acceptance worker timed out".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !(6..=7).contains(&args.len()) {
        return Err("Expected private-clip private-runtime image-paths.json index.bin queries.json NEW-output.json [--resume]".into());
    }
    let owned = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts"))
        .map_err(|e| e.to_string())?;
    let path = PathBuf::from(&args[3]);
    let resume = args.get(6).is_some_and(|a| a == "--resume");
    if !path.is_absolute() || path.exists() != resume {
        return Err("Acceptance needs a new index, or an existing index with --resume".into());
    }
    let parent = std::fs::canonicalize(path.parent().ok_or("Missing index parent")?)
        .map_err(|e| e.to_string())?;
    if !parent.starts_with(&owned) {
        return Err("Acceptance writes only inside owned artifacts".into());
    }
    for directory in [&args[0], &args[1]] {
        if !std::fs::canonicalize(directory)
            .map_err(|e| e.to_string())?
            .starts_with(&owned)
        {
            return Err("Acceptance model/runtime directories must be owned artifacts".into());
        }
    }
    let output_path = std::path::absolute(&args[5]).map_err(|e| e.to_string())?;
    if output_path.exists()
        || output_path.extension().is_none_or(|e| e != "json")
        || !std::fs::canonicalize(output_path.parent().ok_or("Missing output parent")?)
            .map_err(|e| e.to_string())?
            .starts_with(&owned)
    {
        return Err("Acceptance writes a new JSON output only inside owned artifacts".into());
    }
    let paths: Vec<PathBuf> =
        serde_json::from_slice(&std::fs::read(&args[2]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    for file in &paths {
        if !std::fs::canonicalize(file)
            .map_err(|e| e.to_string())?
            .starts_with(&owned)
        {
            return Err("Acceptance reads only owned fixture images".into());
        }
    }
    let files = paths
        .iter()
        .map(|p| capture_file(p))
        .collect::<Result<Vec<_>, _>>()?;
    let backend = backend::ClipBackend::new(PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let revision = backend.revision().to_owned();
    let mut service = Service::start(path.clone(), backend)?;
    if !matches!(event(&mut service)?.outcome, Outcome::Ready) {
        return Err("Expected ready".into());
    }
    assert_eq!(path.exists(), resume);
    service.submit(Command::Index(files.clone()))?;
    let cold = event(&mut service)?;
    assert!(matches!(
        cold.outcome,
        Outcome::Indexed { first_error: None }
    ));
    assert_eq!(cold.progress.added, if resume { 0 } else { files.len() });
    assert_eq!(cold.progress.cached, if resume { files.len() } else { 0 });
    assert_eq!(cold.progress.skipped, 0);
    let previous = std::fs::read(&path).map_err(|e| e.to_string())?;
    service.submit(Command::Index(files.clone()))?;
    let warm = event(&mut service)?;
    assert_eq!(warm.progress.cached, files.len());
    assert_eq!(warm.progress.added, 0);
    assert_eq!(std::fs::read(&path).map_err(|e| e.to_string())?, previous);
    service.submit(Command::Reconcile(files.clone()))?;
    assert!(matches!(event(&mut service)?.outcome, Outcome::Reconciled));
    let queries: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[4]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut searches = Vec::new();
    for query in queries {
        service.submit(Command::Search {
            query: query.clone(),
            eligible: files.clone(),
            maximum: 500,
        })?;
        let Outcome::Found(hits) = event(&mut service)?.outcome else {
            return Err("Expected search hits".into());
        };
        searches.push(serde_json::json!({"query":query,"hits":hits.iter().map(|h|serde_json::json!({"path":h.path,"score":h.score,"score_bits":format!("{:016X}",h.score.to_bits())})).collect::<Vec<_>>()}));
    }
    assert!(focusview_models::Writer::open(PathBuf::from(&args[0])).is_err());
    service.submit(Command::Unload)?;
    assert!(matches!(event(&mut service)?.outcome, Outcome::Unloaded));
    assert!(focusview_models::Writer::open(PathBuf::from(&args[0])).is_ok());
    assert!(focusview_models::Writer::open(PathBuf::from(&args[1])).is_ok());
    service.begin_close();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !service.finish_close() {
        if Instant::now() >= deadline {
            return Err("Close did not drain".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let store = Store::open(path, &revision, &AtomicBool::new(false))?;
    assert!(store.last_error().is_none());
    let rows:Vec<_>=store.snapshot().entries().iter().map(|e|serde_json::json!({"path":e.file().path,"size":e.file().size,"modified_ticks":e.file().modified_ticks,"quantized":e.embedding().as_slice()})).collect();
    let output = serde_json::json!({"revision":revision,"generation":store.snapshot().generation(),"cold_added":cold.progress.added,"cold_cached":cold.progress.cached,"warm_cached":warm.progress.cached,"rows":rows,"searches":searches});
    std::fs::write(
        output_path,
        serde_json::to_vec(&output).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Real CLIP index: {} entries, {} queries, exact warm reuse and explicit unload/close",
        files.len(),
        output["searches"].as_array().unwrap().len()
    );
    Ok(())
}
