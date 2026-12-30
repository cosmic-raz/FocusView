//! Reduced SDR canvases in the accepted encoded-sRGB working space.
//! Resample premultiplied samples so transparent hidden colors cannot fringe.
use image::{DynamicImage, ImageBuffer, Rgba, RgbaImage};

pub use focusview_raster::reduction::thumbnail16;

pub fn thumbnail(
    source: RgbaImage,
    edge: u32,
    mut cancel: impl FnMut() -> bool,
) -> Result<Option<RgbaImage>, String> {
    if cancel() {
        return Ok(None);
    }
    if source.width().max(source.height()) <= edge {
        return Ok(Some(source));
    }
    if source.pixels().all(|p| p[3] == 255) {
        let reduced = DynamicImage::ImageRgba8(source)
            .thumbnail(edge, edge)
            .into_rgba8();
        return Ok((!cancel()).then_some(reduced));
    }
    let (w, h) = source.dimensions();
    let mut data = Vec::new();
    data.try_reserve_exact(source.as_raw().len())
        .map_err(|_| "Premultiplied preview allocation failed")?;
    for row in source.rows() {
        if cancel() {
            return Ok(None);
        }
        for p in row {
            let alpha = u32::from(p[3]);
            for color in &p.0[..3] {
                data.push(((u32::from(*color) * 257 * alpha + 127) / 255) as u16);
            }
            data.push((alpha * 257) as u16);
        }
    }
    drop(source);
    let premultiplied =
        ImageBuffer::<Rgba<u16>, _>::from_raw(w, h, data).ok_or("Invalid preview canvas")?;
    let reduced = DynamicImage::ImageRgba16(premultiplied)
        .thumbnail(edge, edge)
        .into_rgba16();
    let mut output = RgbaImage::new(reduced.width(), reduced.height());
    for (input, output) in reduced.rows().zip(output.rows_mut()) {
        if cancel() {
            return Ok(None);
        }
        for (p, q) in input.zip(output) {
            let alpha = f32::from(p[3]);
            let a = (alpha / 257.0).round() as u8;
            if a != 0 {
                for c in 0..3 {
                    q[c] = (f32::from(p[c]) * 255.0 / alpha).round().clamp(0.0, 255.0) as u8;
                }
                q[3] = a;
            }
        }
    }
    Ok(Some(output))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reduced_transparent_edge_keeps_visible_color_and_excludes_hidden_rgb() {
        let source = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([200, 40, 10, 255])
            } else {
                Rgba([0, 0, 255, 0])
            }
        });
        let reduced = thumbnail(source.clone(), 1, || false).unwrap().unwrap();
        assert_eq!(reduced.dimensions(), (1, 1));
        assert_eq!(reduced.get_pixel(0, 0).0, [200, 40, 10, 128]);
        assert!(thumbnail(source, 1, || true).unwrap().is_none());
    }

    #[test]
    fn high_depth_reduction_cancels_mid_rows_and_preserves_native_size_samples() {
        let source = ImageBuffer::<Rgba<u16>, _>::from_pixel(4, 8, Rgba([129, 32768, 65535, 1]));
        let original = thumbnail16(source.clone(), 8, || false).unwrap().unwrap();
        assert_eq!(original.dimensions(), (4, 8));
        // Native-size conversion preserves even hidden color, with one final
        // nearest-integer quantization. Reduction excludes invisible RGB.
        assert_eq!(original.get_pixel(0, 0).0, [1, 128, 255, 0]);
        let reduced = thumbnail16(source.clone(), 1, || false).unwrap().unwrap();
        assert_eq!(reduced.get_pixel(0, 0).0, [0; 4]);
        let mut calls = 0;
        assert!(
            thumbnail16(source.clone(), 1, || {
                calls += 1;
                calls >= 4
            })
            .unwrap()
            .is_none()
        );
        assert!(thumbnail16(source, 0, || false).is_err());
    }
}
