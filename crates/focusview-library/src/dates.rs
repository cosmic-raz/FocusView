//! Gregorian suggestions from the pinned C# contract. The host supplies timezone
//! conversion for each midnight; the core never guesses a local offset/DST rule.
use crate::Result;
use chrono::{Datelike, Days, NaiveDate};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DateSuggestion {
    pub label: String,
    pub from: NaiveDate,
    pub through: NaiveDate,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtcDateRange {
    pub from_ms: i64,
    pub exclusive_end_ms: i64,
}
impl UtcDateRange {
    pub fn from_calendar(
        from: NaiveDate,
        through: NaiveDate,
        midnight: impl Fn(NaiveDate) -> Result<i64>,
    ) -> Result<Self> {
        Self::from_bounds(Some(from), Some(through), midnight)?.ok_or("Date range is empty.".into())
    }
    pub fn from_bounds(
        from: Option<NaiveDate>,
        through: Option<NaiveDate>,
        midnight: impl Fn(NaiveDate) -> Result<i64>,
    ) -> Result<Option<Self>> {
        if from.is_none() && through.is_none() {
            return Ok(None);
        }
        if from.zip(through).is_some_and(|(a, b)| a > b)
            || from
                .into_iter()
                .chain(through)
                .any(|d| !(1..=9999).contains(&d.year()))
        {
            return Err("Choose a valid ordered date range.".into());
        }
        let a = from.map(&midnight).transpose()?.unwrap_or(i64::MIN);
        let b = through
            .map(|through| {
                let end = through.succ_opt().filter(|d| d.year() <= 9999).ok_or(
                    "Date range needs a next-day boundary (through must precede 9999-12-31).",
                )?;
                midnight(end)
            })
            .transpose()?
            .unwrap_or(i64::MAX);
        if b <= a {
            return Err("Date range has invalid timezone boundaries.".into());
        }
        Ok(Some(Self {
            from_ms: a,
            exclusive_end_ms: b,
        }))
    }
    pub fn contains(&self, ms: i64) -> bool {
        ms >= self.from_ms && ms < self.exclusive_end_ms
    }
}
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}
fn month_end(y: i32, m: u32) -> NaiveDate {
    if m == 12 {
        day(y, 12, 31)
    } else {
        day(y, m + 1, 1).pred_opt().unwrap()
    }
}
pub fn suggest_dates(input: &str, today: NaiveDate, maximum: usize) -> Result<Vec<DateSuggestion>> {
    if input.len() > 256 || maximum == 0 || maximum > 32 || !(1..=9999).contains(&today.year()) {
        return Err("Date suggestion input/limit is out of range.".into());
    }
    let query = input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if query.is_empty() {
        return Ok(vec![]);
    }
    let mut result: Vec<DateSuggestion> = Vec::new();
    let mut add = |label: String, from: NaiveDate, through: NaiveDate| {
        if result.len() < maximum
            && !result
                .iter()
                .any(|s| s.from == from && s.through == through)
        {
            result.push(DateSuggestion {
                label,
                from,
                through,
            });
        }
    };
    let start = day(today.year(), today.month(), 1);
    let week = today
        .checked_sub_days(Days::new(today.weekday().num_days_from_monday() as u64))
        .filter(|d| d.year() >= 1)
        .unwrap_or(day(1, 1, 1));
    let mut relative = vec![
        ("Today", today, today, vec!["today"]),
        (
            "This week",
            week,
            week.checked_add_days(Days::new(6))
                .filter(|d| d.year() <= 9999)
                .unwrap_or(day(9999, 12, 31)),
            vec!["this week", "current week", "week"],
        ),
        (
            "This month",
            start,
            month_end(today.year(), today.month()),
            vec!["this month", "current month", "month"],
        ),
        (
            "This year",
            day(today.year(), 1, 1),
            day(today.year(), 12, 31),
            vec!["this year", "current year", "year"],
        ),
        (
            "Last 7 days",
            today
                .checked_sub_days(Days::new(6))
                .filter(|d| d.year() >= 1)
                .unwrap_or(day(1, 1, 1)),
            today,
            vec!["last 7 days", "past 7 days", "recent"],
        ),
    ];
    if let Some(yesterday) = today.pred_opt().filter(|d| d.year() >= 1) {
        relative.insert(1, ("Yesterday", yesterday, yesterday, vec!["yesterday"]));
    }
    if let Some(end) = start.pred_opt().filter(|d| d.year() >= 1) {
        relative.push((
            "Last month",
            day(end.year(), end.month(), 1),
            end,
            vec!["last month", "previous month"],
        ));
    }
    if today.year() > 1 {
        relative.push((
            "Last year",
            day(today.year() - 1, 1, 1),
            day(today.year() - 1, 12, 31),
            vec!["last year", "previous year"],
        ));
    }
    for (label, from, through, terms) in relative {
        if terms.iter().any(|t| t.starts_with(&query)) {
            add(label.into(), from, through);
        }
    }
    let mut calendar = query.as_str();
    for prefix in ["photos from ", "images from ", "from ", "date "] {
        if let Some(t) = calendar.strip_prefix(prefix) {
            calendar = t.trim();
            break;
        }
    }
    let parse_year = |s: &str| -> Option<i32> {
        if s.len() != 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<i32>().ok().filter(|y| (1..=9998).contains(y))
    };
    if (3..=4).contains(&calendar.len()) && calendar.bytes().all(|b| b.is_ascii_digit()) {
        if let Some(y) = parse_year(calendar) {
            add(format!("Year {y}"), day(y, 1, 1), day(y, 12, 31));
        } else {
            for y in ((today.year() - 10).max(1)..=today.year()).rev() {
                if y.to_string().starts_with(calendar) {
                    add(format!("Year {y}"), day(y, 1, 1), day(y, 12, 31));
                }
            }
        }
    }
    let mut month = |y: i32, m: u32| {
        if y <= 9998 {
            add(
                format!("{} {y}", MONTHS[m as usize - 1]),
                day(y, m, 1),
                month_end(y, m),
            );
        }
    };
    let iso: Vec<_> = calendar.split('-').collect();
    if iso.len() == 2 && iso[1].len() == 2 && iso[1].bytes().all(|b| b.is_ascii_digit()) {
        if let (Some(y), Ok(m)) = (parse_year(iso[0]), iso[1].parse::<u32>())
            && (1..=12).contains(&m)
        {
            month(y, m);
        }
    } else {
        let parts: Vec<_> = calendar.split(' ').filter(|s| !s.is_empty()).collect();
        if (1..=2).contains(&parts.len()) && (parts.len() == 1 || parse_year(parts[1]).is_some()) {
            for (i, name) in MONTHS.iter().enumerate() {
                if name.to_ascii_lowercase().starts_with(parts[0]) {
                    if parts.len() == 2 {
                        month(parse_year(parts[1]).unwrap(), i as u32 + 1);
                    } else {
                        month(today.year(), i as u32 + 1);
                        if today.year() > 1 {
                            month(today.year() - 1, i as u32 + 1);
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_relative_month_year_prefix_and_calendar_ranges() {
        let today = day(2026, 8, 28);
        let a = suggest_dates("last", today, 6).unwrap();
        assert_eq!(
            a.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            ["Last 7 days", "Last month", "Last year"]
        );
        assert_eq!((a[0].from, a[0].through), (day(2026, 8, 22), today));
        for text in [
            "august 2025",
            "aug 2025",
            "2025-08",
            "photos from august 2025",
            "  PHOTOS   from August 2025 ",
        ] {
            let a = suggest_dates(text, today, 6).unwrap();
            assert_eq!(a.len(), 1);
            assert_eq!(
                (a[0].from, a[0].through),
                (day(2025, 8, 1), day(2025, 8, 31))
            );
        }
        assert_eq!(
            suggest_dates("ju", today, 3)
                .unwrap()
                .iter()
                .map(|s| s.label.as_str())
                .collect::<Vec<_>>(),
            ["June 2026", "June 2025", "July 2026"]
        );
        assert_eq!(
            suggest_dates("feb 2024", today, 6).unwrap()[0].through,
            day(2024, 2, 29)
        );
        assert_eq!(
            suggest_dates("2025", today, 6).unwrap()[0].label,
            "Year 2025"
        );
        for text in ["", "  ", "cats on couch", "2025-19", "0000"] {
            assert!(suggest_dates(text, today, 6).unwrap().is_empty());
        }
        assert!(suggest_dates("today", today, 0).is_err());
        assert!(suggest_dates(&"a".repeat(257), today, 6).is_err());
        assert_eq!(
            suggest_dates("yesterday", day(1, 1, 1), 6).unwrap().len(),
            0
        );
    }
    #[test]
    fn utc_range_converts_each_midnight_handles_dst_and_includes_entire_last_day() {
        assert!(
            UtcDateRange::from_bounds(None, None, |_| Err("unused".into()))
                .unwrap()
                .is_none()
        );
        let date = day(2026, 1, 1);
        let lower = UtcDateRange::from_bounds(Some(date), None, |_| Ok(100))
            .unwrap()
            .unwrap();
        let upper = UtcDateRange::from_bounds(None, Some(date), |d| {
            assert_eq!(d, day(2026, 1, 2));
            Ok(200)
        })
        .unwrap()
        .unwrap();
        assert_eq!((lower.from_ms, lower.exclusive_end_ms), (100, i64::MAX));
        assert_eq!((upper.from_ms, upper.exclusive_end_ms), (i64::MIN, 200));
        for (date, start_offset, end_offset, hours) in [
            (day(2025, 3, 9), -5, -4, 23),
            (day(2025, 11, 2), -4, -5, 25),
        ] {
            let r = UtcDateRange::from_calendar(date, date, |d| {
                Ok(d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis()
                    - i64::from(if d == date { start_offset } else { end_offset }) * 3600000)
            })
            .unwrap();
            assert_eq!(r.exclusive_end_ms - r.from_ms, hours * 3600000);
            assert!(r.contains(r.from_ms));
            assert!(r.contains(r.exclusive_end_ms - 1));
            assert!(!r.contains(r.exclusive_end_ms));
        }
        assert!(UtcDateRange::from_calendar(day(2026, 2, 2), day(2026, 2, 1), |_| Ok(0)).is_err());
        assert!(
            UtcDateRange::from_calendar(day(9999, 12, 31), day(9999, 12, 31), |_| Ok(0)).is_err()
        );
        assert!(
            UtcDateRange::from_calendar(day(2026, 1, 1), day(2026, 1, 1), |_| Err(
                "timezone unavailable".into()
            ))
            .is_err()
        );
    }
}
