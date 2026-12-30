//! Read-only native locale and local date labels. Date edits are parsed separately.
use super::Result;
use chrono::{DateTime, Datelike, FixedOffset, Local, Offset, Utc};
use focusview_metadata_edit::MISSING;
use windows::{
    Win32::Globalization::{
        GetLocaleInfoEx, GetNumberFormatEx, LOCALE_NOUSEROVERRIDE, LOCALE_SDECIMAL,
    },
    core::{HSTRING, PCWSTR},
};
const UNIX_TICKS: i64 = 116_444_736_000_000_000;

/// Current-culture digits and grouping, without the default fractional digits.
pub fn integer_label(value: u32) -> Result<String> {
    let input = HSTRING::from(value.to_string());
    let decimal = decimal()?;
    let mut buffer = [0u16; 64];
    // SAFETY: the string is NUL terminated and the output buffer is writable.
    let count = unsafe {
        GetNumberFormatEx(
            PCWSTR::null(),
            0,
            PCWSTR(input.as_ptr()),
            None,
            Some(&mut buffer),
        )
    };
    if count <= 1 || count as usize > buffer.len() {
        return Err("Windows number format is unavailable.".into());
    }
    let mut label = String::from_utf16(&buffer[..count as usize - 1])
        .map_err(|_| "Windows number format is invalid.")?;
    if let Some(index) = label.rfind(&decimal) {
        label.truncate(index);
    }
    Ok(label)
}

/// Current user overrides apply, matching the original current-culture labels.
pub fn decimal() -> Result<String> {
    decimal_impl(None)
}
/// Explicit culture facts use its default number settings, without user overrides.
pub fn decimal_for(locale: &str) -> Result<String> {
    decimal_impl(Some(locale))
}
fn decimal_impl(locale: Option<&str>) -> Result<String> {
    if locale.is_some_and(|s| s.contains('\0') || s.encode_utf16().take(86).count() > 85) {
        return Err("Invalid locale name.".into());
    }
    let name = locale.map(HSTRING::from);
    let pointer = name
        .as_ref()
        .map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr()));
    let flags = LOCALE_SDECIMAL
        | if locale.is_some() {
            LOCALE_NOUSEROVERRIDE
        } else {
            0
        };
    let mut buffer = [0u16; 16];
    // SAFETY: optional owned NUL-terminated locale name or the documented null
    // user-default sentinel; writable bounded output remains alive for the call.
    let count = unsafe { GetLocaleInfoEx(pointer, flags, Some(&mut buffer)) };
    if count <= 1 || count as usize > buffer.len() {
        return Err("Windows decimal separator is unavailable.".into());
    }
    String::from_utf16(&buffer[..count as usize - 1])
        .map_err(|_| "Windows decimal separator is invalid.".into())
}
fn utc(ticks: i64) -> Option<DateTime<Utc>> {
    let ticks = ticks.checked_sub(UNIX_TICKS)?;
    let value = DateTime::from_timestamp(
        ticks.div_euclid(10_000_000),
        (ticks.rem_euclid(10_000_000) * 100) as u32,
    )?;
    (value.year() > 1900 && value.year() <= 9999).then_some(value)
}
fn at_offset(value: DateTime<Utc>, offset: FixedOffset) -> String {
    let local = value.with_timezone(&offset);
    // DateTime.LocalDateTime clamps an overflowing local representation.
    if local.year() > 9999 {
        return "9999-12-31  23:59".into();
    }
    local.format("%Y-%m-%d  %H:%M").to_string()
}
pub fn date_label(ticks: i64) -> String {
    let Some(value) = utc(ticks) else {
        return MISSING.into();
    };
    let offset = value.with_timezone(&Local).offset().fix();
    at_offset(value, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_date_labels_match_captured_native_offsets_and_year_clamping() {
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tools/reference/metadata-edit/date-golden.json"
        ))
        .unwrap();
        let cases = expected["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 15);
        for case in cases {
            let ticks = case["ticks"].as_str().unwrap().parse::<i64>().unwrap();
            let offset =
                FixedOffset::east_opt(case["offset_seconds"].as_i64().unwrap() as i32).unwrap();
            let actual =
                utc(ticks).map_or_else(|| MISSING.into(), |value| at_offset(value, offset));
            assert_eq!(actual, case["label"].as_str().unwrap(), "ticks={ticks}");
        }
        assert_eq!(date_label(i64::MIN), MISSING);
        assert_eq!(date_label(i64::MAX), MISSING);
    }
    #[test]
    fn native_decimal_marks_are_explicit_and_bounded_without_changing_os_settings() {
        assert_eq!(decimal_for("").unwrap(), ".");
        assert_eq!(decimal_for("en-US").unwrap(), ".");
        assert_eq!(decimal_for("de-DE").unwrap(), ",");
        assert_eq!(decimal_for("fr-FR").unwrap(), ",");
        assert!(!decimal().unwrap().is_empty());
        assert!(decimal_for("en-US\0other").is_err());
        assert!(decimal_for(&"x".repeat(86)).is_err());
    }
}
