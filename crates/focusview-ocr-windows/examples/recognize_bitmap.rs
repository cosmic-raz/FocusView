//! Explicit native OCR against supplied loaded RGBA, not a file decode.
//! Arguments: ordinary-source width height packed-rgba.bin. No cache writes.
use focusview_analysis::{Backend, Bitmap, Identity};
use std::sync::atomic::AtomicBool;
struct Pixels {
    source: Identity,
    size: [u32; 2],
    rgba: Vec<u8>,
}
impl Bitmap for Pixels {
    fn dimensions(&self) -> [u32; 2] {
        self.size
    }
    fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    fn is_current(&self, s: &Identity) -> bool {
        *s == self.source && s.current()
    }
}
fn main() -> Result<(), String> {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    if a.len() != 4 {
        return Err("Expected source width height RGBA file".into());
    }
    let source = Identity::capture(std::path::Path::new(&a[0]))?;
    let dimension = |i: usize| {
        a[i].to_str()
            .ok_or("Invalid dimension")?
            .parse::<u32>()
            .map_err(|_| "Invalid dimension")
    };
    let size = [dimension(1)?, dimension(2)?];
    let file = std::fs::File::open(&a[3]).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > 128 * 1024 * 1024 {
        return Err("RGBA exceeds bitmap budget".into());
    }
    let mut rgba = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, 128 * 1024 * 1024 + 1),
        &mut rgba,
    )
    .map_err(|e| e.to_string())?;
    let p = Pixels {
        source: source.clone(),
        size,
        rgba,
    };
    focusview_analysis::validate_bitmap(&p)?;
    let mut ocr = focusview_ocr_windows::NativeOcr;
    assert!(
        ocr.recognize_bitmap(&source, &p, &AtomicBool::new(true))
            .is_err()
    );
    let text = ocr.recognize_bitmap(&source, &p, &AtomicBool::new(false))?;
    println!("{text}");
    Ok(())
}
