use super::*;
#[test]
fn windows_dates_follow_reference_utc_and_year_contract() {
    assert_eq!(
        date(116_444_736_000_000_000).unwrap(),
        CaptureDate {
            local: "1970-01-01 00:00:00".into(),
            offset_minutes: Some(0),
            utc_ms: Some(0)
        }
    );
    let capture = date(116_444_736_000_000_000 + 1_577_836_800_123 * 10_000).unwrap();
    assert_eq!(capture.local, "2020-01-01 00:00:00");
    assert_eq!(capture.utc_ms, Some(1_577_836_800_000));
    assert!(
        PhotoMetadata {
            captured: Some(capture),
            ..Default::default()
        }
        .valid()
    );
    let pre_epoch = date(116_444_736_000_000_000 - 1).unwrap();
    assert_eq!(pre_epoch.utc_ms, Some(-1_000));
    assert!(
        PhotoMetadata {
            captured: Some(pre_epoch),
            ..Default::default()
        }
        .valid()
    );
    assert!(date(0).is_none());
    assert!(date(i64::MIN).is_none());
    assert!(date(i64::MAX).is_none());
}
#[test]
fn property_merge_retains_headers_and_searches_title_keywords_without_new_schema() {
    let base = PhotoMetadata {
        state: State::Read,
        width: Some(320),
        height: Some(240),
        orientation: Some(6),
        lens: "bounded lens".into(),
        description: "existing caption".into(),
        ..Default::default()
    };
    let result = merge(
        base,
        Properties {
            title: "Synthetic café".into(),
            keywords: vec!["keyword-one".into(), "KEYWORD-ONE".into(), "二番".into()],
            make: "maker".into(),
            model: "model".into(),
            ..Default::default()
        },
    );
    assert!(result.valid());
    assert_eq!(result.width, Some(320));
    assert_eq!(result.orientation, Some(6));
    assert_eq!(result.lens, "bounded lens");
    assert_eq!(
        result.description,
        "existing caption Synthetic café keyword-one 二番"
    );
    assert!(result.search_text().contains("keyword-one"));
    assert!(result.search_text().contains("二番"));
}
#[test]
fn property_text_is_utf8_bounded_and_never_admits_controls() {
    let result = merge(
        PhotoMetadata::default(),
        Properties {
            title: "é\n".repeat(300),
            make: "相".repeat(200),
            model: "model\0name".into(),
            keywords: (0..100).map(|i| format!("keyword{i}")).collect(),
            ..Default::default()
        },
    );
    assert!(result.valid());
    assert!(result.description.len() <= 256);
    assert!(result.make.len() <= 256);
    assert!(!result.model.contains('\0'));
    assert!(!result.description.chars().any(char::is_control));
}
#[test]
fn pre_cancel_never_opens_a_source_or_initializes_windows() {
    let error = NativeMetadata
        .read(
            Path::new("missing-photo-must-not-be-opened.jpg"),
            &AtomicBool::new(true),
        )
        .unwrap_err();
    assert!(error.contains("cancelled"));
}

#[test]
fn property_merge_preserves_exif_capture_date_and_only_fills_missing_date_from_windows_utc() {
    let exif_date = CaptureDate {
        local: "2025-07-04 19:30:00".into(),
        offset_minutes: Some(120),
        utc_ms: Some(1_751_650_200_000),
    };
    let os_utc = CaptureDate {
        local: "2025-07-04 17:30:00".into(),
        offset_minutes: Some(0),
        utc_ms: Some(1_751_650_200_000),
    };
    let preserved = merge(
        PhotoMetadata {
            captured: Some(exif_date.clone()),
            ..Default::default()
        },
        Properties {
            captured: Some(os_utc.clone()),
            ..Default::default()
        },
    );
    assert_eq!(preserved.captured, Some(exif_date));

    let filled = merge(
        PhotoMetadata::default(),
        Properties {
            captured: Some(os_utc.clone()),
            ..Default::default()
        },
    );
    assert_eq!(filled.captured, Some(os_utc));
}
