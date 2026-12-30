use crate::Result;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

pub(crate) fn regular(path: &Path, metadata: &fs::Metadata) -> bool {
    !focusview_file_identity::is_reparse_or_link(path, metadata)
}
pub(crate) fn regular_file(file: &File, metadata: &fs::Metadata) -> bool {
    !focusview_file_identity::is_file_reparse_or_link(file, metadata)
}
/// Resolve no links: every existing ancestor must be an ordinary directory.
pub(crate) fn directory(path: &Path, allow_missing: bool) -> Result<()> {
    if !path.is_absolute() || path.parent().is_none() || path.as_os_str().len() > 32767 {
        return Err("An absolute, bounded directory below a volume root is required.".into());
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)|Prefix::UNC(_,_)|Prefix::VerbatimUNC(_,_)))
        {
            return Err("Only ordinary drive or UNC package destinations are supported.".into());
        }
    }
    for component in path.components() {
        if matches!(component, Component::ParentDir | Component::CurDir) {
            return Err("Directory traversal is not allowed.".into());
        }
    }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if regular(ancestor, &m) && m.is_dir() => {}
            Err(e) if allow_missing && e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err("Directory or ancestor is unavailable or a reparse point.".into()),
        }
    }
    Ok(())
}
/// Validate before first-install creation, including Windows ordinal case aliases.
pub fn validate_separate(payload: &Path, installation: &Path) -> Result<()> {
    directory(payload, false)?;
    directory(installation, true)?;
    fn keys(path: &Path) -> Result<Vec<Vec<u16>>> {
        let text = path
            .to_str()
            .ok_or("Installer paths must be valid Unicode")?;
        let normal = if let Some(s) = text.strip_prefix("\\\\?\\UNC\\") {
            format!("\\\\{s}")
        } else {
            text.strip_prefix("\\\\?\\").unwrap_or(text).to_string()
        };
        let path = PathBuf::from(normal);
        path.components()
            .map(|part| {
                part.as_os_str()
                    .to_str()
                    .map(focusview_ordering::ordinal_key)
                    .ok_or_else(|| "Installer path component must be valid Unicode".into())
            })
            .collect()
    }
    let source = keys(payload)?;
    let root = keys(installation)?;
    if source.starts_with(&root) || root.starts_with(&source) {
        return Err("Package and installation directories must be separate.".into());
    }
    Ok(())
}
pub(crate) fn member(path: &str) -> Result<PathBuf> {
    if path.is_empty() || path.len() > 220 || path.contains('\\') || path.starts_with('/') {
        return Err("Invalid portable package member path.".into());
    }
    for part in path.split('/') {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if part.is_empty()
            || part.len() > 128
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || !part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-+ ".contains(&c))
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            return Err("Unsafe or reserved Windows package member.".into());
        }
    }
    Ok(PathBuf::from(path))
}
pub(crate) fn open_read(path: &Path) -> Result<File> {
    directory(path.parent().ok_or("File has no parent")?, false)?;
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !regular(path, &m) || !m.is_file() {
        return Err("Expected an ordinary file; reparse points are refused.".into());
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        o.share_mode(1);
        if m.file_attributes() & focusview_file_identity::FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
            // Do not follow a replacement reparse point on non-cloud files.
            o.custom_flags(0x0020_0000);
        }
    }
    let f = o.open(path).map_err(|e| e.to_string())?;
    let opened = f.metadata().map_err(|e| e.to_string())?;
    if !regular_file(&f, &opened) || !opened.is_file() {
        return Err("File changed to a reparse point.".into());
    }
    Ok(f)
}
pub(crate) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let f = open_read(path)?;
    if f.metadata().map_err(|e| e.to_string())?.len() > limit as u64 {
        return Err("Control document exceeds its size budget.".into());
    }
    let mut data = vec![];
    f.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err("Control document grew beyond its size budget.".into());
    }
    Ok(data)
}
pub(crate) fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    directory(path.parent().ok_or("File has no parent")?, false)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| e.to_string())
}
pub(crate) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if regular(path, &m) => Ok(true),
        Ok(_) => Err("Reparse point found in installation.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
