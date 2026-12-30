//! Viewer adapter for the shared bounded AVIF decoder.
use std::path::Path;
pub fn decode(
    path: &Path,
    edge: u32,
    full: bool,
    cancel: impl FnMut() -> bool,
) -> Result<Option<crate::windows_imaging::NativeFrame>, String> {
    Ok(
        focusview_raster::avif::decode(path, edge, full, cancel)?.map(|frame| {
            crate::windows_imaging::NativeFrame {
                width: frame.width,
                height: frame.height,
                oriented_width: frame.oriented_width,
                oriented_height: frame.oriented_height,
                rgba: frame.rgba,
                description: frame.description,
                editor_safe: false,
                backend: crate::decoder::DecodeBackend::RustAvif,
            }
        }),
    )
}
#[cfg(test)]
#[path = "m5_avif_pipeline.rs"]
mod pipeline;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "manual independent AVIF alpha fixture acceptance"]
    fn verify_avif_alpha_against_independent_decoder() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-continue-20261023");
        let frame = decode(&root.join("alpha.avif"), 4096, false, || false)
            .unwrap()
            .unwrap();
        let expected = image::open(root.join("alpha-reference.png"))
            .unwrap()
            .into_rgba8();
        assert_eq!((frame.width, frame.height), expected.dimensions());
        for (actual, reference) in frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_raw().as_chunks::<4>().0)
        {
            assert_eq!(actual[3], reference[3]);
            if actual[3] != 0 {
                for i in 0..3 {
                    assert!((i16::from(actual[i]) - i16::from(reference[i])).abs() <= 2);
                }
            }
        }
        println!(
            "AVIF_ALPHA_ACCEPTED={}x{}; independent RGB tolerance2, alpha exact",
            frame.width, frame.height
        );
    }
}
