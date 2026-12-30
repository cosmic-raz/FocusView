use std::{path::PathBuf, sync::atomic::AtomicBool};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 {
        return Err("Expected paths.json output-directory".into());
    }
    let paths: Vec<String> =
        serde_json::from_slice(&std::fs::read(&args[0]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let root = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let cancel = AtomicBool::new(false);
    let mut rows = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let source = focusview_analysis::Identity::capture(std::path::Path::new(path))?;
        let raster = focusview_raster::decode_file(&source, &cancel)?;
        let (width, height) = (raster.pixels.width(), raster.pixels.height());
        let (cmyk, alpha, background) = (raster.cmyk, raster.alpha, raster.background);
        let mut pixels = raster.pixels.into_raw();
        focusview_raster::flatten_q8(&mut pixels, cmyk, alpha, background, &cancel)?;
        let rgb: Vec<_> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| p[..3].iter().copied())
            .collect();
        let file = format!("{i:03}.rgb");
        std::fs::write(root.join(&file), rgb).map_err(|e| e.to_string())?;
        rows.push(serde_json::json!({"source":path,"file":file,"width":width,"height":height}));
    }
    std::fs::write(
        root.join("raw.json"),
        serde_json::to_vec(&rows).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("Rust diagnostic raw cases={}", rows.len());
    Ok(())
}
