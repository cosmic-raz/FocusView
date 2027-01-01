//! Shared SDR RGBA8 edit renderer for interactive previews and final exports.
//! Every geometric inverse uses the same logical pixel-center contract. Cropped
//! areas cannot reappear after later rotations. Bilinear sampling is alpha-aware.
use crate::edit_model::*;
use image::{Rgba, RgbaImage};

fn check_cancel(cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("Edit processing cancelled".into())
    } else {
        Ok(())
    }
}
#[derive(Clone, Copy)]
struct Stage {
    op: Geometry,
    input: [u32; 2],
    output: [u32; 2],
    sin: f32,
    cos: f32,
}
fn stages(source: [u32; 2], recipe: &Recipe) -> Result<Vec<Stage>, String> {
    let mut size = source;
    let mut all = Vec::new();
    for &op in &recipe.geometry {
        let output = op.output_size(size)?;
        let (sin, cos) = match op {
            Geometry::Straighten(degrees) => degrees.to_radians().sin_cos(),
            _ => (0.0, 1.0),
        };
        all.push(Stage {
            op,
            input: size,
            output,
            sin,
            cos,
        });
        size = output;
    }
    Ok(all)
}
fn source_point(mut p: [f32; 2], stages: &[Stage]) -> Option<[f32; 2]> {
    for s in stages.iter().rev() {
        if p[0] < 0.0 || p[1] < 0.0 || p[0] > s.output[0] as f32 || p[1] > s.output[1] as f32 {
            return None;
        }
        let [x, y] = p;
        let [w, h] = s.input.map(|v| v as f32);
        p = match s.op {
            Geometry::Clockwise => [y, h - x],
            Geometry::CounterClockwise => [w - y, x],
            Geometry::FlipHorizontal => [w - x, y],
            Geometry::FlipVertical => [x, h - y],
            Geometry::Crop {
                x: left, y: top, ..
            } => [x + left as f32, y + top as f32],
            Geometry::Resize { width, height } => [x * w / width as f32, y * h / height as f32],
            Geometry::Straighten(_) => {
                let dx = x - s.output[0] as f32 / 2.0;
                let dy = y - s.output[1] as f32 / 2.0;
                [
                    s.cos * dx + s.sin * dy + w / 2.0,
                    -s.sin * dx + s.cos * dy + h / 2.0,
                ]
            }
        };
    }
    Some([p[0] - 0.5, p[1] - 0.5])
}
fn bilinear(img: &RgbaImage, x: f32, y: f32) -> [u8; 4] {
    // Outside the geometric image is transparent. Clamp neighbors only when
    // the requested pixel center is inside the source footprint.
    if x < -0.5 || y < -0.5 || x > img.width() as f32 - 0.5 || y > img.height() as f32 - 0.5 {
        return [0; 4];
    }
    let x = x.clamp(0.0, img.width().saturating_sub(1) as f32);
    let y = y.clamp(0.0, img.height().saturating_sub(1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    if fx.abs() < 0.00001 && fy.abs() < 0.00001 {
        return img.get_pixel(x0, y0).0;
    }
    let x1 = (x0 + 1).min(img.width() - 1);
    let y1 = (y0 + 1).min(img.height() - 1);
    let points = [
        (x0, y0, (1.0 - fx) * (1.0 - fy)),
        (x1, y0, fx * (1.0 - fy)),
        (x0, y1, (1.0 - fx) * fy),
        (x1, y1, fx * fy),
    ];
    let mut out = [0.0f32; 4];
    for (xx, yy, weight) in points {
        let p = img.get_pixel(xx, yy).0;
        let a = p[3] as f32 / 255.0;
        for c in 0..3 {
            out[c] += p[c] as f32 * a * weight;
        }
        out[3] += a * weight;
    }
    if out[3] <= 0.00001 {
        return [0; 4];
    }
    [
        byte(out[0] / out[3]),
        byte(out[1] / out[3]),
        byte(out[2] / out[3]),
        byte(out[3] * 255.0),
    ]
}
fn byte(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

pub fn render(
    source: &RgbaImage,
    recipe: &Recipe,
    preview_edge: Option<u32>,
    cancelled: impl Fn() -> bool,
) -> Result<RgbaImage, String> {
    check_cancel(&cancelled)?;
    let original = [source.width(), source.height()];
    let size = recipe.output_size(original)?;
    let source = recipe.base_pixels(source);
    let plan = stages([source.width(), source.height()], recipe)?;
    let factor = preview_edge
        .map(|e| (e.max(1) as f32 / size[0].max(size[1]) as f32).min(1.0))
        .unwrap_or(1.0);
    let width = (size[0] as f32 * factor).round().max(1.0) as u32;
    let height = (size[1] as f32 * factor).round().max(1.0) as u32;
    check_size([width, height])?;
    let mut pixels = RgbaImage::new(width, height);
    let sx = size[0] as f32 / width as f32;
    let sy = size[1] as f32 / height as f32;
    let supersample = sx > 2.0 || sy > 2.0;
    let taps_x = if supersample {
        (sx.ceil() as u32).clamp(2, 4)
    } else {
        1
    };
    let taps_y = if supersample {
        (sy.ceil() as u32).clamp(2, 4)
    } else {
        1
    };
    let inv_taps = 1.0 / (taps_x * taps_y) as f32;
    for y in 0..height {
        if y % 16 == 0 {
            check_cancel(&cancelled)?;
        }
        for x in 0..width {
            let sample = if !supersample {
                source_point([(x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy], &plan)
                    .map(|p| bilinear(source, p[0], p[1]))
                    .unwrap_or([0; 4])
            } else {
                let mut acc = [0.0f32; 4];
                for ty in 0..taps_y {
                    let oy = (y as f32 + (ty as f32 + 0.5) / taps_y as f32) * sy;
                    for tx in 0..taps_x {
                        let ox = (x as f32 + (tx as f32 + 0.5) / taps_x as f32) * sx;
                        if let Some(p) = source_point([ox, oy], &plan) {
                            let s = bilinear(source, p[0], p[1]);
                            let a = s[3] as f32 / 255.0;
                            acc[0] += s[0] as f32 * a;
                            acc[1] += s[1] as f32 * a;
                            acc[2] += s[2] as f32 * a;
                            acc[3] += a;
                        }
                    }
                }
                let avg_a = acc[3] * inv_taps;
                if avg_a <= 0.00001 {
                    [0; 4]
                } else {
                    [
                        byte(acc[0] / acc[3]),
                        byte(acc[1] / acc[3]),
                        byte(acc[2] / acc[3]),
                        byte(avg_a * 255.0),
                    ]
                }
            };
            pixels.put_pixel(x, y, Rgba(sample));
        }
    }
    adjustments(&mut pixels, recipe.adjustments.sanitized(), &cancelled)?;
    for stroke in &recipe.strokes {
        markup(&mut pixels, stroke, &cancelled)?;
    }
    check_cancel(&cancelled)?;
    Ok(pixels)
}
fn luminance(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}
fn colorize(p: &mut [f32; 3], color: [f32; 3], amount: f32) {
    for c in 0..3 {
        p[c] = p[c] * (1.0 - amount) + color[c] * amount;
    }
}
fn saturation(p: &mut [f32; 3], amount: f32) {
    let y = luminance(*p);
    for value in p {
        *value = y + (*value - y) * amount;
    }
}
#[inline]
fn contrast_slope(contrast: f32) -> f32 {
    ((contrast / 100.0 + 1.0) * std::f32::consts::FRAC_PI_4)
        .min(1.55)
        .tan()
}
#[inline]
fn apply_bright_contrast(p: &mut [f32; 3], bright_offset: f32, slope: f32) {
    let shift = 0.5 + bright_offset;
    for value in p {
        *value = (*value - 0.5) * slope + shift;
    }
}
fn preset_contrast_slope(f: TonalFilter) -> f32 {
    use TonalFilter::*;
    match f {
        Fade => contrast_slope(-18.0),
        Punch => contrast_slope(18.0),
        Mono | Film => contrast_slope(8.0),
        Vivid => contrast_slope(12.0),
        Matte | Soft => contrast_slope(-12.0),
        Sepia => contrast_slope(6.0),
        Noir => contrast_slope(25.0),
        Dramatic => contrast_slope(28.0),
        None | Clean | Warm | Cool | Cyan | Rose => 1.0,
    }
}
fn preset(p: &mut [f32; 3], f: TonalFilter, slope: f32) {
    use TonalFilter::*;
    match f {
        None => {}
        Clean => {
            saturation(p, 0.96);
            for v in p {
                *v *= 1.02;
            }
        }
        Warm => {
            colorize(p, [1.0, 0.647, 0.0], 0.07);
            saturation(p, 1.08);
            for v in p {
                *v *= 1.02;
            }
        }
        Cool => colorize(p, [0.678, 0.847, 0.902], 0.07),
        Fade => {
            saturation(p, 0.72);
            for v in p.iter_mut() {
                *v *= 1.08;
            }
            apply_bright_contrast(p, 0.03, slope);
        }
        Punch => {
            saturation(p, 1.18);
            apply_bright_contrast(p, 0.0, slope);
        }
        Mono => {
            let y = luminance(*p);
            *p = [y; 3];
            apply_bright_contrast(p, 0.0, slope);
        }
        Vivid => {
            saturation(p, 1.25);
            for v in p.iter_mut() {
                *v *= 1.02;
            }
            apply_bright_contrast(p, 0.0, slope);
        }
        Matte => {
            saturation(p, 0.82);
            for v in p.iter_mut() {
                *v *= 1.05;
            }
            colorize(p, [0.827; 3], 0.05);
            apply_bright_contrast(p, 0.02, slope);
        }
        Film => {
            colorize(p, [1.0, 0.647, 0.0], 0.04);
            saturation(p, 0.92);
            for v in p.iter_mut() {
                *v *= 0.98;
            }
            apply_bright_contrast(p, 0.01, slope);
        }
        Sepia => {
            let y = luminance(*p);
            *p = [y; 3];
            colorize(p, [0.545, 0.271, 0.075], 0.20);
            apply_bright_contrast(p, 0.03, slope);
        }
        Cyan => {
            colorize(p, [0.678, 0.847, 0.902], 0.10);
            saturation(p, 1.05);
            for v in p {
                *v *= 1.01;
            }
        }
        Rose => {
            colorize(p, [1.0, 0.0, 1.0], 0.07);
            saturation(p, 1.02);
            for v in p {
                *v *= 1.04;
            }
        }
        Noir => {
            let y = luminance(*p);
            *p = [y; 3];
            apply_bright_contrast(p, -0.02, slope);
        }
        Soft => {
            saturation(p, 0.90);
            for v in p.iter_mut() {
                *v *= 1.08;
            }
            apply_bright_contrast(p, 0.02, slope);
        }
        Dramatic => {
            colorize(p, [0.282, 0.239, 0.545], 0.03);
            saturation(p, 0.92);
            for v in p.iter_mut() {
                *v *= 0.98;
            }
            apply_bright_contrast(p, 0.0, slope);
        }
    }
}
fn matte_fade(p: &mut [f32; 3], fade: f32) {
    if fade <= 0.0 {
        return;
    }
    let f = (fade / 100.0).clamp(0.0, 1.0);
    let lift = 0.20 * f;
    let highlight_roll = 0.04 * f;
    for v in p {
        let x = v.clamp(0.0, 1.0);
        let inv = 1.0 - x;
        *v = lift * inv * inv + x * (1.0 - highlight_roll * x);
    }
}

fn hash_lattice(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(0x9E37_79B1)
        ^ (iy as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    // Map uniform 24-bit integer to [-1.0, 1.0].
    ((h & 0x00FF_FFFF) as f32 / 8_388_607.5) - 1.0
}

fn smooth_value_noise(gx: f32, gy: f32, seed: u32) -> f32 {
    let x0 = gx.floor();
    let y0 = gy.floor();
    let fx = gx - x0;
    let fy = gy - y0;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let ix = x0 as i32;
    let iy = y0 as i32;
    let n00 = hash_lattice(ix, iy, seed);
    let n10 = hash_lattice(ix.wrapping_add(1), iy, seed);
    let n01 = hash_lattice(ix, iy.wrapping_add(1), seed);
    let n11 = hash_lattice(ix.wrapping_add(1), iy.wrapping_add(1), seed);
    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    nx0 + (nx1 - nx0) * uy
}

/// Deterministic, normalized-coordinate organic monochrome film grain in `[-1.0, 1.0]`.
/// Prime spatial frequencies avoid binary grid aliasing across preview and full-res sizes.
fn film_grain_sample(u: f32, v: f32, aspect: f32) -> f32 {
    let (ax, ay) = if aspect >= 1.0 {
        (aspect.min(4.0), 1.0)
    } else {
        (1.0, (1.0 / aspect.max(0.25)).min(4.0))
    };
    let coarse = smooth_value_noise(u * 577.0 * ax, v * 577.0 * ay, 0x1A2B_3C4D);
    let medium = smooth_value_noise(u * 1291.0 * ax + 17.3, v * 1291.0 * ay + 29.7, 0x5E6F_7A8B);
    let fine = smooth_value_noise(u * 2389.0 * ax + 41.1, v * 2389.0 * ay + 11.9, 0x9C0D_1E2F);
    (0.35 * coarse + 0.45 * medium + 0.20 * fine).clamp(-1.0, 1.0)
}

fn adjustments(
    image: &mut RgbaImage,
    a: Adjustments,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    if a.is_identity() {
        return Ok(());
    }
    let filter_strength = if a.filter == TonalFilter::None {
        0.0
    } else {
        (a.filter_strength / 100.0).clamp(0.0, 1.0)
    };
    let clean_active = a.filter == TonalFilter::Clean && filter_strength > 0.0;
    let mut hist = [0u32; 256];
    let mut sum = [0.0f64; 3];
    let mut count = 0u64;
    if a.auto_enhance || clean_active {
        for (index, p) in image.pixels().enumerate() {
            if index % 65536 == 0 {
                check_cancel(cancelled)?;
            }
            if p[3] > 0 {
                let rgb = [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ];
                hist[byte(luminance(rgb) * 255.0) as usize] += 1;
                for c in 0..3 {
                    sum[c] += p[c] as f64;
                }
                count += 1;
            }
        }
    }
    let mut lo = 0.0;
    let mut hi = 1.0;
    if count > 0 {
        let mut acc = 0u64;
        let lower = count / 100;
        let upper = count - count / 100;
        let mut found = false;
        for (v, n) in hist.into_iter().enumerate() {
            acc += n as u64;
            if !found && acc > lower {
                lo = v as f32 / 255.0;
                found = true;
            }
            if acc >= upper {
                hi = v as f32 / 255.0;
                break;
            }
        }
        if hi - lo < 0.05 {
            lo = 0.0;
            hi = 1.0;
        }
    }
    let average = (sum[0] + sum[1] + sum[2]) / 3.0;
    let balance = std::array::from_fn::<_, 3, _>(|c| {
        if sum[c] > 1.0 {
            (average / sum[c]).clamp(0.8, 1.2) as f32
        } else {
            1.0
        }
    });
    let exposure = 2.0f32.powf(a.exposure);
    let adj_bright = a.brightness / 100.0;
    let adj_slope = contrast_slope(a.contrast);
    let has_bright_contrast = a.brightness != 0.0 || a.contrast != 0.0;
    let preset_slope = preset_contrast_slope(a.filter);
    let shadow_gamma = (a.shadows != 0.0).then(|| 1.0 / 2.0f32.powf(a.shadows / 200.0));
    let highlights_scale = a.highlights / 100.0 * 0.35;
    let sat_amount = 1.0 + a.saturation / 100.0;
    let has_sat = a.saturation != 0.0;
    let warmth_color = if a.warmth > 0.0 {
        [1.0, 0.647, 0.0]
    } else {
        [0.678, 0.847, 0.902]
    };
    let warmth_amount = a.warmth.abs() * 0.0012;
    let tint_color = if a.tint > 0.0 {
        [1.0, 0.0, 1.0]
    } else {
        [0.0, 0.502, 0.0]
    };
    let tint_amount = a.tint.abs() * 0.0012;
    let inv_range = 1.0 / (hi - lo);
    let width = image.width();
    let height = image.height();
    let inv_w_2 = 2.0 / width.max(1) as f32;
    let inv_h_2 = 2.0 / height.max(1) as f32;
    let vig_scale = a.vignette / 100.0 * 0.80;
    let eval_tone = |mut rgb: [f32; 3], x: u32, y: u32, with_filter: bool| -> [f32; 3] {
        if a.auto_enhance || (with_filter && a.filter == TonalFilter::Clean) {
            for c in 0..3 {
                rgb[c] = ((rgb[c] - lo) * inv_range).clamp(0.0, 1.0);
                if a.auto_enhance {
                    rgb[c] *= balance[c];
                }
            }
        }
        if with_filter {
            preset(&mut rgb, a.filter, preset_slope);
        }
        if a.exposure != 0.0 {
            for v in &mut rgb {
                *v *= exposure;
            }
        }
        if has_bright_contrast {
            apply_bright_contrast(&mut rgb, adj_bright, adj_slope);
        }
        if let Some(gamma) = shadow_gamma {
            for v in &mut rgb {
                *v = v.max(0.0).powf(gamma);
            }
        }
        if a.highlights != 0.0 {
            for v in &mut rgb {
                let c = v.clamp(0.0, 1.0);
                *v += highlights_scale * (c * c) * (1.0 - c * 0.3);
            }
        }
        if has_sat {
            saturation(&mut rgb, sat_amount);
        }
        if a.warmth != 0.0 {
            colorize(&mut rgb, warmth_color, warmth_amount);
        }
        if a.tint != 0.0 {
            colorize(&mut rgb, tint_color, tint_amount);
        }
        if a.vignette > 0.0 {
            let dx = (x as f32 + 0.5) * inv_w_2 - 1.0;
            let dy = (y as f32 + 0.5) * inv_h_2 - 1.0;
            let r2 = ((dx * dx + dy * dy) * 0.5).clamp(0.0, 1.0);
            let vig = 1.0 - vig_scale * (r2 * r2.sqrt());
            for v in &mut rgb {
                *v *= vig;
            }
        }
        matte_fade(&mut rgb, a.fade);
        [
            rgb[0].clamp(0.0, 1.0),
            rgb[1].clamp(0.0, 1.0),
            rgb[2].clamp(0.0, 1.0),
        ]
    };
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if x == 0 && y % 16 == 0 {
            check_cancel(cancelled)?;
        }
        if pixel[3] == 0 {
            continue;
        }
        let raw_rgb = [
            pixel[0] as f32 / 255.0,
            pixel[1] as f32 / 255.0,
            pixel[2] as f32 / 255.0,
        ];
        let rgb = if filter_strength <= 0.0 {
            eval_tone(raw_rgb, x, y, false)
        } else if filter_strength >= 1.0 {
            eval_tone(raw_rgb, x, y, true)
        } else {
            let base = eval_tone(raw_rgb, x, y, false);
            let filtered = eval_tone(raw_rgb, x, y, true);
            [
                base[0] + (filtered[0] - base[0]) * filter_strength,
                base[1] + (filtered[1] - base[1]) * filter_strength,
                base[2] + (filtered[2] - base[2]) * filter_strength,
            ]
        };
        for c in 0..3 {
            pixel[c] = byte(rgb[c] * 255.0);
        }
    }
    let amount = a.sharpness / 100.0 * 1.5 + a.clarity / 100.0 * 0.65;
    if amount.abs() > 0.001 && width > 0 && height > 0 {
        let stride = width as usize * 4;
        let mut row_prev = image.as_raw()[..stride].to_vec();
        let mut row_curr = row_prev.clone();
        let mut row_next = vec![0u8; stride];
        for y in 0..height {
            if y % 8 == 0 {
                check_cancel(cancelled)?;
            }
            if y + 1 < height {
                let start = (y as usize + 1) * stride;
                row_next.copy_from_slice(&image.as_raw()[start..start + stride]);
            } else {
                row_next.copy_from_slice(&row_curr);
            }
            let rows = [&row_prev[..], &row_curr[..], &row_next[..]];
            for x in 0..width {
                let px = x as usize * 4;
                let p = &row_curr[px..px + 4];
                if p[3] == 0 {
                    continue;
                }
                let mut blur = [0.0f32; 3];
                let mut weights = 0.0;
                for row in rows {
                    for dx in -1..=1 {
                        let qx = (x as i64 + dx).clamp(0, width as i64 - 1) as usize * 4;
                        let q = &row[qx..qx + 4];
                        let weight = q[3] as f32 / 255.0;
                        if weight > 0.0 {
                            for c in 0..3 {
                                blur[c] += q[c] as f32 * weight;
                            }
                            weights += weight;
                        }
                    }
                }
                if weights > 0.0 {
                    let out = image.get_pixel_mut(x, y);
                    for c in 0..3 {
                        out[c] = byte(p[c] as f32 + amount * (p[c] as f32 - blur[c] / weights));
                    }
                }
            }
            row_prev.copy_from_slice(&row_curr);
            std::mem::swap(&mut row_curr, &mut row_next);
        }
    }
    if a.grain > 0.0 {
        let strength = (a.grain / 100.0).clamp(0.0, 1.0) * 0.16;
        let aspect = width as f32 / height.max(1) as f32;
        let inv_w = 1.0 / width.max(1) as f32;
        let inv_h = 1.0 / height.max(1) as f32;
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            if x == 0 && y % 16 == 0 {
                check_cancel(cancelled)?;
            }
            if pixel[3] == 0 {
                continue;
            }
            let rgb = [
                pixel[0] as f32 / 255.0,
                pixel[1] as f32 / 255.0,
                pixel[2] as f32 / 255.0,
            ];
            let lum = luminance(rgb).clamp(0.0, 1.0);
            // Softly weight monochrome film grain toward midtones while reducing pure black/white noise.
            let midtone_weight = 0.20 + 0.80 * (4.0 * lum * (1.0 - lum));
            let u = (x as f32 + 0.5) * inv_w;
            let v = (y as f32 + 0.5) * inv_h;
            let delta = film_grain_sample(u, v, aspect) * strength * midtone_weight;
            for c in 0..3 {
                pixel[c] = byte((rgb[c] + delta) * 255.0);
            }
        }
    }
    Ok(())
}
pub fn point_segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = dx * dx + dy * dy;
    let t = if len > 1e-12 {
        ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len
    } else {
        0.0
    }
    .clamp(0.0, 1.0);
    ((p[0] - (a[0] + t * dx)).powi(2) + (p[1] - (a[1] + t * dy)).powi(2)).sqrt()
}
fn markup(
    image: &mut RgbaImage,
    stroke: &Markup,
    cancelled: &impl Fn() -> bool,
) -> Result<(), String> {
    stroke.validate()?;
    check_cancel(cancelled)?;
    let [w, h] = [image.width(), image.height()];
    let mut points: Vec<[f32; 2]> = stroke
        .points
        .iter()
        .map(|p| {
            [
                p[0] * w.saturating_sub(1) as f32,
                p[1] * h.saturating_sub(1) as f32,
            ]
        })
        .collect();
    if matches!(stroke.tool, MarkupTool::Line | MarkupTool::Arrow) {
        points = vec![points[0], *points.last().unwrap()];
    }
    let radius = (w.min(h) as f32 * stroke.width_percent / 100.0 / 2.0).max(0.5);
    let mut segments: Vec<([f32; 2], [f32; 2])> = points.windows(2).map(|p| (p[0], p[1])).collect();
    if stroke.tool == MarkupTool::Arrow {
        let a = points[0];
        let b = *points.last().unwrap();
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2))
            .sqrt()
            .max(1.0);
        let ux = (b[0] - a[0]) / length;
        let uy = (b[1] - a[1]) / length;
        let head = (radius * 8.0).max(length * 0.08);
        let bx = b[0] - ux * head;
        let by = b[1] - uy * head;
        segments.push(([bx - uy * head * 0.45, by + ux * head * 0.45], b));
        segments.push(([bx + uy * head * 0.45, by - ux * head * 0.45], b));
    }
    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    for &(a, b) in &segments {
        let sx0 = (a[0].min(b[0]) - radius - 1.0).floor().clamp(0.0, w as f32) as u32;
        let sx1 = (a[0].max(b[0]) + radius + 1.0).ceil().clamp(0.0, w as f32) as u32;
        let sy0 = (a[1].min(b[1]) - radius - 1.0).floor().clamp(0.0, h as f32) as u32;
        let sy1 = (a[1].max(b[1]) + radius + 1.0).ceil().clamp(0.0, h as f32) as u32;
        min_x = min_x.min(sx0);
        max_x = max_x.max(sx1);
        min_y = min_y.min(sy0);
        max_y = max_y.max(sy1);
    }
    if min_x >= max_x || min_y >= max_y {
        return Ok(());
    }
    let bw = (max_x - min_x) as usize;
    let bh = (max_y - min_y) as usize;
    let mut mask = vec![0u8; bw * bh];
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;
    for (a, b) in segments {
        let x0 = (a[0].min(b[0]) - radius - 1.0)
            .floor()
            .clamp(min_x as f32, max_x as f32) as u32;
        let x1 = (a[0].max(b[0]) + radius + 1.0)
            .ceil()
            .clamp(min_x as f32, max_x as f32) as u32;
        let y0 = (a[1].min(b[1]) - radius - 1.0)
            .floor()
            .clamp(min_y as f32, max_y as f32) as u32;
        let y1 = (a[1].max(b[1]) + radius + 1.0)
            .ceil()
            .clamp(min_y as f32, max_y as f32) as u32;
        for y in y0..y1 {
            if (y - y0).is_multiple_of(8) {
                check_cancel(cancelled)?;
            }
            let row_offset = (y - min_y) as usize * bw;
            let ny = (y as f32 + 0.5) * inv_h;
            for x in x0..x1 {
                if !stroke.visible_at([(x as f32 + 0.5) * inv_w, ny]) {
                    continue;
                }
                let coverage = (radius + 0.5 - point_segment_distance([x as f32, y as f32], a, b))
                    .clamp(0.0, 1.0);
                let idx = row_offset + (x - min_x) as usize;
                mask[idx] = mask[idx].max(byte(coverage * 255.0));
            }
        }
    }
    let tool_opacity = stroke.tool.opacity();
    for y in min_y..max_y {
        if (y - min_y).is_multiple_of(16) {
            check_cancel(cancelled)?;
        }
        let row_offset = (y - min_y) as usize * bw;
        for x in min_x..max_x {
            let m = mask[row_offset + (x - min_x) as usize];
            if m == 0 {
                continue;
            }
            let alpha = m as f32 / 255.0 * tool_opacity;
            let p = image.get_pixel_mut(x, y);
            let old = p[3] as f32 / 255.0;
            let out = alpha + old * (1.0 - alpha);
            for c in 0..3 {
                p[c] =
                    byte((stroke.rgb[c] as f32 * alpha + p[c] as f32 * old * (1.0 - alpha)) / out);
            }
            p[3] = byte(out * 255.0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grid() -> RgbaImage {
        RgbaImage::from_fn(6, 4, |x, y| {
            Rgba([
                (x * 30) as u8,
                (y * 50) as u8,
                99,
                if x == 0 { 0 } else { 127 },
            ])
        })
    }
    #[test]
    fn neutral_recipe_preserves_all_pixels_including_hidden_alpha() {
        let s = grid();
        assert_eq!(render(&s, &Recipe::default(), None, || false).unwrap(), s);
    }
    #[test]
    fn discrete_geometry_matches_golden_coordinate_grid() {
        let s = grid();
        let mut r = Recipe::default();
        r.apply_geometry(Geometry::Clockwise, [6, 4]).unwrap();
        let out = render(&s, &r, None, || false).unwrap();
        assert_eq!(out.dimensions(), (4, 6));
        for y in 0..6 {
            for x in 0..4 {
                assert_eq!(out.get_pixel(x, y), s.get_pixel(y, 3 - x));
            }
        }
        r.apply_geometry(
            Geometry::Crop {
                x: 1,
                y: 1,
                width: 2,
                height: 3,
            },
            [6, 4],
        )
        .unwrap();
        let cropped = render(&s, &r, None, || false).unwrap();
        assert_eq!(cropped.dimensions(), (2, 3));
        assert_eq!(cropped.get_pixel(0, 0), s.get_pixel(1, 2));
    }
    #[test]
    fn crop_does_not_resurrect_pixels_when_later_straightened() {
        let s = RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255]));
        let mut r = Recipe::default();
        r.apply_geometry(
            Geometry::Crop {
                x: 2,
                y: 2,
                width: 4,
                height: 4,
            },
            [8, 8],
        )
        .unwrap();
        r.apply_geometry(Geometry::Straighten(45.0), [8, 8])
            .unwrap();
        let out = render(&s, &r, None, || false).unwrap();
        assert_eq!(out.get_pixel(0, 0)[3], 0);
        assert!(out.get_pixel(3, 3)[3] > 0);
    }
    #[test]
    fn preview_and_export_share_geometry_and_solid_color() {
        let s = RgbaImage::from_pixel(100, 50, Rgba([80, 100, 120, 128]));
        let mut r = Recipe::default();
        r.apply_geometry(
            Geometry::Crop {
                x: 20,
                y: 10,
                width: 60,
                height: 30,
            },
            [100, 50],
        )
        .unwrap();
        r.apply_geometry(Geometry::Clockwise, [100, 50]).unwrap();
        r.adjustments.exposure = 1.0;
        let a = render(&s, &r, None, || false).unwrap();
        let b = render(&s, &r, Some(20), || false).unwrap();
        assert_eq!(a.dimensions(), (30, 60));
        assert_eq!(b.dimensions(), (10, 20));
        assert_eq!(a.get_pixel(15, 30), b.get_pixel(5, 10));
        assert_eq!(a.get_pixel(15, 30)[3], 128);
    }
    #[test]
    fn resize_interpolates_premultiplied_alpha_without_color_fringe() {
        let s = RgbaImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 0])
            }
        });
        let mut r = Recipe::default();
        r.apply_geometry(
            Geometry::Resize {
                width: 3,
                height: 1,
            },
            [2, 1],
        )
        .unwrap();
        let out = render(&s, &r, None, || false).unwrap();
        assert_eq!(out.get_pixel(1, 0).0, [255, 0, 0, 128]);
    }
    #[test]
    fn every_filter_and_adjustment_preserves_source_and_alpha() {
        let s = grid();
        let original = s.clone();
        for f in TonalFilter::ALL {
            let r = Recipe {
                adjustments: Adjustments {
                    filter: f,
                    filter_strength: 100.0,
                    exposure: 0.5,
                    brightness: 12.0,
                    contrast: 10.0,
                    highlights: 20.0,
                    shadows: 20.0,
                    saturation: 12.0,
                    warmth: 10.0,
                    tint: -10.0,
                    fade: 18.0,
                    grain: 25.0,
                    sharpness: 15.0,
                    clarity: 20.0,
                    vignette: 30.0,
                    auto_enhance: true,
                },
                ..Default::default()
            };
            let out = render(&s, &r, None, || false).unwrap();
            for (a, b) in s.pixels().zip(out.pixels()) {
                assert_eq!(a[3], b[3]);
            }
        }
        assert_eq!(s, original);
    }
    #[test]
    fn highlighter_alpha_is_not_repeated_at_segment_joins() {
        let s = RgbaImage::from_pixel(64, 32, Rgba([0, 0, 0, 0]));
        let mut r = Recipe::default();
        r.add_stroke(Markup {
            tool: MarkupTool::Highlighter,
            rgb: [255, 255, 0],
            width_percent: 5.0,
            points: vec![[0.1, 0.5], [0.5, 0.5], [0.9, 0.5]],
            clip: None,
        })
        .unwrap();
        let out = render(&s, &r, None, || false).unwrap();
        assert!(out.pixels().all(|p| p[3] <= 89));
        assert!(out.pixels().any(|p| p[3] > 40));
    }
    #[test]
    fn cropped_annotation_cannot_reappear_in_straightened_corners() {
        let source = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 255]));
        let mut recipe = Recipe::default();
        recipe
            .add_stroke(Markup {
                tool: MarkupTool::Pen,
                rgb: [255, 0, 0],
                width_percent: 3.0,
                points: vec![[0.45, 0.2], [0.45, 0.4]],
                clip: None,
            })
            .unwrap();
        recipe
            .apply_geometry(
                Geometry::Crop {
                    x: 50,
                    y: 0,
                    width: 50,
                    height: 100,
                },
                [100, 100],
            )
            .unwrap();
        recipe
            .apply_geometry(Geometry::Straighten(45.0), [100, 100])
            .unwrap();
        let mut without_markup = recipe.clone();
        without_markup.strokes.clear();
        assert_eq!(
            render(&source, &recipe, None, || false).unwrap(),
            render(&source, &without_markup, None, || false).unwrap()
        );
    }

    #[test]
    fn partially_cropped_stroke_retains_only_its_transformed_visible_region() {
        let source = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 255]));
        let mut recipe = Recipe::default();
        recipe
            .add_stroke(Markup {
                tool: MarkupTool::Line,
                rgb: [255, 0, 0],
                width_percent: 3.0,
                points: vec![[0.2, 0.5], [0.8, 0.5]],
                clip: None,
            })
            .unwrap();
        recipe
            .apply_geometry(
                Geometry::Crop {
                    x: 50,
                    y: 0,
                    width: 50,
                    height: 100,
                },
                [100, 100],
            )
            .unwrap();
        recipe
            .apply_geometry(Geometry::Straighten(30.0), [100, 100])
            .unwrap();
        recipe
            .apply_geometry(Geometry::FlipHorizontal, [100, 100])
            .unwrap();
        let mut unmarked = recipe.clone();
        unmarked.strokes.clear();
        let expected = render(&source, &unmarked, None, || false).unwrap();
        let marked = render(&source, &recipe, None, || false).unwrap();
        assert!(marked.pixels().any(|pixel| pixel[0] > 100));
        for (original, edited) in expected.pixels().zip(marked.pixels()) {
            if original[3] == 0 {
                assert_eq!(
                    edited[3], 0,
                    "cropped annotation escaped into a transparent corner"
                );
            }
        }
    }

    #[test]
    fn render_cancellation_is_observed_without_mutating_source() {
        let s = grid();
        assert!(render(&s, &Recipe::default(), None, || true).is_err());
        assert_eq!(s, grid());
    }

    #[test]
    fn filter_strength_zero_matches_unfiltered_fifty_blends_halfway_hundred_matches_preset() {
        let source = RgbaImage::from_fn(8, 6, |x, y| {
            Rgba([
                (30 + x * 25) as u8,
                (40 + y * 30) as u8,
                (180 - x * 15) as u8,
                255,
            ])
        });
        for filter in TonalFilter::ALL
            .into_iter()
            .filter(|f| *f != TonalFilter::None)
        {
            let mut base_recipe = Recipe::default();
            base_recipe.adjustments.exposure = 0.25;
            let unfiltered = render(&source, &base_recipe, None, || false).unwrap();

            let mut zero_recipe = base_recipe.clone();
            zero_recipe.adjustments.filter = filter;
            zero_recipe.adjustments.filter_strength = 0.0;
            let at_zero = render(&source, &zero_recipe, None, || false).unwrap();
            assert_eq!(
                at_zero, unfiltered,
                "filter_strength = 0 must match unfiltered pixels for {filter:?}"
            );

            let mut full_recipe = base_recipe.clone();
            full_recipe.adjustments.filter = filter;
            full_recipe.adjustments.filter_strength = 100.0;
            let at_full = render(&source, &full_recipe, None, || false).unwrap();

            let mut half_recipe = base_recipe;
            half_recipe.adjustments.filter = filter;
            half_recipe.adjustments.filter_strength = 50.0;
            let at_half = render(&source, &half_recipe, None, || false).unwrap();

            for ((u, h), f) in unfiltered
                .pixels()
                .zip(at_half.pixels())
                .zip(at_full.pixels())
            {
                for c in 0..3 {
                    let expected_mid = (u[c] as f32 + f[c] as f32) * 0.5;
                    assert!(
                        (h[c] as f32 - expected_mid).abs() <= 1.5,
                        "{filter:?} ch {c}: unfiltered={} half={} full={} expected_mid={expected_mid}",
                        u[c],
                        h[c],
                        f[c]
                    );
                }
            }
        }
    }

    #[test]
    fn matte_fade_lifts_blacks_cleanly_while_keeping_highlights_bounded() {
        let source = RgbaImage::from_fn(4, 1, |x, _| match x {
            0 => Rgba([0, 0, 0, 255]),
            1 => Rgba([64, 64, 64, 255]),
            2 => Rgba([192, 192, 192, 255]),
            _ => Rgba([255, 255, 255, 255]),
        });
        let mut r50 = Recipe::default();
        r50.adjustments.fade = 50.0;
        let out50 = render(&source, &r50, None, || false).unwrap();

        let mut r100 = Recipe::default();
        r100.adjustments.fade = 100.0;
        let out100 = render(&source, &r100, None, || false).unwrap();

        // Black floor lifts smoothly (~0.10 at 50, ~0.20 = 51/255 at 100).
        assert!(out50.get_pixel(0, 0)[0] >= 24 && out50.get_pixel(0, 0)[0] <= 28);
        assert_eq!(out100.get_pixel(0, 0).0, [51, 51, 51, 255]);
        // Monotonic tone curve and gently compressed highlights (<= 248, never harsh 255 clip).
        for x in 0..3 {
            assert!(out100.get_pixel(x, 0)[0] < out100.get_pixel(x + 1, 0)[0]);
        }
        assert!(out100.get_pixel(3, 0)[0] < 255 && out100.get_pixel(3, 0)[0] >= 240);
    }

    #[test]
    fn film_grain_is_zero_at_default_deterministic_and_midtone_weighted() {
        let mid = RgbaImage::from_pixel(16, 16, Rgba([128, 128, 128, 255]));
        let zero = render(&mid, &Recipe::default(), None, || false).unwrap();
        assert_eq!(zero, mid);

        let mut grained = Recipe::default();
        grained.adjustments.grain = 75.0;
        let run1 = render(&mid, &grained, None, || false).unwrap();
        let run2 = render(&mid, &grained, None, || false).unwrap();
        assert_eq!(run1, run2, "film grain must be 100% deterministic");
        assert_ne!(run1, mid, "grain > 0 must add organic texture");
        for p in run1.pixels() {
            assert_eq!(p[0], p[1], "film grain must be monochrome");
            assert_eq!(p[1], p[2], "film grain must be monochrome");
        }

        // Midtones receive stronger grain amplitude than pure black/white.
        let black = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 255]));
        let black_out = render(&black, &grained, None, || false).unwrap();
        let mid_energy: u32 = run1
            .pixels()
            .map(|p| (p[0] as i32 - 128).unsigned_abs())
            .sum();
        let black_energy: u32 = black_out.pixels().map(|p| p[0] as u32).sum();
        assert!(mid_energy > black_energy * 2);

        // Normalized-coordinate sampling: matching center sample in 2x vs 1x size.
        let small = RgbaImage::from_pixel(9, 9, Rgba([128, 128, 128, 255]));
        let large = RgbaImage::from_pixel(27, 27, Rgba([128, 128, 128, 255]));
        let small_out = render(&small, &grained, None, || false).unwrap();
        let large_out = render(&large, &grained, None, || false).unwrap();
        assert_eq!(small_out.get_pixel(4, 4), large_out.get_pixel(13, 13));
    }
}
