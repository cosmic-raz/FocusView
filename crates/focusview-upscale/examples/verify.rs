//! Explicit actual-model probe. New raw output only; no source edits or install.
use focusview_analysis::Identity;
use focusview_upscale::{Scale, Upscaler};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Write, path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    assert_eq!(
        args.len(),
        5,
        "Pass private models, runtime, source, scale and NEW output prefix"
    );
    let paths: [PathBuf; 4] = [
        (&args[0]).into(),
        (&args[1]).into(),
        (&args[2]).into(),
        (&args[4]).into(),
    ];
    assert!(paths.iter().all(|p| p.is_absolute()));
    let scale = Scale::try_from(args[3].to_str().ok_or("Invalid scale")?.parse::<u8>()?)?;
    assert!(std::fs::metadata(&paths[2])?.len() <= 128 * 1024 * 1024);
    let before = Sha256::digest(std::fs::read(&paths[2])?);
    let identity = Identity::capture(&paths[2])?;
    let cancel = AtomicBool::new(false);
    let raster = focusview_raster::decode_file(&identity, &cancel)?;
    let mut engine = Upscaler::new(paths[0].clone(), paths[1].clone());
    let mut events = Vec::new();
    let output=engine.apply(raster,scale,&cancel,&mut |p|events.push(serde_json::json!({"pass":p.pass,"passes":p.passes,"completed":p.completed,"total":p.total})))?;
    assert!(identity.current());
    assert_eq!(before, Sha256::digest(std::fs::read(&paths[2])?));
    let digest = format!("{:x}", Sha256::digest(&output.rgba));
    File::create_new(paths[3].with_extension("rgba"))?.write_all(&output.rgba)?;
    let facts = serde_json::json!({"source":output.plan.source,"target":output.plan.target,"passes":output.plan.passes,"scale":scale as u8,"rgba_sha256":digest,"events":events,"source_sha256":format!("{before:x}")});
    File::create_new(paths[3].with_extension("json"))?
        .write_all(serde_json::to_string_pretty(&facts)?.as_bytes())?;
    engine.unload();
    assert!(focusview_models::Writer::open(paths[0].clone()).is_ok());
    assert!(focusview_models::Writer::open(paths[1].clone()).is_ok());
    println!(
        "Actual Real-ESRGAN {:?} -> {:?}, {digest}; source retained and model/runtime writer leases available",
        output.plan.source, output.plan.target
    );
    Ok(())
}
