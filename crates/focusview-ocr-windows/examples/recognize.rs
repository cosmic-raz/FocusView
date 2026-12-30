//! Explicit native adapter probe. No fixture generation or cache mutation.
fn main() {
    let path = std::env::args_os()
        .nth(1)
        .expect("absolute disposable image path required");
    let identity = focusview_analysis::Identity::capture(std::path::Path::new(&path))
        .expect("ordinary bounded source");
    let mut backend = focusview_ocr_windows::NativeOcr;
    let result = focusview_analysis::Backend::recognize(
        &mut backend,
        &identity,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .expect("Windows OCR");
    println!("{result}");
}
