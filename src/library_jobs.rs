//! Explicit sequential library file/import/copy jobs. UI captures owned paths;
//! existing file publication, raster and editor encoding retain their owners.
use crate::{
    edit_model::{Geometry, Recipe},
    edit_worker::{EditSource, ExportFormat, ExportOptions},
    file_actions::{self, Effect, Operation},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
const MAX_ITEMS: usize = 250_000;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub path: PathBuf,
    bytes: u64,
    modified_ms: u64,
    modified_ns: u32,
    identity: Option<focusview_file_identity::FileIdentity>,
}
impl Captured {
    pub fn from_entry(entry: &focusview_library::Entry) -> Self {
        Self {
            path: entry.path.clone(),
            bytes: entry.bytes,
            modified_ms: entry.modified_ms,
            modified_ns: entry.modified_subsec_ns,
            identity: entry.identity,
        }
    }
    /// Worker-side admission; UI selections use from_entry without filesystem I/O.
    pub(crate) fn capture(path: PathBuf) -> Result<Self, String> {
        ordinary(&path, false)?;
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let (modified_ms, modified_ns) = stamp(&metadata);
        Ok(Self {
            identity: focusview_file_identity::capture(&path, &metadata),
            path,
            bytes: metadata.len(),
            modified_ms,
            modified_ns,
        })
    }
    pub(crate) fn verify(&self, destructive: bool) -> Result<(), String> {
        ordinary(&self.path, false)?;
        let metadata = fs::symlink_metadata(&self.path).map_err(|e| e.to_string())?;
        if metadata.len() != self.bytes
            || stamp(&metadata) != (self.modified_ms, self.modified_ns)
            || self.identity.is_some_and(|id| {
                focusview_file_identity::capture(&self.path, &metadata) != Some(id)
            })
        {
            return Err("A captured library source changed. Refresh and select it again.".into());
        }
        #[cfg(windows)]
        if destructive && self.identity.is_none() {
            return Err("Refresh the selected library item to capture its file identity before moving or recycling it.".into());
        }
        #[cfg(not(windows))]
        let _ = destructive;
        Ok(())
    }
}
fn stamp(metadata: &fs::Metadata) -> (u64, u32) {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or((0, 0), |d| {
            (d.as_millis().min(u64::MAX as u128) as u64, d.subsec_nanos())
        })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
    Recycle,
    Rotate,
    Resize1920,
    Convert(ExportFormat),
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "COPY SELECTED FILES",
            Self::Move => "MOVE SELECTED FILES",
            Self::Recycle => "RECYCLE SELECTED FILES",
            Self::Rotate => "ROTATE COPIES CLOCKWISE",
            Self::Resize1920 => "RESIZE COPIES TO 1920",
            Self::Convert(_) => "CONVERT COPIES",
        }
    }
    fn copies(self) -> bool {
        matches!(self, Self::Rotate | Self::Resize1920 | Self::Convert(_))
    }
}
pub enum Request {
    Selected {
        paths: Vec<Captured>,
        kind: Kind,
        destination: Option<PathBuf>,
    },
    Import {
        source: PathBuf,
        destination: PathBuf,
    },
}
#[derive(Default)]
pub struct Progress {
    pub inspected: AtomicUsize,
    pub total: AtomicUsize,
}
#[derive(Default)]
pub struct Report {
    pub sources: Option<focusview_external_windows::synced_sources::Discovery>,
    pub completed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub effect: Effect,
}
pub fn policy() -> focusview_library::MediaPolicy {
    focusview_library::MediaPolicy {
        extensions: crate::m5_formats::MEDIA_EXTENSIONS
            .iter()
            .map(|s| (*s).into())
            .collect(),
        video: crate::m5_formats::VIDEO
            .iter()
            .map(|s| (*s).into())
            .collect(),
        audio: crate::m5_formats::AUDIO
            .iter()
            .map(|s| (*s).into())
            .collect(),
    }
}
fn ordinary(path: &Path, directory: bool) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Choose an absolute local path.".into());
    }
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.is_dir() != directory || (!directory && !metadata.is_file()) {
        return Err("The selected path is not an ordinary file/folder.".into());
    }
    if focusview_file_identity::is_reparse_or_link(path, &metadata) {
        return Err("Links and system paths are excluded from library jobs.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 4 != 0 {
            return Err("Links and system paths are excluded from library jobs.".into());
        }
    }
    Ok(())
}
fn within(path: &Path, root: &Path) -> bool {
    let path = crate::live_folder::path_key(path);
    let root = crate::live_folder::path_key(root);
    path == root
        || path.strip_prefix(root.as_slice()).is_some_and(|tail| {
            tail.first() == Some(&u16::from(if cfg!(windows) { b'\\' } else { b'/' }))
        })
}
fn import_paths(
    source: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>, String> {
    ordinary(source, true)?;
    ordinary(destination, true)?;
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let destination = destination.canonicalize().map_err(|e| e.to_string())?;
    let mut stack = vec![(source, 0usize)];
    let mut paths = Vec::new();
    let mut visited = 0usize;
    let policy = policy();
    while let Some((directory, depth)) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            return Err("Import cancelled before copying.".into());
        }
        if within(&directory, &destination) {
            continue;
        }
        if depth > 64 {
            return Err("Import exceeds the64-folder depth budget; nothing was copied.".into());
        }
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries {
            if cancel.load(Ordering::Acquire) {
                return Err("Import cancelled before copying.".into());
            }
            visited += 1;
            if visited > 1_000_000 {
                return Err(
                    "Import exceeds the directory-entry budget; nothing was copied.".into(),
                );
            }
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            if ordinary(&path, true).is_ok() {
                stack.push((path, depth + 1));
            } else if ordinary(&path, false).is_ok() && policy.classify(&path).is_some() {
                if paths.len() == MAX_ITEMS {
                    return Err("Import exceeds the250,000-file budget; nothing was copied.".into());
                }
                paths.push(path);
            }
        }
    }
    Ok(paths)
}
fn unique(
    directory: &Path,
    source: &Path,
    suffix: &str,
    extension: &std::ffi::OsStr,
) -> Result<PathBuf, String> {
    let stem = source.file_stem().ok_or("Source filename missing")?;
    for index in 1..=10000 {
        let mut name = stem.to_os_string();
        name.push(suffix);
        if index > 1 {
            name.push(format!("_{index}"));
        }
        name.push(".");
        name.push(extension);
        let path = directory.join(name);
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(path);
        }
    }
    Err("Too many output filename collisions; existing files were retained.".into())
}
fn long_edge([width, height]: [u32; 2]) -> [u32; 2] {
    let largest = width.max(height);
    if largest <= 1920 {
        return [width, height];
    }
    let scale = 1920. / f64::from(largest);
    [
        (f64::from(width) * scale).round_ties_even().max(1.) as u32,
        (f64::from(height) * scale).round_ties_even().max(1.) as u32,
    ]
}
fn export(
    path: &Path,
    destination: &Path,
    kind: Kind,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let stopped = || cancel.load(Ordering::Acquire);
    let sha256 = crate::edit_worker::fingerprint(path, &stopped)?;
    let identity = focusview_analysis::Identity::capture(path)?;
    let raster = focusview_raster::decode_file(&identity, cancel)?;
    if crate::edit_worker::fingerprint(path, &stopped)? != sha256 {
        return Err("Batch source changed while decoding.".into());
    }
    let source = EditSource {
        path: path.to_owned(),
        sha256,
        pixels: raster.pixels,
        orientation: Default::default(),
    };
    let mut recipe = Recipe::default();
    let suffix = match kind {
        Kind::Rotate => {
            recipe.geometry.push(Geometry::Clockwise);
            "_rotated"
        }
        Kind::Resize1920 => {
            let [width, height] = long_edge(source.size());
            recipe.geometry.push(Geometry::Resize { width, height });
            "_1920px"
        }
        Kind::Convert(_) => "_converted",
        _ => return Err("Unknown batch image-copy operation.".into()),
    };
    let original = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let extension = match kind {
        Kind::Convert(format) => format.extension(),
        _ => match original.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "bmp" | "tif" | "tiff" => &original,
            _ => "png",
        },
    };
    let format = match extension {
        "jpg" | "jpeg" => ExportFormat::Jpeg,
        "webp" => ExportFormat::WebP,
        "bmp" => ExportFormat::Bmp,
        "tif" | "tiff" => ExportFormat::Tiff,
        _ => ExportFormat::Png,
    };
    let path = unique(destination, path, suffix, std::ffi::OsStr::new(extension))?;
    crate::edit_worker::save_copy(
        &source,
        &recipe,
        &ExportOptions {
            path: path.clone(),
            format,
            quality: 95,
            matte: [255; 3],
            allow_changed_source: false,
        },
        &stopped,
    )?;
    Ok(path)
}
impl Report {
    fn error(&mut self, error: String) {
        self.failed += 1;
        if self.effect.message.is_empty() {
            self.effect.message = error.chars().take(1024).collect();
        }
    }
    fn merge(&mut self, mut effect: Effect) {
        self.effect.changed.append(&mut effect.changed);
        self.effect.renames.append(&mut effect.renames);
        self.effect.removed.append(&mut effect.removed);
    }
}
pub fn run(request: Request, cancel: &AtomicBool, progress: &Progress) -> Report {
    run_with_commit(request, cancel, progress, |_| {})
}
fn run_with_commit(
    request: Request,
    cancel: &AtomicBool,
    progress: &Progress,
    mut committed: impl FnMut(&Report),
) -> Report {
    let mut report = Report::default();
    let operation = (|| -> Result<(), String> {
        let (paths, kind, destination, import) = match request {
            Request::Selected {
                paths,
                kind,
                destination,
            } => (paths, kind, destination, false),
            Request::Import {
                source,
                destination,
            } => {
                let paths = import_paths(&source, &destination, cancel)?;
                let mut captured = Vec::with_capacity(paths.len());
                for path in paths {
                    match Captured::capture(path) {
                        Ok(item) => captured.push(item),
                        Err(_) => report.skipped += 1,
                    }
                }
                (captured, Kind::Copy, Some(destination), true)
            }
        };
        if paths.len() > MAX_ITEMS
            || paths
                .iter()
                .map(|p| p.path.as_os_str().len())
                .sum::<usize>()
                > 32 * 1024 * 1024
        {
            return Err("Selected paths exceed the batch budget.".into());
        }
        if kind != Kind::Recycle {
            ordinary(
                destination
                    .as_deref()
                    .ok_or("Choose a destination folder.")?,
                true,
            )?;
        }
        progress.total.store(paths.len(), Ordering::Release);
        let policy = policy();
        for (index, captured) in paths.into_iter().enumerate() {
            let path = captured.path.clone();
            if cancel.load(Ordering::Acquire) {
                break;
            }
            progress.inspected.store(index + 1, Ordering::Release);
            if kind.copies() && policy.classify(&path) != Some(focusview_library::MediaKind::Photo)
            {
                report.skipped += 1;
                continue;
            }
            let result = (|| -> Result<Option<Effect>, String> {
                captured.verify(matches!(kind, Kind::Move | Kind::Recycle))?;
                if import {
                    let target = unique(
                        destination.as_deref().expect("admitted destination"),
                        &path,
                        "",
                        path.extension().ok_or("Missing media extension")?,
                    )?;
                    let target = file_actions::copy_named(&path, &target, cancel)?;
                    return Ok(Some(Effect {
                        changed: vec![target],
                        ..Default::default()
                    }));
                }
                if kind.copies() {
                    let target = export(
                        &path,
                        destination.as_deref().expect("admitted destination"),
                        kind,
                        cancel,
                    )?;
                    return Ok(Some(Effect {
                        changed: vec![target],
                        ..Default::default()
                    }));
                }
                let operation = if kind == Kind::Recycle {
                    Operation::Recycle {
                        source: path.clone(),
                        expected: Some(crate::decoder::SourceStamp::read(&path)?),
                    }
                } else {
                    Operation::Transfer {
                        sources: vec![path.clone()],
                        destination: destination.clone().expect("admitted destination"),
                        moving: kind == Kind::Move,
                        clipboard_sequence: None,
                    }
                };
                let effect = file_actions::execute(operation, cancel)?;
                if effect.failed {
                    return Err(effect.message);
                }
                Ok((!effect.changed.is_empty()).then_some(effect))
            })();
            match result {
                Ok(Some(effect)) => {
                    report.completed += 1;
                    report.merge(effect);
                    committed(&report);
                }
                Ok(None) => report.skipped += 1,
                Err(error) => {
                    if !cancel.load(Ordering::Acquire) {
                        report.error(error);
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = operation
        && !cancel.load(Ordering::Acquire)
    {
        report.error(error);
    }
    report.cancelled = cancel.load(Ordering::Acquire);
    let detail = std::mem::take(&mut report.effect.message);
    report.effect.message = format!(
        "{} completed; {} skipped; {} failed.{}{}",
        report.completed,
        report.skipped,
        report.failed,
        if report.cancelled {
            " Cancelled; completed copies and moves were retained."
        } else {
            ""
        },
        if detail.is_empty() {
            String::new()
        } else {
            format!(" {detail}")
        }
    );
    report.effect.failed = report.failed > 0;
    report
}

#[cfg(test)]
#[path = "library_jobs_tests.rs"]
mod tests;
