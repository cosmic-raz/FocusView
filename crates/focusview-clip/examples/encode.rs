//! Explicit, read-only native encoder probe; never indexes or downloads.
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 5 {
        return Err(
            "Expected image|text private-runtime private-models inputs.json output.json".into(),
        );
    }
    let vision = args[0] == "image";
    if !vision && args[0] != "text" {
        return Err("Unknown encoder mode".into());
    }
    let paths: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[3]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut encoder =
        focusview_clip::Encoder::new(PathBuf::from(&args[2]), PathBuf::from(&args[1]));
    let cancel = AtomicBool::new(false);
    let mut rows = Vec::new();
    for query in paths {
        let start = std::time::Instant::now();
        let embedding = if vision {
            focusview_analysis::Identity::capture(std::path::Path::new(&query))
                .and_then(|id| encoder.encode_image(&id, &cancel))
        } else {
            encoder.encode_text(&query, &cancel)
        }?;
        let quantized = focusview_semantic::quantize(&embedding)?;
        rows.push(serde_json::json!({"query":query,"embedding":embedding.as_slice(),"quantized":quantized.as_slice(),"milliseconds":start.elapsed().as_secs_f64()*1000.}));
    }
    assert!(
        focusview_models::Writer::open(PathBuf::from(&args[2])).is_err(),
        "Live encoders must retain the model lease"
    );
    encoder.unload();
    assert!(
        focusview_models::Writer::open(PathBuf::from(&args[2])).is_ok(),
        "Explicit unload must release model files"
    );
    assert!(
        focusview_models::Writer::open(PathBuf::from(&args[1])).is_ok(),
        "Explicit unload must release runtime files"
    );
    std::fs::write(
        &args[4],
        serde_json::to_vec(&serde_json::json!({"results":rows})).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Rust native CPU encoder: {} inputs; model/runtime leases released after unload",
        rows.len()
    );
    Ok(())
}
