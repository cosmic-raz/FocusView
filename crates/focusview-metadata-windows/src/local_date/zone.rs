//! Local timezone projection. Read-only Windows standard-bias fallback handles
//! skipped wall times; ambiguity uses standard time for the captured Dhaka cases.
use crate::Result;
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDateTime, Offset, TimeZone, Utc};
pub(super) trait Zone {
    fn project_utc(&self, date: DateTime<Utc>) -> Result<NaiveDateTime>;
    fn offset(&self, date: NaiveDateTime) -> Result<i32>;
}
pub(super) struct Local;
impl Zone for Local {
    fn project_utc(&self, date: DateTime<Utc>) -> Result<NaiveDateTime> {
        if date.year() < 1601 {
            date.naive_utc()
                .checked_add_signed(Duration::seconds(i64::from(standard_offset(date.year())?)))
                .ok_or_else(|| "Local date is out of range.".into())
        } else {
            Ok(date.with_timezone(&chrono::Local).naive_local())
        }
    }
    fn offset(&self, date: NaiveDateTime) -> Result<i32> {
        if date.year() < 1601 {
            return standard_offset(date.year());
        }
        match chrono::Local.from_local_datetime(&date) {
            LocalResult::Single(value) => Ok(value.offset().fix().local_minus_utc()),
            LocalResult::Ambiguous(_, _) | LocalResult::None => standard_offset(date.year()),
        }
    }
}
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}
#[repr(C)]
#[derive(Default)]
struct Information {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SystemTime,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SystemTime,
    daylight_bias: i32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTimeZoneInformationForYear(
        year: u16,
        dynamic: *const std::ffi::c_void,
        information: *mut Information,
    ) -> i32;
    fn GetTimeZoneInformation(information: *mut Information) -> u32;
}
fn standard_offset(year: i32) -> Result<i32> {
    let mut info = Information::default();
    // SAFETY: exact SDK TIME_ZONE_INFORMATION layout and writable output; null
    // dynamic pointer requests the local zone. No system timezone is changed.
    let found = (1601..=9999).contains(&year)
        && unsafe { GetTimeZoneInformationForYear(year as u16, std::ptr::null(), &mut info) } != 0;
    if !found && unsafe { GetTimeZoneInformation(&mut info) } == u32::MAX {
        return Err("Windows local timezone is unavailable.".into());
    }
    info.bias
        .checked_add(info.standard_bias)
        .and_then(|v| v.checked_mul(-60))
        .filter(|v| v.unsigned_abs() <= 14 * 3600)
        .ok_or_else(|| "Windows timezone offset is out of range.".into())
}
#[cfg(test)]
pub(super) struct Fixed(pub i32);
#[cfg(test)]
impl Zone for Fixed {
    fn project_utc(&self, date: DateTime<Utc>) -> Result<NaiveDateTime> {
        date.naive_utc()
            .checked_add_signed(Duration::seconds(i64::from(self.0)))
            .ok_or_else(|| "Date is out of range.".into())
    }
    fn offset(&self, _: NaiveDateTime) -> Result<i32> {
        Ok(self.0)
    }
}
