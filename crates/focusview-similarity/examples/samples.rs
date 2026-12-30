//! Explicit local preprocessing probe; prints hash and 64 samples, writes nothing.
fn main() {
    for path in std::env::args_os().skip(1) {
        let source = focusview_analysis::Identity::capture(std::path::Path::new(&path))
            .expect("ordinary source");
        let samples =
            focusview_similarity::samples_file(&source, &std::sync::atomic::AtomicBool::new(false))
                .expect("preprocessing");
        println!(
            "{}\t{:016X}\t{}",
            std::path::Path::new(&path)
                .file_name()
                .unwrap()
                .to_string_lossy(),
            focusview_analysis::average_hash(&samples).unwrap(),
            samples
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
    }
}
