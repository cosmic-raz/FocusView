use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("Expected image-paths.json output-directory".into());
    }
    let paths: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[0]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let root = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let result = focusview_analysis::Identity::capture(std::path::Path::new(path))
            .and_then(|id| focusview_clip::prepare_file(&id, &AtomicBool::new(false)));
        match result {
            Ok(values) => {
                let data: Vec<u8> = values.into_iter().flat_map(f32::to_le_bytes).collect();
                let file = format!("{i:03}.f32");
                std::fs::write(root.join(&file), data).map_err(|e| e.to_string())?;
                rows.push(serde_json::json!({"source":path,"file":file}));
            }
            Err(error) => rows.push(serde_json::json!({"source":path,"error":error})),
        }
    }
    std::fs::write(
        root.join("prepared.json"),
        serde_json::to_vec(&rows).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("Rust prepared {} inputs", rows.len());
    Ok(())
}
