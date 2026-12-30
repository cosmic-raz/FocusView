//! Viewer composition of shared PNG normalization and its existing HDR path.
pub use focusview_raster::profile::rgba8_transform;
#[cfg(test)]
use image::{DynamicImage, metadata::Orientation};
#[cfg(test)]
use moxcms::ColorProfile;
use std::path::Path;

pub fn decode_profiled_png(
    path: &Path,
    edge: u32,
    full: bool,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<crate::windows_imaging::NativeFrame>, String> {
    if cancel() {
        return Ok(None);
    }
    let header = crate::m5_png::inspect(path)?;
    if header
        .cicp
        .is_some_and(|value| [16, 18].contains(&value[1]))
    {
        return crate::m5_hdr::decode_png(path, edge, full, header, cancel);
    }
    let Some(normalized) = focusview_raster::png_sdr::decode(
        path,
        &header,
        &mut |width, height| {
            if full {
                crate::windows_imaging::full_pixel_bytes(width, height, edge)?;
            }
            Ok(())
        },
        &mut cancel,
    )?
    else {
        return Ok(None);
    };
    let depth = normalized.depth;
    let (oriented_width, oriented_height) = normalized.pixels.dimensions();
    if full {
        crate::windows_imaging::full_pixel_bytes(oriented_width, oriented_height, edge)?;
    }
    let output_edge = if full {
        oriented_width.max(oriented_height)
    } else {
        edge
    };
    let Some(pixels) = crate::m5_pixels::thumbnail16(normalized.pixels, output_edge, &mut cancel)?
    else {
        return Ok(None);
    };
    Ok(Some(crate::windows_imaging::NativeFrame {
        width: pixels.width(),
        height: pixels.height(),
        oriented_width,
        oriented_height,
        description: format!(
            "PNG source: {depth} bits/channel, {} → 16-bit sRGB normalization / alpha-safe reduction → straight RGBA8 display. Monitor profile/HDR output not verified.",
            if header.cicp.is_some() {
                "cICP (takes precedence over ICC)"
            } else {
                "embedded ICC"
            }
        ),
        editor_safe: depth <= 8,
        backend: crate::decoder::DecodeBackend::ManagedPng,
        rgba: pixels.into_raw(),
    }))
}

pub fn requires_normalization(path: &Path) -> Result<bool, String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        let metadata = crate::m5_png::inspect(path)?;
        Ok(metadata.icc || metadata.cicp.is_some())
    } else {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;
    fn linear_profile() -> Vec<u8> {
        let mut profile = ColorProfile::new_srgb();
        let linear = moxcms::ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        profile.encode().unwrap()
    }
    #[test]
    fn icc_16_bit_samples_are_transformed_before_quantization_and_alpha_survives() {
        let path = std::env::temp_dir().join(format!("focusview-icc16-{}.png", std::process::id()));
        let values = [32768u16, 16384, 8192, 32768];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let mut output = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut output);
        encoder.set_icc_profile(linear_profile()).unwrap();
        encoder
            .write_image(&bytes, 1, 1, image::ExtendedColorType::Rgba16)
            .unwrap();
        std::fs::write(&path, output).unwrap();
        assert!(requires_normalization(&path).unwrap());
        let actual = decode_profiled_png(&path, 4096, true, || false)
            .unwrap()
            .unwrap();
        // Independent IEC sRGB transfer function, applied to original u16 samples.
        for (i, sample) in values[..3].iter().enumerate() {
            let linear = f64::from(*sample) / 65535.0;
            let expected = (255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055)).round() as i32;
            assert!(
                (i32::from(actual.rgba[i]) - expected).abs() <= 2,
                "{} vs {expected}",
                actual.rgba[i]
            );
        }
        assert_eq!(actual.rgba[3], 128);
        assert!(!actual.editor_safe);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn malformed_icc_is_an_error_and_never_silently_unmanaged() {
        let path =
            std::env::temp_dir().join(format!("focusview-bad-icc-{}.png", std::process::id()));
        let mut output = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut output);
        encoder.set_icc_profile(vec![0; 256]).unwrap();
        encoder
            .write_image(&[128, 64, 32, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(&path, output).unwrap();
        assert!(decode_profiled_png(&path, 4096, false, || false).is_err());
        assert!(
            decode_profiled_png(&path, 4096, false, || true)
                .unwrap()
                .is_none()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn profiled_png_reduction_excludes_hidden_rgb_and_quantizes_after_resampling() {
        let path =
            std::env::temp_dir().join(format!("fv-png-reduction-{}.png", std::process::id()));
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .set_icc_profile(ColorProfile::new_srgb().encode().unwrap())
            .unwrap();
        encoder
            .write_image(
                &[200, 40, 10, 255, 0, 0, 255, 0],
                2,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let original = std::fs::read(&path).unwrap();
        let reduced = decode_profiled_png(&path, 1, false, || false)
            .unwrap()
            .unwrap();
        assert_eq!((reduced.width, reduced.height), (1, 1));
        assert_eq!(reduced.rgba, [200, 40, 10, 128]);
        assert_eq!((reduced.oriented_width, reduced.oriented_height), (2, 1));
        assert_eq!(std::fs::read(&path).unwrap(), original);

        // All samples remain near black in a 16-bit sRGB source. Quantizing
        // each sample first makes three pixels 1/255 and the average too bright.
        let values: Vec<u16> = [129u16, 129, 129, 0]
            .into_iter()
            .flat_map(|v| [v, v, v, 65535])
            .collect();
        let samples: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .set_icc_profile(ColorProfile::new_srgb().encode().unwrap())
            .unwrap();
        encoder
            .write_image(&samples, 4, 1, image::ExtendedColorType::Rgba16)
            .unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let reduced = decode_profiled_png(&path, 1, false, || false)
            .unwrap()
            .unwrap();
        assert_eq!(reduced.rgba, [0, 0, 0, 255]);
        assert!(!reduced.editor_safe);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn normalized_png_orientation_preview_and_real_thumbnail_share_alpha_safe_pixels() {
        let path = std::env::temp_dir().join(format!("fv-png-routes-{}.png", std::process::id()));
        let source = image::RgbaImage::from_fn(512, 256, |x, _| {
            image::Rgba(if x % 2 == 0 {
                [200, 40, 10, 255]
            } else {
                [0, 0, 255, 0]
            })
        });
        let mut bytes = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .write_image(source.as_raw(), 512, 256, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut metadata = crate::m5_png::chunk(b"cICP", &[1, 13, 0, 1]);
        metadata.extend(crate::m5_png::chunk(
            b"eXIf",
            &[
                73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
            ],
        ));
        bytes.splice(33..33, metadata);
        std::fs::write(&path, &bytes).unwrap();
        let full = crate::windows_imaging::decode_full(&path, 8192, 100_000_000, || false)
            .unwrap()
            .unwrap();
        assert_eq!((full.width, full.height), (256, 512));
        let mut expected = DynamicImage::ImageRgba8(source);
        expected.apply_orientation(Orientation::Rotate90);
        assert_eq!(full.rgba, expected.into_rgba8().into_raw());
        let preview = crate::windows_imaging::decode_preview(&path, 256, 100_000_000, || false)
            .unwrap()
            .unwrap();
        let thumbnail = crate::thumbnails::decode_thumb(&path, || false)
            .unwrap()
            .unwrap();
        assert_eq!((preview.width, preview.height), (128, 256));
        assert_eq!(thumbnail.size, [128, 256]);
        assert_eq!(preview.rgba, thumbnail.rgba);
        assert!(
            preview
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [200, 40, 10, 128])
        );
        assert!(preview.editor_safe);
        assert!(
            crate::thumbnails::decode_thumb(&path, || true)
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn explicit_hdr_profiles_are_refused_instead_of_silently_clipped() {
        let path =
            std::env::temp_dir().join(format!("focusview-hdr-policy-{}.png", std::process::id()));
        for profile in [
            ColorProfile::new_bt2020_pq(),
            ColorProfile::new_bt2020_hlg(),
        ] {
            let mut png = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
            encoder.set_icc_profile(profile.encode().unwrap()).unwrap();
            encoder
                .write_image(&[128, 128, 128, 255], 1, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            std::fs::write(&path, png).unwrap();
            assert!(
                decode_profiled_png(&path, 4096, false, || false)
                    .unwrap_err()
                    .contains("HDR")
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn display_p3_uses_independent_gamut_matrix_and_gray_uses_its_transfer() {
        let path = std::env::temp_dir().join(format!("focusview-p3-{}.png", std::process::id()));
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .set_icc_profile(ColorProfile::new_display_p3().encode().unwrap())
            .unwrap();
        encoder
            .write_image(&[128, 64, 32, 200], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        let output = decode_profiled_png(&path, 4096, false, || false)
            .unwrap()
            .unwrap();
        let linear = [128.0f64, 64.0, 32.0].map(|x| {
            let v = x / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        // D65 Display-P3 -> linear sRGB; independent published primary matrices.
        let matrix = [
            [1.224745, -0.224904, 0.0],
            [-0.042058, 1.042081, 0.0],
            [-0.019642, -0.078655, 1.098537],
        ];
        for (i, row) in matrix.iter().enumerate() {
            let v = (row[0] * linear[0] + row[1] * linear[1] + row[2] * linear[2]).clamp(0.0, 1.0);
            let encoded = if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            assert!((i32::from(output.rgba[i]) - (encoded * 255.0).round() as i32).abs() <= 3);
        }
        assert_eq!(output.rgba[3], 200);
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        encoder
            .set_icc_profile(ColorProfile::new_gray_with_gamma(2.2).encode().unwrap())
            .unwrap();
        encoder
            .write_image(&[128, 99], 1, 1, image::ExtendedColorType::La8)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        let output = decode_profiled_png(&path, 4096, false, || false)
            .unwrap()
            .unwrap();
        let linear = (128.0f64 / 255.0).powf(2.2);
        let expected = (255.0 * (1.055 * linear.powf(1.0 / 2.4) - 0.055)).round() as i32;
        for channel in &output.rgba[..3] {
            assert!((i32::from(*channel) - expected).abs() <= 2);
        }
        assert_eq!(output.rgba[3], 99);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn untagged_16_bit_gradient_is_reported_and_not_editor_eligible() {
        let path =
            std::env::temp_dir().join(format!("focusview-native16-{}.png", std::process::id()));
        let image = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_fn(256, 1, |x, _| {
            image::Rgba([(x * 257) as u16, 32768, 16384, 40000])
        });
        image.save(&path).unwrap();
        assert!(!requires_normalization(&path).unwrap());
        let output = crate::windows_imaging::decode_full(&path, 4096, 100_000_000, || false)
            .unwrap()
            .unwrap();
        assert!(!output.editor_safe, "{}", output.description);
        for (i, pixel) in output.rgba.as_chunks::<4>().0.iter().enumerate() {
            assert!((i32::from(pixel[0]) - i as i32).abs() <= 1);
            assert!((i32::from(pixel[1]) - 128).abs() <= 1);
            assert!((i32::from(pixel[2]) - 64).abs() <= 1);
            assert!((i32::from(pixel[3]) - 156).abs() <= 1);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn png_cicp_precedes_conflicting_icc_and_p3_matches_primary_matrix() {
        let path =
            std::env::temp_dir().join(format!("fv-cicp-priority-{}.png", std::process::id()));
        for (signal, expected) in [
            ([1, 13, 0, 1], [128u8, 64, 32, 200]),
            ([12, 13, 0, 1], [138, 59, 21, 200]),
        ] {
            let mut bytes = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
            encoder.set_icc_profile(linear_profile()).unwrap();
            encoder
                .write_image(&[128, 64, 32, 200], 1, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            bytes.splice(33..33, crate::m5_png::chunk(b"cICP", &signal));
            std::fs::write(&path, &bytes).unwrap();
            let output = decode_profiled_png(&path, 4096, true, || false)
                .unwrap()
                .unwrap();
            for (actual, reference) in output.rgba.iter().zip(expected) {
                assert!((i16::from(*actual) - i16::from(reference)).abs() <= 2);
            }
            assert!(output.description.contains("takes precedence"));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "manual native ICC/high-depth fixture generation"]
    fn emit_native_m5_color_fixtures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts/m5-native-acceptance-20261023/format-fixtures");
        std::fs::create_dir_all(&root).unwrap();
        for (name, profile) in [
            ("linear-icc", linear_profile()),
            (
                "display-p3",
                ColorProfile::new_display_p3().encode().unwrap(),
            ),
        ] {
            let pixels = image::RgbaImage::from_pixel(240, 150, image::Rgba([128, 64, 32, 255]));
            let mut bytes = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
            encoder.set_icc_profile(profile).unwrap();
            encoder
                .write_image(pixels.as_raw(), 240, 150, image::ExtendedColorType::Rgba8)
                .unwrap();
            std::fs::write(root.join(format!("{name}.png")), bytes).unwrap();
        }
        let image = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_fn(512, 128, |x, _| {
            image::Rgba([(x * 65535 / 511) as u16, 32768, 16384, 65535])
        });
        image.save(root.join("gradient-16bit.png")).unwrap();
        println!("M5_COLOR_FIXTURES={}", root.display());
    }

    #[test]
    #[ignore = "manual normalized PNG alpha/depth/orientation fixture and pipeline acceptance"]
    fn verify_m5_png_reduction_fixtures() {
        use sha2::{Digest, Sha256};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("artifacts/m5-png-alpha-20261023");
        let media = root.join("media-stable");
        std::fs::create_dir_all(&media).unwrap();
        let mut report = String::new();
        for (name, width, height, depth, profile, cicp, rotate, expected, tolerance) in [
            (
                "01-srgb8-alpha.png",
                512,
                256,
                8,
                Some(ColorProfile::new_srgb().encode().unwrap()),
                None,
                false,
                [200, 40, 10],
                0,
            ),
            (
                "02-linear16-alpha-exif6.png",
                512,
                256,
                16,
                Some(linear_profile()),
                None,
                true,
                [188, 137, 99],
                2,
            ),
            (
                "03-p3-16-alpha-wide.png",
                5000,
                40,
                16,
                None,
                Some([12, 13, 0, 1]),
                false,
                [138, 59, 21],
                2,
            ),
        ] {
            let values = if depth == 8 {
                [200, 40, 10]
            } else if rotate {
                [32768, 16384, 8192]
            } else {
                [128 * 257, 64 * 257, 32 * 257]
            };
            let pixels =
                image::ImageBuffer::<image::Rgba<u16>, _>::from_fn(width, height, |x, _| {
                    image::Rgba(if x % 2 == 0 {
                        [values[0], values[1], values[2], 65535]
                    } else {
                        [0, 0, 65535, 0]
                    })
                });
            let mut bytes = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
            if let Some(mut icc) = profile {
                // The profile encoder writes wall-clock creation time. Freeze
                // only that non-color header field for reproducible fixtures.
                let date: Vec<_> = [2026u16, 10, 23, 0, 0, 0]
                    .into_iter()
                    .flat_map(u16::to_be_bytes)
                    .collect();
                icc[24..36].copy_from_slice(&date);
                encoder.set_icc_profile(icc).unwrap();
            }
            if depth == 8 {
                let samples: Vec<_> = pixels
                    .as_raw()
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        if i % 4 == 3 {
                            (*v / 257) as u8
                        } else {
                            (*v).min(255) as u8
                        }
                    })
                    .collect();
                encoder
                    .write_image(&samples, width, height, image::ExtendedColorType::Rgba8)
                    .unwrap();
            } else {
                let samples: Vec<_> = pixels
                    .as_raw()
                    .iter()
                    .flat_map(|v| v.to_ne_bytes())
                    .collect();
                encoder
                    .write_image(&samples, width, height, image::ExtendedColorType::Rgba16)
                    .unwrap();
            }
            let mut metadata = Vec::new();
            if let Some(cicp) = cicp {
                metadata.extend(crate::m5_png::chunk(b"cICP", &cicp));
            }
            if rotate {
                metadata.extend(crate::m5_png::chunk(
                    b"eXIf",
                    &[
                        73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0,
                        0, 0,
                    ],
                ));
            }
            bytes.splice(33..33, metadata);
            let path = media.join(name);
            if path.exists() {
                assert!(
                    std::fs::read(&path).unwrap() == bytes,
                    "Refuse to overwrite a changed fixture"
                );
            }
            std::fs::write(&path, &bytes).unwrap();
            let full = crate::windows_imaging::decode_full(&path, 8192, 100_000_000, || false)
                .unwrap()
                .unwrap();
            let preview = crate::windows_imaging::decode_preview(&path, 256, 100_000_000, || false)
                .unwrap()
                .unwrap();
            let thumbnail = crate::thumbnails::decode_thumb(&path, || false)
                .unwrap()
                .unwrap();
            assert_eq!(
                (full.width, full.height),
                if rotate {
                    (height, width)
                } else {
                    (width, height)
                }
            );
            assert_eq!(preview.rgba, thumbnail.rgba);
            assert_eq!(preview.editor_safe, depth == 8);
            for p in preview.rgba.as_chunks::<4>().0 {
                // The wide fixture has 19/20 source columns per thumbnail
                // pixel. An odd bin contains one extra opaque/clear column;
                // 255/(2*19) bounds that occupancy error to seven alpha codes.
                let alpha_tolerance = if width == 5000 { 7 } else { 0 };
                assert!((i32::from(p[3]) - 128).abs() <= alpha_tolerance);
                for (c, expected) in p[..3].iter().zip(expected) {
                    assert!(
                        (i32::from(*c) - expected).abs() <= tolerance,
                        "{name}: {p:?}"
                    );
                }
            }
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            report.push_str(&format!("{name}: source {}x{} depth {depth}; oriented {}x{}; thumbnail {}x{}; first {:?}; expected {:?} tolerance {tolerance}; preview/thumbnail exact; source SHA256 {:x} unchanged\n",width,height,full.width,full.height,preview.width,preview.height,&preview.rgba[..4],expected,Sha256::digest(&bytes)));
        }
        std::fs::write(root.join("pipeline-acceptance.txt"), &report).unwrap();
        println!("{report}");
    }
}
