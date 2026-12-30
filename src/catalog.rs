//! Bounded, single-directory enumeration and deterministic natural-name ordering.
//! Intentionally does not traverse folders or initialize the optional library.
use std::cmp::Ordering;
#[cfg(test)]
use std::io;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

pub const SUPPORTED_EXTENSIONS: &[&str] = crate::m5_formats::MEDIA_EXTENSIONS;

pub fn is_supported(path: &Path) -> bool {
    crate::m5_formats::browsable(path)
}

/// Shared original-compatible ordinal/numeric filename ordering.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    focusview_ordering::natural_compare(a, b)
}

#[cfg(test)]
pub fn list_images(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut result = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        if item.file_type()?.is_file() && is_supported(&item.path()) {
            result.push(item.path());
        }
    }
    result.sort_by(|a, b| {
        natural_cmp(
            &a.file_name().unwrap_or_default().to_string_lossy(),
            &b.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
    Ok(result)
}

#[cfg(test)]
pub fn open_target(target: &Path) -> io::Result<(Vec<PathBuf>, Option<usize>)> {
    if target.is_dir() {
        let files = list_images(target)?;
        let index = (!files.is_empty()).then_some(0);
        return Ok((files, index));
    }
    if !target.is_file() || !is_supported(target) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Not a supported image or folder",
        ));
    }
    let canonical = target.canonicalize()?;
    let folder = canonical
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No parent folder"))?;
    let mut files = list_images(folder)?;
    let index = files.iter().position(|p| p == &canonical);
    if index.is_none() {
        files.push(canonical);
    }
    let selected = index.or_else(|| files.len().checked_sub(1));
    Ok((files, selected))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_csharp_natural_order_matches_all_pair_signs() {
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../tools/reference/ordering/natural-golden.json"
        ))
        .unwrap();
        let names = golden["names"].as_array().unwrap();
        let mismatches: Vec<_> = golden["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| {
                let left = names[row[0].as_u64().unwrap() as usize].as_str().unwrap();
                let right = names[row[1].as_u64().unwrap() as usize].as_str().unwrap();
                let expected = row[2].as_i64().unwrap();
                let actual = match natural_cmp(left, right) {
                    Ordering::Less => -1,
                    Ordering::Equal => 0,
                    Ordering::Greater => 1,
                };
                (actual != expected).then_some((left, right, expected, actual))
            })
            .collect();
        assert!(
            mismatches.is_empty(),
            "{} mismatches: {:?}",
            mismatches.len(),
            &mismatches[..mismatches.len().min(12)]
        );
    }
    #[test]
    fn natural_numbers() {
        assert_eq!(natural_cmp("image2.png", "image10.png"), Ordering::Less);
        assert_eq!(natural_cmp("image02.png", "image2.png"), Ordering::Greater);
        assert_eq!(natural_cmp("A001.png", "a002.png"), Ordering::Less);
        assert_eq!(
            natural_cmp("x9999999999999999999", "x10000000000000000000"),
            Ordering::Less
        );
    }
    #[test]
    fn formats_are_explicit() {
        assert!(is_supported(Path::new("PICTURE.JPEG")));
        assert!(is_supported(Path::new("movie.mp4")));
        assert!(is_supported(Path::new("image.avif"))); // Optional Windows codec.
    }
    #[test]
    fn indexes_disposable_folder_and_preserves_target_selection() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("focusview-catalog-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).expect("fixture directory");
        for name in ["image10.png", "image2.png", "image1.png", "unrelated.txt"] {
            std::fs::write(root.join(name), b"test fixture").expect("fixture file");
        }
        let result = open_target(&root.join("image10.png"));
        std::fs::remove_dir_all(&root).expect("cleanup folder");
        let (files, selected) = result.expect("index images");
        let names: Vec<_> = files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, ["image1.png", "image2.png", "image10.png"]);
        assert_eq!(selected, Some(2));
    }

    #[test]
    fn rejects_missing_target() {
        assert!(open_target(Path::new("Z:/focusview/nonexistent-image.png")).is_err());
    }
}
