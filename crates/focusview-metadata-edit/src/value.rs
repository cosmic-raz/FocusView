//! Exactly five writable properties. Oversized values are refused, never trimmed
//! down to an editable prefix. Native date parsing stays with the Windows leaf.
use crate::{MAX_KEYWORDS, MISSING, bounded};

/// An error makes the native field read-only. No lossy editable prefix is returned.
pub fn read_text(units: &[u16]) -> Result<String, String> {
    if units.len() > crate::MAX_TEXT_UNITS {
        return Err("This metadata value is too large to edit safely.".into());
    }
    if units.contains(&0) {
        return Err("This metadata value contains a NUL character and is read-only.".into());
    }
    String::from_utf16(units)
        .map_err(|_| "This metadata value contains invalid UTF-16 and is read-only.".into())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Property {
    Title,
    Keywords,
    CameraManufacturer,
    CameraModel,
    DateTaken,
}
impl TryFrom<&str> for Property {
    type Error = String;
    fn try_from(name: &str) -> Result<Self, String> {
        match name {
            "Title" => Ok(Self::Title),
            "Keywords" => Ok(Self::Keywords),
            "CameraManufacturer" => Ok(Self::CameraManufacturer),
            "CameraModel" => Ok(Self::CameraModel),
            "DateTaken" => Ok(Self::DateTaken),
            _ => Err("Unknown metadata property.".into()),
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Text(String),
    Keywords(Vec<String>),
    LocalDateInput(String),
}
pub fn normalize(property: Property, input: &str) -> Result<Option<Value>, String> {
    if !bounded(input) {
        return Err(
            "This metadata value is too large to edit safely; the file is unchanged.".into(),
        );
    }
    if input.contains('\0') {
        return Err("Metadata text cannot contain a NUL character.".into());
    }
    if property == Property::DateTaken {
        let value = input.trim();
        if value == MISSING {
            return Ok(None);
        }
        if value.is_empty() {
            return Err("Use a date and time such as 2026-08-27 18:45.".into());
        }
        return Ok(Some(Value::LocalDateInput(value.into())));
    }
    let value = if input == MISSING { "" } else { input.trim() };
    if property != Property::Keywords {
        return Ok(Some(Value::Text(value.into())));
    }
    let mut keywords = Vec::new();
    if !value.is_empty() {
        // Original RemoveEmptyEntries happens BEFORE trimming each tag.
        for tag in value.split(',').filter(|part| !part.is_empty()) {
            if keywords.len() == MAX_KEYWORDS {
                return Err("Too many keywords to edit safely; the file is unchanged.".into());
            }
            keywords.push(tag.trim().to_owned());
        }
    }
    Ok(Some(Value::Keywords(keywords)))
}

#[cfg(test)]
#[path = "value_tests.rs"]
mod tests;
