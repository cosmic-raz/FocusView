//! Q8 channel conversion/composition only; this is not an ICC profile transform.
// Composition follows ImageMagick 7.1.2-29 channel.c / pixel-accessor.h.
// Copyright @ 1999 ImageMagick Studio LLC. Modified for bounded Rust RGBA/CMYK.
// See third_party/ImageMagick-LICENSE.txt and ImageMagick-NOTICE.txt.
use crate::{Result, check};
use std::sync::atomic::AtomicBool;
/// Like the reference Alpha(Remove), a transparent background retains blending.
pub fn flatten_q8(
    pixels: &mut [u8],
    cmyk: bool,
    alpha: bool,
    background: [u8; 4],
    cancel: &AtomicBool,
) -> Result<()> {
    if !pixels.len().is_multiple_of(4) {
        return Err("Invalid four-channel raster.".into());
    }
    for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        let mut output_alpha = 255;
        if cmyk {
            let black = 1.0 - f64::from(pixel[3]) / 255.;
            for value in &mut pixel[..3] {
                *value = ((255. - f64::from(*value)) * black + 0.5)
                    .floor()
                    .clamp(0., 255.) as u8;
            }
        } else if alpha {
            let a = f64::from(pixel[3]) / 255.;
            let b = f64::from(background[3]) / 255.;
            let gamma = a + b * (1. - a);
            output_alpha = (gamma * 255. + 0.5).floor().clamp(0., 255.) as u8;
            for channel in 0..3 {
                pixel[channel] = ((if gamma == 0. {
                    0.
                } else {
                    (f64::from(pixel[channel]) * a + f64::from(background[channel]) * b * (1. - a))
                        / gamma
                }) + 0.5)
                    .floor()
                    .clamp(0., 255.) as u8;
            }
        }
        pixel[3] = output_alpha;
    }
    check(cancel)
}
/// ImageMagick7.1.2-29 CompositeOverImage Q8 expression order. Adapted with
/// attribution retained in third_party/ImageMagick-LICENSE.txt and -NOTICE.txt.
pub fn over_q8(source: [u8; 4], background: [u8; 4]) -> [u8; 4] {
    let quantum = |v: f64| (v + 0.5).floor().clamp(0., 255.) as u8;
    let scale = 1. / 255.;
    let a = scale * f64::from(source[3]);
    let b = scale * f64::from(background[3]);
    let out = a + b - a * b;
    let inverse = if out.abs() >= 1e-12 {
        1. / out
    } else {
        1. / 1e-12
    };
    let mut result = [0; 4];
    for c in 0..3 {
        let foreground = scale * a * f64::from(source[c]);
        let behind = scale * b * f64::from(background[c]);
        result[c] = quantum(255. * inverse * (foreground + behind * (1. - a)));
    }
    result[3] = quantum(out * 255.);
    result
}
