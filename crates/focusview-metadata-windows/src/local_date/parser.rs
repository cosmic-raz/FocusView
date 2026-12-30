//! Bounded date grammar, current-calendar first, invariant fallback,100ns math.
use super::{
    culture::{self, Culture, Order},
    try_calendar_date,
    zone::Zone,
};
use crate::Result;
use chrono::{DateTime, Datelike, Duration, NaiveDateTime, Utc};
const UNIX_TICKS: i128 = 116_444_736_000_000_000;
fn invalid() -> String {
    "Enter a valid local date and time.".into()
}
pub(super) fn parse(input: &str, culture: &Culture, zone: &impl Zone) -> Result<i64> {
    if input.encode_utf16().take(1025).count() > 1024 || input.contains('\0') {
        return Err("Date input exceeds the safe limit.".into());
    }
    let input = input.trim();
    if input.is_empty() || input == focusview_metadata_edit::MISSING {
        return Err(invalid());
    }
    let compact = input
        .split(':')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(":");
    let input = compact.as_str();
    let is_iso = input.char_indices().any(|(index, ch)| {
        matches!(ch, 'T' | 't')
            && index > 0
            && input.as_bytes()[index - 1].is_ascii_digit()
            && input
                .as_bytes()
                .get(index + 1)
                .is_some_and(u8::is_ascii_digit)
    });
    let local = if is_iso {
        iso(input, zone)?
    } else if let Some(value) = attempt(input, culture, zone)? {
        value
    } else {
        attempt(input, &Culture::load("", false)?, zone)?.ok_or_else(invalid)?
    };
    ticks(local, zone)
}
fn ticks(local: NaiveDateTime, zone: &impl Zone) -> Result<i64> {
    if !(1..=9999).contains(&local.year()) {
        return Err(invalid());
    }
    let offset = zone.offset(local)?;
    if offset.unsigned_abs() > 14 * 3600 {
        return Err("Local timezone is out of range.".into());
    }
    let utc = local.and_utc();
    let ticks = i128::from(utc.timestamp()) * 10_000_000
        + i128::from(utc.timestamp_subsec_nanos() / 100)
        + UNIX_TICKS
        - i128::from(offset) * 10_000_000;
    if !(-504_911_232_000_000_000..=2_650_467_743_999_999_999).contains(&ticks) {
        return Err(invalid());
    }
    i64::try_from(ticks).map_err(|_| invalid())
}
fn fraction(digits: &str) -> Option<(u32, bool)> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut ticks = 0u32;
    for i in 0..7 {
        ticks = ticks * 10 + u32::from(digits.as_bytes().get(i).copied().unwrap_or(b'0') - b'0');
    }
    if let Some(&next) = digits.as_bytes().get(7) {
        let rest = digits.as_bytes()[8..].iter().any(|b| *b != b'0');
        if next > b'5' || next == b'5' && (rest || ticks % 2 == 1) {
            ticks += 1;
        }
    }
    if ticks == 10_000_000 {
        Some((0, true))
    } else {
        Some((ticks, false))
    }
}
fn iso(input: &str, zone: &impl Zone) -> Result<NaiveDateTime> {
    let mut text = input.to_owned();
    let mut carry = false;
    if let Some(dot) = text.find('.') {
        let end = dot
            + 1
            + text[dot + 1..]
                .bytes()
                .take_while(|b| b.is_ascii_digit())
                .count();
        let (ticks, rounded) = fraction(&text[dot + 1..end]).ok_or_else(invalid)?;
        carry = rounded;
        text.replace_range(dot + 1..end, &format!("{ticks:07}"));
    }
    if let Ok(date) = DateTime::parse_from_rfc3339(&text) {
        if date.timestamp_subsec_nanos() >= 1_000_000_000 {
            return Err(invalid());
        }
        let utc = date
            .with_timezone(&Utc)
            .checked_add_signed(Duration::seconds(i64::from(carry)))
            .ok_or_else(invalid)?;
        return zone.project_utc(utc);
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(date) = NaiveDateTime::parse_from_str(&text, format) {
            return date
                .checked_add_signed(Duration::seconds(i64::from(carry)))
                .ok_or_else(invalid);
        }
    }
    Err(invalid())
}
fn attempt(input: &str, culture: &Culture, zone: &impl Zone) -> Result<Option<NaiveDateTime>> {
    let words = input.split_whitespace().collect::<Vec<_>>();
    let time = words
        .iter()
        .position(|word| word.contains(':'))
        .unwrap_or(words.len());
    let date = words[..time].join(" ").replace(',', " ");
    let date_words = date.split_whitespace().collect::<Vec<_>>();
    let weekday = date_words
        .first()
        .and_then(|first| {
            culture
                .weekdays
                .iter()
                .find(|(name, _)| *name == culture::fold(first))
        })
        .map(|(_, day)| *day);
    let date = if weekday.is_some() {
        date_words[1..].join(" ")
    } else {
        date
    };
    let Some((year, month, day)) = date_fields(&date, culture) else {
        return Ok(None);
    };
    let Some(date) = try_calendar_date(culture.calendar, year, month, day)? else {
        return Ok(None);
    };
    if weekday.is_some_and(|expected| date.weekday().num_days_from_monday() != expected) {
        return Ok(None);
    }
    let Some(clock) = time_fields(&words[time..], culture) else {
        return Ok(None);
    };
    let value = date
        .and_hms_opt(clock.hour, clock.minute, clock.second)
        .and_then(|value| {
            value.checked_add_signed(
                Duration::nanoseconds(i64::from(clock.subticks) * 100)
                    + Duration::seconds(i64::from(clock.carry)),
            )
        });
    if let (Some(value), Some(offset)) = (value, clock.offset) {
        let utc = value
            .and_utc()
            .checked_sub_signed(Duration::seconds(i64::from(offset)))
            .ok_or_else(invalid)?;
        return zone.project_utc(utc).map(Some);
    }
    Ok(value)
}
fn number(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        None
    } else {
        value.parse().ok()
    }
}
fn date_fields(input: &str, culture: &Culture) -> Option<(i32, u32, u32)> {
    let words = input.split_whitespace().collect::<Vec<_>>();
    if words.len() == 3 {
        if let Some(month) = culture.month(words[0]) {
            return Some((culture.year(words[2])?, month, number(words[1])?));
        }
        if let Some(month) = culture.month(words[1]) {
            if words[0].len() >= 3 {
                return Some((culture.year(words[0])?, month, number(words[2])?));
            }
            return Some((culture.year(words[2])?, month, number(words[0])?));
        }
    }
    let fields = input
        .split(['-', '/', '.'])
        .map(str::trim)
        .collect::<Vec<_>>();
    if fields.len() != 3 {
        return None;
    }
    let order = if fields[0].len() >= 3 {
        Order::Ymd
    } else {
        culture.order
    };
    let (year, month, day) = match order {
        Order::Mdy => (fields[2], fields[0], fields[1]),
        Order::Dmy => (fields[2], fields[1], fields[0]),
        Order::Ymd => (fields[0], fields[1], fields[2]),
    };
    Some((culture.year(year)?, number(month)?, number(day)?))
}
#[derive(Default)]
struct Clock {
    hour: u32,
    minute: u32,
    second: u32,
    subticks: u32,
    carry: bool,
    offset: Option<i32>,
}
fn time_fields(words: &[&str], culture: &Culture) -> Option<Clock> {
    if words.is_empty() {
        return Some(Clock::default());
    }
    let mut clock = words[0].to_owned();
    let mut rest = words[1..].to_vec();
    let mut offset = None;
    if let Some(zone) = rest
        .last()
        .copied()
        .filter(|zone| zone.starts_with(['+', '-']) || matches!(*zone, "Z" | "z" | "GMT" | "UTC"))
    {
        offset = Some(parse_offset(zone)?);
        rest.pop();
    }
    if clock.ends_with(['Z', 'z']) {
        if offset.is_some() {
            return None;
        }
        clock.pop();
        offset = Some(0);
    } else if let Some(index) = clock
        .char_indices()
        .rev()
        .find(|(i, ch)| *i > 0 && matches!(ch, '+' | '-'))
        .map(|(i, _)| i)
    {
        if offset.is_some() {
            return None;
        }
        offset = Some(parse_offset(&clock[index..])?);
        clock.truncate(index);
    }
    let mut attached = None;
    let folded = culture::fold(&clock);
    if rest.is_empty() {
        for period in [&culture.am, &culture.pm] {
            if !period.is_empty() && folded.ends_with(period.as_str()) {
                let index = clock.len().checked_sub(period.len())?;
                if !clock.is_char_boundary(index) {
                    return None;
                }
                attached = Some(period.clone());
                clock.truncate(index);
                break;
            }
        }
    }
    if rest.len() > 1 {
        return None;
    }
    let period = attached.or_else(|| rest.first().map(|value| culture::fold(value)));
    let fields = clock.split(':').collect::<Vec<_>>();
    if !(2..=3).contains(&fields.len()) {
        return None;
    }
    let mut hour = number(fields[0])?;
    let minute = number(fields[1])?;
    let (second, subticks, carry) = if let Some(value) = fields.get(2) {
        if let Some((seconds, digits)) = value.split_once('.') {
            let (ticks, carry) = fraction(digits)?;
            (number(seconds)?, ticks, carry)
        } else {
            (number(value)?, 0, false)
        }
    } else {
        (0, 0, false)
    };
    if let Some(period) = period {
        if !(1..=12).contains(&hour) {
            return None;
        }
        if !culture.am.is_empty() && period == culture.am {
            hour %= 12;
        } else if !culture.pm.is_empty() && period == culture.pm {
            hour = hour % 12 + 12;
        } else {
            return None;
        }
    }
    (hour < 24 && minute < 60 && second < 60).then_some(Clock {
        hour,
        minute,
        second,
        subticks,
        carry,
        offset,
    })
}
fn parse_offset(text: &str) -> Option<i32> {
    if matches!(text, "Z" | "z" | "GMT" | "UTC") {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let body = &text[1..];
    let (hour, minute) = if let Some((hour, minute)) = body.split_once(':') {
        (number(hour)?, number(minute)?)
    } else if body.len() == 4 {
        (number(&body[..2])?, number(&body[2..])?)
    } else {
        (number(body)?, 0)
    };
    if hour > 14 || minute > 59 || hour == 14 && minute != 0 {
        return None;
    }
    Some(sign * (hour as i32 * 3600 + minute as i32 * 60))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expanded_original_date_syntax_and_all_two_digit_years_match() {
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tools/reference/metadata-edit/local-date-expanded-golden.json"
        ))
        .unwrap();
        let zone = super::super::zone::Fixed(21600);
        let cases = expected["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 870);
        let mut failures = Vec::new();
        for case in cases {
            let culture = Culture::load(case["culture"].as_str().unwrap(), false).unwrap();
            let actual = case["input"]
                .as_str()
                .map(|input| parse(input, &culture, &zone))
                .unwrap_or_else(|| Err(invalid()));
            let expected = case["ticks"].as_str().and_then(|s| s.parse::<i64>().ok());
            if actual.as_ref().ok().copied() != expected {
                failures.push(format!(
                    "{} {:?}: {actual:?}, expected{expected:?}",
                    case["culture"], case["input"]
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} mismatches:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
    #[test]
    fn all_fresh_original_six_culture_cases_match_captured_plus_six_hour_projection() {
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tools/reference/metadata-edit/local-date-golden.json"
        ))
        .unwrap();
        assert_eq!(expected["timezone"], "Bangladesh Standard Time");
        let cases = expected["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 162);
        let zone = super::super::zone::Fixed(21600);
        let mut failures = Vec::new();
        for case in cases {
            let culture = Culture::load(case["culture"].as_str().unwrap(), false).unwrap();
            let actual = case["input"]
                .as_str()
                .map(|input| parse(input, &culture, &zone))
                .unwrap_or_else(|| Err(invalid()));
            let expected = case["ticks"].as_str().and_then(|s| s.parse::<i64>().ok());
            if actual.as_ref().ok().copied() != expected {
                failures.push(format!(
                    "{} {:?}: {actual:?}, expected{expected:?}",
                    case["culture"], case["input"]
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} mismatches:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
    #[test]
    fn fractional_ticks_round_ties_to_even_and_input_is_bounded_before_native_dates() {
        assert_eq!(fraction("12345675"), Some((1234568, false)));
        assert_eq!(fraction("12345685"), Some((1234568, false)));
        assert_eq!(fraction("999999999"), Some((0, true)));
        let culture = Culture::load("en-US", false).unwrap();
        let zone = super::super::zone::Fixed(0);
        assert!(parse(&"x".repeat(1025), &culture, &zone).is_err());
        assert!(parse("2026-01-01\0", &culture, &zone).is_err());
    }
}
