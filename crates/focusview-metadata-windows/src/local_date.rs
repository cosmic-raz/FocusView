//! Bounded native calendar conversion for the local-date parser. No file,
//! timezone setting, GUI or source mutation; fractional ticks stay in Rust.
mod calendar;
mod culture;
mod parser;
mod zone;
use crate::Result;
use chrono::NaiveDate;

/// Windows calendar identifiers used by the captured six-culture oracle.
/// Unsupported calendars fail explicitly; callers may then try the original
/// invariant-culture fallback. This function does not parse a date string.
pub fn calendar_date(calendar: u32, year: i32, month: u32, day: u32) -> Result<NaiveDate> {
    try_calendar_date(calendar, year, month, day)?.ok_or_else(|| "Invalid calendar date.".into())
}
fn try_calendar_date(calendar: u32, year: i32, month: u32, day: u32) -> Result<Option<NaiveDate>> {
    let date = match calendar {
        1 => NaiveDate::from_ymd_opt(year, month, day),
        7 => year
            .checked_sub(543)
            .and_then(|year| NaiveDate::from_ymd_opt(year, month, day)),
        23 => return calendar::umalqura(year, month, day),
        _ => return Err("This local calendar is unavailable for date editing.".into()),
    };
    Ok(date.filter(|date| (1..=9999).contains(&chrono::Datelike::year(date))))
}

/// Explicit worker-only parse using the user's current date conventions, then
/// invariant fallback. This candidate still requires original/native/UI gates.
pub fn parse(input: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<i64> {
    crate::check(cancel)?;
    let culture = culture::Culture::load(&culture::current_name()?, true)?;
    let result = parser::parse(input, &culture, &zone::Local);
    crate::check(cancel)?;
    result
}
pub fn parse_for_locale(
    input: &str,
    locale: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<i64> {
    crate::check(cancel)?;
    let culture = culture::Culture::load(locale, false)?;
    let result = parser::parse(input, &culture, &zone::Local);
    crate::check(cancel)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_calendar_cases_use_proleptic_gregorian_thai_and_native_umalqura() {
        assert_eq!(
            calendar_date(1, 2026, 8, 27).unwrap().to_string(),
            "2026-08-27"
        );
        assert_eq!(
            calendar_date(7, 2026, 8, 27).unwrap().to_string(),
            "1483-08-27"
        );
        // Actual pinned formatter results for ar-SA01/02/26 and01/02/50,
        // converted from their recorded UTC ticks at the captured+06 offset.
        assert_eq!(
            calendar_date(23, 1426, 2, 1).unwrap().to_string(),
            "2005-03-11"
        );
        assert_eq!(
            calendar_date(23, 1450, 2, 1).unwrap().to_string(),
            "2028-06-24"
        );
        for args in [
            (23, 2026, 8, 27),
            (23, 1426, 2, 31),
            (23, 1426, 0, 1),
            (7, 1, 1, 1),
            (1, 2026, 2, 29),
            (1, 10000, 1, 1),
            (99, 2026, 1, 1),
        ] {
            assert!(
                calendar_date(args.0, args.1, args.2, args.3).is_err(),
                "{args:?}"
            );
        }
    }
}
