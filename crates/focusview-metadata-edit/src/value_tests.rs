use super::*;

#[test]
fn keyword_split_removes_empty_entries_before_trimming_and_preserves_duplicates() {
    assert_eq!(
        normalize(Property::Keywords, ",, , alpha,,alpha, beta ").unwrap(),
        Some(Value::Keywords(vec![
            "".into(),
            "alpha".into(),
            "alpha".into(),
            "beta".into()
        ]))
    );
    assert_eq!(
        normalize(Property::Keywords, ",,,,").unwrap(),
        Some(Value::Keywords(vec![]))
    );
    assert_eq!(
        normalize(Property::Keywords, MISSING).unwrap(),
        Some(Value::Keywords(vec![]))
    );
}
#[test]
fn placeholders_and_local_date_input_keep_original_commit_semantics() {
    assert_eq!(
        normalize(Property::Title, MISSING).unwrap(),
        Some(Value::Text("".into()))
    );
    assert_eq!(
        normalize(Property::Title, " — ").unwrap(),
        Some(Value::Text(MISSING.into()))
    );
    assert_eq!(normalize(Property::DateTaken, " — ").unwrap(), None);
    assert!(normalize(Property::DateTaken, "").is_err());
    assert_eq!(
        normalize(Property::DateTaken, " 2026-08-27  18:45 ").unwrap(),
        Some(Value::LocalDateInput("2026-08-27  18:45".into()))
    );
    for property in [
        Property::Title,
        Property::CameraManufacturer,
        Property::CameraModel,
    ] {
        assert_eq!(
            normalize(property, "  বাংলা camera  ").unwrap(),
            Some(Value::Text("বাংলা camera".into()))
        );
    }
    assert!(Property::try_from("title").is_err());
    assert!(Property::try_from("System.GPS.Latitude").is_err());
}
#[test]
fn oversized_or_invalid_native_text_never_becomes_a_truncated_editable_value() {
    let text = "😀".repeat(crate::MAX_TEXT_UNITS / 2);
    let units = text.encode_utf16().collect::<Vec<_>>();
    assert_eq!(read_text(&units).unwrap(), text);
    assert!(normalize(Property::Title, &text).is_ok());
    let oversized = format!("{text}x");
    assert!(normalize(Property::Title, &oversized).is_err());
    assert!(read_text(&oversized.encode_utf16().collect::<Vec<_>>()).is_err());
    assert!(read_text(&[0xd800, 65]).is_err());
    assert!(read_text(&[65, 0]).is_err());
    assert!(normalize(Property::Title, "a\0b").is_err());
}
#[test]
fn keyword_overflow_refuses_the_whole_edit_and_keeps_the_admitted_limit_exact() {
    let maximum = vec!["tag"; crate::MAX_KEYWORDS].join(",");
    assert!(
        matches!(normalize(Property::Keywords,&maximum).unwrap(),Some(Value::Keywords(tags)) if tags.len() == crate::MAX_KEYWORDS)
    );
    assert!(normalize(Property::Keywords, &format!("{maximum},extra")).is_err());
}
