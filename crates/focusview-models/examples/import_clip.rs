//! Explicit local-only import tool. The legacy source stays read-only.
use focusview_models::{CLIP, Status, Writer};
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err(
            "Expected explicit source-model-directory and private-destination-directory".into(),
        );
    }
    let source = PathBuf::from(&args[0]);
    let destination = PathBuf::from(&args[1]);
    if !source.is_absolute() || !destination.is_absolute() || source == destination {
        return Err("Use distinct absolute source/destination directories.".into());
    }
    let cancel = AtomicBool::new(false);
    let mut writer = Writer::open(destination)?;
    for asset in CLIP {
        let manifest = asset.manifest()?;
        if writer.verify(&manifest, &cancel)? != Status::Verified {
            writer.import(&manifest, &source.join(asset.name), &cancel, |_, _| {})?;
        }
        if writer.verify(&manifest, &cancel)? != Status::Verified {
            return Err("Post-import verification failed.".into());
        }
        println!("VERIFIED {} {} {}", asset.name, asset.bytes, asset.sha256);
    }
    Ok(())
}
