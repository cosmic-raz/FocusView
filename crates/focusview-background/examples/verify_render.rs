//! Explicit differential probe. Reads a supplied reference mask without claiming
//! that it is Rust inference; detect.rs independently checks actual model output.
use focusview_analysis::Identity;
use focusview_background::{Effect, Subject, render};
use focusview_matte::{Mode, Point, Stroke};
use std::{io::Write, path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.len() != 3 || args.iter().any(|p| !p.is_absolute()) {
        return Err("Pass absolute source, reference mask and NEW output directory.".into());
    }
    std::fs::create_dir(&args[2]).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&args[1]).map_err(|e| e.to_string())?;
    if bytes.len() != 1024 * 1024 * 4 {
        return Err("Expected a 1024-square reference mask".into());
    }
    let source = Identity::capture(&args[0])?;
    let cancel = AtomicBool::new(false);
    let subject = Subject::from_mask(
        source,
        1024,
        1024,
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
        &cancel,
    )?;
    let strokes = [
        Stroke {
            mode: Mode::Protect,
            radius: 0.06,
            points: vec![Point { x: 0.2, y: 0.5 }, Point { x: 0.8, y: 0.5 }],
        },
        Stroke {
            mode: Mode::Remove,
            radius: 0.05,
            points: vec![Point { x: 0.5, y: 0.5 }],
        },
    ];
    for cap in [None, Some(1600)] {
        for corrected in [false, true] {
            for (name, effect) in [
                ("Remove", Effect::Remove),
                ("Blur", Effect::Blur { sigma: 6. }),
                ("Replace", Effect::Replace([0x22, 0x44, 0x66, 255])),
            ] {
                let image = render(
                    &subject,
                    effect,
                    if corrected { &strokes } else { &[] },
                    cap,
                    &cancel,
                )?;
                let name = format!(
                    "{}-{}-{}.rgba",
                    name,
                    cap.map_or("full".into(), |n| n.to_string()),
                    if corrected { "corrected" } else { "base" }
                );
                let mut out = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(args[2].join(name))
                    .map_err(|e| e.to_string())?;
                out.write_all(&image.rgba).map_err(|e| e.to_string())?;
            }
        }
    }
    println!("Rendered twelve original-mask comparisons; source bytes not written.");
    Ok(())
}
