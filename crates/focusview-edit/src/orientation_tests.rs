use super::*;
use crate::{Recipe, edit_pixels};
#[test]
fn all_286_actual_original_controller_operation_and_geometry_projections_match() {
    let data: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/original-viewer-orientation.json"
    ))
    .unwrap();
    let cases = data["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 286);
    for case in cases {
        let mut state = Orientation::from_parts(
            case["initial_turns"].as_i64().unwrap() as i32,
            case["initial_flip"].as_bool().unwrap(),
        );
        for op in case["sequence"].as_str().unwrap().chars() {
            state = match op {
                'R' => state.clockwise(),
                'F' => state.flip_displayed_horizontally(),
                _ => unreachable!(),
            };
        }
        assert_eq!(
            u64::from(state.quarter_turns()),
            case["turns"].as_u64().unwrap(),
            "{case}"
        );
        assert_eq!(state.flipped(), case["flip"].as_bool().unwrap(), "{case}");
        assert_eq!(
            state.is_identity(),
            case["identity"].as_bool().unwrap(),
            "{case}"
        );
        assert_eq!(
            state.dimensions([7, 5]),
            [
                case["width"].as_u64().unwrap() as u32,
                case["height"].as_u64().unwrap() as u32
            ],
            "{case}"
        );
        let operations: Vec<_> = state
            .geometry()
            .into_iter()
            .map(|op| match op {
                Geometry::FlipHorizontal => "FlipHorizontalOperation",
                Geometry::Clockwise => "RotateClockwiseOperation",
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(serde_json::json!(operations), case["operations"], "{case}");
    }
}
#[test]
fn all_eight_actual_pixel_permutations_match_existing_edit_renderer_and_gpu_uvs() {
    let source = RgbaImage::from_fn(7, 5, |x, y| {
        image::Rgba([
            (x * 31) as u8,
            (y * 43) as u8,
            (x + y * 7) as u8,
            ((x + y * 7) * 7) as u8,
        ])
    });
    for flip in [false, true] {
        for turns in 0..4 {
            let state = Orientation::from_parts(turns, flip);
            let size = state.dimensions([7, 5]);
            let actual = state.apply_owned(source.clone(), || false).unwrap();
            let recipe = Recipe {
                geometry: state.geometry(),
                ..Default::default()
            };
            let expected = edit_pixels::render(&source, &recipe, None, || false).unwrap();
            assert_eq!(actual, expected, "{state:?}");
            assert_eq!([actual.width(), actual.height()], size);
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let [sx, sy] = state.source_pixel([x, y], [7, 5]).unwrap();
                    assert_eq!(actual.get_pixel(x, y), source.get_pixel(sx, sy));
                    let [u, v] = state.source_uv([
                        (x as f32 + 0.5) / size[0] as f32,
                        (y as f32 + 0.5) / size[1] as f32,
                    ]);
                    assert_eq!(
                        [(u * 7.).floor() as u32, (v * 5.).floor() as u32],
                        [sx, sy],
                        "{state:?}:{x},{y}"
                    );
                }
            }
            assert_eq!(state.source_pixel(size, [7, 5]), None);
            assert_eq!(state.source_pixel([0, 0], [0, 5]), None);
        }
    }
}
#[test]
fn serialization_normalizes_signed_turns_and_preserves_the_eight_canonical_states() {
    for initial in [i32::MIN, -7, -1, 0, 1, 3, 4, i32::MAX] {
        for flip in [false, true] {
            let state: Orientation = serde_json::from_value(
                serde_json::json!({"quarter_turns":initial,"flip_horizontal":flip}),
            )
            .unwrap();
            assert_eq!(state, Orientation::from_parts(initial, flip));
            let value = serde_json::to_value(state).unwrap();
            assert_eq!(
                value["quarter_turns"].as_u64(),
                Some(u64::from(state.quarter_turns()))
            );
            assert_eq!(serde_json::from_value::<Orientation>(value).unwrap(), state);
        }
    }
    let states: std::collections::BTreeSet<_> = (0..4)
        .flat_map(|q| [false, true].map(move |f| Orientation::from_parts(q, f).cache_tag()))
        .collect();
    assert_eq!(states.len(), 8);
}
#[test]
fn identity_retains_allocation_and_cancellation_or_invalid_size_never_returns_partial_pixels() {
    let source = RgbaImage::new(40, 40);
    let pointer = source.as_raw().as_ptr();
    let result = Orientation::default()
        .apply_owned(source, || false)
        .unwrap();
    assert_eq!(result.as_raw().as_ptr(), pointer);
    let calls = std::cell::Cell::new(0);
    let source = RgbaImage::new(40, 40);
    assert!(
        Orientation::from_parts(1, true)
            .apply_owned(source, || {
                let next = calls.get() + 1;
                calls.set(next);
                next == 3
            })
            .is_err()
    );
    assert_eq!(calls.get(), 3);
    assert!(
        Orientation::default()
            .apply_owned(RgbaImage::new(1, 1), || true)
            .is_err()
    );
    assert!(
        Orientation::from_parts(1, false)
            .apply_owned(RgbaImage::new(0, 5), || false)
            .is_err()
    );
}
#[test]
fn borrowed_orientation_has_one_exact_output_accepts_existing_wide_rasters_and_bounds_malformed_input()
 {
    let source = RgbaImage::from_fn(16384, 1, |x, _| {
        image::Rgba([(x % 251) as u8, 17, 23, (x % 256) as u8])
    });
    for turns in 0..4 {
        for flip in [false, true] {
            let orientation = Orientation::from_parts(turns, flip);
            let output = orientation
                .copy_rgba(source.as_raw(), [16384, 1], || false)
                .unwrap();
            assert_eq!(
                output,
                orientation.apply_owned(source.clone(), || false).unwrap()
            );
        }
    }
    let q = Orientation::from_parts(1, true);
    assert!(q.copy_rgba(&[0; 3], [1, 1], || false).is_err());
    assert!(q.copy_rgba(&[], [u32::MAX, u32::MAX], || false).is_err());
    assert!(q.copy_rgba(&[0; 4], [1, 1], || true).is_err());
    let calls = std::cell::Cell::new(0);
    assert!(
        q.copy_rgba(&vec![0; 40 * 40 * 4], [40, 40], || {
            calls.set(calls.get() + 1);
            calls.get() == 3
        })
        .is_err()
    );
    assert_eq!(calls.get(), 3);
}
