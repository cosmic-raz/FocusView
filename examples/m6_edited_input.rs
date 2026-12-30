//! Explicit offline acceptance probe. Inputs are owned fixtures; outputs require
//! a new private directory. No source/model writes or downloads.
use focusview_edit::{
    InputEdits,
    edit_model::{Geometry, Recipe},
};
use focusview_erase::{Command as E, Output as EOut};
use focusview_matte::{Point, erase::Stroke};
use focusview_upscale::{Command as U, Output as UOut, Scale};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
fn main() -> Result<(), String> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 3 || args.iter().any(|p| !p.is_absolute()) {
        return Err("owned source PNG, private model root, NEW output directory".into());
    }
    let bytes = fs::read(&args[0]).map_err(|e| e.to_string())?;
    let original = image::open(&args[0]).map_err(|e| e.to_string())?.to_rgba8();
    if original.dimensions() != (264, 140) {
        return Err("264x140 authored fixture required".into());
    }
    fs::create_dir(&args[2]).map_err(|e| e.to_string())?;
    let mut recipe = Recipe::default();
    for op in [
        Geometry::Clockwise,
        Geometry::Crop {
            x: 4,
            y: 8,
            width: 132,
            height: 248,
        },
        Geometry::FlipHorizontal,
    ] {
        recipe.apply_geometry(op, [264, 140])?;
    }
    let edits = InputEdits::Snapshot {
        orientation: Default::default(),
        recipe,
        source_sha256: Sha256::digest(&bytes).into(),
    };
    let mut upscale =
        focusview_upscale::Service::start(args[1].join("realesrgan"), args[1].join("onnx-1.24.4"))?;
    let mut id = 0;
    for scale in [Scale::Enhance, Scale::Two, Scale::Four, Scale::Eight] {
        id += 1;
        upscale.submit(
            id,
            U::GenerateEdited {
                source: args[0].clone(),
                edits: edits.clone(),
                scale,
            },
        )?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let preview = loop {
            if let Some(e) = upscale.poll() {
                let UOut::Preview(p) = e.result? else {
                    return Err("Upscale preview required".into());
                };
                break p;
            }
            if Instant::now() > deadline {
                return Err("Upscale deadline".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        id += 1;
        let target = args[2].join(format!("geometry-{}x.png", scale as u8));
        upscale.submit(
            id,
            U::Export {
                source: preview.source,
                scale,
                target: target.clone(),
            },
        )?;
        loop {
            if let Some(e) = upscale.poll() {
                e.result?;
                break;
            }
            if Instant::now() > deadline {
                return Err("Upscale copy deadline".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!(
            "UPSCALE {}x {:?} {}",
            scale as u8,
            preview.plan.target,
            target.display()
        );
    }
    drop(upscale);
    let mut erase =
        focusview_erase::Service::start(args[1].join("lama"), args[1].join("onnx-1.24.4"))?;
    erase.submit(
        1,
        E::PrepareEdited {
            source: args[0].clone(),
            edits,
        },
    )?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let source = loop {
        if let Some(e) = erase.poll() {
            let EOut::Preview(p) = e.result? else {
                return Err("Erase preparation required".into());
            };
            assert_eq!(p.full_size, [132, 248]);
            break p.source;
        }
        if Instant::now() > deadline {
            return Err("Prepare deadline".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    erase.submit(
        2,
        E::Generate {
            source: source.clone(),
            strokes: vec![Stroke {
                radius: 0.05,
                points: vec![Point { x: 0.5, y: 0.5 }],
            }],
        },
    )?;
    loop {
        if let Some(e) = erase.poll() {
            let EOut::Preview(p) = e.result? else {
                return Err("Erase review required".into());
            };
            assert_eq!(p.full_size, [132, 248]);
            break;
        }
        if Instant::now() > deadline {
            return Err("Erase deadline".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let target = args[2].join("geometry-erased.png");
    erase.submit(
        3,
        E::Export {
            source,
            review: 2,
            target: target.clone(),
        },
    )?;
    loop {
        if let Some(e) = erase.poll() {
            e.result?;
            break;
        }
        if Instant::now() > deadline {
            return Err("Erase copy deadline".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(erase);
    assert_eq!(fs::read(&args[0]).map_err(|e| e.to_string())?, bytes);
    println!(
        "ERASE [132,248] {}; original bytes preserved",
        target.display()
    );
    Ok(())
}
