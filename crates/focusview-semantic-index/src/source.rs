use crate::{Result, UNIX_EPOCH_TICKS};
use focusview_analysis::Identity;
use focusview_semantic::index::{FileIdentity, compare_paths};
use std::path::Path;
/// A display/catalog path spelling, independent of Windows' canonical verbatim prefix.
pub fn logical_path(value: &str) -> String {
    #[cfg(windows)]
    {
        if let Some(tail) = value.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{tail}");
        }
        if let Some(tail) = value.strip_prefix(r"\\?\") {
            return tail.to_owned();
        }
    }
    value.to_owned()
}
pub fn file_from_source(source: &Identity) -> Result<FileIdentity> {
    let ticks = i128::from(source.modified_seconds) * 10_000_000
        + i128::from(source.modified_nanos / 100)
        + i128::from(UNIX_EPOCH_TICKS);
    FileIdentity::new(
        &logical_path(&source.path),
        i64::try_from(source.bytes).map_err(|_| "Source size outside semantic range")?,
        i64::try_from(ticks).map_err(|_| "Source time outside semantic range")?,
    )
}
pub fn capture_file(path: &Path) -> Result<FileIdentity> {
    file_from_source(&Identity::capture(path)?)
}
pub(crate) fn capture_expected(expected: &FileIdentity) -> Result<Identity> {
    let source = Identity::capture(Path::new(&expected.path))?;
    let actual = file_from_source(&source)?;
    if compare_paths(&actual.path, &logical_path(&expected.path)) != std::cmp::Ordering::Equal
        || actual.size != expected.size
        || actual.modified_ticks != expected.modified_ticks
    {
        return Err("Source changed since the frozen semantic selection; skipped.".into());
    }
    Ok(source)
}
