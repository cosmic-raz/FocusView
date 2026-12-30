use super::Target;
#[derive(Clone, Copy)]
struct ExpectedTarget<'a> {
    pane: u8,
    path: &'a str,
    property: &'a str,
}
struct Case {
    active: u8,
    telemetry: u8,
    path: Option<&'static str>,
    displayed: Option<&'static str>,
    property: Option<&'static str>,
    target: Option<ExpectedTarget<'static>>,
    current: Option<bool>,
    later: Option<bool>,
}
include!("../../../tools/reference/metadata-edit/target-golden.rs");
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn all_700_actual_original_capture_current_and_later_cases_match() {
    assert_eq!(CASES.len(), 700);
    for (index, case) in CASES.iter().enumerate() {
        let path = case.path.map(wide);
        let displayed = case.displayed.map(wide);
        let actual = Target::capture(
            case.active,
            case.telemetry,
            path.as_deref(),
            displayed.as_deref(),
            case.property,
        );
        assert_eq!(
            actual
                .as_ref()
                .map(|t| (t.pane(), t.path().to_vec(), t.property())),
            case.target.map(|t| (t.pane, wide(t.path), t.property)),
            "capture{index}"
        );
        assert_eq!(
            actual.as_ref().map(|t| t.is_current(
                case.active,
                case.telemetry,
                path.as_deref(),
                displayed.as_deref()
            )),
            case.current,
            "current{index}"
        );
        let later = wide(r"C:\Photos\Later.jpg");
        assert_eq!(
            actual.as_ref().map(|t| t.is_current(
                case.active,
                case.telemetry,
                Some(&later),
                Some(&later)
            )),
            case.later,
            "later{index}"
        );
    }
}
#[test]
fn captured_native_units_remain_distinct_and_oversized_targets_are_refused() {
    let mut path = wide(r"C:\Photos\");
    path.push(0xd800);
    let mut other = wide(r"C:\Photos\");
    other.push(0xd801);
    let target = Target::capture(0, 0, Some(&path), Some(&path), Some("Title")).unwrap();
    assert!(!target.is_current(0, 0, Some(&other), Some(&other)));
    assert_eq!(target.path(), path);
    assert!(Target::capture(0, 0, Some(&vec![65; 32768]), Some(&path), Some("Title")).is_none());
    assert!(Target::capture(0, 0, Some(&path), Some(&path), Some(&"x".repeat(129))).is_none());
}
