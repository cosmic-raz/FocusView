//! Read-only bounded JPEG/PNG/classic TIFF headers. Default metadata excludes GPS.
//! Only the separate explicit location API reads it. No pixel decoding, network,
//! OS shell property handlers, or assumed capture-date timezone.
pub mod location;
mod location_parser;
mod parser;
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Optional platform enrichment is injected by the host. Constructing a reader
/// performs no I/O; the catalog calls it only for an explicit metadata command.
/// Location remains a separate API and is absent from this result type.
pub trait PhotoReader: Send + Sync {
    fn read(&self, path: &Path, cancel: &AtomicBool) -> Result<PhotoMetadata, String>;
}
pub struct HeaderReader;
impl PhotoReader for HeaderReader {
    fn read(&self, path: &Path, cancel: &AtomicBool) -> Result<PhotoMetadata, String> {
        read_photo(path, cancel)
    }
}

pub const HEADER_BYTES: usize = 256 * 1024;
/// Separate explicit location result; default photo metadata never contains GPS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationMetadata {
    pub state: State,
    pub location: Option<location::Location>,
    pub note: String,
}
pub fn inspect_location(data: &[u8]) -> LocationMetadata {
    let data = &data[..data.len().min(HEADER_BYTES)];
    match location_parser::parse(data) {
        Ok(value) => LocationMetadata {
            state: State::Read,
            location: value,
            note: "Bounded GPS header read; ASCII area labels only; no network".into(),
        },
        Err(note) => LocationMetadata {
            state: if note == "Unsupported location container" {
                State::Unsupported
            } else {
                State::Invalid
            },
            location: None,
            note: note.into(),
        },
    }
}
/// Explicit entry point; no write, lookup or image decoding. The catalog host
/// must enforce its opt-in and source identity around this call.
pub fn read_location(path: &Path, cancel: &AtomicBool) -> Result<LocationMetadata, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Location read cancelled; catalog unchanged.".into());
    }
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let data = read_prefix(&mut file, cancel)?;
    let result = inspect_location(&data);
    if cancel.load(Ordering::Acquire) {
        return Err("Location read cancelled; catalog unchanged.".into());
    }
    Ok(result)
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    #[default]
    Unread,
    Read,
    Unsupported,
    Invalid,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureDate {
    pub local: String,
    pub offset_minutes: Option<i16>,
    pub utc_ms: Option<i64>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoMetadata {
    pub state: State,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: Option<u8>,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub description: String,
    pub captured: Option<CaptureDate>,
    pub note: String,
}
impl PhotoMetadata {
    pub fn search_text(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.make,
            self.model,
            self.lens,
            self.description,
            self.captured.as_ref().map_or("", |d| d.local.as_str())
        )
    }
    pub fn text_bytes(&self) -> usize {
        self.make.len()
            + self.model.len()
            + self.lens.len()
            + self.description.len()
            + self.note.len()
            + self.captured.as_ref().map_or(0, |d| d.local.len())
    }
    pub fn valid(&self) -> bool {
        [
            &self.make,
            &self.model,
            &self.lens,
            &self.description,
            &self.note,
        ]
        .iter()
        .all(|s| s.len() <= 256 && !s.chars().any(char::is_control))
            && self.width.is_none_or(|v| v > 0 && v <= 1_000_000)
            && self.height.is_none_or(|v| v > 0 && v <= 1_000_000)
            && self.orientation.is_none_or(|v| (1..=8).contains(&v))
            && self
                .captured
                .as_ref()
                .is_none_or(|d| capture(&d.local, d.offset_minutes).as_ref() == Some(d))
    }
}
pub fn read_photo(path: &Path, cancel: &AtomicBool) -> Result<PhotoMetadata, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    Ok(inspect(&read_prefix(&mut file, cancel)?))
}
fn read_prefix(file: &mut impl Read, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(4096);
    let mut block = [0u8; 4096];
    while data.len() < HEADER_BYTES {
        if cancel.load(Ordering::Acquire) {
            return Err("Metadata read cancelled; catalog unchanged.".into());
        }
        let remaining = (HEADER_BYTES - data.len()).min(block.len());
        let count = file
            .read(&mut block[..remaining])
            .map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        data.extend_from_slice(&block[..count]);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Metadata read cancelled; catalog unchanged.".into());
    }
    Ok(data)
}
/// Header facts do not certify container integrity or decoder availability.
pub fn inspect(data: &[u8]) -> PhotoMetadata {
    let data = &data[..data.len().min(HEADER_BYTES)];
    match parser::parse(data) {
        Ok(mut value) => {
            value.note = "Bounded header read; GPS excluded".into();
            value
        }
        Err(note) => PhotoMetadata {
            state: State::Invalid,
            note: note.into(),
            ..Default::default()
        },
    }
}
pub(crate) fn capture(text: &str, offset: Option<i16>) -> Option<CaptureDate> {
    let b = text.as_bytes();
    if b.len() != 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b' '
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let number = |a: usize, z: usize| -> Option<i64> {
        b[a..z].iter().try_fold(0i64, |n, c| {
            if c.is_ascii_digit() {
                Some(n * 10 + (c - b'0') as i64)
            } else {
                None
            }
        })
    };
    let (year, month, day, hour, minute, second) = (
        number(0, 4)?,
        number(5, 7)?,
        number(8, 10)?,
        number(11, 13)?,
        number(14, 16)?,
        number(17, 19)?,
    );
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1900..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days[month as usize - 1]
        || hour > 23
        || minute > 59
        || second > 59
        || offset.is_some_and(|v| !(-840..=840).contains(&v))
    {
        return None;
    }
    // Gregorian civil date to days since 1970; no host timezone or DST lookup.
    let y = year - i64::from(month <= 2);
    let era = y / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + day - 1;
    let seconds = (era * 146097 + doe - 719468) * 86400 + hour * 3600 + minute * 60 + second;
    Some(CaptureDate {
        local: text.into(),
        offset_minutes: offset,
        utc_ms: offset.map(|v| (seconds - i64::from(v) * 60) * 1000),
    })
}
