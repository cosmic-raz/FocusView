//! Explicit real worker/cache/unload/active-stop acceptance on an owned fixture.
use focusview_erase::{Command, Event, Output, Service, Stage};
use focusview_matte::{Point, erase::Stroke};
use focusview_models::Writer;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
fn event(s: &mut Service) -> Result<Event, String> {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(e) = s.poll() {
            return Ok(e);
        }
        if Instant::now() > end {
            return Err("Worker reply deadline".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}
fn strokes() -> Vec<Stroke> {
    vec![Stroke {
        radius: 0.05,
        points: vec![Point { x: 0.5, y: 0.5 }],
    }]
}
fn stop(s: &mut Service) -> Result<(), String> {
    s.request_stop();
    let end = Instant::now() + Duration::from_secs(30);
    while !s.is_finished() {
        if Instant::now() > end {
            return Err("Worker stop deadline".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    s.finish()
}
fn main() -> Result<(), String> {
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if a.len() != 4 || a.iter().any(|p| !p.is_absolute()) {
        return Err("private models runtime source NEW-output-directory".into());
    }
    fs::create_dir(&a[3]).map_err(|e| e.to_string())?;
    let before = Sha256::digest(fs::read(&a[2]).map_err(|e| e.to_string())?);
    assert!(!focusview_onnx::Runtime::restart_required_for_changes());
    let mut s = Service::start(a[0].clone(), a[1].clone())?;
    s.submit(1, Command::Prepare(a[2].clone()))?;
    let e = event(&mut s)?;
    assert!(e.prepared && !e.cache_valid);
    let Output::Preview(original) = e.result? else {
        return Err("Source preview required".into());
    };
    assert!(original.review.is_none());
    assert!(!focusview_onnx::Runtime::restart_required_for_changes());
    let source = original.source;
    s.submit(
        2,
        Command::Generate {
            source: source.clone(),
            strokes: strokes(),
        },
    )?;
    assert!(s.submit(99, Command::Unload).is_err());
    let e = event(&mut s)?;
    assert!(e.cache_valid);
    let Output::Preview(preview) = e.result? else {
        return Err("Reviewed preview required".into());
    };
    assert_eq!(preview.review, Some(2));
    assert!(Writer::open(a[0].clone()).is_err());
    fs::write(a[3].join("preview.rgba"), &preview.rgba).map_err(|e| e.to_string())?;
    let target = a[3].join("erased.png");
    s.submit(
        3,
        Command::Export {
            source: source.clone(),
            review: 2,
            target: target.clone(),
        },
    )?;
    assert!(matches!(
        event(&mut s)?.result?,
        Output::Exported { review: 2, .. }
    ));
    let saved = fs::read(&target).map_err(|e| e.to_string())?;
    s.submit(
        4,
        Command::Export {
            source: source.clone(),
            review: 2,
            target: target.clone(),
        },
    )?;
    let e = event(&mut s)?;
    assert!(e.result.is_err() && e.cache_valid);
    assert_eq!(fs::read(&target).map_err(|e| e.to_string())?, saved);
    let stale = a[3].join("stale.png");
    s.submit(
        5,
        Command::Export {
            source,
            review: 99,
            target: stale.clone(),
        },
    )?;
    assert!(event(&mut s)?.result.is_err() && !stale.exists());
    s.submit(6, Command::Unload)?;
    let e = event(&mut s)?;
    assert!(matches!(e.result?, Output::Unloaded) && !e.prepared && !e.cache_valid);
    drop(Writer::open(a[0].clone())?);
    drop(Writer::open(a[1].clone())?);
    stop(&mut s)?;
    // Warm a fresh owned worker, then stop a second active Generate. No output
    // command is submitted during the cancelled generation.
    let mut s = Service::start(a[0].clone(), a[1].clone())?;
    s.submit(10, Command::Prepare(a[2].clone()))?;
    let Output::Preview(p) = event(&mut s)?.result? else {
        return Err("Prepare required".into());
    };
    s.submit(
        11,
        Command::Generate {
            source: p.source.clone(),
            strokes: strokes(),
        },
    )?;
    assert!(event(&mut s)?.result.is_ok());
    s.submit(
        12,
        Command::Generate {
            source: p.source,
            strokes: strokes(),
        },
    )?;
    let end = Instant::now() + Duration::from_secs(30);
    while !matches!(s.progress(), Some(Stage::Inpainting)) {
        if Instant::now() > end {
            return Err("Missed active generation".into());
        }
        thread::sleep(Duration::from_millis(2));
    }
    thread::sleep(Duration::from_millis(20));
    let start = Instant::now();
    stop(&mut s)?;
    let stop_ms = start.elapsed().as_secs_f64() * 1000.;
    let cancelled = event(&mut s)?;
    assert_eq!(cancelled.id, 12);
    let error = cancelled
        .result
        .err()
        .ok_or("Active stop unexpectedly completed")?;
    assert!(!cancelled.cache_valid);
    drop(Writer::open(a[0].clone())?);
    drop(Writer::open(a[1].clone())?);
    let after = Sha256::digest(fs::read(&a[2]).map_err(|e| e.to_string())?);
    assert_eq!(before, after);
    let proof = serde_json::json!({"cold_prepare_without_runtime":true,"preview_size":preview.size,"size":preview.full_size,"preview_sha256":format!("{:x}",Sha256::digest(&preview.rgba)),"png_sha256":format!("{:x}",Sha256::digest(saved)),"collision_retained_bytes_and_cache":true,"stale_review_refused":true,"unload_releases_leases":true,"workers_joined":true,"active_stop_error":error,"unmatched_stop_ms":stop_ms,"model_and_runtime_leases_released":true,"source_unchanged":true});
    fs::write(
        a[3].join("proof.json"),
        serde_json::to_string_pretty(&proof).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    println!("{proof}");
    Ok(())
}
