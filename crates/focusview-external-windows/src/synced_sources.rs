//! Explicit discovery of existing local synced photo folders. No provider API,
//! media enumeration, authentication or catalog mutation.
use crate::{Result, check};
use focusview_ordering::{ordinal_compare, ordinal_key};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub const MAX_ROOTS: usize = 64;
const MAX_PATH: usize = 32767;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Provider {
    OneDrive,
    ICloud,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub provider: Provider,
    pub name: String,
    pub path: PathBuf,
}
#[derive(Default)]
pub struct Inputs {
    pub profile: Option<PathBuf>,
    pub pictures: Option<PathBuf>,
    pub one_drive: Vec<PathBuf>,
    pub limited: bool,
}
#[derive(Default)]
pub struct Discovery {
    pub sources: Vec<Source>,
    pub limited: bool,
}
fn normalize(path: &Path) -> Option<PathBuf> {
    let text = path.to_str()?;
    if text.trim().is_empty()
        || text.contains('\0')
        || !path.is_absolute()
        || text.encode_utf16().take(MAX_PATH + 1).count() > MAX_PATH
    {
        return None;
    }
    let mut result = std::path::absolute(path).ok()?;
    // Keep volume/share roots while removing the final directory separator.
    if result.parent().is_some() {
        let text = result.to_str()?.trim_end_matches(std::path::is_separator);
        result = PathBuf::from(text);
    }
    Some(result)
}
fn key(path: &Path) -> Vec<u16> {
    ordinal_key(path.to_str().unwrap_or_default())
}
fn within(path: &Path, root: &Path) -> bool {
    let path = key(path);
    let root = key(root);
    path == root
        || (path.starts_with(&root)
            && (root
                .last()
                .is_some_and(|&x| x == b'\\' as u16 || x == b'/' as u16)
                || path
                    .get(root.len())
                    .is_some_and(|&x| x == b'\\' as u16 || x == b'/' as u16)))
}
/// Bounded, deterministic policy with injected existence checks. Normalization
/// is lexical; only the supplied callback may access a directory.
pub fn discover_with(
    inputs: Inputs,
    cancel: &AtomicBool,
    mut exists: impl FnMut(&Path) -> bool,
) -> Result<Discovery> {
    check(cancel)?;
    let limited = inputs.limited || inputs.one_drive.len() > MAX_ROOTS;
    let mut paths = BTreeMap::new();
    let mut roots = std::collections::BTreeSet::new();
    {
        let mut add = |provider, name: String, path: PathBuf| {
            if let Some(path) = normalize(&path) {
                let key = key(&path);
                if !paths.contains_key(&key) && exists(&path) {
                    paths.insert(
                        key,
                        Source {
                            provider,
                            name,
                            path,
                        },
                    );
                }
            }
        };
        for path in inputs.one_drive.into_iter().take(MAX_ROOTS) {
            check(cancel)?;
            let Some(root) = normalize(&path) else {
                continue;
            };
            if !roots.insert(key(&root)) {
                continue;
            }
            let account = root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            for folder in ["Photos", "Pictures", "Camera Roll"] {
                check(cancel)?;
                let account =
                    if account.trim().is_empty() || ordinal_compare(account, "OneDrive").is_eq() {
                        "OneDrive"
                    } else {
                        account
                    };
                add(
                    Provider::OneDrive,
                    format!("{account} {folder}"),
                    root.join(folder),
                );
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(pictures) = inputs.pictures.as_deref().and_then(normalize) {
        let container = pictures.join("iCloud Photos");
        let photos = container.join("Photos");
        check(cancel)?;
        candidates.push(if exists(&photos) { photos } else { container });
    }
    if let Some(profile) = inputs.profile.as_deref().and_then(normalize) {
        candidates.extend([
            profile.join("iCloudPhotos/Photos"),
            profile.join("iCloud Photos/Photos"),
        ]);
    }
    for path in candidates {
        check(cancel)?;
        let Some(path) = normalize(&path) else {
            continue;
        };
        let key = key(&path);
        if !paths.contains_key(&key) && exists(&path) {
            paths.insert(
                key,
                Source {
                    provider: Provider::ICloud,
                    name: "iCloud Photos".into(),
                    path,
                },
            );
        }
    }
    let mut candidates: Vec<_> = paths.into_values().collect();
    candidates.sort_by(|a, b| {
        a.provider
            .cmp(&b.provider)
            .then_with(|| {
                a.path
                    .to_str()
                    .unwrap_or_default()
                    .encode_utf16()
                    .count()
                    .cmp(&b.path.to_str().unwrap_or_default().encode_utf16().count())
            })
            .then_with(|| {
                ordinal_compare(
                    a.path.to_str().unwrap_or_default(),
                    b.path.to_str().unwrap_or_default(),
                )
            })
    });
    let mut sources: Vec<Source> = Vec::new();
    for candidate in candidates {
        check(cancel)?;
        if !sources
            .iter()
            .any(|p| p.provider == candidate.provider && within(&candidate.path, &p.path))
        {
            sources.push(candidate);
        }
    }
    sources.sort_by(|a, b| {
        a.provider
            .cmp(&b.provider)
            .then_with(|| ordinal_compare(&a.name, &b.name))
            .then_with(|| {
                ordinal_compare(
                    a.path.to_str().unwrap_or_default(),
                    b.path.to_str().unwrap_or_default(),
                )
            })
    });
    check(cancel)?;
    Ok(Discovery { sources, limited })
}
/// Call only from an explicitly requested worker. This reads configured folder
/// locations and attributes, never photo contents or account credentials.
pub fn discover(cancel: &AtomicBool) -> Result<Discovery> {
    #[cfg(windows)]
    {
        discover_with(crate::native::synced_inputs(cancel)?, cancel, Path::is_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = cancel;
        Err("Local synced-folder discovery requires Windows.".into())
    }
}
#[cfg(test)]
#[path = "synced_sources_tests.rs"]
mod tests;
