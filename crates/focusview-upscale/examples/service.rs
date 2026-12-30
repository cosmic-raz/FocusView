//! Explicit real worker/cache/copy/unload probe in a NEW owned output directory.
use focusview_upscale::{Command, Event, Output, Scale, Service};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
fn wait(service: &mut Service) -> Event {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(e) = service.poll() {
            return e;
        }
        assert!(Instant::now() < until, "Worker timeout");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    assert_eq!(
        args.len(),
        4,
        "Pass private models, runtime, source and NEW output directory"
    );
    assert!(args.iter().all(|p| p.is_absolute()));
    fs::create_dir(&args[3])?;
    let before = Sha256::digest(fs::read(&args[2])?);
    let mut service = Service::start(args[0].clone(), args[1].clone())?;
    service.submit(
        1,
        Command::Generate {
            source: args[2].clone(),
            scale: Scale::Two,
        },
    )?;
    assert!(service.submit(2, Command::Unload).is_err());
    let event = wait(&mut service);
    assert!(event.cache_valid && !event.fatal);
    let Output::Preview(preview) = event.result? else {
        panic!("Expected preview")
    };
    File::create_new(args[3].join("preview.rgba"))?.write_all(&preview.rgba)?;
    let target = args[3].join("upscaled.png");
    service.submit(
        2,
        Command::Export {
            source: preview.source.clone(),
            scale: Scale::Two,
            target: target.clone(),
        },
    )?;
    let saved = wait(&mut service);
    assert!(saved.cache_valid);
    let Output::Exported { size, .. } = saved.result? else {
        panic!("Expected saved copy")
    };
    let png = fs::read(&target)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&png)).read_info()?;
    let mut rgba = vec![0; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut rgba)?;
    rgba.truncate(info.buffer_size());
    assert_eq!(size, preview.plan.target);
    if preview.size == size {
        assert_eq!(preview.rgba, rgba);
    }
    service.submit(
        3,
        Command::Export {
            source: preview.source,
            scale: Scale::Two,
            target: target.clone(),
        },
    )?;
    let collision = wait(&mut service);
    assert!(collision.result.is_err() && collision.cache_valid);
    assert_eq!(fs::read(&target)?, png);
    service.submit(4, Command::Unload)?;
    let unloaded = wait(&mut service);
    assert!(matches!(unloaded.result, Ok(Output::Unloaded)) && !unloaded.cache_valid);
    assert!(focusview_models::Writer::open(args[0].clone()).is_ok());
    assert!(focusview_models::Writer::open(args[1].clone()).is_ok());
    service.request_stop();
    let until = Instant::now() + Duration::from_secs(10);
    while !service.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
    service.finish()?;
    drop(service);
    assert_eq!(before, Sha256::digest(fs::read(&args[2])?));
    let proof = serde_json::json!({"size":size,"preview_size":preview.size,"rgba_sha256":format!("{:x}",Sha256::digest(&rgba)),"png_sha256":format!("{:x}",Sha256::digest(&png)),"collision_preserved":true,"model_runtime_leases_released":true,"worker_joined":true,"source_preserved":true});
    File::create_new(args[3].join("proof.json"))?
        .write_all(serde_json::to_string_pretty(&proof)?.as_bytes())?;
    println!("Actual worker/cache/PNG/collision/unload/shutdown verified: {size:?}");
    Ok(())
}
