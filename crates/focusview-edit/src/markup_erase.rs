//! Whole-annotation erasing in normalized output coordinates. Geometry and
//! visibility masks stay immutable; callers commit the returned recipe once.
use crate::{edit_model::Markup, edit_pixels::point_segment_distance};

const PAIR_BUDGET: usize = 8_000_000;

pub fn erase_crossed(
    strokes: &[Markup],
    paths: &[Vec<[f32; 2]>],
    width_percent: f32,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<Markup>, String> {
    if !(0.05..=5.).contains(&width_percent)
        || paths.is_empty()
        || paths.len() > 16
        || paths.iter().any(|path| {
            path.len() < 2
                || path.len() > 2048
                || path
                    .iter()
                    .flatten()
                    .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
        })
    {
        return Err("Invalid annotation eraser gesture.".into());
    }
    let mut budget = PAIR_BUDGET;
    let mut retained = Vec::with_capacity(strokes.len());
    for stroke in strokes {
        stroke.validate()?;
        let radius = width_percent / 100. + stroke.width_percent / 200.;
        let mut hit = false;
        'segments: for segment in stroke.points.windows(2) {
            if cancelled() {
                return Err("Annotation erase canceled; edits retained.".into());
            }
            let Some((a, b)) = visible_segment(stroke, segment[0], segment[1]) else {
                continue;
            };
            for path in paths {
                for eraser in path.windows(2) {
                    if budget == 0 {
                        return Err("Annotation erase exceeds the comparison budget. Use a shorter gesture.".into());
                    }
                    budget -= 1;
                    if budget.is_multiple_of(256) && cancelled() {
                        return Err("Annotation erase canceled; edits retained.".into());
                    }
                    if separated(a, b, eraser[0], eraser[1], radius) {
                        continue;
                    }
                    if distance(a, b, eraser[0], eraser[1]) <= radius {
                        hit = true;
                        break 'segments;
                    }
                }
            }
        }
        if !hit {
            retained.push(stroke.clone());
        }
    }
    Ok(retained)
}

fn separated(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2], radius: f32) -> bool {
    (0..2).any(|axis| {
        a[axis].min(b[axis]) > c[axis].max(d[axis]) + radius
            || c[axis].min(d[axis]) > a[axis].max(b[axis]) + radius
    })
}
fn cross(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn distance(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> f32 {
    let intersects = !separated(a, b, c, d, 0.)
        && cross(a, b, c) * cross(a, b, d) <= 0.
        && cross(c, d, a) * cross(c, d, b) <= 0.;
    if intersects {
        0.
    } else {
        point_segment_distance(a, c, d)
            .min(point_segment_distance(b, c, d))
            .min(point_segment_distance(c, a, b))
            .min(point_segment_distance(d, a, b))
    }
}

// Clip the centerline to the transformed convex mask before hit testing, so
// annotations cropped out of view cannot be erased by an invisible extension.
fn visible_segment(stroke: &Markup, a: [f32; 2], b: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let Some(polygon) = &stroke.clip else {
        return Some((a, b));
    };
    if polygon.len() < 3 {
        return None;
    }
    let area: f32 = polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
        .sum();
    if area.abs() < 1e-8 {
        return None;
    }
    let mut lo = 0f32;
    let mut hi = 1f32;
    for (p, q) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let start = cross(*p, *q, a) * area.signum();
        let delta = (cross(*p, *q, b) - cross(*p, *q, a)) * area.signum();
        if delta.abs() < 1e-12 {
            if start < 0. {
                return None;
            }
        } else if delta > 0. {
            lo = lo.max(-start / delta);
        } else {
            hi = hi.min(-start / delta);
        }
        if lo > hi {
            return None;
        }
    }
    let at = |t: f32| [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
    Some((at(lo), at(hi)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_model::MarkupTool;
    fn line(y: f32) -> Markup {
        Markup {
            tool: MarkupTool::Pen,
            rgb: [255, 59, 48],
            width_percent: 0.6,
            points: vec![[0.1, y], [0.9, y]],
            clip: None,
        }
    }
    #[test]
    fn crossing_erases_all_hits_even_when_both_gesture_endpoints_miss() {
        let strokes = vec![line(0.25), line(0.5), line(0.75)];
        let original = strokes.clone();
        let retained =
            erase_crossed(&strokes, &[vec![[0.5, 0.1], [0.5, 0.6]]], 0.6, &|| false).unwrap();
        assert_eq!(retained, vec![line(0.75)]);
        assert_eq!(strokes, original);
    }
    #[test]
    fn thickness_and_convex_crop_visibility_are_respected_in_both_windings() {
        assert!(
            erase_crossed(
                &[line(0.5)],
                &[vec![[0.2, 0.508], [0.8, 0.508]]],
                0.6,
                &|| false
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            erase_crossed(
                &[line(0.5)],
                &[vec![[0.2, 0.52], [0.8, 0.52]]],
                0.6,
                &|| false
            )
            .unwrap()
            .len(),
            1
        );
        for reverse in [false, true] {
            let mut stroke = line(0.5);
            let mut polygon = vec![[0.4, 0.], [0.6, 0.], [0.6, 1.], [0.4, 1.]];
            if reverse {
                polygon.reverse();
            }
            stroke.clip = Some(polygon);
            assert_eq!(
                erase_crossed(
                    &[stroke.clone()],
                    &[vec![[0.2, 0.1], [0.2, 0.9]]],
                    0.6,
                    &|| false
                )
                .unwrap(),
                vec![stroke.clone()]
            );
            assert!(
                erase_crossed(&[stroke], &[vec![[0.5, 0.1], [0.5, 0.9]]], 0.6, &|| false)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    #[test]
    fn cancellation_and_invalid_paths_do_not_mutate_the_input() {
        let strokes = vec![line(0.5)];
        let original = strokes.clone();
        assert!(erase_crossed(&strokes, &[vec![[0., 0.], [1., 1.]]], 0.6, &|| true).is_err());
        assert!(
            erase_crossed(&strokes, &[vec![[0., 0.], [f32::NAN, 1.]]], 0.6, &|| false).is_err()
        );
        assert_eq!(strokes, original);
    }
}
