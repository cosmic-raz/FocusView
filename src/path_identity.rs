//! Shared lexical preference identity. No filesystem canonicalization or access.
use std::path::Path;
pub fn key(path: &Path) -> Option<String> {
    let path = path.to_str()?.trim();
    if path.is_empty()
        || path.contains('\0')
        || path.encode_utf16().count() > 32767
        || !Path::new(path).is_absolute()
    {
        return None;
    }
    #[cfg(not(windows))]
    return Some(path.trim_end_matches('/').to_owned());
    #[cfg(windows)]
    {
        let path = path.replace('/', "\\");
        let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
        };
        Some(String::from_utf16_lossy(&focusview_ordering::ordinal_key(
            path.trim_end_matches('\\'),
        )))
    }
}
