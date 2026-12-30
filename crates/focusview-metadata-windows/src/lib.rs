//! Explicit property enrichment. Default construction starts no OS work.
//! These are exactly the pinned C# reader's five search keys; no GPS request.
use chrono::{Datelike, Utc};
use focusview_metadata::{CaptureDate, PhotoMetadata, PhotoReader, State};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub type Result<T> = std::result::Result<T, String>;
pub const SEARCH_KEYS: [&str; 5] = [
    "System.Title",
    "System.Keywords",
    "System.Photo.DateTaken",
    "System.Photo.CameraManufacturer",
    "System.Photo.CameraModel",
];
const MAX_OS_SOURCE: u64 = 512 * 1024 * 1024;
#[cfg(test)]
mod tests;
#[derive(Default)]
pub struct NativeMetadata;
#[derive(Default)]
struct Properties {
    title: String,
    keywords: Vec<String>,
    make: String,
    model: String,
    captured: Option<CaptureDate>,
}
fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err("Metadata cancelled; catalog unchanged.".into())
    } else {
        Ok(())
    }
}
fn text(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if out.len() + ch.len_utf8() > 256 {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}
fn date(ticks: i64) -> Option<CaptureDate> {
    // Catalog v4 stores whole seconds. Round toward the earlier second, including
    // pre-1970 dates, so the existing validated representation stays readable.
    let ms = ticks
        .checked_sub(116_444_736_000_000_000)?
        .div_euclid(10_000_000)
        .checked_mul(1_000)?;
    let value = chrono::DateTime::<Utc>::from_timestamp_millis(ms)?;
    (value.year() > 1900 && value.year() <= 9999).then(|| CaptureDate {
        local: value.format("%Y-%m-%d %H:%M:%S").to_string(),
        offset_minutes: Some(0),
        utc_ms: Some(ms),
    })
}
fn merge(mut base: PhotoMetadata, properties: Properties) -> PhotoMetadata {
    let extra = !properties.title.is_empty()
        || !properties.keywords.is_empty()
        || !properties.make.is_empty()
        || !properties.model.is_empty()
        || properties.captured.is_some();
    if !properties.make.is_empty() {
        base.make = text(&properties.make)
    }
    if !properties.model.is_empty() {
        base.model = text(&properties.model)
    }
    if base.captured.is_none() && properties.captured.is_some() {
        base.captured = properties.captured
    }
    let mut words = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for value in std::iter::once(base.description.as_str())
        .chain(std::iter::once(properties.title.as_str()))
        .chain(properties.keywords.iter().take(32).map(String::as_str))
    {
        let value = text(value);
        if !value.is_empty() && seen.insert(value.to_lowercase()) {
            words.push(value)
        }
    }
    base.description = text(&words.join(" "));
    if extra {
        base.state = State::Read;
    }
    base.note="Windows search properties; OS UTC capture date; bounded header details retained; GPS not requested".into();
    base
}
impl PhotoReader for NativeMetadata {
    fn read(&self, path: &Path, cancel: &AtomicBool) -> Result<PhotoMetadata> {
        check(cancel)?;
        let before = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !before.is_file() || before.file_type().is_symlink() {
            return Err("Metadata source is not an ordinary file.".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if before.file_attributes() & 4 != 0
                || focusview_file_identity::is_reparse_or_link(path, &before)
            {
                return Err("Windows metadata refuses reparse/system sources.".into());
            }
        }
        let base = focusview_metadata::read_photo(path, cancel)?;
        #[cfg(windows)]
        {
            if before.len() > MAX_OS_SOURCE {
                let mut base = base;
                base.note = "Windows property source exceeds512MiB; bounded headers only.".into();
                return Ok(base);
            }
            let Some(identity) = focusview_file_identity::capture(path, &before) else {
                let mut base = base;
                base.note = "Windows property identity unavailable; bounded headers only.".into();
                return Ok(base);
            };
            let properties = native::read(path, identity, cancel)?;
            check(cancel)?;
            let after = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if !after.is_file()
                || after.len() != before.len()
                || after.modified().ok() != before.modified().ok()
                || focusview_file_identity::capture(path, &after) != Some(identity)
            {
                return Err(
                    "Source changed during Windows metadata read; catalog unchanged.".into(),
                );
            }
            let result = merge(base, properties);
            if !result.valid() {
                return Err("Windows metadata exceeds the catalog contract.".into());
            }
            Ok(result)
        }
        #[cfg(not(windows))]
        {
            let _ = MAX_OS_SOURCE;
            Ok(base)
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        ffi::OsString,
        marker::PhantomData,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
        time::Duration,
    };
    use windows::{
        Foundation::{IPropertyValue, PropertyType},
        Storage::StorageFile,
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::{HSTRING, Interface, RuntimeType},
    };
    use windows_future::{AsyncStatus, IAsyncOperation};
    pub(super) struct Apartment(PhantomData<*mut ()>);
    impl Apartment {
        pub(super) fn enter() -> Result<Self> {
            // SAFETY: explicit worker-only !Send guard balances successful init.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
                .map_err(|e| format!("Windows metadata initialization failed: {e}"))?;
            Ok(Self(PhantomData))
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    pub(super) fn wait<T: RuntimeType + Interface>(
        op: IAsyncOperation<T>,
        cancel: &AtomicBool,
    ) -> Result<T> {
        let mut requested = false;
        while op.Status().map_err(|e| e.to_string())? == AsyncStatus::Started {
            if !requested && cancel.load(Ordering::Acquire) {
                requested = true;
                let _ = op.Cancel();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let result = op.GetResults();
        let _ = op.Close();
        check(cancel)?;
        result.map_err(|e| {
            format!("Windows search properties unavailable; existing catalog preserved: {e}")
        })
    }
    fn scalar(value: Option<IPropertyValue>) -> String {
        value
            .and_then(|v| v.GetString().ok())
            .filter(|s| s.len() <= 4096)
            .map(|s| text(&s.to_string_lossy()))
            .unwrap_or_default()
    }
    pub(super) fn open(
        path: &Path,
        expected: focusview_file_identity::FileIdentity,
        cancel: &AtomicBool,
    ) -> Result<StorageFile> {
        let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
        if raw.len() > 32767 || raw.contains(&0) {
            return Err("Windows metadata path exceeds limits.".into());
        }
        let extended_unc: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
        let extended: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        let normalized = if raw.starts_with(&extended_unc) {
            let mut p: Vec<u16> = "\\\\".encode_utf16().collect();
            p.extend(&raw[extended_unc.len()..]);
            p
        } else if raw.starts_with(&extended) {
            raw[extended.len()..].to_vec()
        } else {
            raw
        };
        let file = wait(
            StorageFile::GetFileFromPathAsync(&HSTRING::from_wide(&normalized))
                .map_err(|e| e.to_string())?,
            cancel,
        )?;
        let actual = PathBuf::from(OsString::from_wide(
            &file.Path().map_err(|e| e.to_string())?,
        ));
        let actual_meta = std::fs::symlink_metadata(&actual).map_err(|e| e.to_string())?;
        if focusview_file_identity::capture(&actual, &actual_meta) != Some(expected) {
            return Err("Windows property source differs from admitted file.".into());
        }
        Ok(file)
    }
    pub(super) fn read(
        path: &Path,
        expected: focusview_file_identity::FileIdentity,
        cancel: &AtomicBool,
    ) -> Result<Properties> {
        check(cancel)?;
        let _apartment = Apartment::enter()?;
        let file = open(path, expected, cancel)?;
        let keys: windows_collections::IIterable<HSTRING> = SEARCH_KEYS
            .iter()
            .map(|s| HSTRING::from(*s))
            .collect::<Vec<_>>()
            .into();
        let values = wait(
            file.Properties()
                .map_err(|e| e.to_string())?
                .RetrievePropertiesAsync(&keys)
                .map_err(|e| e.to_string())?,
            cancel,
        )?;
        let get = |key: &str| {
            values
                .Lookup(&HSTRING::from(key))
                .ok()
                .and_then(|v| v.cast::<IPropertyValue>().ok())
        };
        let mut keywords = Vec::new();
        if let Some(value) = get(SEARCH_KEYS[1]) {
            if value.Type().ok() == Some(PropertyType::StringArray) {
                let mut array = windows::core::Array::<HSTRING>::new();
                if value.GetStringArray(&mut array).is_ok() {
                    for value in array.iter().take(32) {
                        if value.len() <= 4096 {
                            let s = text(&value.to_string_lossy());
                            if !s.is_empty() {
                                keywords.push(s)
                            }
                        }
                    }
                }
            } else {
                let s = scalar(Some(value));
                if !s.is_empty() {
                    keywords.push(s)
                }
            }
        }
        let captured = get(SEARCH_KEYS[2])
            .and_then(|v| v.GetDateTime().ok())
            .and_then(|d| date(d.UniversalTime));
        check(cancel)?;
        Ok(Properties {
            title: scalar(get(SEARCH_KEYS[0])),
            keywords,
            make: scalar(get(SEARCH_KEYS[3])),
            model: scalar(get(SEARCH_KEYS[4])),
            captured,
        })
    }
}

#[cfg(windows)]
pub mod info;

#[cfg(windows)]
pub mod local_date;
#[cfg(windows)]
pub mod locale;

#[cfg(windows)]
pub mod staged;

#[cfg(windows)]
pub mod recovery;
