use super::*;
use std::{ffi::OsString, os::windows::ffi::OsStringExt};

#[derive(serde::Deserialize)]
struct Reference {
    cases: Vec<Case>,
}
#[derive(serde::Deserialize)]
struct Case {
    id: String,
    left: Vec<u16>,
    right: Vec<u16>,
    same: bool,
}

#[test]
fn path_identity_matches_actual_original_folder_changes_without_losing_utf16() {
    let reference: Reference = serde_json::from_str(include_str!(
        "../tools/reference/ordering/ordinal-path-golden.json"
    ))
    .unwrap();
    assert_eq!(reference.cases.len(), 17);
    let mismatches: Vec<_> = reference
        .cases
        .into_iter()
        .filter_map(|case| {
            let left = PathBuf::from(OsString::from_wide(&case.left));
            let right = PathBuf::from(OsString::from_wide(&case.right));
            let actual = same_path(&left, &right);
            (actual != case.same).then_some((case.id, case.same, actual))
        })
        .collect();
    assert!(
        mismatches.is_empty(),
        "Original FolderChangeSet identity mismatches: {mismatches:?}"
    );
}

#[test]
fn unicode_watch_hints_map_only_the_original_ordinal_identity() {
    let mut changes = ChangeSet::full(PathBuf::from(r"C:\Photos"));
    changes.full = false;
    changes.changed.insert(PathBuf::from(r"C:\Photos\Σ.png"));
    changes.changed.insert(PathBuf::from(r"C:\Photos\K.png"));
    changes.renames.push((
        PathBuf::from(r"C:\Photos\Σ.png"),
        PathBuf::from(r"C:\Photos\renamed.png"),
    ));
    assert!(changes.affects(Path::new(r"C:\Photos\ς.png")));
    assert!(!changes.affects(Path::new(r"C:\Photos\K.png")));
    assert_eq!(
        changes.mapped(Path::new(r"C:\Photos\ς.png")),
        PathBuf::from(r"C:\Photos\renamed.png")
    );
    assert_eq!(
        changes.mapped(Path::new(r"C:\Photos\K.png")),
        PathBuf::from(r"C:\Photos\K.png")
    );
    assert!(same_path(
        Path::new(r"\\?\UNC\Server\Share\Σ.png"),
        Path::new("//server/share/ς.png")
    ));
    assert!(same_path(
        Path::new(r"\\?\C:\Photos\Σ.png"),
        Path::new("c:/photos/ς.png")
    ));
}
