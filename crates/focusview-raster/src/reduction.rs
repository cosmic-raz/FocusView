//! Shared alpha-safe reduction of normalized high-depth samples.
use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage};
/// Keep normalized high-depth samples until after the spatial reduction.
/// The caller admits the source dimensions/allocation before constructing it.
pub fn thumbnail16(
    mut source: ImageBuffer<Rgba<u16>, Vec<u16>>,
    edge: u32,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<RgbaImage>, String> {
    if edge == 0 {
        return Err("Preview edge must be nonzero".into());
    }
    if cancel() {
        return Ok(None);
    }
    let reduce = source.width().max(source.height()) > edge;
    if reduce {
        for row in source.rows_mut() {
            if cancel() {
                return Ok(None);
            }
            for p in row {
                let alpha = u32::from(p[3]);
                for c in &mut p.0[..3] {
                    *c = ((u32::from(*c) * alpha + 32767) / 65535) as u16;
                }
            }
        }
        source = DynamicImage::ImageRgba16(source)
            .thumbnail(edge, edge)
            .into_rgba16();
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(source.as_raw().len())
        .map_err(|_| "Normalized preview allocation failed")?;
    for row in source.rows() {
        if cancel() {
            return Ok(None);
        }
        for p in row {
            let alpha = u32::from(p[3]);
            let a = ((alpha + 128) / 257) as u8;
            for c in &p.0[..3] {
                bytes.push(if reduce {
                    if a == 0 {
                        0
                    } else {
                        ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8
                    }
                } else {
                    ((u32::from(*c) + 128) / 257) as u8
                });
            }
            bytes.push(a);
        }
    }
    let output = RgbaImage::from_raw(source.width(), source.height(), bytes)
        .ok_or("Invalid normalized preview canvas")?;
    Ok(Some(output))
}
