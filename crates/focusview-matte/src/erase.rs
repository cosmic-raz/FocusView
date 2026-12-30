//! Pure C# erase-context/ellipse contract, with explicit work admission.
use super::{MAX_POINTS, MAX_STROKES, Point, Result, check};
use std::sync::atomic::AtomicBool;
pub const MIN_RADIUS: f32 = 0.0025;
pub const MAX_RADIUS: f32 = 0.25;
#[derive(Clone, Debug)]
pub struct Stroke {
    pub radius: f32,
    pub points: Vec<Point>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Context {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
fn validate(size: [u32; 2], strokes: &[Stroke]) -> Result<()> {
    if size.contains(&0)
        || size.iter().any(|&s| s > 65535)
        || u64::from(size[0]) * u64::from(size[1]) > 100_000_000
        || strokes.is_empty()
        || strokes.len() > MAX_STROKES
    {
        return Err("Invalid or oversized erase source/stroke count.".into());
    }
    let mut count = 0;
    for s in strokes {
        count += s.points.len();
        if !s.radius.is_finite()
            || !(MIN_RADIUS..=MAX_RADIUS).contains(&s.radius)
            || s.points.is_empty()
            || s.points.len() > 4096
            || count > MAX_POINTS
            || s.points
                .iter()
                .any(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return Err(
                "Erase strokes need finite points and a supported radius within the point budget."
                    .into(),
            );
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
pub fn plan(size: [u32; 2], strokes: &[Stroke], cancel: &AtomicBool) -> Result<Context> {
    check(cancel)?;
    validate(size, strokes)?;
    let [w, h] = size;
    let (wf, hf) = (w as f32, h as f32);
    let (mut left, mut top, mut right, mut bottom) = (wf, hf, 0f32, 0f32);
    for s in strokes {
        let r = s.radius * w.min(h) as f32;
        for p in &s.points {
            check(cancel)?;
            let p = clamp(*p);
            let x = p.x * (w - 1) as f32;
            let y = p.y * (h - 1) as f32;
            left = left.min((x - r).max(0.));
            top = top.min((y - r).max(0.));
            right = right.max((x + r + 1.).min(wf));
            bottom = bottom.max((y + r + 1.).min(hf));
        }
    }
    let extent = ((right - left).ceil() as u32)
        .max(1)
        .max(((bottom - top).ceil() as u32).max(1));
    let padding = 32.max((extent as f32 * 0.75).ceil() as u32);
    let side = extent + padding * 2;
    if side >= w.min(h) {
        return Ok(Context {
            x: 0,
            y: 0,
            width: w,
            height: h,
        });
    }
    let x = (((left + right) / 2. - side as f32 / 2.).round_ties_even())
        .clamp(0., (w - side) as f32) as u32;
    let y = (((top + bottom) / 2. - side as f32 / 2.).round_ties_even())
        .clamp(0., (h - side) as f32) as u32;
    Ok(Context {
        x,
        y,
        width: side,
        height: side,
    })
}
#[derive(Default)]
struct Budget {
    visits: u64,
    stamps: u64,
}
impl Budget {
    fn stamp(&mut self, visits: u64) -> Result<()> {
        self.stamps += 1;
        self.visits = self.visits.saturating_add(visits);
        if self.stamps > 1_000_000 || self.visits > 100_000_000 {
            Err("Erase mask exceeds its bounded paint work budget.".into())
        } else {
            Ok(())
        }
    }
}
pub fn rasterize(
    size: [u32; 2],
    strokes: &[Stroke],
    context: Context,
    output: [u32; 2],
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    check(cancel)?;
    validate(size, strokes)?;
    if context.width == 0
        || context.height == 0
        || context
            .x
            .checked_add(context.width)
            .is_none_or(|r| r > size[0])
        || context
            .y
            .checked_add(context.height)
            .is_none_or(|b| b > size[1])
        || output.contains(&0)
        || output.iter().any(|&s| s > 4096)
        || u64::from(output[0]) * u64::from(output[1]) > 1_048_576
    {
        return Err("Invalid or oversized erase context/mask.".into());
    }
    let mut mask = vec![0; output[0] as usize * output[1] as usize];
    let mut budget = Budget::default();
    for s in strokes {
        let radius = s.radius * size[0].min(size[1]) as f32;
        let mut previous = clamp(s.points[0]);
        ellipse(
            &mut mask,
            output,
            size,
            context,
            previous,
            radius,
            &mut budget,
            cancel,
        )?;
        for &point in &s.points[1..] {
            check(cancel)?;
            let current = clamp(point);
            let dx = (current.x - previous.x) * size[0] as f32;
            let dy = (current.y - previous.y) * size[1] as f32;
            let distance = (dx * dx + dy * dy).sqrt();
            let steps = ((distance / (radius * 0.3).max(0.75)).ceil() as u32).max(1);
            if budget.stamps + u64::from(steps) > 1_000_000 {
                return Err("Erase mask exceeds its bounded stamp budget.".into());
            }
            for step in 1..=steps {
                check(cancel)?;
                let amount = step as f32 / steps as f32;
                ellipse(
                    &mut mask,
                    output,
                    size,
                    context,
                    Point {
                        x: previous.x + (current.x - previous.x) * amount,
                        y: previous.y + (current.y - previous.y) * amount,
                    },
                    radius,
                    &mut budget,
                    cancel,
                )?;
            }
            previous = current;
        }
    }
    check(cancel)?;
    Ok(mask)
}
#[allow(clippy::too_many_arguments)]
fn ellipse(
    mask: &mut [u8],
    output: [u32; 2],
    size: [u32; 2],
    context: Context,
    point: Point,
    radius: f32,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    let x = if context.width == 1 {
        0.
    } else {
        (point.x * (size[0] - 1) as f32 - context.x as f32) / (context.width as f32 - 1.)
            * (output[0] as f32 - 1.)
    };
    let y = if context.height == 1 {
        0.
    } else {
        (point.y * (size[1] - 1) as f32 - context.y as f32) / (context.height as f32 - 1.)
            * (output[1] as f32 - 1.)
    };
    let rx = (radius * output[0] as f32 / context.width as f32).max(0.5);
    let ry = (radius * output[1] as f32 / context.height as f32).max(0.5);
    let left = ((x - rx).floor() as i32).max(0);
    let right = ((x + rx).ceil() as i32).min(output[0] as i32 - 1);
    let top = ((y - ry).floor() as i32).max(0);
    let bottom = ((y + ry).ceil() as i32).min(output[1] as i32 - 1);
    if left > right || top > bottom {
        budget.stamp(0)?;
        return Ok(());
    }
    budget.stamp((right - left + 1) as u64 * (bottom - top + 1) as u64)?;
    for py in top..=bottom {
        check(cancel)?;
        let ny = (py as f32 - y) / ry;
        for px in left..=right {
            let nx = (px as f32 - x) / rx;
            if nx * nx + ny * ny <= 1. {
                mask[py as usize * output[0] as usize + px as usize] = 255;
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    fn strokes(pattern: usize) -> Vec<Stroke> {
        let s = |radius, points: &[(f32, f32)]| Stroke {
            radius,
            points: points.iter().map(|&(x, y)| Point { x, y }).collect(),
        };
        match pattern {
            0 => vec![s(0.05, &[(0.5, 0.5)])],
            1 => vec![s(MIN_RADIUS, &[(0., 0.)])],
            2 => vec![s(0.025, &[(-0.1, 0.2), (0.4, 0.8), (1.1, 1.2)])],
            3 => vec![
                s(0.01, &[(0.1, 0.9), (0.8, 0.1)]),
                s(MAX_RADIUS, &[(0.6, 0.6)]),
            ],
            4 => vec![s(MAX_RADIUS, &[(1., 1.)])],
            5 => vec![s(MIN_RADIUS, &[(0.5, 0.5), (0.5, 0.5)])],
            _ => panic!("Unknown oracle pattern"),
        }
    }
    #[test]
    fn original_csharp_contexts_and_binary_masks_are_exact() {
        let c = AtomicBool::new(false);
        let mut count = 0;
        for line in include_str!("erase-golden.csv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let p: Vec<_> = line.split(',').collect();
            assert_eq!(p.len(), 11);
            let n = |i: usize| p[i].parse::<u32>().unwrap();
            let size = [n(0), n(1)];
            let strokes = strokes(n(2) as usize);
            let ctx = plan(size, &strokes, &c).unwrap();
            assert_eq!(
                [ctx.x, ctx.y, ctx.width, ctx.height],
                [n(5), n(6), n(7), n(8)],
                "{line}"
            );
            let mask = rasterize(size, &strokes, ctx, [n(3), n(4)], &c).unwrap();
            assert_eq!(mask.iter().filter(|&&p| p == 255).count(), n(9) as usize);
            assert_eq!(format!("{:x}", Sha256::digest(mask)), p[10], "{line}");
            count += 1;
        }
        assert_eq!(count, 96);
    }
    #[test]
    fn no_strokes_invalid_geometry_cancellation_and_work_are_refused() {
        let c = AtomicBool::new(false);
        let s = strokes(0);
        assert!(plan([10, 10], &[], &c).is_err());
        for size in [
            [0, 1],
            [1, 0],
            [65536, 1],
            [10001, 10000],
            [u32::MAX, u32::MAX],
        ] {
            assert!(plan(size, &s, &c).is_err());
        }
        for radius in [
            0.,
            MIN_RADIUS - 0.0001,
            MAX_RADIUS + 0.0001,
            f32::NAN,
            f32::INFINITY,
        ] {
            let mut s = s.clone();
            s[0].radius = radius;
            assert!(plan([10, 10], &s, &c).is_err());
        }
        let mut invalid = s.clone();
        invalid[0].points[0].x = f32::NAN;
        assert!(plan([10, 10], &invalid, &c).is_err());
        let ctx = plan([100, 100], &s, &c).unwrap();
        assert!(
            rasterize(
                [100, 100],
                &s,
                Context { x: u32::MAX, ..ctx },
                [512, 512],
                &c
            )
            .is_err()
        );
        assert!(rasterize([100, 100], &s, ctx, [4096, 4096], &c).is_err());
        assert!(plan([100, 100], &s, &AtomicBool::new(true)).is_err());
        assert!(rasterize([100, 100], &s, ctx, [512, 512], &AtomicBool::new(true)).is_err());
        let mut budget = Budget {
            visits: 100_000_000,
            stamps: 0,
        };
        let mut pixels = vec![0; 100];
        assert!(
            ellipse(
                &mut pixels,
                [10, 10],
                [100, 100],
                Context {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100
                },
                Point { x: 0.5, y: 0.5 },
                5.,
                &mut budget,
                &c
            )
            .is_err()
        );
        assert!(pixels.iter().all(|&p| p == 0));
        let mut budget = Budget {
            visits: 0,
            stamps: 1_000_000,
        };
        assert!(budget.stamp(0).is_err());
    }
}
