//! AVIF samples stay at 16-bit precision through color/alpha/geometry reduction.
use super::{Decoder, MAX_FILE, MAX_PIXELS, Picture, permit};
use crate::avif_meta::Metadata;
use image::{ImageBuffer, Rgba};
use moxcms::{ColorProfile, Layout, TransformOptions};
use std::{io::Read, path::Path};

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub oriented_width: u32,
    pub oriented_height: u32,
    pub rgba: Vec<u8>,
    pub description: String,
}
fn full_pixel_bytes(width: u32, height: u32, edge: u32) -> Result<(), String> {
    let bytes = u64::from(width) * u64::from(height) * 4;
    if width == 0 || height == 0 || width.max(height) > edge.min(8192) {
        return Err("Source exceeds the single-texture dimension limit; preview retained".into());
    }
    if bytes > 128 * 1024 * 1024 {
        return Err("Source exceeds the 128 MiB final-surface budget; preview retained".into());
    }
    Ok(())
}

struct Plane<'a> {
    bytes: &'a [u8],
    stride: usize,
    sample_bytes: usize,
}
impl Plane<'_> {
    fn sample(&self, x: usize, y: usize) -> u16 {
        let offset = y * self.stride + x * self.sample_bytes;
        if self.sample_bytes == 1 {
            u16::from(self.bytes[offset])
        } else {
            u16::from_ne_bytes([self.bytes[offset], self.bytes[offset + 1]])
        }
    }
}
fn plane(
    picture: &Picture,
    index: usize,
    width: usize,
    height: usize,
) -> Result<Plane<'_>, String> {
    if ![8, 10, 12].contains(&picture.0.p.bpc) || index > 2 || width == 0 || height == 0 {
        return Err("Unsupported AVIF plane".into());
    }
    let sample_bytes = if picture.0.p.bpc == 8 { 1 } else { 2 };
    let stride = usize::try_from(picture.0.stride[usize::from(index != 0)])
        .map_err(|_| "Invalid AVIF stride")?;
    let row_bytes = width
        .checked_mul(sample_bytes)
        .ok_or("AVIF row size overflow")?;
    if stride < row_bytes || stride > 128 * 1024 || stride % sample_bytes != 0 {
        return Err("Invalid AVIF plane stride".into());
    }
    let count = stride
        .checked_mul(height - 1)
        .and_then(|n| n.checked_add(row_bytes))
        .ok_or("AVIF plane extent overflow")?;
    let pointer = picture.0.data[index].ok_or("AVIF plane missing")?;
    // SAFETY: the default rav1d allocator owns all admitted logical rows for
    // this picture lifetime. Positive stride/extent/depth exclude final padding.
    Ok(Plane {
        bytes: unsafe { std::slice::from_raw_parts(pointer.as_ptr().cast::<u8>(), count) },
        stride,
        sample_bytes,
    })
}

pub(super) fn rgb16(
    y: u16,
    u: u16,
    v: u16,
    depth: u8,
    matrix: u16,
    full: bool,
) -> Result<[u16; 3], String> {
    if ![8, 10, 12].contains(&depth) {
        return Err("Unsupported AVIF sample depth".into());
    }
    let maximum = f64::from((1u16 << depth) - 1);
    if [y, u, v].iter().any(|s| f64::from(*s) > maximum) {
        return Err("AVIF sample exceeds declared depth".into());
    }
    if matrix == 0 {
        return Ok([v, y, u].map(|s| (f64::from(s) / maximum * 65535.0).round() as u16));
    }
    let (kr, kb) = match matrix {
        1 => (0.2126, 0.0722),
        5 | 6 => (0.299, 0.114),
        9 => (0.2627, 0.0593),
        _ => return Err(format!("AVIF matrix {matrix} is not supported")),
    };
    let scale = f64::from(1u16 << (depth - 8));
    let center = f64::from(1u16 << (depth - 1));
    let (y, cb, cr) = if full {
        (
            f64::from(y) / maximum,
            (f64::from(u) - center) / maximum,
            (f64::from(v) - center) / maximum,
        )
    } else {
        (
            (f64::from(y) - 16.0 * scale) / (219.0 * scale),
            (f64::from(u) - center) / (224.0 * scale),
            (f64::from(v) - center) / (224.0 * scale),
        )
    };
    let r = y + 2.0 * (1.0 - kr) * cr;
    let b = y + 2.0 * (1.0 - kb) * cb;
    let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
    Ok([r, g, b].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16))
}

fn color_profile(
    metadata: &Metadata,
    primaries: u16,
    transfer: u16,
) -> Result<Option<ColorProfile>, String> {
    use moxcms::{
        CicpColorPrimaries, CicpProfile, DataColorSpace, MatrixCoefficients, ParsingOptions,
        TransferCharacteristics,
    };
    if [16, 18].contains(&transfer) {
        return Err(
            "AVIF PQ/HLG requires a separately verified HDR-to-SDR path; refusing unmanaged HDR"
                .into(),
        );
    }
    if let Some(icc) = &metadata.icc {
        crate::profile::check_icc_sdr(icc)?;
        let profile = ColorProfile::new_from_slice_with_options(
            icc,
            ParsingOptions {
                max_profile_size: 4 * 1024 * 1024,
                max_allowed_clut_size: 4_000_000,
                max_allowed_trc_size: 40_000,
            },
        )
        .map_err(|e| format!("Invalid AVIF ICC: {e}"))?;
        if profile.color_space != DataColorSpace::Rgb {
            return Err("AVIF ICC must describe RGB samples".into());
        }
        return Ok(Some(profile));
    }
    let primaries = if primaries == 2 { 1 } else { primaries };
    let transfer = if transfer == 2 { 13 } else { transfer };
    if ![1, 5, 6, 9, 12].contains(&primaries) || ![1, 6, 8, 13, 14, 15].contains(&transfer) {
        return Err("Unsupported AVIF SDR primaries/transfer".into());
    }
    if primaries == 1 && transfer == 13 {
        return Ok(None);
    }
    Ok(Some(ColorProfile::new_from_cicp(CicpProfile {
        color_primaries: CicpColorPrimaries::try_from(primaries as u8)
            .map_err(|e| e.to_string())?,
        transfer_characteristics: TransferCharacteristics::try_from(transfer as u8)
            .map_err(|e| e.to_string())?,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    })))
}

fn color_signal(
    metadata: &Metadata,
    stream: [u16; 3],
    full_range: bool,
) -> Result<[u16; 3], String> {
    let signal = metadata.color.unwrap_or(stream);
    if [signal[1], stream[1]].iter().any(|t| [16, 18].contains(t)) {
        return Err("AVIF HDR transfer requires a separately verified tone-mapping path".into());
    }
    if metadata.color.is_some() && stream.iter().zip(signal).any(|(a, b)| *a != 2 && *a != b) {
        return Err("AVIF container and bitstream color declarations disagree".into());
    }
    if metadata.full_range.is_some_and(|range| range != full_range) {
        return Err("AVIF container and bitstream ranges disagree".into());
    }
    Ok(signal)
}

pub fn decode(
    path: &Path,
    edge: u32,
    full: bool,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<Frame>, String> {
    if cancel() {
        return Ok(None);
    }
    if edge == 0 {
        return Err("AVIF target edge must be nonzero".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_FILE {
        return Err("AVIF exceeds the 64 MiB input bound".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("AVIF input changed beyond its bound".into());
    }
    if cancel() {
        return Ok(None);
    }
    let metadata = crate::avif_meta::inspect(&bytes)?;
    let Some(_permit) = permit(&mut cancel) else {
        return Ok(None);
    };
    let avif = avif_parse::read_avif(&mut std::io::Cursor::new(&bytes))
        .map_err(|e| format!("AVIF container decode failed: {e}"))?;
    let info = avif.primary_item_metadata().map_err(|e| e.to_string())?;
    let (w, h) = (info.max_frame_width.get(), info.max_frame_height.get());
    if !info.still_picture
        || ![8, 10, 12].contains(&info.bit_depth)
        || u64::from(w) * u64::from(h) > u64::from(MAX_PIXELS)
        || w.max(h) > 8192
    {
        return Err("AVIF accepts bounded 8/10/12-bit SDR stills up to 16 MP / 8192 edge".into());
    }
    if metadata.dimensions != Some([w, h]) {
        return Err("AVIF primary spatial extent disagrees with bitstream".into());
    }
    if full {
        full_pixel_bytes(w, h, edge)?;
    }
    if let Some(alpha) = avif.alpha_item_metadata().map_err(|e| e.to_string())?
        && (!alpha.still_picture
            || alpha.bit_depth != info.bit_depth
            || alpha.max_frame_width.get() != w
            || alpha.max_frame_height.get() != h)
    {
        return Err("AVIF alpha geometry/depth is unsupported".into());
    }
    let mut decoder = Decoder::new()?;
    let picture = decoder.frame(&avif.primary_item)?;
    if cancel() {
        return Ok(None);
    }
    if picture.0.p.w != w as i32
        || picture.0.p.h != h as i32
        || picture.0.p.bpc != i32::from(info.bit_depth)
    {
        return Err("AVIF picture geometry/depth disagrees with header".into());
    }
    let header = picture.0.seq_hdr.ok_or("AVIF sequence header missing")?;
    // SAFETY: picture retains its immutable reference-counted sequence header.
    let header = unsafe { header.as_ref() };
    let full_range = header.color_range != 0;
    let [primaries, transfer, matrix] = color_signal(
        &metadata,
        [header.pri as u16, header.trc as u16, header.mtrx as u16],
        full_range,
    )?;
    if ![0, 1, 5, 6, 9].contains(&matrix) {
        return Err("Unsupported AVIF decoded color matrix".into());
    }
    let source_profile = color_profile(&metadata, primaries, transfer)?;
    let (width, height) = (w as usize, h as usize);
    let (sx, sy) = match picture.0.p.layout {
        0 => (0, 0),
        1 => (1, 1),
        2 => (1, 0),
        3 => (0, 0),
        _ => return Err("Unsupported AVIF chroma layout".into()),
    };
    if matrix == 0 && (picture.0.p.layout != 3 || !full_range) {
        return Err("AVIF identity matrix requires full-range 4:4:4".into());
    }
    let y = plane(&picture, 0, width, height)?;
    let chroma = if picture.0.p.layout == 0 {
        None
    } else {
        let (cw, ch) = (
            (width + (1 << sx) - 1) >> sx,
            (height + (1 << sy) - 1) >> sy,
        );
        Some((plane(&picture, 1, cw, ch)?, plane(&picture, 2, cw, ch)?))
    };
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(width * height * 4)
        .map_err(|_| "AVIF normalized output allocation failed")?;
    let center = 1u16 << (info.bit_depth - 1);
    for row in 0..height {
        if cancel() {
            return Ok(None);
        }
        for col in 0..width {
            let pixel = if let Some((u, v)) = &chroma {
                rgb16(
                    y.sample(col, row),
                    u.sample(col >> sx, row >> sy),
                    v.sample(col >> sx, row >> sy),
                    info.bit_depth,
                    matrix,
                    full_range,
                )?
            } else {
                rgb16(
                    y.sample(col, row),
                    center,
                    center,
                    info.bit_depth,
                    1,
                    full_range,
                )?
            };
            rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 65535]);
        }
    }
    drop(picture);
    if let Some(alpha) = &avif.alpha_item {
        let alpha = decoder.frame(alpha)?;
        if alpha.0.p.w != w as i32
            || alpha.0.p.h != h as i32
            || alpha.0.p.bpc != i32::from(info.bit_depth)
            || alpha.0.p.layout != 0
        {
            return Err("AVIF alpha picture geometry/depth is invalid".into());
        }
        let plane = plane(&alpha, 0, width, height)?;
        let header = alpha.0.seq_hdr.ok_or("AVIF alpha header missing")?;
        // SAFETY: alpha retains this immutable header for conversion.
        let range = unsafe { header.as_ref().color_range != 0 };
        let maximum = (1u16 << info.bit_depth) - 1;
        let scale = f64::from(1u16 << (info.bit_depth - 8));
        for row in 0..height {
            if cancel() {
                return Ok(None);
            }
            for col in 0..width {
                let sample = plane.sample(col, row);
                if sample > maximum {
                    return Err("AVIF alpha sample exceeds declared depth".into());
                }
                let a = if range {
                    (f64::from(sample) / f64::from(maximum) * 65535.0).round() as u16
                } else {
                    ((f64::from(sample) - 16.0 * scale) / (219.0 * scale) * 65535.0)
                        .clamp(0.0, 65535.0)
                        .round() as u16
                };
                let p = &mut rgba[(row * width + col) * 4..][..4];
                p[3] = a;
                if avif.premultiplied_alpha {
                    for c in &mut p[..3] {
                        *c = if a == 0 {
                            0
                        } else {
                            ((u64::from(*c) * 65535 + u64::from(a) / 2) / u64::from(a)).min(65535)
                                as u16
                        };
                    }
                }
            }
        }
    }
    if let Some(profile) = source_profile {
        let transform = profile
            .create_transform_16bit(
                Layout::Rgba,
                &ColorProfile::new_srgb(),
                Layout::Rgba,
                TransformOptions {
                    prefer_fixed_point: false,
                    ..Default::default()
                },
            )
            .map_err(|e| format!("AVIF color normalization failed: {e}"))?;
        let mut output_row = vec![0; width * 4];
        for row in rgba.chunks_exact_mut(width * 4) {
            if cancel() {
                return Ok(None);
            }
            transform
                .transform(row, &mut output_row)
                .map_err(|e| format!("AVIF color conversion failed: {e}"))?;
            row.copy_from_slice(&output_row);
        }
    }
    let pixels = ImageBuffer::<Rgba<u16>, _>::from_raw(w, h, rgba)
        .ok_or("Invalid AVIF normalized canvas")?;
    let Some(pixels) = metadata.orient(pixels, &mut cancel)? else {
        return Ok(None);
    };
    let (oriented_width, oriented_height) = pixels.dimensions();
    if full {
        full_pixel_bytes(oriented_width, oriented_height, edge)?;
    }
    let Some(output) = crate::reduction::thumbnail16(
        pixels,
        if full {
            oriented_width.max(oriented_height)
        } else {
            edge
        },
        &mut cancel,
    )?
    else {
        return Ok(None);
    };
    Ok(Some(Frame {
        width: output.width(),
        height: output.height(),
        oriented_width,
        oriented_height,
        rgba: output.into_raw(),
        description: format!(
            "AVIF source: {}-bit SDR, matrix {matrix}, {} range → 16-bit {} normalization, primary crop/rotate/mirror, alpha-safe reduction → straight sRGB RGBA8 display. Unspecified transfer assumes sRGB; nearest chroma reconstruction. HDR/animation and EXIF-only orientation are not accepted.",
            info.bit_depth,
            if full_range { "full" } else { "limited" },
            if metadata.icc.is_some() {
                "ICC"
            } else {
                "CICP"
            }
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn high_depth_range_endpoints_identity_and_invalid_samples() {
        for depth in [8, 10, 12] {
            let scale = 1 << (depth - 8);
            let center = 1 << (depth - 1);
            let maximum = (1 << depth) - 1;
            assert_eq!(
                rgb16(16 * scale, center, center, depth, 1, false).unwrap(),
                [0; 3]
            );
            assert_eq!(
                rgb16(235 * scale, center, center, depth, 9, false).unwrap(),
                [65535; 3]
            );
            assert_eq!(
                rgb16(maximum, maximum, 0, depth, 0, true).unwrap(),
                [0, 65535, 65535]
            );
            assert!(rgb16(maximum + 1, center, center, depth, 6, true).is_err());
        }
    }
    #[test]
    fn hdr_invalid_profile_and_unknown_transfer_fail_instead_of_assuming_srgb() {
        let metadata = Metadata::default();
        for transfer in [16, 18, 0, 3] {
            assert!(color_profile(&metadata, 1, transfer).is_err());
        }
        assert!(color_profile(&metadata, 2, 2).unwrap().is_none());
        let mut invalid = Metadata::default();
        invalid.icc = Some(vec![0; 256]);
        assert!(color_profile(&invalid, 1, 13).is_err());
    }

    #[test]
    fn conflicting_color_and_hidden_hdr_are_refused() {
        let mut metadata = Metadata::default();
        metadata.color = Some([1, 13, 1]);
        metadata.full_range = Some(true);
        assert_eq!(
            color_signal(&metadata, [2, 2, 2], true).unwrap(),
            [1, 13, 1]
        );
        for stream in [[9, 13, 1], [1, 8, 1], [1, 13, 9], [1, 16, 1], [1, 18, 1]] {
            assert!(color_signal(&metadata, stream, true).is_err());
        }
        assert!(color_signal(&metadata, [1, 13, 1], false).is_err());
    }
}
