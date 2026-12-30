//! Visible metadata contracts. This core performs no I/O, native property access,
//! date/timezone parsing, pixel decoding or GUI work.
pub mod format;
pub mod target;
pub mod value;

pub const MISSING: &str = "—";
pub const MAX_TEXT_UNITS: usize = 65_536;
pub const MAX_KEYWORDS: usize = 256;

fn bounded(text: &str) -> bool {
    text.encode_utf16().take(MAX_TEXT_UNITS + 1).count() <= MAX_TEXT_UNITS
}
