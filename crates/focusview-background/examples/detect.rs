//! Explicit native parity probe; create-new raw buffers, no automatic model install.
use focusview_analysis::Identity;
use focusview_background::{Detector, Effect, prepare_file, render};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::atomic::AtomicBool,
};
fn write(path: PathBuf, values: &[f32]) -> Result<(), Box<dyn std::error::Error>> {
    let mut out = BufWriter::new(File::create_new(path)?);
    for value in values {
        out.write_all(&value.to_le_bytes())?;
    }
    out.flush()?;
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    assert_eq!(
        args.len(),
        4,
        "Pass private models, private runtime, source and NEW output prefix"
    );
    assert!(args.iter().all(|p| p.is_absolute()));
    let cancel = AtomicBool::new(false);
    let source = Identity::capture(&args[2])?;
    write(
        args[3].with_extension("input.bin"),
        &prepare_file(&source, &cancel)?,
    )?;
    let mut detector = Detector::new(args[0].clone(), args[1].clone());
    let subject = detector.detect(&source, &cancel)?;
    write(args[3].with_extension("mask.bin"), &subject.values)?;
    for (name, effect) in [
        ("remove", Effect::Remove),
        ("replace", Effect::Replace([0x22, 0x44, 0x66, 255])),
        ("blur", Effect::Blur { sigma: 6. }),
    ] {
        let image = render(&subject, effect, &[], None, &cancel)?;
        let mut file = File::create_new(args[3].with_extension(format!("{name}.rgba")))?;
        file.write_all(&image.rgba)?;
    }
    detector.unload();
    assert!(focusview_models::Writer::open(args[0].clone()).is_ok());
    assert!(focusview_models::Writer::open(args[1].clone()).is_ok());
    println!(
        "Actual subject model: {}×{} matte; sessions unloaded and writer leases available",
        subject.width, subject.height
    );
    Ok(())
}
