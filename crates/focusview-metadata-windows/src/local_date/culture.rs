//! Bounded read-only Windows date conventions; no user setting is changed.
use crate::Result;
use windows::{
    Win32::Globalization::*,
    core::{HSTRING, PCWSTR},
};
#[derive(Clone, Copy)]
pub(super) enum Order {
    Mdy,
    Dmy,
    Ymd,
}
pub(super) struct Culture {
    pub calendar: u32,
    pub order: Order,
    pub two_digit_max: u32,
    pub am: String,
    pub pm: String,
    pub months: Vec<(String, u32)>,
    pub weekdays: Vec<(String, u32)>,
}
pub(super) fn current_name() -> Result<String> {
    let mut name = [0u16; 85];
    let count = unsafe { GetUserDefaultLocaleName(&mut name) };
    if !(2..=85).contains(&count) {
        return Err("Windows date locale is unavailable.".into());
    }
    String::from_utf16(&name[..count as usize - 1])
        .map_err(|_| "Windows date locale is invalid.".into())
}
impl Culture {
    pub fn load(locale: &str, overrides: bool) -> Result<Self> {
        if locale.encode_utf16().count() > 85 || locale.contains('\0') {
            return Err("Invalid date locale.".into());
        }
        let name = HSTRING::from(locale);
        let pointer = PCWSTR(name.as_ptr());
        let flags = if overrides { 0 } else { LOCALE_NOUSEROVERRIDE };
        let text = |kind| -> Result<String> {
            let mut buffer = [0u16; 128];
            // SAFETY: owned terminated name and bounded writable UTF16 output.
            let count = unsafe { GetLocaleInfoEx(pointer, kind | flags, Some(&mut buffer)) };
            if !(1..=128).contains(&count) {
                return Err("Windows date conventions are unavailable.".into());
            }
            String::from_utf16(&buffer[..count as usize - 1])
                .map_err(|_| "Invalid native date convention.".into())
        };
        let mut calendar = 0u32;
        // SAFETY: DWORD-aligned buffer exposed as the required two WCHAR units
        // for LOCALE_RETURN_NUMBER. The native name remains alive.
        let output =
            unsafe { std::slice::from_raw_parts_mut((&mut calendar as *mut u32).cast::<u16>(), 2) };
        if unsafe {
            GetLocaleInfoEx(
                pointer,
                LOCALE_ICALENDARTYPE | LOCALE_RETURN_NUMBER | flags,
                Some(output),
            )
        } != 2
        {
            return Err("Windows date calendar is unavailable.".into());
        }
        let mut two_digit_max = 0u32;
        // SAFETY: explicit supported calendar/locale and writable DWORD result.
        if unsafe {
            GetCalendarInfoEx(
                pointer,
                calendar,
                PCWSTR::null(),
                CAL_ITWODIGITYEARMAX
                    | CAL_RETURN_NUMBER
                    | if overrides { 0 } else { CAL_NOUSEROVERRIDE },
                None,
                Some(&mut two_digit_max),
            )
        } == 0
        {
            return Err("Windows two-digit date year range is unavailable.".into());
        }
        let pattern = text(LOCALE_SSHORTDATE)?;
        let mut quoted = false;
        let mut fields = Vec::new();
        for ch in pattern.chars() {
            if ch == '\'' {
                quoted = !quoted;
                continue;
            }
            if !quoted && matches!(ch, 'M' | 'd' | 'y') && !fields.contains(&ch) {
                fields.push(ch);
            }
        }
        let order = match fields.as_slice() {
            ['M', 'd', 'y'] => Order::Mdy,
            ['d', 'M', 'y'] => Order::Dmy,
            ['y', 'M', 'd'] => Order::Ymd,
            _ => return Err("This native date order is unavailable.".into()),
        };
        let mut months = Vec::new();
        for index in 0..12 {
            for kind in [LOCALE_SMONTHNAME1, LOCALE_SABBREVMONTHNAME1] {
                let name = text(kind + index)?;
                if !name.is_empty() {
                    months.push((fold(&name), index + 1));
                }
            }
        }
        // DateTime parsing also recognizes invariant month names while keeping
        // the current calendar (the Thai original Aug27 case demonstrates it).
        for (index, (short, long)) in [
            ("Jan", "January"),
            ("Feb", "February"),
            ("Mar", "March"),
            ("Apr", "April"),
            ("May", "May"),
            ("Jun", "June"),
            ("Jul", "July"),
            ("Aug", "August"),
            ("Sep", "September"),
            ("Oct", "October"),
            ("Nov", "November"),
            ("Dec", "December"),
        ]
        .into_iter()
        .enumerate()
        {
            for name in [short, long] {
                months.push((fold(name), index as u32 + 1));
            }
        }
        let mut weekdays = Vec::new();
        for index in 0..7 {
            for kind in [LOCALE_SDAYNAME1, LOCALE_SABBREVDAYNAME1] {
                weekdays.push((fold(&text(kind + index)?), index));
            }
        }
        for (index, (short, long)) in [
            ("Mon", "Monday"),
            ("Tue", "Tuesday"),
            ("Wed", "Wednesday"),
            ("Thu", "Thursday"),
            ("Fri", "Friday"),
            ("Sat", "Saturday"),
            ("Sun", "Sunday"),
        ]
        .into_iter()
        .enumerate()
        {
            for name in [short, long] {
                weekdays.push((fold(name), index as u32));
            }
        }
        Ok(Self {
            calendar,
            order,
            two_digit_max,
            am: fold(&text(LOCALE_S1159)?),
            pm: fold(&text(LOCALE_S2359)?),
            months,
            weekdays,
        })
    }
    pub fn year(&self, text: &str) -> Option<i32> {
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let number = text.parse::<u32>().ok()?;
        let year = if text.len() <= 2 {
            let century = self.two_digit_max / 100;
            let last = self.two_digit_max % 100;
            (if number > last {
                century.checked_sub(1)?
            } else {
                century
            })
            .checked_mul(100)?
            .checked_add(number)?
        } else {
            number
        };
        i32::try_from(year).ok()
    }
    pub fn month(&self, text: &str) -> Option<u32> {
        let folded = fold(text);
        self.months
            .iter()
            .find(|(name, _)| *name == folded)
            .map(|(_, n)| *n)
    }
}
pub(super) fn fold(value: &str) -> String {
    value.trim().trim_end_matches('.').to_lowercase()
}
