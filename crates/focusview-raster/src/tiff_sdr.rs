//! Original-precision profiled TIFF samples, including explicit gray alpha.
use crate::{Raster, Result, check};
use image::DynamicImage;
use moxcms::{DataColorSpace, Layout};
use std::{
    io::{Read, Seek},
    sync::atomic::{AtomicBool, Ordering},
};
use tiff::{
    decoder::{Decoder, DecodingResult},
    tags::Tag,
};

pub(super) fn decode(input: impl Read + Seek, icc: &[u8], cancel: &AtomicBool) -> Result<Raster> {
    let profile = crate::profile::parse_icc_sdr(icc)?;
    let mut limits = tiff::decoder::Limits::default();
    limits.decoding_buffer_size = 128 * 1024 * 1024;
    let mut decoder = Decoder::new(input)
        .map_err(|e| e.to_string())?
        .with_limits(limits);
    let (width, height) = decoder.dimensions().map_err(|e| e.to_string())?;
    crate::icc_pixels::dimensions(width, height)?;
    let samples = decoder
        .get_tag_u32(Tag::SamplesPerPixel)
        .map_err(|e| e.to_string())?;
    let photo = decoder
        .get_tag_u32(Tag::PhotometricInterpretation)
        .map_err(|e| e.to_string())?;
    let (layout, alpha) = match (profile.color_space, photo, samples) {
        (DataColorSpace::Rgb, 2, 3) => (Layout::Rgba, false),
        (DataColorSpace::Rgb, 2, 4) => (Layout::Rgba, true),
        (DataColorSpace::Gray, 0 | 1, 1) => (Layout::GrayAlpha, false),
        (DataColorSpace::Gray, 1, 2) => (Layout::GrayAlpha, true),
        (DataColorSpace::Cmyk, 5, 4) => (Layout::Rgba, false),
        _ => return Err("ICC profile color space does not match accepted TIFF samples".into()),
    };
    // Extra channels are never silently interpreted as alpha. Associated alpha
    // is expanded at original precision before nonlinear profile conversion.
    let associated = if alpha {
        match decoder
            .get_tag_u16_vec(Tag::ExtraSamples)
            .map_err(|e| e.to_string())?
            .as_slice()
        {
            [1] => true,
            [2] => false,
            _ => return Err("Profiled TIFF requires one explicit alpha interpretation".into()),
        }
    } else {
        false
    };
    let orientation = decoder
        .get_tag_u32(Tag::Orientation)
        .ok()
        .and_then(|n| u8::try_from(n).ok())
        .and_then(image::metadata::Orientation::from_exif)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    check(cancel)?;
    let values = match decoder.read_image().map_err(|e| e.to_string())? {
        DecodingResult::U8(values) => values.into_iter().map(|v| u16::from(v) * 257).collect(),
        DecodingResult::U16(values) => values,
        _ => return Err("Profiled TIFF requires unsigned 8-bit or 16-bit samples".into()),
    };
    let values = expand(values, samples as usize, layout, alpha, associated, cancel)?;
    let pixels = crate::icc_pixels::samples(&profile, layout, width, height, values, &mut || {
        cancel.load(Ordering::Acquire)
    })?
    .ok_or("TIFF ICC conversion cancelled")?;
    let mut image = DynamicImage::ImageRgba16(pixels);
    image.apply_orientation(orientation);
    let pixels = crate::reduction::thumbnail16(image.into_rgba16(), u32::MAX, || {
        cancel.load(Ordering::Acquire)
    })?
    .ok_or("TIFF conversion cancelled")?;
    Ok(Raster {
        pixels,
        alpha,
        palette: false,
        cmyk: false,
        background: [255; 4],
    })
}

fn expand(
    values: Vec<u16>,
    samples: usize,
    layout: Layout,
    alpha: bool,
    associated: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u16>> {
    let channels = if layout == Layout::GrayAlpha { 2 } else { 4 };
    if !values.len().is_multiple_of(samples) {
        return Err("TIFF sample count is not integral".into());
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(values.len() / samples * channels)
        .map_err(|_| "TIFF sample allocation failed")?;
    for (i, pixel) in values.chunks_exact(samples).enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        let opacity = if alpha { pixel[samples - 1] } else { 65535 };
        if associated {
            for value in &pixel[..samples - 1] {
                output.push(if opacity == 0 {
                    0
                } else {
                    ((u64::from(*value) * 65535 + u64::from(opacity) / 2) / u64::from(opacity))
                        .min(65535) as u16
                });
            }
            output.push(opacity);
        } else {
            output.extend_from_slice(pixel);
            if samples < channels {
                output.push(65535);
            }
        }
    }
    Ok(output)
}
