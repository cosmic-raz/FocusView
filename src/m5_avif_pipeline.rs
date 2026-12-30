//! Original independent presentation/resource acceptance for the shared decoder.
use super::decode;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "independent libavif/LittleCMS fixtures; set FOCUSVIEW_AVIF_FIXTURES"]
    fn verify_avif_primary_orientation_icc_depth_and_reduction() {
        let root = std::path::PathBuf::from(
            std::env::var_os("FOCUSVIEW_AVIF_FIXTURES").expect("fixture root is required"),
        );
        let cases = std::fs::read_to_string(root.join("manifest.tsv")).unwrap();
        let mut accepted = 0;
        let mut refused = 0;
        for line in cases.lines() {
            let case: Vec<_> = line.split('\t').collect();
            assert_eq!(case.len(), 6);
            let name = case[0];
            let path = root.join(case[1]);
            if case[3] == "True" {
                let error = decode(&path, 8192, true, || false).err().unwrap();
                assert!(error.contains("HDR"), "{name}: {error}");
                println!("AVIF_REFUSED {name}: {error}");
                refused += 1;
                continue;
            }
            let frame = decode(&path, 8192, true, || false).unwrap().unwrap();
            let reference16 = image::open(root.join(case[2])).unwrap().into_rgba16();
            let reference = image::RgbaImage::from_raw(
                reference16.width(),
                reference16.height(),
                reference16
                    .as_raw()
                    .iter()
                    .map(|s| ((u32::from(*s) + 128) / 257) as u8)
                    .collect(),
            )
            .unwrap();
            assert_eq!(
                (frame.width, frame.height),
                reference.dimensions(),
                "{name}"
            );
            assert_eq!(
                (frame.oriented_width, frame.oriented_height),
                reference.dimensions(),
                "{name} source geometry"
            );
            assert!(!frame.editor_safe, "{name}: no silent SDR editor promotion");
            let mut error = [0i16; 4];
            for (actual, expected) in frame.rgba.as_chunks::<4>().0.iter().zip(reference.pixels()) {
                error[3] = error[3].max((i16::from(actual[3]) - i16::from(expected[3])).abs());
                // Fully transparent color is unobservable; lower alpha amplifies
                // differences in independent premultiplication implementations.
                if actual[3] >= 16 {
                    for c in 0..3 {
                        error[c] =
                            error[c].max((i16::from(actual[c]) - i16::from(expected[c])).abs());
                    }
                }
            }
            let tolerance: i16 = case[5].parse().unwrap();
            assert!(
                error[..3].iter().all(|v| *v <= tolerance),
                "{name}: {error:?}"
            );
            assert!(error[3] <= 1, "{name} alpha: {error:?}");
            let preview = decode(&path, 64, false, || false).unwrap().unwrap();
            assert!(preview.width.max(preview.height) <= 64, "{name}");
            assert_eq!(
                (preview.oriented_width, preview.oriented_height),
                reference.dimensions()
            );
            let thumb = decode(&path, 1, false, || false).unwrap().unwrap();
            assert_eq!((thumb.width, thumb.height), (1, 1));
            if case[4] == "True" {
                assert_eq!(thumb.rgba, [240, 40, 10, 128]);
            }
            let mut calls = 0;
            assert!(
                decode(&path, 64, false, || {
                    calls += 1;
                    calls >= 8
                })
                .unwrap()
                .is_none(),
                "{name}: active cancellation"
            );
            assert!(decode(&path, 64, false, || true).unwrap().is_none());
            println!(
                "AVIF_ACCEPTED {name}: {}x{}, max RGBA error {error:?}, preview/1px/active-cancel/protected editor",
                frame.width, frame.height
            );
            accepted += 1;
        }
        assert_eq!(accepted, 22);
        assert_eq!(refused, 2);
    }

    #[test]
    #[ignore = "large independent AVIF fixture/resource acceptance; set FOCUSVIEW_AVIF_FIXTURES"]
    fn verify_avif_large_depth_resources_and_cancelled_reuse() {
        use sha2::{Digest, Sha256};
        let root = std::path::PathBuf::from(
            std::env::var_os("FOCUSVIEW_AVIF_FIXTURES").expect("fixture root is required"),
        );
        let path = root.join("large-12.avif");
        let before = Sha256::digest(std::fs::read(&path).unwrap());
        let full = decode(&path, 8192, true, || false).unwrap().unwrap();
        assert_eq!((full.width, full.height), (3200, 2400));
        assert!(!full.editor_safe);
        assert!(full.description.contains("12-bit SDR"));
        let reference = image::open(root.join("large-12-reference16.png"))
            .unwrap()
            .into_rgba16();
        assert_eq!((full.width, full.height), reference.dimensions());
        let max_error = full
            .rgba
            .iter()
            .zip(reference.as_raw())
            .map(|(a, b)| (i32::from(*a) - ((u32::from(*b) + 128) / 257) as i32).abs())
            .max()
            .unwrap();
        assert!(
            max_error <= 1,
            "large independent reference error {max_error}"
        );
        drop(reference);
        drop(full);
        let small = decode(&path, 256, false, || false).unwrap().unwrap();
        assert_eq!((small.width, small.height), (256, 192));
        assert_eq!((small.oriented_width, small.oriented_height), (3200, 2400));
        let mut calls = 0;
        assert!(
            decode(&path, 256, false, || {
                calls += 1;
                calls >= 8
            })
            .unwrap()
            .is_none()
        );
        let cases = std::fs::read_to_string(root.join("manifest.tsv")).unwrap();
        let paths: Vec<_> = cases
            .lines()
            .filter_map(|line| {
                let case: Vec<_> = line.split('\t').collect();
                (case[3] == "False").then(|| root.join(case[1]))
            })
            .collect();
        let mut baseline = None;
        for n in 0..88 {
            let file = &paths[n % paths.len()];
            let frame = decode(file, 64, false, || false).unwrap().unwrap();
            assert!(frame.width.max(frame.height) <= 64);
            let mut calls = 0;
            assert!(
                decode(file, 64, false, || {
                    calls += 1;
                    calls >= 8
                })
                .unwrap()
                .is_none()
            );
            assert_eq!(focusview_raster::avif::active_decodes(), 0);
            if n == 21 {
                baseline = Some(crate::m5_acceptance::resources());
            }
        }
        let baseline = baseline.unwrap();
        let end = crate::m5_acceptance::resources();
        assert!(
            end.1 <= baseline.1 + 8,
            "AVIF handle growth {baseline:?} -> {end:?}"
        );
        assert!(
            end.0 <= baseline.0 + 128 * 1024 * 1024,
            "AVIF private growth {baseline:?} -> {end:?}"
        );
        assert_eq!(Sha256::digest(std::fs::read(&path).unwrap()), before);
        println!(
            "AVIF_LARGE_RESOURCE_ACCEPTED=3200x2400/12-bit, full max RGBA error {max_error}, 256x192 preview, active cancellation, 88 decode/cancel pairs, permits drained; resources {baseline:?} -> {end:?}; source SHA unchanged"
        );
    }
}
