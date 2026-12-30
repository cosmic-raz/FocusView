//! Native metadata writes are confined to a new private copy. This module has
//! no source replacement API. Pixel/profile verification and durable publication
//! belong to the host transaction, after this stage has passed native readback.
use crate::{
    Result, check,
    info::{self, Info, Proof, source::Guard},
    native,
};
use focusview_metadata_edit::value::{Property, Value};
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{Foundation::DateTime, Win32::Foundation::E_HANDLE, core::HSTRING};
use windows_future::{AsyncStatus, IAsyncAction};
#[path = "staged_admission.rs"]
mod admission;
#[path = "staged_cleanup.rs"]
pub(crate) mod cleanup;
#[path = "staged_times.rs"]
mod times;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WriteValue {
    Title(String),
    Keywords(Vec<String>),
    CameraManufacturer(String),
    CameraModel(String),
    /// Exact Windows UTC ticks, not milliseconds or a floating point date.
    DateTaken(i64),
}
impl WriteValue {
    pub fn normalized(property: Property, input: &str) -> Result<Option<Self>> {
        let Some(value) = focusview_metadata_edit::value::normalize(property, input)? else {
            return Ok(None);
        };
        Ok(Some(match (property, value) {
            (Property::Title, Value::Text(value)) => Self::Title(value),
            (Property::Keywords, Value::Keywords(value)) => Self::Keywords(value),
            (Property::CameraManufacturer, Value::Text(value)) => Self::CameraManufacturer(value),
            (Property::CameraModel, Value::Text(value)) => Self::CameraModel(value),
            (Property::DateTaken, _) => {
                return Err("Date edits need a parsed local date and time.".into());
            }
            _ => return Err("Metadata property and value do not agree.".into()),
        }))
    }
    fn validate(&self) -> Result<()> {
        let valid = |value: &str| {
            !value.contains('\0')
                && value
                    .encode_utf16()
                    .take(focusview_metadata_edit::MAX_TEXT_UNITS + 1)
                    .count()
                    <= focusview_metadata_edit::MAX_TEXT_UNITS
        };
        let accepted = match self {
            Self::Title(v) | Self::CameraManufacturer(v) | Self::CameraModel(v) => valid(v),
            Self::Keywords(v) => {
                v.len() <= focusview_metadata_edit::MAX_KEYWORDS
                    && v.iter().all(|s| valid(s))
                    && v.iter().map(|s| s.encode_utf16().count()).sum::<usize>()
                        <= focusview_metadata_edit::MAX_TEXT_UNITS
            }
            Self::DateTaken(v) => {
                (-504_911_232_000_000_000..=2_650_467_743_999_999_999).contains(v)
            }
        };
        if accepted {
            Ok(())
        } else {
            Err("Metadata value exceeds the safe edit limits.".into())
        }
    }
}

/// An owned copy, never the captured original. Failed stages are retained with
/// their path in the error. Successful stages also require explicit host cleanup.
#[derive(Debug)]
pub struct StagedEdit {
    root: PathBuf,
    directory: cleanup::Directory,
    source: Proof,
    after: Info,
}
impl StagedEdit {
    pub(crate) fn hold_parent(&self) -> Result<std::fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let parent = self
            .source
            .path()
            .parent()
            .ok_or("Metadata source has no parent.")?;
        let held = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(parent)
            .map_err(|e| e.to_string())?;
        let meta = held.metadata().map_err(|e| e.to_string())?;
        if !meta.is_dir() || focusview_file_identity::is_file_reparse_or_link(&held, &meta) {
            return Err(
                "Metadata publication refuses a changed or linked parent directory.".into(),
            );
        }
        Ok(held)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn path(&self) -> &Path {
        self.after.source.path()
    }
    pub fn original(&self) -> &Proof {
        &self.source
    }
    pub fn information(&self) -> &Info {
        &self.after
    }
    /// Read-only capability check, not a reservation or publication. The future
    /// commit owner must revalidate these facts while retaining its guards.
    pub fn check_publication_layout(&self, cancel: &AtomicBool) -> Result<()> {
        admission::check_layout(&self.source, &self.after.source, cancel)
    }
    /// Dispose only this still-unpublished stage. Changed/foreign objects are
    /// retained. An error includes the retained root for explicit recovery.
    pub fn discard(self, cancel: &AtomicBool) -> Result<()> {
        self.directory
            .discard(
                &self.root,
                self.source
                    .path()
                    .parent()
                    .ok_or("Metadata source has no parent.")?,
                &self.after.source,
                cancel,
            )
            .map_err(|e| format!("{e} Metadata stage retained at {}.", self.root.display()))
    }
}

pub fn prepare(before: &Info, value: &WriteValue, cancel: &AtomicBool) -> Result<StagedEdit> {
    check(cancel)?;
    value.validate()?;
    // Never turn malformed or truncated native values into a writable prefix.
    before.title.as_ref().map_err(Clone::clone)?;
    before.keywords.as_ref().map_err(Clone::clone)?;
    before.camera_manufacturer.as_ref().map_err(Clone::clone)?;
    before.camera_model.as_ref().map_err(Clone::clone)?;
    let extension = before
        .source
        .path()
        .extension()
        .and_then(|v| v.to_str())
        .filter(|v| !v.is_empty() && v.len() <= 16 && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or("A bounded ordinary image extension is required for metadata staging.")?;
    let mut guard = Guard::open(before.source.path(), cancel)?;
    if guard.proof() != &before.source {
        return Err("The captured source changed; metadata was not staged.".into());
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    // Sibling staging keeps eventual no-replace moves on the source volume.
    // The reserved prefix is excluded by the viewer/library media policies.
    let root = before
        .source
        .path()
        .parent()
        .ok_or("Metadata source has no parent.")?
        .join(format!(
            ".focusview-metadata-stage-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir(&root).map_err(|e| format!("Cannot create a private metadata stage: {e}"))?;
    let path = root.join(format!("image.{extension}"));
    struct PrepareRollback {
        root: PathBuf,
        path: PathBuf,
        directory: Option<cleanup::Directory>,
    }
    impl Drop for PrepareRollback {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
            if let Some(dir) = self.directory.take() {
                let _ = dir.discard_empty(&self.root);
            }
            let _ = fs::remove_dir(&self.root);
        }
    }
    let mut rollback = PrepareRollback {
        root: root.clone(),
        path: path.clone(),
        directory: None,
    };
    rollback.directory = Some(
        cleanup::Directory::open(&root)
            .map_err(|e| format!("{e} No source write was performed."))?,
    );
    let operation = (|| {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        guard.copy_to(&mut output, cancel)?;
        drop(output);
        let initial = info::read(&path, cancel, ".")?;
        if initial.source.sha256() != before.source.sha256() {
            return Err("The metadata stage differs from the captured source.".into());
        }
        save(&initial.source, value, cancel)?;
        times::preserve_created(&path, before.source.created(), cancel)?;
        let after = info::read(&path, cancel, ".")?;
        verify(before, &after, value)?;
        admission::preserve_security(&before.source, &after.source, cancel)?;
        guard.finish(cancel)?;
        Ok(after)
    })();
    let after = operation.map_err(|e: String| format!("{e} No source write was performed."))?;
    let directory = rollback.directory.take().expect("opened stage directory");
    std::mem::forget(rollback);
    Ok(StagedEdit {
        root,
        directory,
        source: before.source.clone(),
        after,
    })
}

fn save(stage: &Proof, value: &WriteValue, cancel: &AtomicBool) -> Result<()> {
    let mut result = write(stage, value, cancel)?;
    // The PNG property handler can report an invalid handle after accepting
    // the save. Retry once on a fresh StorageFile if the failed operation
    // finished and the private copy still has the same identity and bytes.
    if matches!(&result, Err(error) if error.code() == E_HANDLE) && stage.still_matches(cancel)? {
        result = write(stage, value, cancel)?;
    }
    result.map_err(|e| format!("Windows cannot save this metadata value: {e}"))
}

fn write(
    stage: &Proof,
    value: &WriteValue,
    cancel: &AtomicBool,
) -> Result<windows::core::Result<()>> {
    check(cancel)?;
    let _apartment = native::Apartment::enter()?;
    let file = native::open(stage.path(), stage.identity(), cancel)?;
    let properties = file.Properties().map_err(|e| e.to_string())?;
    let image = native::wait(
        properties
            .GetImagePropertiesAsync()
            .map_err(|e| e.to_string())?,
        cancel,
    )?;
    let result = match value {
        WriteValue::Title(value) => image.SetTitle(&HSTRING::from(value)),
        WriteValue::CameraManufacturer(value) => image.SetCameraManufacturer(&HSTRING::from(value)),
        WriteValue::CameraModel(value) => image.SetCameraModel(&HSTRING::from(value)),
        WriteValue::DateTaken(ticks) => image.SetDateTaken(DateTime {
            UniversalTime: *ticks,
        }),
        WriteValue::Keywords(values) => (|| {
            let keywords = image.Keywords()?;
            keywords.Clear()?;
            for value in values {
                keywords.Append(&HSTRING::from(value))?;
            }
            Ok(())
        })(),
    };
    result.map_err(|e| format!("Windows cannot set this metadata value: {e}"))?;
    check(cancel)?;
    wait_action(
        image
            .SavePropertiesAsyncOverloadDefault()
            .map_err(|e| e.to_string())?,
        cancel,
    )
}

fn wait_action(operation: IAsyncAction, cancel: &AtomicBool) -> Result<windows::core::Result<()>> {
    let mut requested = false;
    // Cancellation requests are observed, but the operation must finish before
    // its owner can release or clean the stage. No detached OS write is allowed.
    while operation.Status().map_err(|e| e.to_string())? == AsyncStatus::Started {
        if !requested && cancel.load(Ordering::Acquire) {
            requested = true;
            let _ = operation.Cancel();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = operation.GetResults();
    let _ = operation.Close();
    check(cancel)?;
    Ok(result)
}

fn verify(before: &Info, after: &Info, value: &WriteValue) -> Result<()> {
    let expected_title = if let WriteValue::Title(value) = value {
        value
    } else {
        before.title.as_ref().map_err(Clone::clone)?
    };
    let expected_keywords = if let WriteValue::Keywords(value) = value {
        value
    } else {
        before.keywords.as_ref().map_err(Clone::clone)?
    };
    let expected_make = if let WriteValue::CameraManufacturer(value) = value {
        value
    } else {
        before.camera_manufacturer.as_ref().map_err(Clone::clone)?
    };
    let expected_model = if let WriteValue::CameraModel(value) = value {
        value
    } else {
        before.camera_model.as_ref().map_err(Clone::clone)?
    };
    let expected_date = if let WriteValue::DateTaken(value) = value {
        *value
    } else {
        before.date_taken_ticks
    };
    if after.title.as_ref() != Ok(expected_title)
        || after.keywords.as_ref() != Ok(expected_keywords)
        || after.camera_manufacturer.as_ref() != Ok(expected_make)
        || after.camera_model.as_ref() != Ok(expected_model)
        || after.date_taken_ticks != expected_date
        || (after.width, after.height) != (before.width, before.height)
    {
        return Err("Native metadata readback did not preserve the requested value and other editable fields.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "staged_tests.rs"]
mod tests;
