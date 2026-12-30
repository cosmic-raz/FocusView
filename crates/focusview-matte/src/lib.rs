//! Pure matte math. No GUI, image decoder, filesystem, model runtime or transport.
#![forbid(unsafe_code)]
pub mod erase;
use std::sync::atomic::{AtomicBool, Ordering};
pub type Result<T> = std::result::Result<T, String>;
pub const MAX_PIXELS: usize = 16_777_216;
pub const MAX_STROKES: usize = 128;
pub const MAX_POINTS: usize = 16_384;
const MAX_PAINT_VISITS: u64 = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Protect,
    Remove,
}
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
#[derive(Clone, Debug)]
pub struct Stroke {
    pub mode: Mode,
    pub radius: f32,
    pub points: Vec<Point>,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Matte operation cancelled; result discarded.".into())
    } else {
        Ok(())
    }
}
/// Original C# finite min/max normalization, including flat/range-overflow refusal.
pub fn normalize(output: &[f32], cancel: &AtomicBool) -> Result<Vec<f32>> {
    check(cancel)?;
    if output.is_empty() || output.len() > MAX_PIXELS {
        return Err("Invalid or oversized matte output.".into());
    }
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for (i, &value) in output.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        if !value.is_finite() {
            return Err("Subject model returned a non-finite matte value.".into());
        }
        low = low.min(value);
        high = high.max(value);
    }
    let range = high - low;
    if !range.is_finite() || range < 1e-6 {
        return Err("Subject model returned a flat matte.".into());
    }
    let mut result = Vec::with_capacity(output.len());
    for (i, &value) in output.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        result.push(((value - low) / range).clamp(0., 1.));
    }
    check(cancel)?;
    Ok(result)
}
fn validate(
    width: usize,
    height: usize,
    base: &[f32],
    strokes: &[Stroke],
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    if width == 0
        || height == 0
        || width > 65535
        || height > 65535
        || width.checked_mul(height) != Some(base.len())
        || base.len() > MAX_PIXELS
    {
        return Err("Matte dimensions exceed their pixel budget.".into());
    }
    validate_strokes(strokes)?;
    for (i, &value) in base.iter().enumerate() {
        if i % 4096 == 0 {
            check(cancel)?;
        }
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err("Base matte must contain normalized finite values.".into());
        }
    }
    Ok(())
}
/// Validate a bounded request before admitting it to a worker queue.
pub fn validate_strokes(strokes: &[Stroke]) -> Result<()> {
    let mut points = 0usize;
    if strokes.len() > MAX_STROKES {
        return Err("Too many matte corrections.".into());
    }
    for stroke in strokes {
        points = points
            .checked_add(stroke.points.len())
            .ok_or("Correction count overflow")?;
        if !stroke.radius.is_finite()
            || stroke.points.len() > 4096
            || points > MAX_POINTS
            || stroke
                .points
                .iter()
                .any(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return Err("Invalid or oversized matte correction.".into());
        }
    }
    Ok(())
}
fn clamp(p: Point) -> Point {
    Point {
        x: p.x.clamp(0., 1.),
        y: p.y.clamp(0., 1.),
    }
}
struct Painter<'a> {
    width: usize,
    height: usize,
    mask: Vec<f32>,
    remaining: u64,
    cancel: &'a AtomicBool,
}
impl Painter<'_> {
    fn circle(&mut self, point: Point, radius: f32, target: f32) -> Result<()> {
        check(self.cancel)?;
        let cx = point.x * (self.width - 1) as f32;
        let cy = point.y * (self.height - 1) as f32;
        let left = (cx - radius).floor().max(0.) as usize;
        let right = ((cx + radius).ceil() as usize).min(self.width - 1);
        let top = (cy - radius).floor().max(0.) as usize;
        let bottom = ((cy + radius).ceil() as usize).min(self.height - 1);
        let visits = (right - left + 1) as u64 * (bottom - top + 1) as u64;
        self.remaining = self
            .remaining
            .checked_sub(visits)
            .ok_or("Matte brush work budget exceeded; result discarded")?;
        let squared = radius * radius;
        for y in top..=bottom {
            check(self.cancel)?;
            let dy = y as f32 - cy;
            for x in left..=right {
                let dx = x as f32 - cx;
                let distance = dx * dx + dy * dy;
                if distance > squared {
                    continue;
                }
                let normalized = distance.sqrt() / radius;
                let weight = if normalized <= 0.72 {
                    1.
                } else {
                    ((1. - normalized) / (1. - 0.72)).clamp(0., 1.)
                };
                let pixel = &mut self.mask[y * self.width + x];
                *pixel = (*pixel + (target - *pixel) * weight).clamp(0., 1.);
            }
        }
        Ok(())
    }
    fn stroke(&mut self, stroke: &Stroke) -> Result<()> {
        let Some(&first) = stroke.points.first() else {
            return Ok(());
        };
        let radius = stroke.radius.clamp(0.001, 0.25) * self.width.min(self.height) as f32;
        let target = if stroke.mode == Mode::Protect { 1. } else { 0. };
        let mut previous = clamp(first);
        self.circle(previous, radius, target)?;
        for &point in stroke.points.iter().skip(1) {
            let current = clamp(point);
            let dx = (current.x - previous.x) * self.width as f32;
            let dy = (current.y - previous.y) * self.height as f32;
            let distance = (dx * dx + dy * dy).sqrt();
            let steps = (distance / (radius * 0.35).max(0.5)).ceil().max(1.) as usize;
            for step in 1..=steps {
                let amount = step as f32 / steps as f32;
                self.circle(
                    Point {
                        x: previous.x + (current.x - previous.x) * amount,
                        y: previous.y + (current.y - previous.y) * amount,
                    },
                    radius,
                    target,
                )?;
            }
            previous = current;
        }
        Ok(())
    }
}
/// Immutable base, ordered feathered strokes. Failed/cancelled work publishes nothing.
pub fn correct(
    width: usize,
    height: usize,
    base: &[f32],
    strokes: &[Stroke],
    cancel: &AtomicBool,
) -> Result<Vec<f32>> {
    validate(width, height, base, strokes, cancel)?;
    let mut painter = Painter {
        width,
        height,
        mask: base.to_vec(),
        remaining: MAX_PAINT_VISITS,
        cancel,
    };
    for stroke in strokes {
        painter.stroke(stroke)?;
    }
    check(cancel)?;
    Ok(painter.mask)
}

#[cfg(test)]
mod tests;
