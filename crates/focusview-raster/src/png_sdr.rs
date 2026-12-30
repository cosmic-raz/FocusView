//! Shared bounded PNG working-SDR normalization; retain u16 until reduction.
use crate::png_header::ColorHeader;
use image::{DynamicImage, ImageDecoder, metadata::Orientation};
use moxcms::{ColorProfile, ParsingOptions};
use std::{fs::File, io::BufReader, path::Path};
const MAX_PIXELS: u64 = 16_000_000;
// Match the existing viewer's 128 MiB full RGBA8 surface budget for
// low-depth RGB PNGs. Normalization retains a 256 MiB RGBA16 ceiling.
const MAX_RGB8_PIXELS: u64 = 128 * 1024 * 1024 / 4;
const MAX_ICC: usize = 4 * 1024 * 1024;
pub struct Normalized {
    pub pixels: image::ImageBuffer<image::Rgba<u16>, Vec<u16>>,
    pub depth: u16,
    pub alpha: bool,
}
pub fn decode(
    path: &Path,
    header: &ColorHeader,
    admit: &mut dyn FnMut(u32, u32) -> Result<(), String>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Normalized>, String> {
    if cancel() {
        return Ok(None);
    }
    if header.cicp.is_some_and(|v| [16, 18].contains(&v[1])) {
        return Err(
            "HDR PNG is not a working-SDR image-tool input; use an explicit SDR copy.".into(),
        );
    }
    let cicp_source = match header.cicp {
        Some([1, 13, 0, 1]) => Some(ColorProfile::new_srgb()),
        Some([12, 13, 0, 1]) => Some(ColorProfile::new_display_p3()),
        Some(_) => return Err(
            "PNG cICP color semantics are not accepted; refusing an assumed sRGB interpretation"
                .into(),
        ),
        None => None,
    };
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(65_535);
    limits.max_image_height = Some(65_535);
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut decoder = image::codecs::png::PngDecoder::with_limits(BufReader::new(file), limits)
        .map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    let color = decoder.color_type();
    admit_normalization(width, height, color)?;
    admit(width, height)?;
    let alpha = color.has_alpha();
    let depth = color.bits_per_pixel() / u16::from(color.channel_count());
    let source = if let Some(source) = cicp_source {
        source
    } else {
        let icc = decoder
            .icc_profile()
            .map_err(|e| e.to_string())?
            .ok_or("PNG ICC profile is missing or malformed")?;
        if icc.len() > MAX_ICC {
            return Err("Expanded ICC profile exceeds 4 MiB".into());
        }
        ColorProfile::new_from_slice_with_options(
            &icc,
            ParsingOptions {
                max_profile_size: MAX_ICC,
                max_allowed_clut_size: 4_000_000,
                max_allowed_trc_size: 40_000,
            },
        )
        .map_err(|e| format!("Invalid PNG ICC profile: {e}"))?
    };
    crate::profile::validate_transfer(&source)?;
    let orientation = decoder
        .exif_metadata()
        .map_err(|e| e.to_string())?
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    if cancel() {
        return Ok(None);
    }
    let image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let Some(pixels) = crate::icc_pixels::image(image, &source, cancel)? else {
        return Ok(None);
    };
    if cancel() {
        return Ok(None);
    }
    let mut image = DynamicImage::ImageRgba16(pixels);
    image.apply_orientation(orientation);

    Ok(Some(Normalized {
        pixels: image.into_rgba16(),
        depth,
        alpha,
    }))
}

fn admit_normalization(width: u32, height: u32, color: image::ColorType) -> Result<(), String> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 {
        return Err("ICC PNG dimensions must be nonzero".into());
    }
    if matches!(color, image::ColorType::Rgb8 | image::ColorType::Rgba8) {
        if pixels > MAX_RGB8_PIXELS {
            return Err("ICC PNG exceeds the 256 MiB normalized RGBA16 budget".into());
        }
    } else if pixels > MAX_PIXELS {
        return Err("ICC PNG exceeds the 16 MP normalization limit".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb8_budget_matches_the_viewer_surface_and_high_depth_keeps_the_existing_limit() {
        assert!(admit_normalization(6000, 4000, image::ColorType::Rgb8).is_ok());
        assert!(admit_normalization(8192, 4096, image::ColorType::Rgba8).is_ok());
        assert!(admit_normalization(8192, 4097, image::ColorType::Rgba8).is_err());
        assert!(admit_normalization(4096, 4096, image::ColorType::Rgb16).is_err());
        assert!(admit_normalization(0, 4096, image::ColorType::Rgb8).is_err());
    }
}
