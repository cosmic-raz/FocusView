//! Explicit read-only acceptance on the captured native timezone, not a media
//! writer. A different timezone should fail instead of producing a false pass.
fn main() {
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/reference/metadata-edit/local-date-expanded-golden.json"
    ))
    .unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let cases = expected["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let result = case["input"].as_str().map(|input| {
            focusview_metadata_windows::local_date::parse_for_locale(
                input,
                case["culture"].as_str().unwrap(),
                &cancel,
            )
        });
        let actual = result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .copied();
        let ticks = case["ticks"].as_str().and_then(|s| s.parse::<i64>().ok());
        if actual != ticks {
            failures.push(format!(
                "{} {:?}: {result:?}, expected{ticks:?}",
                case["culture"], case["input"]
            ));
        }
    }
    assert_eq!(cases.len(), 870);
    assert!(
        failures.is_empty(),
        "{} native mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
    println!(
        "870 actual native local-date results match unchanged original on captured {}. No photos opened or written; no locale/timezone settings changed.",
        expected["timezone"]
    );
}
