//! Explicit full image information. Call on an owned worker, never the GUI thread.
//! Catalog enrichment retains its independent truncated search-value contract.
pub(crate) mod source;
use super::{Result, check, native};
use focusview_metadata_edit::{
    format::{self, Numeric},
    value::read_text,
};
pub use source::Proof;
use std::{path::Path, sync::atomic::AtomicBool};
use windows::{
    Foundation::{IPropertyValue, PropertyType},
    core::{HSTRING, Interface},
};

pub const EXTENDED_KEYS: [&str; 7] = [
    "System.Image.HorizontalResolution",
    "System.Image.VerticalResolution",
    "System.Image.BitDepth",
    "System.Photo.ISOSpeed",
    "System.Photo.FocalLength",
    "System.Photo.FNumber",
    "System.Photo.ExposureTime",
];
/// Err means that field is read-only. No shortened value is returned for editing.
pub type Text = Result<String>;
#[derive(Debug)]
pub struct Info {
    pub source: Proof,
    pub width: u32,
    pub height: u32,
    pub created_ticks: i64,
    pub modified_ticks: i64,
    pub date_taken_ticks: i64,
    pub created_label: String,
    pub modified_label: String,
    pub date_taken_label: String,
    pub title: Text,
    pub keywords: Result<Vec<String>>,
    pub camera_manufacturer: Text,
    pub camera_model: Text,
    /// The seven keys above, formatted in the same order.
    pub technical: [String; 7],
    pub technical_diagnostic: Option<String>,
}

fn text(value: windows::core::Result<HSTRING>) -> Text {
    value
        .map_err(|e| e.to_string())
        .and_then(|value| read_text(&value))
}
enum Number {
    Scalar(Numeric<'static>),
    Text(String),
}
impl Number {
    fn value(&self) -> Numeric<'_> {
        match self {
            Self::Scalar(v) => *v,
            Self::Text(v) => Numeric::Text(v),
        }
    }
}
fn number(value: Option<IPropertyValue>) -> Number {
    let Some(value) = value else {
        return Number::Scalar(Numeric::Null);
    };
    let scalar = match value.Type().ok() {
        Some(PropertyType::Boolean) => value.GetBoolean().ok().map(Numeric::Bool),
        Some(PropertyType::UInt8) => value.GetUInt8().ok().map(|v| Numeric::Uint(u64::from(v))),
        Some(PropertyType::Int16) => value.GetInt16().ok().map(|v| Numeric::Int(i64::from(v))),
        Some(PropertyType::UInt16) => value.GetUInt16().ok().map(|v| Numeric::Uint(u64::from(v))),
        Some(PropertyType::Int32) => value.GetInt32().ok().map(|v| Numeric::Int(i64::from(v))),
        Some(PropertyType::UInt32) => value.GetUInt32().ok().map(|v| Numeric::Uint(u64::from(v))),
        Some(PropertyType::Int64) => value.GetInt64().ok().map(Numeric::Int),
        Some(PropertyType::UInt64) => value.GetUInt64().ok().map(Numeric::Uint),
        Some(PropertyType::Single) => value
            .GetSingle()
            .ok()
            .map(|v| Numeric::Double(f64::from(v))),
        Some(PropertyType::Double) => value.GetDouble().ok().map(Numeric::Double),
        Some(PropertyType::String) => {
            if let Ok(value) = value.GetString()
                && value.len() <= 1024
                && let Ok(value) = String::from_utf16(&value)
            {
                return Number::Text(value);
            }
            None
        }
        _ => None,
    };
    Number::Scalar(scalar.unwrap_or(Numeric::Null))
}

/// Full raw fields plus a captured source proof. decimal is supplied explicitly;
/// native locale/date handling and edit publication are separate operations.
pub fn read(path: &Path, cancel: &AtomicBool, decimal: &str) -> Result<Info> {
    check(cancel)?;
    let mut guard = source::Guard::open(path, cancel)?;
    let _apartment = native::Apartment::enter()?;
    let file = native::open(path, guard.proof().identity(), cancel)?;
    let properties = file.Properties().map_err(|e| e.to_string())?;
    let image = native::wait(
        properties
            .GetImagePropertiesAsync()
            .map_err(|e| e.to_string())?,
        cancel,
    )?;
    let basic = native::wait(
        file.GetBasicPropertiesAsync().map_err(|e| e.to_string())?,
        cancel,
    )?;
    let title = text(image.Title());
    let camera_manufacturer = text(image.CameraManufacturer());
    let camera_model = text(image.CameraModel());
    let keywords = (|| {
        let values = image.Keywords().map_err(|e| e.to_string())?;
        let count = values.Size().map_err(|e| e.to_string())?;
        if count as usize > focusview_metadata_edit::MAX_KEYWORDS {
            return Err("Too many keywords to edit safely.".into());
        }
        let mut result = Vec::with_capacity(count as usize);
        let mut units = 0usize;
        for index in 0..count {
            check(cancel)?;
            let value = values.GetAt(index).map_err(|e| e.to_string())?;
            units = units
                .checked_add(value.len())
                .ok_or("Keywords exceed the edit limit.")?;
            if units > focusview_metadata_edit::MAX_TEXT_UNITS {
                return Err("Keywords exceed the edit limit.".into());
            }
            result.push(read_text(&value)?);
        }
        Ok(result)
    })();
    let mut technical = std::array::from_fn(|_| focusview_metadata_edit::MISSING.into());
    let extended = (|| {
        let keys: windows_collections::IIterable<HSTRING> = EXTENDED_KEYS
            .iter()
            .map(|s| HSTRING::from(*s))
            .collect::<Vec<_>>()
            .into();
        let values = native::wait(
            properties
                .RetrievePropertiesAsync(&keys)
                .map_err(|e| e.to_string())?,
            cancel,
        )?;
        let raw = EXTENDED_KEYS.map(|key| {
            number(
                values
                    .Lookup(&HSTRING::from(key))
                    .ok()
                    .and_then(|v| v.cast::<IPropertyValue>().ok()),
            )
        });
        Ok::<_, String>([
            format::dpi(raw[0].value(), decimal),
            format::dpi(raw[1].value(), decimal),
            format::bit_depth(raw[2].value()),
            format::iso(raw[3].value()),
            format::focal_length(raw[4].value(), decimal),
            format::aperture(raw[5].value(), decimal),
            format::exposure_time(raw[6].value(), decimal),
        ])
    })();
    let technical_diagnostic = match extended {
        Ok(values) => {
            technical = values;
            None
        }
        Err(error) => Some(error),
    };
    check(cancel)?;
    let width = image.Width().map_err(|e| e.to_string())?;
    let height = image.Height().map_err(|e| e.to_string())?;
    let created_ticks = file.DateCreated().map_err(|e| e.to_string())?.UniversalTime;
    let modified_ticks = basic
        .DateModified()
        .map_err(|e| e.to_string())?
        .UniversalTime;
    let date_taken_ticks = image.DateTaken().map_err(|e| e.to_string())?.UniversalTime;
    let created_label = crate::locale::date_label(created_ticks);
    let modified_label = crate::locale::date_label(modified_ticks);
    let date_taken_label = crate::locale::date_label(date_taken_ticks);
    drop(image);
    drop(basic);
    drop(properties);
    drop(file);
    let source = guard.finish(cancel)?;
    Ok(Info {
        source,
        width,
        height,
        created_ticks,
        modified_ticks,
        date_taken_ticks,
        created_label,
        modified_label,
        date_taken_label,
        title,
        keywords,
        camera_manufacturer,
        camera_model,
        technical,
        technical_diagnostic,
    })
}

#[cfg(test)]
#[path = "info_tests.rs"]
mod tests;
