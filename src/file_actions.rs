//! Safe, asynchronous, explicit file commands. Paths are captured when the
//! user invokes an action; later selection changes never redirect that action.
//! Copies stage into a private sibling and publish without overwriting. Native
//! moves never use REPLACE_EXISTING. Delete always means Recycle Bin.
use crate::{
    decoder::SourceStamp,
    live_folder::{path_key, same_path},
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileCommand {
    CopyFile,
    CutFile,
    CopyPath,
    CopyImage,
    OpenWith,
    Favorite,
    Reveal,
    Rename,
    Recycle,
    PermanentDelete,
    CopyTo,
    MoveTo,
    NewFolder,
    Paste,
}
impl FileCommand {
    pub fn label(self) -> &'static str {
        match self {
            Self::CopyFile => "Copy file",
            Self::CutFile => "Cut file",
            Self::CopyPath => "Copy path",
            Self::CopyImage => "Copy image",
            Self::OpenWith => "Open with…",
            Self::Favorite => "Pin / unpin item",
            Self::Reveal => "Show in File Explorer",
            Self::Rename => "Rename",
            Self::PermanentDelete => "Delete permanently",
            Self::Recycle => "Move to Recycle Bin",
            Self::CopyTo => "Copy to folder…",
            Self::MoveTo => "Move to folder…",
            Self::NewFolder => "New folder",
            Self::Paste => "Paste into this folder",
        }
    }
}
#[derive(Debug, Clone)]
pub struct PasteOffer {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    pub sequence: u32,
    pub destination: PathBuf,
}
#[derive(Debug)]
pub enum Operation {
    Rename {
        source: PathBuf,
        name: String,
        expected: Option<SourceStamp>,
    },
    PermanentDelete {
        source: PathBuf,
        file: std::fs::File,
    },
    Recycle {
        source: PathBuf,
        expected: Option<SourceStamp>,
    },
    Transfer {
        sources: Vec<PathBuf>,
        destination: PathBuf,
        moving: bool,
        clipboard_sequence: Option<u32>,
    },
    NewFolder {
        directory: PathBuf,
        name: String,
    },
    CopyPaths {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    CopyText(String),
    CopyImage {
        path: PathBuf,
        orientation: focusview_edit::Orientation,
        expected: Option<SourceStamp>,
    },
    Reveal(PathBuf),
    PreparePaste(PathBuf),
}
#[derive(Default, Debug)]
pub struct Effect {
    pub message: String,
    pub changed: Vec<PathBuf>,
    pub renames: Vec<(PathBuf, PathBuf)>,
    pub removed: Vec<PathBuf>,
    pub paste: Option<PasteOffer>,
    pub failed: bool,
}
#[path = "file_actions_runtime.rs"]
mod runtime;
pub use runtime::FileWorker;
fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("Operation cancelled; uncompleted sources are retained".into())
    } else {
        Ok(())
    }
}
fn reparse(path: &Path, metadata: &std::fs::Metadata) -> bool {
    focusview_file_identity::is_reparse_or_link(path, metadata)
}
fn checked_source(
    source: &Path,
    expected: Option<SourceStamp>,
) -> Result<std::fs::Metadata, String> {
    if !source.is_absolute() || source.file_name().is_none() {
        return Err(
            "An absolute file/folder path is required; drive roots cannot be changed".into(),
        );
    }
    let metadata = std::fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if reparse(source, &metadata) {
        return Err("Links and reparse points are not modified by these commands".into());
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err("Not a regular file or directory".into());
    }
    if let Some(expected) = expected
        && SourceStamp::read(source)? != expected
    {
        return Err("The source changed since it was displayed. Refresh and confirm again".into());
    }
    Ok(metadata)
}
pub fn prepare_permanent_delete(
    source: &Path,
    expected: Option<SourceStamp>,
) -> Result<std::fs::File, String> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
        };
        let file = std::fs::OpenOptions::new()
            .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(source)
            .map_err(|err| err.to_string())?;
        let metadata = file.metadata().map_err(|err| err.to_string())?;
        if !metadata.is_file() || focusview_file_identity::is_file_reparse_or_link(&file, &metadata)
        {
            return Err("Choose a regular file to delete permanently".into());
        }
        checked_source(source, expected)?;
        Ok(file)
    }
    #[cfg(not(windows))]
    {
        let _ = (source, expected);
        Err("Permanent deletion requires Windows".into())
    }
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.trim() != name
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
    {
        return Err(
            "Enter a valid Windows item name, not a path (maximum 255 UTF-16 units)".into(),
        );
    }
    let device = name.split('.').next().unwrap_or("").to_uppercase();
    if matches!(
        device.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || ((device.starts_with("COM") || device.starts_with("LPT"))
        && device.chars().count() == 4
        && device
            .chars()
            .last()
            .is_some_and(|c| "123456789¹²³".contains(c)))
    {
        return Err("This name is reserved by Windows".into());
    }
    Ok(())
}
pub fn rename_target(source: &Path, name: &str, is_directory: bool) -> Result<PathBuf, String> {
    validate_name(name)?;
    let mut name = name.to_string();
    if !is_directory
        && Path::new(&name).extension().is_none()
        && let Some(extension) = source.extension()
    {
        name.push('.');
        name.push_str(&extension.to_string_lossy());
    }
    validate_name(&name)?;
    let parent = source.parent().ok_or("Source has no parent")?;
    Ok(parent.join(name))
}
fn destination_directory(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("Choose an absolute destination directory".into());
    }
    let m = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_dir() || reparse(path, &m) {
        return Err("Destination must be a real directory, not a link".into());
    }
    path.canonicalize().map_err(|e| e.to_string())
}
fn unique_target(directory: &Path, source: &Path, is_directory: bool) -> Result<PathBuf, String> {
    let name = source.file_name().ok_or("Source has no filename")?;
    let candidate = directory.join(name);
    if !candidate.try_exists().map_err(|e| e.to_string())? {
        return Ok(candidate);
    }
    let extension = if is_directory {
        None
    } else {
        source.extension()
    };
    let stem = if extension.is_some() {
        source.file_stem().unwrap_or(name)
    } else {
        name
    };
    for index in 2..10000 {
        let mut next = stem.to_os_string();
        next.push(format!(" ({index})"));
        if let Some(ext) = extension {
            next.push(".");
            next.push(ext)
        }
        let candidate = directory.join(next);
        if !candidate.try_exists().map_err(|e| e.to_string())? {
            return Ok(candidate);
        }
    }
    Err("Too many filename collisions".into())
}
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::native_shell::rename_no_replace(from, to)
    }
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err("Destination already exists".into());
        }
        if from.is_file() {
            std::fs::hard_link(from, to).map_err(|e| e.to_string())?;
            std::fs::remove_file(from).map_err(|e| e.to_string())
        } else {
            std::fs::rename(from, to).map_err(|e| e.to_string())
        }
    }
}
fn copy_file(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<(), String> {
    cancelled(cancel)?;
    let stamp = SourceStamp::read(from)?;
    checked_source(from, Some(stamp))?;
    #[cfg(windows)]
    crate::native_shell::copy_no_replace(from, to, cancel)?;
    #[cfg(not(windows))]
    {
        use std::io::{Read, Write};
        let mut reader = std::fs::File::open(from).map_err(|e| e.to_string())?;
        let mut writer = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(to)
            .map_err(|e| e.to_string())?;
        let mut buffer = [0u8; 65536];
        loop {
            cancelled(cancel)?;
            let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            writer.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
        writer.sync_all().map_err(|e| e.to_string())?;
    }
    if SourceStamp::read(from)? != stamp {
        return Err("Source changed during copy; original retained".into());
    }
    cancelled(cancel)
}
struct Stage {
    path: PathBuf,
    directory: bool,
    committed: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.committed {
            if self.directory {
                let _ = std::fs::remove_dir_all(&self.path);
            } else {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}
fn plan_directory(root: &Path, cancel: &AtomicBool) -> Result<Vec<(PathBuf, bool)>, String> {
    let mut plan = vec![];
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    let mut total = 0u64;
    while let Some((directory, depth)) = stack.pop() {
        cancelled(cancel)?;
        if depth > 32 {
            return Err("Folder depth exceeds the safe copy limit (32)".into());
        }
        for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let meta = checked_source(&path, None)?;
            if plan.len() >= 50000 {
                return Err(
                    "Folder contains more than 50,000 entries; copy refused before writing".into(),
                );
            }
            total = total.saturating_add(if meta.is_file() { meta.len() } else { 0 });
            if total > 128 * 1024 * 1024 * 1024 {
                return Err("Folder exceeds the 128 GiB transfer budget".into());
            }
            plan.push((
                path.strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_path_buf(),
                meta.is_dir(),
            ));
            if meta.is_dir() {
                stack.push((path, depth + 1));
            }
        }
    }
    // Parent directories must precede children regardless of enumeration order.
    plan.sort_by_key(|(path, is_dir)| (!*is_dir, path.components().count()));
    Ok(plan)
}
fn transfer_one(
    source: &Path,
    destination: &Path,
    moving: bool,
    cancel: &AtomicBool,
) -> Result<Option<PathBuf>, String> {
    transfer_named(source, destination, moving, None, cancel)
}
/// Existing protected copy publication with an already planned new filename.
/// The caller never gets overwrite semantics, including a late collision.
pub(crate) fn copy_named(
    source: &Path,
    target: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let name = target.file_name().ok_or("Copy filename missing")?;
    validate_name(name.to_str().ok_or("Unsupported copy filename")?)?;
    transfer_named(
        source,
        target.parent().ok_or("Copy folder missing")?,
        false,
        Some(name),
        cancel,
    )?
    .ok_or_else(|| "Copy was not published.".into())
}
fn transfer_named(
    source: &Path,
    destination: &Path,
    moving: bool,
    name: Option<&std::ffi::OsStr>,
    cancel: &AtomicBool,
) -> Result<Option<PathBuf>, String> {
    cancelled(cancel)?;
    let meta = checked_source(source, None)?;
    let source = source.canonicalize().map_err(|e| e.to_string())?;
    let destination = destination_directory(destination)?;
    if moving && source.parent().is_some_and(|p| same_path(p, &destination)) {
        return Ok(None);
    }
    let root = path_key(&source);
    let target = path_key(&destination);
    let mut descendant = root.clone();
    descendant.push(u16::from(b'\\'));
    if meta.is_dir() && (target == root || target.starts_with(&descendant)) {
        return Err("Cannot copy/move a folder into itself or a descendant".into());
    }
    let target = match name {
        Some(name) => destination.join(name),
        None => unique_target(&destination, &source, meta.is_dir())?,
    };
    if same_path(&source, &target) || target.try_exists().map_err(|e| e.to_string())? {
        return Err("The copy destination exists; nothing was overwritten.".into());
    }
    if moving {
        #[cfg(windows)]
        crate::native_shell::move_no_replace(&source, &target, meta.is_dir(), cancel)?;
        #[cfg(not(windows))]
        rename_no_replace(&source, &target)?;
        return Ok(Some(target));
    }
    let plan = if meta.is_dir() {
        plan_directory(&source, cancel)?
    } else {
        vec![]
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let stage = destination.join(format!(
        ".focusview-transfer-{}-{nonce}.tmp",
        std::process::id()
    ));
    // Refuse pre-existing staging paths; cleanup owns only paths created here.
    // Atomically reserve an owned directory even for a single-file copy. A
    // failed CREATE_NEW can never make cleanup remove somebody else's file.
    std::fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let mut cleanup = Stage {
        path: stage.clone(),
        directory: true,
        committed: false,
    };
    let payload = if meta.is_dir() {
        stage.clone()
    } else {
        stage.join("payload")
    };
    if meta.is_dir() {
        for (relative, is_dir) in plan {
            cancelled(cancel)?;
            let from = source.join(&relative);
            let to = stage.join(&relative);
            checked_source(&from, None)?;
            if is_dir {
                std::fs::create_dir(&to).map_err(|e| e.to_string())?;
            } else {
                copy_file(&from, &to, cancel)?;
            }
        }
    } else {
        copy_file(&source, &payload, cancel)?;
    }
    cancelled(cancel)?;
    rename_no_replace(&payload, &target)?;
    cleanup.committed = meta.is_dir();
    Ok(Some(target))
}
pub(crate) fn execute(operation: Operation, cancel: &AtomicBool) -> Result<Effect, String> {
    cancelled(cancel)?;
    match operation {
        Operation::Rename {
            source,
            name,
            expected,
        } => {
            let meta = checked_source(&source, expected)?;
            let target = rename_target(&source, &name, meta.is_dir())?;
            if source == target {
                return Ok(Effect {
                    message: "Name unchanged".into(),
                    ..Default::default()
                });
            }
            if target.exists() && !same_path(&source, &target) {
                return Err(
                    "A file or folder with that name already exists; nothing overwritten".into(),
                );
            }
            rename_no_replace(&source, &target)?;
            Ok(Effect {
                message: format!(
                    "Renamed to {}",
                    target.file_name().unwrap_or_default().to_string_lossy()
                ),
                changed: vec![source.clone(), target.clone()],
                renames: vec![(source, target)],
                ..Default::default()
            })
        }
        Operation::NewFolder { directory, name } => {
            validate_name(&name)?;
            let directory = destination_directory(&directory)?;
            let path = directory.join(name);
            std::fs::create_dir(&path).map_err(|e| format!("Folder not created: {e}"))?;
            Ok(Effect {
                message: "Folder created".into(),
                changed: vec![path],
                ..Default::default()
            })
        }
        Operation::PermanentDelete { source, file } => {
            #[cfg(windows)]
            crate::native_shell::delete_held_file(&file)?;
            #[cfg(not(windows))]
            {
                let _ = (source, file);
                return Err("Permanent deletion requires Windows".into());
            }
            #[cfg(windows)]
            Ok(Effect {
                message: "File permanently deleted".into(),
                changed: vec![source.clone()],
                removed: vec![source],
                ..Default::default()
            })
        }
        Operation::Recycle { source, expected } => {
            checked_source(&source, expected)?;
            #[cfg(windows)]
            crate::native_shell::recycle(&source)?;
            #[cfg(not(windows))]
            return Err(
                "Native Recycle Bin is unavailable; permanent deletion is never used".into(),
            );
            #[cfg(windows)]
            Ok(Effect {
                message: "Moved to Recycle Bin".into(),
                changed: vec![source.clone()],
                removed: vec![source],
                ..Default::default()
            })
        }
        Operation::Transfer {
            sources,
            destination,
            moving,
            clipboard_sequence,
        } => {
            if sources.is_empty() || sources.len() > 128 {
                return Err("Choose 1–128 source items".into());
            }
            let mut effect = Effect::default();
            let mut count = 0;
            let mut errors = vec![];
            for source in sources {
                match transfer_one(&source, &destination, moving, cancel) {
                    Ok(Some(target)) => {
                        count += 1;
                        effect.changed.push(target.clone());
                        if moving {
                            effect.changed.push(source.clone());
                            effect.renames.push((source, target));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => errors.push(format!(
                        "{}: {error}",
                        source.file_name().unwrap_or_default().to_string_lossy()
                    )),
                }
                if cancel.load(Ordering::Acquire) {
                    break;
                }
            }
            effect.message = format!(
                "{} {count} item(s)",
                if moving { "Moved" } else { "Copied" }
            );
            if !errors.is_empty() {
                effect.failed = true;
                effect.message.push_str(&format!("; {}", errors[0]));
            }
            #[cfg(windows)]
            if moving
                && errors.is_empty()
                && count > 0
                && !cancel.load(Ordering::Acquire)
                && let Some(sequence) = clipboard_sequence
            {
                let _ = crate::native_shell::clear_cut_if_unchanged(sequence);
            }
            #[cfg(not(windows))]
            let _ = clipboard_sequence;
            Ok(effect)
        }
        Operation::CopyPaths { paths, cut } => {
            for path in &paths {
                checked_source(path, None)?;
            }
            #[cfg(windows)]
            crate::native_shell::copy_paths(&paths, cut)?;
            #[cfg(not(windows))]
            return Err("Windows clipboard required".into());
            #[cfg(windows)]
            Ok(Effect {
                message: if cut {
                    "Cut to clipboard; choose destination and Paste"
                } else {
                    "File(s) copied to clipboard"
                }
                .into(),
                ..Default::default()
            })
        }
        Operation::CopyText(text) => {
            #[cfg(windows)]
            crate::native_shell::copy_text(&text)?;
            #[cfg(not(windows))]
            {
                let _ = text;
                return Err("Windows clipboard required".into());
            }
            #[cfg(windows)]
            Ok(Effect {
                message: "Path copied to clipboard".into(),
                ..Default::default()
            })
        }
        Operation::CopyImage {
            path,
            orientation,
            expected,
        } => {
            checked_source(&path, expected)?;
            #[cfg(windows)]
            crate::native_shell::copy_image(&path, orientation, expected, cancel)?;
            #[cfg(not(windows))]
            return Err("Windows clipboard required".into());
            #[cfg(windows)]
            Ok(Effect {
                message: "Displayed source-resolution sRGB image copied".into(),
                ..Default::default()
            })
        }
        Operation::Reveal(path) => {
            checked_source(&path, None)?;
            #[cfg(windows)]
            crate::native_shell::reveal(&path)?;
            #[cfg(not(windows))]
            return Err("Windows Explorer required".into());
            #[cfg(windows)]
            Ok(Effect {
                message: "Shown in Windows Explorer".into(),
                ..Default::default()
            })
        }
        Operation::PreparePaste(destination) => {
            let destination = destination_directory(&destination)?;
            #[cfg(windows)]
            {
                let content = crate::native_shell::read_paths()?;
                Ok(Effect {
                    paste: Some(PasteOffer {
                        paths: content.paths,
                        cut: content.cut,
                        sequence: content.sequence,
                        destination,
                    }),
                    ..Default::default()
                })
            }
            #[cfg(not(windows))]
            {
                let _ = destination;
                Err("Windows clipboard required".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "fv-files-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[cfg(windows)]
    #[test]
    fn permanent_delete_pins_one_regular_file_until_cancel_or_confirm() {
        let fixture = Fixture::new();
        let path = fixture.0.join("disposable.txt");
        std::fs::write(&path, b"fixture").unwrap();
        let stamp = SourceStamp::read(&path).unwrap();
        let cancelled = prepare_permanent_delete(&path, Some(stamp)).unwrap();
        assert!(std::fs::rename(&path, fixture.0.join("moved.txt")).is_err());
        drop(cancelled);
        assert_eq!(std::fs::read(&path).unwrap(), b"fixture");
        assert!(prepare_permanent_delete(&fixture.0, None).is_err());
        std::fs::write(&path, b"changed fixture").unwrap();
        assert!(prepare_permanent_delete(&path, Some(stamp)).is_err());
        let file =
            prepare_permanent_delete(&path, Some(SourceStamp::read(&path).unwrap())).unwrap();
        let effect = execute(
            Operation::PermanentDelete {
                source: path.clone(),
                file,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(effect.removed, vec![path.clone()]);
        assert!(!path.exists());
    }
    #[test]
    fn names_reject_paths_ads_devices_and_trailing_aliases() {
        for name in [
            "",
            "..",
            "../x",
            "a:b",
            "a/b",
            "a\\b",
            "CON",
            "nul.png",
            "COM1.txt",
            "LPT³.jpg",
            "tail.",
            " space",
            "x\0y",
        ] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
        for name in ["বাংলা ছবি.png", "photo (2).jpg", "com10.png"] {
            assert!(validate_name(name).is_ok());
        }
    }
    #[test]
    fn rename_preserves_extension_when_user_types_only_a_stem() {
        assert!(
            rename_target(Path::new("photo.jpg"), "new", false)
                .unwrap()
                .ends_with("new.jpg")
        );
        assert!(
            rename_target(Path::new("folder"), "new", true)
                .unwrap()
                .ends_with("new")
        );
    }
    #[test]
    fn copy_collision_keeps_both_original_and_existing_target() {
        let f = Fixture::new();
        let src = f.0.join("a.png");
        let dst = f.0.join("dest");
        std::fs::create_dir(&dst).unwrap();
        std::fs::write(&src, b"original").unwrap();
        std::fs::write(dst.join("a.png"), b"existing").unwrap();
        let target = transfer_one(&src, &dst, false, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert!(target.ends_with("a (2).png"));
        assert_eq!(std::fs::read(target).unwrap(), b"original");
        assert_eq!(std::fs::read(dst.join("a.png")).unwrap(), b"existing");
        assert!(src.exists());
    }
    #[cfg(windows)]
    #[test]
    fn distinct_native_unicode_directories_are_not_mistaken_for_the_source_itself() {
        let f = Fixture::new();
        let source = f.0.join("K");
        let destination = f.0.join("K");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        std::fs::write(source.join("owned.png"), b"owned source bytes").unwrap();
        let target = transfer_one(&source, &destination, false, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read(target.join("owned.png")).unwrap(),
            b"owned source bytes"
        );
        assert_eq!(
            std::fs::read(source.join("owned.png")).unwrap(),
            b"owned source bytes"
        );
        assert_eq!(
            target.parent(),
            Some(destination.canonicalize().unwrap().as_path())
        );
    }
    #[test]
    fn rename_collision_never_overwrites_and_changed_source_is_refused() {
        let f = Fixture::new();
        let src = f.0.join("a.png");
        let other = f.0.join("b.png");
        std::fs::write(&src, b"a").unwrap();
        std::fs::write(&other, b"b").unwrap();
        assert!(
            execute(
                Operation::Rename {
                    source: src.clone(),
                    name: "b.png".into(),
                    expected: None
                },
                &AtomicBool::new(false)
            )
            .is_err()
        );
        let stamp = SourceStamp::read(&src).unwrap();
        std::fs::write(&src, b"changed").unwrap();
        assert!(
            execute(
                Operation::Rename {
                    source: src.clone(),
                    name: "c.png".into(),
                    expected: Some(stamp)
                },
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&other).unwrap(), b"b");
        assert!(src.exists());
    }
    #[test]
    fn move_copy_folder_and_cancel_obey_safe_boundaries() {
        let f = Fixture::new();
        let source = f.0.join("source");
        let dest = f.0.join("dest");
        std::fs::create_dir_all(source.join("child")).unwrap();
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(source.join("child/a.png"), b"bytes").unwrap();
        assert!(
            transfer_one(
                &source,
                &source.join("child"),
                false,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(transfer_one(&source, &dest, false, &AtomicBool::new(true)).is_err());
        let copy = transfer_one(&source, &dest, false, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(copy.join("child/a.png")).unwrap(), b"bytes");
        assert!(source.exists());
        let moved = transfer_one(&source, &dest, true, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        assert!(moved.exists());
        assert!(!source.exists());
    }
    #[test]
    fn same_folder_move_is_noop_and_new_folder_collision_errors() {
        let f = Fixture::new();
        let src = f.0.join("a.png");
        std::fs::write(&src, b"a").unwrap();
        assert_eq!(
            transfer_one(&src, &f.0, true, &AtomicBool::new(false)).unwrap(),
            None
        );
        execute(
            Operation::NewFolder {
                directory: f.0.clone(),
                name: "fresh".into(),
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(
            execute(
                Operation::NewFolder {
                    directory: f.0.clone(),
                    name: "fresh".into()
                },
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }
    #[test]
    fn worker_completes_without_ui_thread_file_io() {
        let f = Fixture::new();
        let mut worker = FileWorker::new(eframe::egui::Context::default());
        worker
            .submit(Operation::NewFolder {
                directory: f.0.clone(),
                name: "async".into(),
            })
            .unwrap();
        assert!(
            worker
                .submit(Operation::CopyText("should not run".into()))
                .is_err()
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut done = false;
        while std::time::Instant::now() < end {
            if let Some(result) = worker.take() {
                result.unwrap();
                done = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(done);
        assert!(f.0.join("async").exists());
    }
    #[test]
    #[ignore = "manual M3 native browsing and file-operation fixture generation"]
    fn emit_m3_workflow_fixture() {
        use image::{ImageFormat, Rgba, RgbaImage};
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("artifacts");
        let root = base.join(format!(
            "m3-workflow-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        for directory in ["photos", "photos/child", "destination", "replacements"] {
            std::fs::create_dir_all(root.join(directory)).unwrap();
        }
        for (i, (width, height, color)) in [
            (64, 48, [240, 40, 20, 255]),
            (96, 64, [20, 60, 240, 255]),
            (48, 48, [30, 220, 80, 255]),
        ]
        .into_iter()
        .enumerate()
        {
            let path = root.join(format!("photos/image{}.png", i + 1));
            RgbaImage::from_pixel(width, height, Rgba(color))
                .save_with_format(&path, ImageFormat::Png)
                .unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(
                    UNIX_EPOCH + std::time::Duration::from_secs(1700000000 + (3 - i) as u64 * 60),
                )
                .unwrap();
        }
        RgbaImage::from_pixel(192, 80, Rgba([30, 220, 120, 255]))
            .save_with_format(root.join("replacements/updated.png"), ImageFormat::Png)
            .unwrap();
        RgbaImage::from_pixel(32, 32, Rgba([250, 200, 40, 255]))
            .save_with_format(root.join("photos/child/child.png"), ImageFormat::Png)
            .unwrap();
        std::fs::write(root.join("photos/ignored.txt"), b"disposable non-image").unwrap();
        std::fs::write(
            base.join("m3-workflow-latest.txt"),
            root.to_string_lossy().as_bytes(),
        )
        .unwrap();
        println!("M3_WORKFLOW_ROOT={}", root.display());
        println!(
            "M3_FIRST_IMAGE={}",
            root.join("photos/image1.png").display()
        );
    }
    #[test]
    #[ignore = "manual recycle integration: only a newly created disposable fixture"]
    fn recycle_disposable_file_through_windows_shell() {
        let f = Fixture::new();
        let path = f.0.join("focusview-recycle-test.txt");
        std::fs::write(&path, b"FocusView disposable native recycle test").unwrap();
        let path = path.canonicalize().unwrap(); // real viewer uses extended Win32 paths
        execute(
            Operation::Recycle {
                source: path.clone(),
                expected: None,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!path.exists());
    }
}
