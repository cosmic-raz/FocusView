//! Settings document adapter. Filesystem transactions remain in focusview-storage.
use crate::preferences::{BODY_LIMIT, KEY, Preferences, SCHEMA};
use focusview_storage::{DocumentKind, DocumentSource, SaveRecord, VersionedFile};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::atomic::AtomicBool};
pub const FILE_LIMIT: usize = 4 * 1024 * 1024;
pub const APP_ID: &str = "FocusView Rust Developer";
pub type Values = BTreeMap<String, String>;
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
/// Same data field names as the previous public egui-winit WindowSettings format.
/// GUI commands and monitor validation live in preferences_window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    pub inner_position_pixels: Option<Point>,
    pub outer_position_pixels: Option<Point>,
    pub fullscreen: bool,
    pub maximized: bool,
    pub inner_size_points: Option<Point>,
}
#[derive(Clone, Debug)]
pub struct Loaded {
    pub preferences: Preferences,
    pub window: Option<Placement>,
    pub readonly: bool,
    pub diagnostic: Option<String>,
    pub source: DocumentSource,
}
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub window: Option<Placement>,
    pub merge_with_loaded: bool,
}
struct Header {
    schema: u32,
}
impl<'de> Deserialize<'de> for Header {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(field_identifier)]
        enum Field {
            #[serde(rename = "schema")]
            Schema,
            #[serde(other)]
            Other,
        }
        struct ReadHeader;
        impl<'de> serde::de::Visitor<'de> for ReadHeader {
            type Value = Header;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("viewer preference fields")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut fields: A,
            ) -> Result<Header, A::Error> {
                let mut schema = None;
                while let Some(field) = fields.next_key::<Field>()? {
                    match field {
                        Field::Schema => {
                            if schema.is_some() {
                                return Err(serde::de::Error::duplicate_field("schema"));
                            }
                            schema = Some(fields.next_value::<u32>()?);
                        }
                        Field::Other => {
                            fields.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Header {
                    schema: schema.unwrap_or(SCHEMA),
                })
            }
        }
        // No expected struct name: a future producer can spell its named RON
        // document differently without being mistaken for corrupt old data.
        deserializer.deserialize_any(ReadHeader)
    }
}
pub fn classify(bytes: &[u8]) -> DocumentKind {
    let Ok(values) = ron::de::from_bytes::<Values>(bytes) else {
        return DocumentKind::Invalid;
    };
    let Some(body) = values.get(KEY) else {
        return DocumentKind::Current;
    };
    if body.len() > BODY_LIMIT {
        return DocumentKind::Invalid;
    }
    let Ok(header) = ron::from_str::<Header>(body) else {
        return DocumentKind::Invalid;
    };
    if header.schema > SCHEMA {
        return DocumentKind::Future;
    }
    if header.schema == 0 || ron::from_str::<Preferences>(body).is_err() {
        return DocumentKind::Invalid;
    }
    if header.schema < SCHEMA {
        DocumentKind::Legacy
    } else {
        DocumentKind::Current
    }
}
pub struct Disk {
    file: VersionedFile,
    values: Values,
    loaded: Preferences,
}
impl Disk {
    pub fn writable(&self) -> bool {
        self.file.writable()
    }
    /// Exact normalized/merged preferences from the last successful commit.
    /// A failed commit leaves this value unchanged.
    pub fn committed(&self) -> &Preferences {
        &self.loaded
    }
    pub fn open(path: PathBuf) -> Result<(Self, Loaded), String> {
        let (file, record) = VersionedFile::open(path, FILE_LIMIT, classify)?;
        let values = record
            .bytes
            .as_deref()
            .map(ron::de::from_bytes::<Values>)
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let preferences = values
            .get(KEY)
            .and_then(|v| ron::from_str::<Preferences>(v).ok())
            .unwrap_or_default()
            .sanitize();
        let window = values
            .get("window")
            .and_then(|v| ron::from_str::<Placement>(v).ok());
        let loaded = Loaded {
            preferences: preferences.clone(),
            window,
            readonly: !file.writable(),
            diagnostic: record.diagnostic,
            source: record.source,
        };
        Ok((
            Self {
                file,
                values,
                loaded: preferences,
            },
            loaded,
        ))
    }
    pub fn save(&mut self, snapshot: Snapshot, cancel: &AtomicBool) -> Result<SaveRecord, String> {
        let preferences = if snapshot.merge_with_loaded {
            Preferences::merge_changes(
                &Preferences::default(),
                &snapshot.preferences,
                self.loaded.clone(),
            )
        } else {
            snapshot.preferences.sanitize()
        };
        let mut values = self.values.clone();
        let body = ron::to_string(&preferences).map_err(|e| e.to_string())?;
        if body.len() > BODY_LIMIT {
            return Err(
                "Viewer preferences exceed the 4 MiB budget; previous settings preserved.".into(),
            );
        }
        values.insert(KEY.into(), body);
        if let Some(window) = snapshot.window {
            values.insert(
                "window".into(),
                ron::to_string(&window).map_err(|e| e.to_string())?,
            );
        }
        let bytes = ron::to_string(&values).map_err(|e| e.to_string())?;
        let result = self.file.commit(bytes.as_bytes(), cancel)?;
        self.values = values;
        self.loaded = preferences;
        Ok(result)
    }
}
/// Resolve only Rust's existing namespace. Directory creation/read/write happens
/// on the worker, with no fallback to another application's profile.
pub fn path() -> Result<PathBuf, String> {
    if let Some(path) = crate::preferences::isolated_path().map_err(|e| e.to_string())? {
        return Ok(path);
    }
    #[cfg(windows)]
    let root = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .ok_or("Windows roaming app-data path is unavailable")?;
    #[cfg(not(windows))]
    let root = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")))
        .ok_or("Application data path is unavailable")?;
    if !root.is_absolute() {
        return Err("Application data path must be absolute".into());
    }
    #[cfg(windows)]
    let path = root.join(APP_ID).join("data/app.ron");
    #[cfg(not(windows))]
    let path = root.join("focusviewrustdeveloper/app.ron");
    Ok(path)
}

/// Fast startup-only read of the user's GPU power preference before the graphics
/// device is initialized. Falls back to `false` (Power Saver / Integrated GPU).
pub fn read_high_performance_gpu() -> bool {
    #[derive(Deserialize)]
    struct GpuPref {
        #[serde(default)]
        high_performance_gpu: bool,
    }
    let Ok(file_path) = path() else {
        return false;
    };
    let Ok(meta) = std::fs::metadata(&file_path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > FILE_LIMIT as u64 {
        return false;
    }
    let Ok(bytes) = std::fs::read(&file_path) else {
        return false;
    };
    let Ok(values) = ron::de::from_bytes::<Values>(&bytes) else {
        return false;
    };
    let Some(raw) = values.get(KEY) else {
        return false;
    };
    ron::from_str::<GpuPref>(raw).is_ok_and(|p| p.high_performance_gpu)
}

#[cfg(test)]
#[path = "preferences_tests.rs"]
mod tests;
