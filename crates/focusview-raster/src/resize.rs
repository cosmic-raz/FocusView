// Resampling adapted from ImageMagick 7.1.2-29 MagickCore/resize.c.
// Copyright @ 1999 ImageMagick Studio LLC. Original software design: Cristy.
// Modified for FocusView: Rust Q8 RGBA/CMYK, explicit sizes, Q8 cubic, budgets/cancel,
// no native image cache, OpenCL, channel masks, artifacts or unrelated filters.
// Licensed under the ImageMagick License; see third_party/ImageMagick-LICENSE.txt
// and ImageMagick-NOTICE.txt. Upstream: https://imagemagick.org/license/
use crate::{Result, check};
use std::sync::atomic::AtomicBool;
const EPS: f64 = 1e-12;
#[derive(Clone, Copy)]
pub enum Filter {
    Lanczos,
    Mitchell,
    Cubic,
}
impl Filter {
    fn support(self) -> f64 {
        match self {
            Self::Lanczos => 3.0,
            Self::Mitchell | Self::Cubic => 2.0,
        }
    }
    fn weight(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Self::Lanczos => {
                if x >= 3.0 {
                    0.0
                } else {
                    sinc(x) * sinc(x / 3.0)
                }
            }
            Self::Cubic => {
                if x < 1.0 {
                    (1.0 - 1.0 / 3.0) + x * (x * (-1.0 + x * 0.5))
                } else if x < 2.0 {
                    4.0 / 3.0 + x * (-2.0 + x * (1.0 + x * (-1.0 / 6.0)))
                } else {
                    0.0
                }
            }
            Self::Mitchell => {
                // Literal CubicBC coefficient construction/evaluation. Algebraic
                // simplification changes Q8 half-boundary pixels on large masks.
                let b = 1.0 / 3.0;
                let c = b;
                let two_b = b + b;
                let p = [
                    1.0 - (1.0 / 3.0) * b,
                    -3.0 + two_b + c,
                    2.0 - 1.5 * b - c,
                    (4.0 / 3.0) * b + 4.0 * c,
                    -8.0 * c - two_b,
                    b + 5.0 * c,
                    (-1.0 / 6.0) * b - c,
                ];
                if x < 1.0 {
                    p[0] + x * (x * (p[1] + x * p[2]))
                } else if x < 2.0 {
                    p[3] + x * (p[4] + x * (p[5] + x * p[6]))
                } else {
                    0.0
                }
            }
        }
    }
}
fn sinc(x: f64) -> f64 {
    if x > 4.0 {
        let t = std::f64::consts::PI * x;
        return t.sin() / t;
    }
    // Original Q8 SincFast polynomial, Nicolas Robidoux/Chantal Racette,
    // funded by the Natural Sciences and Engineering Research Council of Canada.
    let xx = x * x;
    let c = [
        0.0017361001648919755,
        -0.00038418611507566017,
        0.00003936846032878601,
        -0.0000024894721068225917,
        0.00000010779183783966229,
        -0.000000003248740738957358,
        0.00000000006281552166066953,
        -0.0000000000005861106440393483,
    ];
    let p = c[0]
        + xx * (c[1]
            + xx * (c[2] + xx * (c[3] + xx * (c[4] + xx * (c[5] + xx * (c[6] + xx * c[7]))))));
    (xx - 1.) * (xx - 4.) * (xx - 9.) * (xx - 16.) * p
}
fn quantum(x: f64) -> u8 {
    (x + 0.5).floor().clamp(0.0, 255.0) as u8
}
fn taps(
    length: u32,
    target: u32,
    filter: Filter,
    cancel: &AtomicBool,
) -> Result<Vec<Vec<(u32, f64)>>> {
    let factor = f64::from(target) / f64::from(length);
    let scale = (1.0 / factor + EPS).max(1.0);
    let support = scale * filter.support();
    // Fixed-output taps can still be large for hostile one-dimensional headers.
    if f64::from(target) * (2.0 * support + 3.0) * 16.0 > 64.0 * 1024.0 * 1024.0 {
        return Err("Raster filter weights exceed the 64 MiB budget.".into());
    }
    let mut all = Vec::with_capacity(target as usize);
    for out in 0..target {
        check(cancel)?;
        let center = (f64::from(out) + 0.5) / factor + EPS;
        let start = (center - support + 0.5).max(0.0) as u32;
        let stop = (center + support + 0.5).min(f64::from(length)) as u32;
        let mut weights = Vec::with_capacity((stop - start) as usize);
        let mut density = 0.0;
        for index in start..stop {
            if index % 4096 == 0 {
                check(cancel)?;
            }
            let weight = filter.weight((f64::from(index) - center + 0.5) / scale);
            density += weight;
            weights.push((index, weight));
        }
        if density != 0.0 && density != 1.0 {
            let inverse = if density.abs() < EPS {
                density.signum() / EPS
            } else {
                1.0 / density
            };
            for (_, weight) in &mut weights {
                *weight *= inverse;
            }
        }
        all.push(weights);
    }
    Ok(all)
}
fn pass(
    shape: [u32; 2],
    pixels: &[u8],
    horizontal: bool,
    target: u32,
    filter: Filter,
    alpha: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    let [width, height] = shape;
    let (length, outer) = if horizontal {
        (width, height)
    } else {
        (height, width)
    };
    let size = usize::try_from(u64::from(outer) * u64::from(target) * 4)
        .map_err(|_| "Raster intermediate size overflow")?;
    if size > 400_000_000 {
        return Err("Raster intermediate exceeds the 100 MP output budget.".into());
    }
    let weights = taps(length, target, filter, cancel)?;
    let mut output = vec![0; size];
    for other in 0..outer {
        check(cancel)?;
        for (out, weights) in weights.iter().enumerate() {
            let mut sum = [0.0; 4];
            let mut gamma = 0.0;
            for &(index, weight) in weights {
                if index % 4096 == 0 {
                    check(cancel)?;
                }
                let offset = if horizontal {
                    (u64::from(other) * u64::from(width) + u64::from(index)) * 4
                } else {
                    (u64::from(index) * u64::from(width) + u64::from(other)) * 4
                } as usize;
                let pixel = &pixels[offset..offset + 4];
                let a = if alpha {
                    f64::from(pixel[3]) / 255.0
                } else {
                    1.0
                };
                let blend = weight * a;
                gamma += blend;
                for channel in 0..3 {
                    sum[channel] += blend * f64::from(pixel[channel]);
                }
                sum[3] += weight * f64::from(pixel[3]);
            }
            let offset = if horizontal {
                (other as usize * target as usize + out) * 4
            } else {
                (out * width as usize + other as usize) * 4
            };
            let inverse = if !alpha {
                1.0
            } else if gamma.abs() < EPS {
                if gamma < 0.0 { -1.0 / EPS } else { 1.0 / EPS }
            } else {
                1.0 / gamma
            };
            for channel in 0..3 {
                output[offset + channel] = quantum(sum[channel] * inverse);
            }
            output[offset + 3] = quantum(sum[3]);
        }
    }
    Ok(output)
}
/// Bounded separable Q8 RGBA/four-channel resize. `alpha` selects alpha weighting.
pub fn resize_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    target: [u32; 2],
    filter: Filter,
    alpha: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    resize(
        [width, height],
        pixels,
        target,
        filter,
        alpha,
        cancel,
        16_777_216,
    )
}
/// Explicit full-image output adapter. Analysis callers retain the smaller
/// 16 MP/64 MiB limits above. Both passes and output stay within 100 MP/400 MB.
pub fn resize_output_rgba(
    width: u32,
    height: u32,
    pixels: &[u8],
    target: [u32; 2],
    filter: Filter,
    alpha: bool,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    resize(
        [width, height],
        pixels,
        target,
        filter,
        alpha,
        cancel,
        100_000_000,
    )
}
fn resize(
    shape: [u32; 2],
    pixels: &[u8],
    target: [u32; 2],
    filter: Filter,
    alpha: bool,
    cancel: &AtomicBool,
    max_pixels: u64,
) -> Result<Vec<u8>> {
    let [width, height] = shape;
    check(cancel)?;
    if width == 0
        || height == 0
        || target.contains(&0)
        || u64::from(width) * u64::from(height) > 100_000_000
        || u64::from(target[0]) * u64::from(target[1]) > max_pixels
        || u64::from(width) * u64::from(height) * 4 != pixels.len() as u64
    {
        return Err("Invalid or oversized raster/resize dimensions.".into());
    }
    if width == target[0] && height == target[1] {
        return Ok(pixels.to_vec());
    }
    let x = f64::from(target[0]) / f64::from(width);
    let y = f64::from(target[1]) / f64::from(height);
    let intermediate = if x > y {
        u64::from(target[0]) * u64::from(height)
    } else {
        u64::from(width) * u64::from(target[1])
    };
    if intermediate > max_pixels {
        return Err("Raster intermediate exceeds this caller's pixel budget.".into());
    }
    if x > y {
        let first = pass(
            [width, height],
            pixels,
            true,
            target[0],
            filter,
            alpha,
            cancel,
        )?;
        pass(
            [target[0], height],
            &first,
            false,
            target[1],
            filter,
            alpha,
            cancel,
        )
    } else {
        let first = pass(
            [width, height],
            pixels,
            false,
            target[1],
            filter,
            alpha,
            cancel,
        )?;
        pass(
            [width, target[1]],
            &first,
            true,
            target[0],
            filter,
            alpha,
            cancel,
        )
    }
}
