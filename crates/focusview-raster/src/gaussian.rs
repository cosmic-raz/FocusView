// Adapted from ImageMagick7.1.2-29 MagickCore effect.c/gem.c/morphology.c.
// Copyright @ 1999 ImageMagick Studio LLC. Original software design: Cristy.
// Modified for FocusView: bounded Q8 RGBA, explicit cancellation, no image cache,
// channel registry, native allocations, OpenCL or unrelated morphology methods.
// ImageMagick License: third_party/ImageMagick-LICENSE.txt and -NOTICE.txt.
use crate::{Result, check};
use std::sync::atomic::AtomicBool;
const EPS: f64 = 1e-12;
fn kernel(sigma: f64) -> Result<(usize, Vec<f64>)> {
    if !sigma.is_finite() {
        return Err("Raster blur needs a finite radius.".into());
    }
    let sigma = sigma.clamp(0.6, 64.);
    let a = 1. / (2. * sigma * sigma);
    let b = 1. / (2. * std::f64::consts::PI * sigma * sigma);
    let mut width = 5usize;
    loop {
        let radius = (width - 1) as i32 / 2;
        let mut sum = 0.;
        for y in -radius..=radius {
            for x in -radius..=radius {
                sum += (-f64::from(x * x + y * y) * a).exp() * b;
            }
        }
        let edge = (-f64::from(radius * radius) * a).exp() * b / sum;
        if edge < 1. / 255. || edge < EPS {
            width -= 2;
            break;
        }
        width += 2;
        if width > 129 {
            return Err("Raster Gaussian kernel exceeds its work budget.".into());
        }
    }
    let radius = (width - 1) as i32 / 2;
    let mut values = Vec::with_capacity(width * width);
    let mut sum = 0.;
    for y in -radius..=radius {
        for x in -radius..=radius {
            let v = (-f64::from(x * x + y * y) * a).exp() * b;
            values.push(v);
            sum += v;
        }
    }
    let scale = 1. / sum;
    for value in &mut values {
        *value *= scale;
    }
    Ok((width, values))
}
/// Exact two-dimensional Q8 convolution and edge pixels. RGB uses alpha-weighted
/// normalization when the decoded source has an active alpha channel.
pub fn gaussian_q8(
    width: u32,
    height: u32,
    source: &[u8],
    alpha: bool,
    sigma: f64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    check(cancel)?;
    let (size, kernel) = kernel(sigma)?;
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) * 4 != source.len() as u64
        || u64::from(width) * u64::from(height) > 100_000_000
        || u64::from(width) * u64::from(height) * (size * size) as u64 > 22_500_000_000
    {
        return Err("Raster blur exceeds its bounded pixel/work budget.".into());
    }
    let radius = (size - 1) as i64 / 2;
    let mut result = vec![0; source.len()];
    let render_rows = |first: usize, output: &mut [u8]| -> Result<()> {
        for (row, row_pixels) in output.chunks_exact_mut(width as usize * 4).enumerate() {
            let y = (first + row) as u32;
            check(cancel)?;
            for x in 0..width {
                let mut values = [0.; 4];
                let mut gamma = if alpha { 0. } else { 1. };
                let mut k = kernel.len();
                for dy in -radius..=radius {
                    let sy = (i64::from(y) + dy).clamp(0, i64::from(height) - 1) as usize;
                    for dx in -radius..=radius {
                        let sx = (i64::from(x) + dx).clamp(0, i64::from(width) - 1) as usize;
                        k -= 1;
                        let pixel = &source[(sy * width as usize + sx) * 4..][..4];
                        let weight = kernel[k];
                        let opacity = if alpha {
                            (1. / 255.) * f64::from(pixel[3])
                        } else {
                            1.
                        };
                        for c in 0..3 {
                            values[c] += opacity * weight * f64::from(pixel[c]);
                        }
                        values[3] += weight * f64::from(pixel[3]);
                        if alpha {
                            gamma += opacity * weight;
                        }
                    }
                }
                let inverse = if gamma.abs() >= EPS {
                    1. / gamma
                } else {
                    1. / EPS
                };
                let at = x as usize * 4;
                for c in 0..3 {
                    row_pixels[at + c] = (inverse * values[c] + 0.5).floor().clamp(0., 255.) as u8;
                }
                row_pixels[at + 3] = if alpha {
                    (values[3] + 0.5).floor().clamp(0., 255.) as u8
                } else {
                    255
                };
            }
        }
        Ok(())
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(6)
        .min(height as usize);
    if workers == 1 || source.len() < 262_144 * 4 {
        render_rows(0, &mut result)?;
    } else {
        let rows = (height as usize).div_ceil(workers);
        std::thread::scope(|scope| -> Result<()> {
            let mut handles = Vec::with_capacity(workers);
            for (index, output) in result.chunks_mut(rows * width as usize * 4).enumerate() {
                let render_rows = &render_rows;
                handles.push(
                    std::thread::Builder::new()
                        .name(format!("focusview-raster-blur-{index}"))
                        .spawn_scoped(scope, move || render_rows(index * rows, output))
                        .map_err(|e| e.to_string())?,
                );
            }
            for handle in handles {
                handle.join().map_err(|_| "Raster blur worker panicked")??;
            }
            Ok(())
        })?;
    }
    check(cancel)?;
    Ok(result)
}
