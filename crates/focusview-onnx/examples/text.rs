//! Native reference comparison entry point; all locations supplied explicitly.
use focusview_onnx::{CpuSession, Element, Input, Runtime, TensorSpec};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 4 {
        return Err("Expected private-runtime private-clip queries.json output.json".into());
    }
    let cancel = AtomicBool::new(false);
    let runtime = Runtime::load(PathBuf::from(&args[0]), &cancel)?;
    let build = runtime.build_info().to_string();
    let models = Arc::new(focusview_models::Reader::open(PathBuf::from(&args[1]))?);
    let vocab = models.verified_path(&focusview_models::CLIP[3].pin()?, &cancel)?;
    let merges = models.verified_path(&focusview_models::CLIP[2].pin()?, &cancel)?;
    let mut tokenizer = focusview_semantic::Tokenizer::from_bytes(
        &std::fs::read(vocab).map_err(|e| e.to_string())?,
        &std::fs::read(merges).map_err(|e| e.to_string())?,
    )?;
    let mut session = CpuSession::load(
        runtime,
        Arc::clone(&models),
        &focusview_models::CLIP[0].pin()?,
        &[TensorSpec {
            name: "input_ids",
            element: Element::I64,
            shape: &[1, 77],
        }],
        &[TensorSpec {
            name: "text_embeds",
            element: Element::F32,
            shape: &[1, 512],
        }],
        &cancel,
    )?;
    let queries: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[2]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for query in queries {
        let tokens = tokenizer.tokenize(&query, &cancel)?;
        let output = session.run(
            &[Input::I64 {
                name: "input_ids",
                shape: &[1, 77],
                data: &tokens,
            }],
            "text_embeds",
            &cancel,
        )?;
        let embedding = focusview_semantic::normalize(&output.values)?;
        let quantized = focusview_semantic::quantize(&embedding)?;
        results.push(serde_json::json!({"query":query,"tokens":tokens.as_slice(),"embedding":embedding.as_slice(),"quantized":quantized.as_slice()}));
    }
    assert!(focusview_models::Writer::open(PathBuf::from(&args[1])).is_err());
    drop(session);
    drop(models);
    assert!(focusview_models::Writer::open(PathBuf::from(&args[1])).is_ok());
    std::fs::write(
        &args[3],
        serde_json::to_vec(&serde_json::json!({"build_info":build,"results":results}))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "Rust native CPU text prompts={} (file leases held through session, then released)",
        results.len()
    );
    Ok(())
}
