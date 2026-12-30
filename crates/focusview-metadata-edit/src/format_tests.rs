use super::Numeric as Value;
use super::*;
include!("../../../tools/reference/metadata-edit/numeric-golden.rs");

#[test]
fn all_1026_actual_original_labels_match_in_three_cultures() {
    assert_eq!(CASES.len() * 6, 1026);
    let mut cultures = std::collections::BTreeSet::new();
    for &(culture, decimal, value, expected, input) in CASES {
        cultures.insert(culture);
        let decimal = decimal.to_string();
        let actual = [
            dpi(value, &decimal),
            bit_depth(value),
            iso(value),
            focal_length(value, &decimal),
            aperture(value, &decimal),
            exposure_time(value, &decimal),
        ];
        assert_eq!(
            actual,
            expected.map(str::to_owned),
            "culture={culture}, input={input}"
        );
    }
    assert_eq!(cultures.len(), 3);
}
#[test]
fn oversized_numeric_property_text_is_bounded_and_does_not_allocate_a_large_formatted_value() {
    let text = "9".repeat(1025);
    assert_eq!(dpi(Numeric::Text(&text), "."), MISSING);
    assert_eq!(bit_depth(Numeric::Text(&text)), MISSING);
    assert_eq!(exposure_time(Numeric::Text(&text), "."), MISSING);
}
