//! Lexical Windows favorite labels. Does not normalize identity or touch the filesystem.
use std::path::Path;
fn separator(c: u8) -> bool {
    matches!(c, b'\\' | b'/')
}
fn root_len(path: &str) -> usize {
    let bytes = path.as_bytes();
    let device = bytes.len() >= 4
        && ((bytes[0] == b'\\' && bytes[1] == b'?' && bytes[2] == b'?' && bytes[3] == b'\\')
            || (separator(bytes[0])
                && separator(bytes[1])
                && matches!(bytes[2], b'.' | b'?')
                && separator(bytes[3])));
    let device_unc = device && bytes.len() >= 8 && &bytes[4..7] == b"UNC" && separator(bytes[7]);
    if device && !device_unc {
        let end = bytes
            .iter()
            .enumerate()
            .skip(4)
            .find(|(_, c)| separator(**c))
            .map_or(bytes.len(), |(i, _)| i);
        return end + usize::from(end < bytes.len() && end > 4);
    }
    if bytes.len() >= 3 && bytes[1] == b':' && separator(bytes[2]) {
        return 3;
    }
    if bytes.len() >= 2 && separator(bytes[0]) && separator(bytes[1]) {
        let mut remaining = 2;
        for (i, &c) in bytes
            .iter()
            .enumerate()
            .skip(if device_unc { 8 } else { 2 })
        {
            if separator(c) {
                remaining -= 1;
                if remaining == 0 {
                    return i;
                }
            }
        }
        return bytes.len();
    }
    usize::from(bytes.first().is_some_and(|&c| separator(c)))
}
fn trimmed(path: &str) -> &str {
    if path.len() > root_len(path) && path.as_bytes().last().is_some_and(|&c| separator(c)) {
        &path[..path.len() - 1]
    } else {
        path
    }
}
pub fn display_name(path: &Path) -> &str {
    let Some(full) = path.to_str() else {
        return "Invalid favorite path";
    };
    let trimmed = trimmed(full);
    let start = trimmed
        .as_bytes()
        .iter()
        .rposition(|&c| separator(c))
        .map_or(0, |i| i + 1);
    let name = &trimmed[start.max(root_len(trimmed))..];
    if name.trim().is_empty() { full } else { name }
}
pub fn parent_label(path: &Path) -> String {
    let full = path.to_str().unwrap_or("Invalid favorite path");
    let trimmed = trimmed(full);
    let root = root_len(trimmed);
    if trimmed.len() <= root {
        return full.to_owned();
    }
    let bytes = trimmed.as_bytes();
    let mut end = trimmed.len();
    while end > root {
        end -= 1;
        if separator(bytes[end]) {
            break;
        }
    }
    while end > root && separator(bytes[end - 1]) {
        end -= 1;
    }
    let parent = &trimmed[..end];
    if parent.trim().is_empty() {
        return full.to_owned();
    }
    let mut result = String::with_capacity(parent.len());
    for (i, c) in parent.chars().enumerate() {
        if matches!(c, '/' | '\\') {
            if i == 1 || !result.ends_with('\\') {
                result.push('\\');
            }
        } else {
            result.push(c);
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_original_lexical_labels_include_roots_dots_and_trailing_separators() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/favorite-projection-original.json"
        ))
        .unwrap();
        for row in fixture["lexical"].as_array().unwrap() {
            let path = Path::new(row["path"].as_str().unwrap());
            assert_eq!(
                display_name(path),
                row["displayName"].as_str().unwrap(),
                "{}",
                path.display()
            );
            assert_eq!(
                parent_label(path),
                row["parent"].as_str().unwrap(),
                "{}",
                path.display()
            );
        }
    }
}
