//! Explicit host transaction. Native staging/publication, raster facts and the
//! private catalog retain separate owners. Call only after the library service
//! and its watcher have joined; this operation retains the exclusive store lease.
use focusview_library::{Catalog, Limits, Store};
use focusview_metadata_windows::{
    info::{self, Info},
    recovery::{Journal, State},
    staged::{self, WriteValue},
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub struct Request {
    pub captured: std::sync::Arc<Info>,
    pub value: Value,
    pub catalog: PathBuf,
    pub recovery_directory: PathBuf,
}
pub enum Value {
    Native(WriteValue),
    LocalDateInput(String),
}
impl From<WriteValue> for Value {
    fn from(value: WriteValue) -> Self {
        Self::Native(value)
    }
}
#[derive(Debug)]
pub struct Outcome {
    pub path: PathBuf,
    pub published: bool,
    pub message: String,
    pub journal: Option<PathBuf>,
}
impl Outcome {
    fn failed(path: PathBuf, message: String, journal: Option<PathBuf>) -> Self {
        Self {
            path,
            published: false,
            message,
            journal,
        }
    }
}
/// A successful photo commit is retained even if late cancellation or catalog
/// acknowledgement fails. The durable journal/grant then remain for recovery.
pub fn save(request: Request, cancel: &AtomicBool) -> Outcome {
    let path = request.captured.source.path().to_path_buf();
    let mut journal_path = None;
    let operation = (|| {
        let value = match &request.value {
            Value::Native(value) => value.clone(),
            Value::LocalDateInput(input) => WriteValue::DateTaken(
                focusview_metadata_windows::local_date::parse(input, cancel)?,
            ),
        };
        // Opening is read-only apart from the private lease. A different active
        // instance or an invalid catalog refuses before any media is moved.
        let (mut store, mut catalog) = Store::open(request.catalog, Limits::default())?;
        std::fs::create_dir_all(&request.recovery_directory).map_err(|e| e.to_string())?;
        let before = info::read(&path, cancel, ".")?;
        if before.source != request.captured.source {
            return Err("The captured image changed; metadata was not saved.".into());
        }
        let catalog_path = indexed_path(&catalog, &before)?;
        let pixels = focusview_raster::metadata_integrity::capture(&path, cancel)?;
        if !before.source.still_matches(cancel)? {
            return Err(
                "The image changed during metadata verification; nothing was saved.".into(),
            );
        }
        let stage = staged::prepare(&before, &value, cancel)?;
        let after = stage.information();
        if before.technical_diagnostic.is_some()
            || after.technical_diagnostic.is_some()
            || before.technical != after.technical
        {
            return Err(format!(
                "Untargeted image information could not be verified. The original is unchanged; stage retained at {}.",
                stage.root().display()
            ));
        }
        let edited_pixels = focusview_raster::metadata_integrity::capture(stage.path(), cancel)?;
        if pixels != edited_pixels {
            return Err(format!(
                "Metadata staging changed image samples, profile or orientation. The original is unchanged; stage retained at {}.",
                stage.root().display()
            ));
        }
        let journal = Journal::prepare(&stage, &request.recovery_directory, cancel)?;
        journal_path = Some(journal.path().to_path_buf());
        if let Some(catalog_path) = &catalog_path {
            catalog = store.prepare_metadata_replacement(
                &catalog,
                catalog_path,
                before.source.identity(),
                stage.information().source.identity(),
                cancel,
            )?;
        }
        let result = journal.publish(&stage, cancel, |original, copy| {
            // The publisher rechecks these strong proofs under exclusive live
            // handles after this callback, closing the verification/move race.
            if original != &before.source
                || copy != &after.source
                || !original.still_matches(cancel)?
                || !copy.still_matches(cancel)?
            {
                return Err("Metadata source or stage changed after full verification.".into());
            }
            Ok(())
        });
        match result {
            Ok(published) => {
                // Live publication leases outlive acknowledgement. A late UI
                // cancel cannot leave known catalog bookkeeping half-complete.
                let ack = acknowledge(&mut store, &mut catalog, catalog_path.as_deref());
                drop(published);
                Ok(Outcome {
                    path: path.clone(),
                    published: true,
                    message: match ack {
                        Ok(()) => {
                            "Metadata saved. The original backup and recovery record were retained."
                                .into()
                        }
                        Err(e) => format!(
                            "Metadata saved; catalog recovery is required: {e}. The original backup and recovery record were retained."
                        ),
                    },
                    journal: journal_path.clone(),
                })
            }
            Err(error) => {
                let state = journal.inspect(&AtomicBool::new(false));
                match state {
                    Ok(State::OriginalIntact) => {
                        let ack = acknowledge(&mut store, &mut catalog, catalog_path.as_deref());
                        Err(match ack {
                            Ok(()) => error,
                            Err(e) => format!("{error} Catalog recovery is required: {e}"),
                        })
                    }
                    Ok(State::Published) => Ok(Outcome {
                        path: path.clone(),
                        published: true,
                        message: format!(
                            "Metadata is present at the source path; recovery review is required: {error}"
                        ),
                        journal: journal_path.clone(),
                    }),
                    _ => Err(format!(
                        "{error} Review the retained metadata recovery record before retrying."
                    )),
                }
            }
        }
    })();
    operation.unwrap_or_else(|error| Outcome::failed(path, error, journal_path))
}
/// Persisted catalog keys retain their existing representation. Resolve an
/// ephemeral viewer alias to the stored path, but never infer an external move
/// or weaken the captured full identity to authorize a replacement.
fn indexed_path(catalog: &Catalog, before: &Info) -> Result<Option<PathBuf>, String> {
    let mut matches = catalog.entries.iter().filter(|entry| {
        crate::live_folder::same_path(&entry.path, before.source.path())
            || entry
                .identity
                .is_some_and(|id| id.same_file_object(before.source.identity()))
    });
    let Some(entry) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some()
        || !crate::live_folder::same_path(&entry.path, before.source.path())
        || entry.identity != Some(before.source.identity())
    {
        return Err("Refresh the saved library item before editing its metadata.".into());
    }
    let metadata = std::fs::symlink_metadata(&entry.path).map_err(
        |_| "The saved library path is unavailable; refresh it before editing metadata.",
    )?;
    if focusview_file_identity::capture(&entry.path, &metadata) != Some(before.source.identity()) {
        return Err("The saved library path changed; refresh it before editing metadata.".into());
    }
    Ok(Some(entry.path.clone()))
}
fn acknowledge(
    store: &mut Store,
    catalog: &mut Catalog,
    path: Option<&Path>,
) -> Result<(), String> {
    if let Some(path) = path {
        *catalog = store.finish_metadata_replacement(catalog, path, &AtomicBool::new(false))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "metadata_transaction_tests.rs"]
mod tests;
