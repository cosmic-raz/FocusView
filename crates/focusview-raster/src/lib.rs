//! Read-only raster adapter shared by similarity and local image-model pipelines.
//! No GUI, native model session, background service or transport.
#[cfg(windows)]
pub mod avif;
pub mod avif_meta;
mod color;
mod decode;
#[cfg(test)]
mod format_tests;
mod gaussian;
#[cfg(windows)]
mod heic;
pub mod heif;
mod icc_pixels;
mod jpeg_icc;
pub mod jxl;
#[cfg(windows)]
pub mod metadata_integrity;
pub mod png_header;
pub mod png_sdr;
pub mod profile;
mod raw;
pub mod reduction;
mod resize;
mod tiff_meta;
mod tiff_sdr;
#[cfg(windows)]
mod windows_codec;
pub use color::{flatten_q8, over_q8};
pub use decode::Raster;
pub use focusview_edit::InputEdits;
pub use gaussian::gaussian_q8;
pub use resize::{Filter, resize_output_rgba, resize_rgba};
pub type Result<T> = std::result::Result<T, String>;
use std::sync::atomic::{AtomicBool, Ordering};
pub(crate) fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Raster operation cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
pub fn decode_file(source: &focusview_analysis::Identity, cancel: &AtomicBool) -> Result<Raster> {
    check(cancel)?;
    if !source.current() {
        return Err("Raster source is no longer current.".into());
    }
    let raster = decode::file(source, cancel)?;
    check(cancel)?;
    if !source.current() {
        return Err("Raster source changed while decoding.".into());
    }
    Ok(raster)
}

/// Convert unprofiled CMYK (`raster.cmyk == true`) in-place to opaque sRGB RGBA8.
pub fn normalize_cmyk(raster: &mut Raster, cancel: &AtomicBool) -> Result<()> {
    check(cancel)?;
    if raster.cmyk {
        flatten_q8(raster.pixels.as_mut(), true, false, [255; 4], cancel)?;
        raster.cmyk = false;
        raster.alpha = false;
    }
    Ok(())
}

/// Apply a captured editor recipe at full resolution, preserving the raster's
/// read-only decode policy. File-digest admission belongs to the caller's source
/// proof; this pure operation performs no filesystem or model work.
pub fn apply_edits(mut raster: Raster, edits: &InputEdits, cancel: &AtomicBool) -> Result<Raster> {
    check(cancel)?;
    normalize_cmyk(&mut raster, cancel)?;
    raster.pixels = edits.render_owned(raster.pixels, || cancel.load(Ordering::Acquire))?;
    raster.alpha = raster.pixels.pixels().any(|pixel| pixel.0[3] != 255);
    // Rendered edit pixels are normalized RGBA, not a source palette/CMYK plane.
    raster.palette = false;
    raster.cmyk = false;
    check(cancel)?;
    Ok(raster)
}

#[cfg(test)]
mod edited_tests {
    use super::*;
    use focusview_edit::edit_model::{Geometry, Markup, MarkupTool, Recipe};
    use image::{Rgba, RgbaImage};
    fn raster(pixels: RgbaImage) -> Raster {
        Raster {
            pixels,
            alpha: false,
            palette: true,
            cmyk: false,
            background: [9, 8, 7, 255],
        }
    }
    fn edits(recipe: Recipe) -> InputEdits {
        InputEdits::Snapshot {
            orientation: Default::default(),
            recipe,
            source_sha256: [0; 32],
        }
    }
    #[test]
    fn viewer_base_precedes_crop_and_all_64_user_geometry_slots_without_losing_source_proof() {
        use focusview_edit::Orientation;
        let source = RgbaImage::from_fn(7, 5, |x, y| {
            Rgba([
                x as u8 * 29,
                y as u8 * 41,
                (x + y) as u8,
                if x == 0 { 0 } else { 127 },
            ])
        });
        for turns in 0..4 {
            for flip in [false, true] {
                let orientation = Orientation::from_parts(turns, flip);
                let oriented = orientation.dimensions([7, 5]);
                let [width, height] = oriented.map(|n| n - 2);
                let mut recipe = Recipe::default();
                recipe
                    .apply_geometry(
                        Geometry::Crop {
                            x: 1,
                            y: 1,
                            width,
                            height,
                        },
                        oriented,
                    )
                    .unwrap();
                for _ in 0..63 {
                    recipe
                        .apply_geometry(Geometry::FlipHorizontal, oriented)
                        .unwrap();
                }
                assert_eq!(recipe.geometry.len(), 64);
                let input = InputEdits::Snapshot {
                    recipe,
                    source_sha256: [19; 32],
                    orientation,
                };
                assert_eq!(input.source_sha256(), Some(&[19; 32]));
                let output =
                    apply_edits(raster(source.clone()), &input, &AtomicBool::new(false)).unwrap();
                assert_eq!(output.pixels.dimensions(), (width, height));
                for y in 0..height {
                    for x in 0..width {
                        let [sx, sy] = orientation
                            .source_pixel([width - x, y + 1], [7, 5])
                            .unwrap();
                        assert_eq!(output.pixels.get_pixel(x, y), source.get_pixel(sx, sy));
                    }
                }
                assert!(output.alpha && !output.palette && !output.cmyk);
                let viewer = InputEdits::ViewerOrientation(orientation);
                assert_eq!(viewer.source_sha256(), None);
                let displayed =
                    apply_edits(raster(source.clone()), &viewer, &AtomicBool::new(false)).unwrap();
                assert_eq!(displayed.pixels.dimensions(), (oriented[0], oriented[1]));
                for y in 0..oriented[1] {
                    for x in 0..oriented[0] {
                        let [sx, sy] = orientation.source_pixel([x, y], [7, 5]).unwrap();
                        assert_eq!(displayed.pixels.get_pixel(x, y), source.get_pixel(sx, sy));
                    }
                }
            }
        }
    }
    #[test]
    fn model_pixels_apply_ordered_geometry_and_preserve_alpha() {
        let pixels = RgbaImage::from_fn(6, 4, |x, y| {
            Rgba([x as u8 * 30, y as u8 * 50, 99, x as u8 * 40])
        });
        let mut recipe = Recipe::default();
        for op in [
            Geometry::Clockwise,
            Geometry::Crop {
                x: 1,
                y: 1,
                width: 2,
                height: 3,
            },
            Geometry::FlipHorizontal,
        ] {
            recipe.apply_geometry(op, [6, 4]).unwrap();
        }
        let result = apply_edits(
            raster(pixels.clone()),
            &edits(recipe),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.pixels.dimensions(), (2, 3));
        for y in 0..3 {
            for x in 0..2 {
                assert_eq!(
                    result.pixels.get_pixel(x, y),
                    pixels.get_pixel(y + 1, x + 1)
                );
            }
        }
        assert!(result.alpha && !result.palette && !result.cmyk);
        assert_eq!(result.background, [9, 8, 7, 255]);
    }
    #[test]
    fn model_adjustments_precede_markup_and_alpha_is_recomputed() {
        let mut recipe = Recipe::default();
        recipe.adjustments.exposure = 1.;
        recipe
            .add_stroke(Markup {
                tool: MarkupTool::Pen,
                rgb: [0, 255, 0],
                width_percent: 5.,
                points: vec![[0., 4. / 7.], [1., 4. / 7.]],
                clip: None,
            })
            .unwrap();
        let result = apply_edits(
            raster(RgbaImage::from_pixel(8, 8, Rgba([40, 40, 40, 255]))),
            &edits(recipe),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(result.pixels.get_pixel(4, 4).0, [0, 255, 0, 255]);
        assert!(!result.alpha);
        let mut recipe = Recipe::default();
        recipe
            .apply_geometry(Geometry::Straighten(30.), [8, 8])
            .unwrap();
        let result = apply_edits(
            raster(RgbaImage::from_pixel(8, 8, Rgba([40, 40, 40, 255]))),
            &edits(recipe),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(result.alpha);
        assert_eq!(result.pixels.get_pixel(0, 0).0, [0; 4]);
    }
    #[test]
    fn invalid_geometry_and_cancellation_never_yield_a_model_input() {
        let mut recipe = Recipe::default();
        recipe.geometry.push(Geometry::Crop {
            x: 8,
            y: 0,
            width: 1,
            height: 1,
        });
        assert!(
            apply_edits(
                raster(RgbaImage::new(8, 8)),
                &edits(recipe),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(
            apply_edits(
                raster(RgbaImage::new(8, 8)),
                &edits(Recipe::default()),
                &AtomicBool::new(true)
            )
            .is_err()
        );
        // Cancellation during row traversal, rather than admission alone.
        let count = std::cell::Cell::new(0);
        assert!(
            focusview_edit::edit_pixels::render(
                &RgbaImage::new(128, 128),
                &Recipe::default(),
                None,
                || {
                    count.set(count.get() + 1);
                    count.get() > 3
                }
            )
            .is_err()
        );
        assert!(count.get() > 3);
    }

    #[test]
    fn unprofiled_cmyk_converts_to_opaque_srgb_before_edits_instead_of_treating_k_as_alpha() {
        // Pure cyan (C=255, M=0, Y=0, K=0) -> R=0, G=255, B=255, A=255 (NOT A=0 transparent!).
        // Mid-key magenta (C=0, M=255, Y=0, K=128) -> R=127, G=0, B=127, A=255.
        let mut pixels = RgbaImage::new(2, 1);
        pixels.put_pixel(0, 0, Rgba([255, 0, 0, 0]));
        pixels.put_pixel(1, 0, Rgba([0, 255, 0, 128]));
        let cmyk_raster = Raster {
            pixels,
            alpha: false,
            palette: false,
            cmyk: true,
            background: [255; 4],
        };
        let output = apply_edits(
            cmyk_raster,
            &edits(Recipe::default()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!output.cmyk);
        assert!(!output.alpha);
        assert_eq!(output.pixels.get_pixel(0, 0).0, [0, 255, 255, 255]);
        assert_eq!(output.pixels.get_pixel(1, 0).0, [127, 0, 127, 255]);
    }
}
