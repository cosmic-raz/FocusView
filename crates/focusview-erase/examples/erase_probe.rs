//! Explicit disposable-fixture acceptance, never viewer startup work.
use focusview_erase::Eraser;
use focusview_image_output::{Destination, Source};
use focusview_matte::{Point, erase::Stroke};
use sha2::{Digest, Sha256};
use std::{io::Write, path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.len() != 5 {
        return Err("models runtime source pattern NEW-output-prefix".into());
    }
    let models = PathBuf::from(&a[0]);
    let runtime = PathBuf::from(&a[1]);
    let path = PathBuf::from(&a[2]);
    let pattern = a[3]
        .to_str()
        .ok_or("Pattern")?
        .parse::<u8>()
        .map_err(|e| e.to_string())?;
    let prefix = PathBuf::from(&a[4]);
    if !models.is_absolute()
        || !runtime.is_absolute()
        || !path.is_absolute()
        || !prefix.is_absolute()
    {
        return Err("Absolute owned paths required.".into());
    }
    for suffix in ["json", "rgba", "png"] {
        if prefix.with_extension(suffix).exists() {
            return Err("New output prefix required.".into());
        }
    }
    let stroke = |radius, points: &[(f32, f32)]| Stroke {
        radius,
        points: points.iter().map(|&(x, y)| Point { x, y }).collect(),
    };
    let strokes = match pattern {
        0 => vec![stroke(0.05, &[(0.5, 0.5)])],
        1 => vec![stroke(0.025, &[(0.15, 0.2), (0.4, 0.8), (0.85, 0.5)])],
        _ => return Err("Pattern must be0 or1.".into()),
    };
    let cancel = AtomicBool::new(false);
    let source = Source::capture(&path, &cancel)?;
    let before = Sha256::digest(std::fs::read(&path).map_err(|e| e.to_string())?);
    let target = Destination::new(&prefix.with_extension("png"))?;
    let raster = focusview_raster::decode_file(source.identity(), &cancel)?;
    let mut engine = Eraser::new(models.clone(), runtime.clone());
    let mut events = Vec::new();
    let result = engine.apply(raster, &strokes, &cancel, &mut |s| {
        events.push(format!("{s:?}"))
    })?;
    source.verify(&cancel)?;
    let mut raw = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(prefix.with_extension("rgba"))
        .map_err(|e| e.to_string())?;
    raw.write_all(&result.rgba).map_err(|e| e.to_string())?;
    drop(raw);
    source.publish_png(target, result.size, &result.rgba, &cancel)?;
    engine.unload();
    drop(focusview_models::Writer::open(models)?);
    drop(focusview_models::Writer::open(runtime)?);
    let after = Sha256::digest(std::fs::read(path).map_err(|e| e.to_string())?);
    if before != after {
        return Err("Source changed.".into());
    }
    let proof = serde_json::json!({"size":result.size,"context":[result.context.x,result.context.y,result.context.width,result.context.height],"rgba_sha256":format!("{:x}",Sha256::digest(&result.rgba)),"events":events,"source_unchanged":true,"model_and_runtime_leases_released":true});
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(prefix.with_extension("json"))
        .map_err(|e| e.to_string())?;
    out.write_all(serde_json::to_string_pretty(&proof).unwrap().as_bytes())
        .map_err(|e| e.to_string())?;
    println!("{proof}");
    Ok(())
}
