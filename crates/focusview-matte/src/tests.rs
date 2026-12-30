use super::*;
use sha2::{Digest, Sha256};
fn hash(values: &[f32]) -> String {
    let mut hash = Sha256::new();
    for value in values {
        hash.update(value.to_le_bytes());
    }
    format!("{:x}", hash.finalize())
}
fn strokes() -> Vec<Stroke> {
    vec![
        Stroke {
            mode: Mode::Protect,
            radius: 0.06,
            points: vec![Point { x: 0.2, y: 0.5 }, Point { x: 0.8, y: 0.5 }],
        },
        Stroke {
            mode: Mode::Remove,
            radius: 0.05,
            points: vec![Point { x: 0.5, y: 0.5 }],
        },
        Stroke {
            mode: Mode::Protect,
            radius: 99.,
            points: vec![Point { x: -4., y: 3. }],
        },
        Stroke {
            mode: Mode::Remove,
            radius: 0.,
            points: vec![Point { x: 0.7, y: 0.1 }, Point { x: 0.1, y: 0.9 }],
        },
    ]
}
#[test]
fn exact_original_csharp_correction_facts_include_continuity_order_feather_and_clamps() {
    // Original SubjectMaskEditor compiled read-only at C#020831ed, .NET8.0.30.
    // artifacts/m6-background-20261029/csharp/facts.json and raw f32 buffers.
    let cancel = AtomicBool::new(false);
    for (w, h, expected) in [
        (
            1,
            1,
            "df3f619804a92fdb4057192dc43dd748ea778adc52bc498ce80524c014b81119",
        ),
        (
            2,
            17,
            "c70968925907609b126ebdb5b63d78de931a78f1107c91ec6a5408586256b2a4",
        ),
        (
            20,
            20,
            "ad0b8d85b682b8026f57b5c98492148fb14339f89f73b99407f1e941747f6cd0",
        ),
        (
            57,
            31,
            "a9f67f6c9f71172cbf5e6a7debcbdb616ba0c398c051bbc8a3becdffe6ed6431",
        ),
    ] {
        let base: Vec<f32> = (0..w * h)
            .map(|i| ((i * 37 + 11) % 101) as f32 / 100.)
            .collect();
        let before = base.clone();
        let corrected = correct(w, h, &base, &strokes(), &cancel).unwrap();
        assert_eq!(hash(&corrected), expected);
        assert_eq!(base, before);
    }
}
#[test]
fn normalization_exact_csharp_range_and_invalid_output_refusals() {
    let cancel = AtomicBool::new(false);
    let values = normalize(&[-2., -1., 0., 2.], &cancel).unwrap();
    assert_eq!(values, [0., 0.25, 0.5, 1.]);
    assert_eq!(
        hash(&values),
        "853c546e8e6312a0ab23b67267d5ba1a34b3120a2f472181f6e6d00786aa3a69"
    );
    for values in [
        vec![],
        vec![0.4, 0.4],
        vec![0., f32::NAN, 1.],
        vec![0., f32::INFINITY, 1.],
        vec![f32::MIN, f32::MAX],
    ] {
        assert!(normalize(&values, &cancel).is_err());
    }
}
#[test]
fn hostile_corrections_dimensions_values_and_cancellation_are_refused() {
    let cancel = AtomicBool::new(false);
    let base = [0.5; 4];
    assert!(correct(0, 2, &base, &[], &cancel).is_err());
    assert!(correct(2, 3, &base, &[], &cancel).is_err());
    assert!(correct(2, 2, &[0., f32::NAN, 1., 0.], &[], &cancel).is_err());
    assert!(
        correct(
            2,
            2,
            &base,
            &[Stroke {
                mode: Mode::Protect,
                radius: f32::NAN,
                points: vec![]
            }],
            &cancel
        )
        .is_err()
    );
    assert!(
        correct(
            2,
            2,
            &base,
            &[Stroke {
                mode: Mode::Protect,
                radius: 0.1,
                points: vec![Point {
                    x: f32::INFINITY,
                    y: 0.
                }]
            }],
            &cancel
        )
        .is_err()
    );
    assert!(
        correct(
            2,
            2,
            &base,
            &vec![
                Stroke {
                    mode: Mode::Protect,
                    radius: 0.1,
                    points: vec![]
                };
                MAX_STROKES + 1
            ],
            &cancel
        )
        .is_err()
    );
    cancel.store(true, Ordering::Release);
    assert!(normalize(&[0., 1.], &cancel).is_err());
    assert!(correct(2, 2, &base, &[], &cancel).is_err());
    assert_eq!(base, [0.5; 4]);
}
#[test]
fn brush_work_budget_refuses_before_painting_and_empty_strokes_preserve_source() {
    let cancel = AtomicBool::new(false);
    let base = vec![0.5; 400];
    let mut painter = Painter {
        width: 20,
        height: 20,
        mask: base.clone(),
        remaining: 0,
        cancel: &cancel,
    };
    assert!(painter.circle(Point { x: 0.5, y: 0.5 }, 4., 1.).is_err());
    assert_eq!(painter.mask, base);
    assert_eq!(
        correct(
            20,
            20,
            &base,
            &[Stroke {
                mode: Mode::Protect,
                radius: 0.1,
                points: vec![]
            }],
            &cancel
        )
        .unwrap(),
        base
    );
}
