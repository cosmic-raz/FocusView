//! Bounded software ICC pixels; never quantize high-depth samples before color.
use image::{DynamicImage, GenericImageView, ImageBuffer, Rgba};
use moxcms::{
    ColorProfile, DataColorSpace, Layout, Transform16BitExecutor, TransformOptions, Xyzd,
};
use std::sync::Arc;
pub(crate) type Rgba16 = ImageBuffer<Rgba<u16>, Vec<u16>>;
pub(crate) fn dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16_000_000 {
        return Err("ICC image exceeds the 16 MP software normalization limit".into());
    }
    Ok(())
}
pub(crate) fn image(
    image: DynamicImage,
    source: &ColorProfile,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Rgba16>, String> {
    if cancel() {
        return Ok(None);
    }
    let (width, height) = image.dimensions();
    let channels = match image.color() {
        image::ColorType::Rgb8 => Some(3),
        image::ColorType::Rgba8 => Some(4),
        _ => None,
    };
    if let Some(channels) = channels {
        return rgb8_rows(&image, source, channels, cancel);
    }
    dimensions(width, height)?;
    let gray = matches!(
        image.color(),
        image::ColorType::L8
            | image::ColorType::La8
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let layout = match source.color_space {
        DataColorSpace::Rgb if !gray => Layout::Rgba,
        DataColorSpace::Gray if gray => Layout::GrayAlpha,
        _ => return Err("ICC profile color space does not match the source samples".into()),
    };
    let values = if gray {
        image.into_luma_alpha16().into_raw()
    } else {
        image.into_rgba16().into_raw()
    };
    samples(source, layout, width, height, values, cancel)
}
pub(crate) fn samples(
    source: &ColorProfile,
    layout: Layout,
    width: u32,
    height: u32,
    values: Vec<u16>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Rgba16>, String> {
    if cancel() {
        return Ok(None);
    }
    dimensions(width, height)?;
    let channels = match layout {
        Layout::GrayAlpha => 2,
        Layout::Rgba => 4,
        _ => return Err("Unsupported ICC source layout".into()),
    };
    if values.len() as u64 != u64::from(width) * u64::from(height) * channels as u64 {
        return Err("ICC sample count does not match source dimensions".into());
    }
    let transform = transform(source, layout)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(width as usize * height as usize * 4)
        .map_err(|_| "ICC output allocation failed")?;
    let mut row = vec![0u16; width as usize * 4];
    for input in values.chunks_exact(width as usize * channels) {
        if cancel() {
            return Ok(None);
        }
        transform
            .transform(input, &mut row)
            .map_err(|e| format!("ICC conversion failed: {e}"))?;
        if source.color_space == DataColorSpace::Cmyk {
            for p in row.as_chunks_mut::<4>().0 {
                p[3] = 65535;
            }
        }
        rgba.extend_from_slice(&row);
    }
    Ok(Some(
        ImageBuffer::from_raw(width, height, rgba).ok_or("Invalid normalized ICC canvas")?,
    ))
}

fn transform(source: &ColorProfile, layout: Layout) -> Result<Arc<Transform16BitExecutor>, String> {
    let mut target = ColorProfile::new_srgb();
    // Use the Little CMS sRGB D50 colorants, expressed in ICC s15Fixed16 units.
    // The temperature-derived defaults shift dark RGB codes even for nominal sRGB inputs.
    let xyz = |x, y, z| Xyzd {
        x: f64::from(x) / 65_536.,
        y: f64::from(y) / 65_536.,
        z: f64::from(z) / 65_536.,
    };
    target.red_colorant = xyz(0x6fa0, 0x38f5, 0x0390);
    target.green_colorant = xyz(0x6297, 0xb787, 0x18d9);
    target.blue_colorant = xyz(0x249f, 0x0f84, 0xb6c3);
    source
        .create_transform_16bit(
            layout,
            &target,
            Layout::Rgba,
            TransformOptions {
                prefer_fixed_point: false,
                ..Default::default()
            },
        )
        .map_err(|e| format!("ICC transform unavailable: {e}"))
}

/// Expand and transform one decoded PNG row at a time. The only
/// image-sized 16-bit allocation is the normalized output.
fn rgb8_rows(
    image: &DynamicImage,
    source: &ColorProfile,
    channels: usize,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Rgba16>, String> {
    if source.color_space != DataColorSpace::Rgb {
        return Err("ICC profile color space does not match the source samples".into());
    }
    let (width, height) = image.dimensions();
    let row_pixels = width as usize;
    let row_samples = row_pixels * 4;
    let transform = transform(source, Layout::Rgba)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(row_samples * height as usize)
        .map_err(|_| "ICC output allocation failed")?;
    let mut expanded = vec![u16::MAX; row_samples];
    let mut normalized = vec![0; row_samples];
    for row in image.as_bytes().chunks_exact(row_pixels * channels) {
        if cancel() {
            return Ok(None);
        }
        let (expanded_pixels, _) = expanded.as_chunks_mut::<4>();
        for (source_pixel, expanded_pixel) in row.chunks_exact(channels).zip(expanded_pixels) {
            for (input, output) in source_pixel.iter().zip(expanded_pixel) {
                *output = u16::from(*input) * 257;
            }
        }
        transform
            .transform(&expanded, &mut normalized)
            .map_err(|e| format!("ICC conversion failed: {e}"))?;
        rgba.extend_from_slice(&normalized);
    }
    ImageBuffer::from_raw(width, height, rgba)
        .map(Some)
        .ok_or_else(|| "Invalid normalized ICC canvas".into())
}
