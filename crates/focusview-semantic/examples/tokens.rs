use focusview_semantic::Tokenizer;
use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 3 {
        return Err("Expected private-clip-directory queries.json output.json".into());
    }
    let reader = focusview_models::Reader::open(PathBuf::from(&args[0]))?;
    let cancel = AtomicBool::new(false);
    let vocab = reader.verified_path(&focusview_models::CLIP[3].pin()?, &cancel)?;
    let merges = reader.verified_path(&focusview_models::CLIP[2].pin()?, &cancel)?;
    let mut tokenizer = Tokenizer::from_bytes(
        &std::fs::read(vocab).map_err(|e| e.to_string())?,
        &std::fs::read(merges).map_err(|e| e.to_string())?,
    )?;
    let queries: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[1]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for query in queries {
        let tokens = tokenizer.tokenize(&query, &cancel)?;
        result.push(serde_json::json!({"query":query,"tokens":tokens.as_slice()}));
    }
    std::fs::write(
        &args[2],
        serde_json::to_vec(&result).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("Rust tokenizer cases={}", result.len());
    Ok(())
}
