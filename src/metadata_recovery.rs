//! Explicit bounded restart review; native recovery and the catalog remain
//! separate owners. Call only on the joined worker after library lease transfer.
use focusview_metadata_windows::recovery::{Journal, State};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub enum Command {
    Review,
    Resolve { journal: PathBuf, finish: bool },
}
pub struct Request {
    pub catalog: PathBuf,
    pub command: Command,
}
pub struct Row {
    pub journal: PathBuf,
    pub image: Option<PathBuf>,
    pub state: Result<State, String>,
}
#[derive(Default)]
pub struct Report {
    pub rows: Vec<Row>,
    pub changed: Vec<PathBuf>,
    pub message: String,
}
fn directory(catalog: &std::path::Path) -> Result<PathBuf, String> {
    Ok(catalog
        .parent()
        .ok_or("Metadata recovery directory is unavailable.")?
        .join("metadata-recovery"))
}
fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Metadata recovery cancelled; retained files remain available for review.".into())
    } else {
        Ok(())
    }
}
fn review(directory: &std::path::Path, cancel: &AtomicBool) -> Result<Vec<Row>, String> {
    check(cancel)?;
    let metadata = match fs::symlink_metadata(directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other.map_err(|e| e.to_string())?,
    };
    if !directory.is_absolute()
        || !metadata.is_dir()
        || metadata.file_attributes() & 4 != 0
        || focusview_file_identity::is_reparse_or_link(directory, &metadata)
    {
        return Err("Metadata recovery needs an ordinary private directory.".into());
    }
    let mut paths = Vec::new();
    for (index, entry) in fs::read_dir(directory)
        .map_err(|e| e.to_string())?
        .enumerate()
    {
        check(cancel)?;
        if index >= 128 {
            return Err(
                "More than128 recovery-directory entries; retained files need individual review."
                    .into(),
            );
        }
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|s| s == "ron") {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|path| match Journal::open(&path, cancel) {
            Ok(journal) => Row {
                image: Some(journal.original_path().to_owned()),
                state: journal.inspect(cancel),
                journal: path,
            },
            Err(error) => Row {
                journal: path,
                image: None,
                state: Err(error),
            },
        })
        .collect())
}
fn resolve(
    request: &Request,
    path: &std::path::Path,
    finish: bool,
    cancel: &AtomicBool,
    changed: &mut Vec<PathBuf>,
) -> Result<String, String> {
    check(cancel)?;
    if path.parent() != Some(directory(&request.catalog)?.as_path()) {
        return Err("The selected recovery record is outside this profile.".into());
    }
    let (mut store, catalog) = focusview_library::Store::open(
        request.catalog.clone(),
        focusview_library::Limits::default(),
    )?;
    let journal = Journal::open(path, cancel)?;
    let state = journal.inspect(cancel)?;
    if let State::NeedsAttention(error) = state {
        return Err(error);
    }
    if state == State::RestoreAvailable {
        let result = journal.restore_original(cancel);
        // A completed restore remains committed across a late cancellation or
        // verification error; preserve its visible effect and finish bookkeeping.
        if journal.inspect(&AtomicBool::new(false))? == State::OriginalIntact {
            changed.push(journal.original_path().to_owned());
        }
        result?;
    }
    let grants = catalog
        .metadata_replacements
        .iter()
        .filter(|grant| crate::live_folder::same_path(grant.path(), journal.original_path()))
        .map(|grant| grant.path().to_owned())
        .collect::<Vec<_>>();
    if grants.len() > 1 {
        return Err("Ambiguous catalog recovery; all recovery files were retained.".into());
    }
    if let Some(path) = grants.first() {
        store.finish_metadata_replacement(&catalog, path, &AtomicBool::new(false))?;
    } else {
        // A catalog entry without a pending authorization must already identify
        // the current photo. Never erase its only recovery copy on a stale ID.
        let info = focusview_metadata_windows::info::read(
            journal.original_path(),
            &AtomicBool::new(false),
            ".",
        )?;
        let matching = catalog
            .entries
            .iter()
            .filter(|entry| {
                crate::live_folder::same_path(&entry.path, journal.original_path())
                    || entry
                        .identity
                        .is_some_and(|id| id.same_file_object(info.source.identity()))
            })
            .collect::<Vec<_>>();
        if matching.len() > 1 {
            return Err("Ambiguous saved library item; recovery files were retained.".into());
        }
        for entry in matching {
            if !crate::live_folder::same_path(&entry.path, journal.original_path())
                || entry.identity != Some(info.source.identity())
            {
                return Err(
                    "Refresh or recover the saved library entry before finishing this record."
                        .into(),
                );
            }
        }
    }
    // Keep the exclusive catalog lease until native finalization has completed.
    if finish {
        journal.finish(cancel)?;
        Ok("Recovery finished. The current image was kept; its verified recovery copy and record were removed.".into())
    } else {
        Ok("Recovery checked. The current image is present and catalog recovery is complete. The recovery copy and record were kept.".into())
    }
}
pub fn run(request: Request, cancel: &AtomicBool) -> Report {
    let mut report = Report::default();
    report.message = match &request.command {
        Command::Review => "Recovery review loaded. No images were changed.".into(),
        Command::Resolve { journal, finish } => {
            resolve(&request, journal, *finish, cancel, &mut report.changed)
                .unwrap_or_else(|error| format!("Recovery needs review: {error}"))
        }
    };
    match directory(&request.catalog).and_then(|directory| review(&directory, cancel)) {
        Ok(rows) => report.rows = rows,
        Err(error) => report.message.push_str(&format!(" {error}")),
    }
    report
}
