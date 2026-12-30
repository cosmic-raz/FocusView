//! Invert the bounded Windows NLS Um Al Qura date projection. The original
//! .NET table and system ICU differ on historical dates; NLS matches the actual
//! original oracle. No calendar data, implementation or foreign code is copied.
use crate::Result;
use chrono::{Datelike, Duration, NaiveDate};
use windows::{
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{
            ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, LOCALE_ICALENDARTYPE,
            LOCALE_RETURN_NUMBER,
        },
    },
    core::{HSTRING, PCWSTR},
};
fn fields(date: NaiveDate) -> Result<(i32, u32, u32)> {
    let locale = HSTRING::from("ar-SA");
    let format = HSTRING::from("yyyy/MM/dd");
    let native = SYSTEMTIME {
        wYear: date.year() as u16,
        wMonth: date.month() as u16,
        wDay: date.day() as u16,
        ..Default::default()
    };
    let mut out = [0u16; 16];
    // SAFETY: fixed locale/format, valid Gregorian SYSTEMTIME and bounded UTF16
    // output. Flags must be0 with a custom format; calendar is reserved/null.
    let count = unsafe {
        GetDateFormatEx(
            &locale,
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(&native),
            &format,
            Some(&mut out),
            PCWSTR::null(),
        )
    };
    if !(2..=16).contains(&count) {
        return Err("The system Um Al Qura date projection is unavailable.".into());
    }
    let text = String::from_utf16(&out[..count as usize - 1])
        .map_err(|_| "Invalid native calendar date.")?;
    let values = text
        .split('/')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "Invalid numeric native calendar date.")?;
    if values.len() != 3 {
        return Err("Invalid native calendar fields.".into());
    }
    Ok((values[0] as i32, values[1], values[2]))
}
pub(super) fn umalqura(year: i32, month: u32, day: u32) -> Result<Option<NaiveDate>> {
    if !(1318..=1500).contains(&year) || !(1..=12).contains(&month) || !(1..=30).contains(&day) {
        return Ok(None);
    }
    let locale = HSTRING::from("ar-SA");
    let mut calendar = 0u32;
    // SAFETY: DWORD-aligned storage exposed as the documented two WCHAR units.
    let buffer =
        unsafe { std::slice::from_raw_parts_mut((&mut calendar as *mut u32).cast::<u16>(), 2) };
    if unsafe {
        GetLocaleInfoEx(
            &locale,
            LOCALE_ICALENDARTYPE | LOCALE_RETURN_NUMBER,
            Some(buffer),
        )
    } != 2
        || calendar != 23
    {
        return Err(
            "The system Um Al Qura calendar is unavailable; no other calendar was substituted."
                .into(),
        );
    }
    // Documented .NET supported domain; no unbounded scan. The monotonic native
    // year/month/day projection needs at most17 comparisons over these65k days.
    let first = NaiveDate::from_ymd_opt(1900, 4, 30).expect("constant date");
    let last = NaiveDate::from_ymd_opt(2077, 11, 16).expect("constant date");
    let span = (last - first).num_days();
    let target = (year, month, day);
    let (mut low, mut high) = (0, span + 1);
    for _ in 0..18 {
        if low == high {
            break;
        }
        let mid = low + (high - low) / 2;
        if fields(first + Duration::days(mid))? < target {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    if low != high {
        return Err("Native calendar search exceeded its budget.".into());
    }
    if low > span {
        return Ok(None);
    }
    let date = first + Duration::days(low);
    Ok((fields(date)? == target).then_some(date))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn every_supported_native_umalqura_day_matches_the_original_calendar_digest() {
        // Independently generated using .NET8 UmAlQuraCalendar, the calendar
        // used by the pinned original. All64850 supported Gregorian days,
        // ASCII yyyy/MM/dd plus LF; no original table/code is incorporated.
        let first = NaiveDate::from_ymd_opt(1900, 4, 30).unwrap();
        let last = NaiveDate::from_ymd_opt(2077, 11, 16).unwrap();
        let mut digest = Sha256::new();
        let mut previous = None;
        let mut days = 0;
        for index in 0..=(last - first).num_days() {
            let projected = fields(first + Duration::days(index)).unwrap();
            assert!(previous.is_none_or(|prior| prior < projected));
            digest.update(format!(
                "{:04}/{:02}/{:02}\n",
                projected.0, projected.1, projected.2
            ));
            previous = Some(projected);
            days += 1;
        }
        assert_eq!(days, 64850);
        assert_eq!(
            format!("{:X}", digest.finalize()),
            "CDFE6028F683CC9DCD550FD0CB849CA247CA0CAEEA532BE5D7BADF8ACB946896"
        );
        assert_eq!(umalqura(1318, 1, 1).unwrap(), Some(first));
        assert_eq!(umalqura(1500, 12, 30).unwrap(), Some(last));
        assert_eq!(umalqura(1317, 12, 30).unwrap(), None);
        assert_eq!(umalqura(1501, 1, 1).unwrap(), None);
    }
}
