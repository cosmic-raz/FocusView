use crate::{Catalog, Entry, Limits, MediaPolicy, Result, path_key};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

pub(crate) fn excluded(path: &Path, meta: &fs::Metadata) -> bool {
    if focusview_file_identity::is_reparse_or_link(path, meta) {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x4 != 0 {
            return true;
        }
    }
    false
}
pub(crate) fn modified(meta: &fs::Metadata) -> (u64, u32) {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| {
            (d.as_millis().min(u64::MAX as u128) as u64, d.subsec_nanos())
        })
}
/// Enumeration metadata is only a candidate. A live owned handle must agree;
/// an unavailable key requires a fresh lstat before path-based fallback.
pub(crate) fn file_observation(
    path: &Path,
    meta: fs::Metadata,
    from_directory: bool,
) -> Result<(fs::Metadata, Option<focusview_file_identity::FileIdentity>)> {
    let identity = focusview_file_identity::capture(path, &meta);
    if identity.is_some() || !from_directory {
        return Ok((meta, identity));
    }
    let fresh = fs::symlink_metadata(path)
        .map_err(|e| format!("Source changed during enumeration; catalog unchanged: {e}"))?;
    if !fresh.is_file() || excluded(path, &fresh) {
        return Err("Source became a link, excluded file or non-file; catalog unchanged.".into());
    }
    let identity = focusview_file_identity::capture(path, &fresh);
    Ok((fresh, identity))
}
pub(crate) fn rebuild(
    catalog: &Catalog,
    requested: &Path,
    policy: &MediaPolicy,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Catalog> {
    refresh(
        catalog,
        requested,
        None,
        ScanConfig {
            policy,
            limits,
            cancel,
            progress,
        },
    )
}
pub(crate) fn reconcile_paths(
    catalog: &Catalog,
    requested: &Path,
    paths: Vec<std::path::PathBuf>,
    policy: &MediaPolicy,
    limits: Limits,
    cancel: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Catalog> {
    if paths.is_empty() || paths.len() > 256 {
        return Err("Request 1–256 settled watch paths; reconcile the root after overflow.".into());
    }
    if !catalog
        .roots
        .iter()
        .any(|r| path_key(r) == path_key(requested))
    {
        return Err("Watched root was removed; stale hint ignored.".into());
    }
    refresh(
        catalog,
        requested,
        Some(paths),
        ScanConfig {
            policy,
            limits,
            cancel,
            progress,
        },
    )
}
struct ScanConfig<'a> {
    policy: &'a MediaPolicy,
    limits: Limits,
    cancel: &'a AtomicBool,
    progress: &'a AtomicUsize,
}
fn key_within(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|s| s.starts_with(if cfg!(windows) { '\\' } else { '/' }))
}
fn refresh(
    catalog: &Catalog,
    requested: &Path,
    paths: Option<Vec<std::path::PathBuf>>,
    config: ScanConfig<'_>,
) -> Result<Catalog> {
    let ScanConfig {
        policy,
        limits,
        cancel,
        progress,
    } = config;
    if !requested.is_absolute() {
        return Err("Choose an absolute library folder path.".into());
    }
    let metadata = fs::symlink_metadata(requested).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || excluded(requested, &metadata) {
        return Err("Choose an existing folder, not a link/reparse/system directory.".into());
    }
    let root = requested.canonicalize().map_err(|e| e.to_string())?;
    let key = path_key(&root);
    let incremental = paths.is_some();
    if incremental && key != path_key(requested) {
        return Err("Watched root identity changed; refresh the saved root explicitly.".into());
    }
    let mut scopes = paths.unwrap_or_else(|| vec![root.clone()]);
    for path in &mut scopes {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        if !crate::model::valid_path(path) || !crate::model::within(path, &root) {
            return Err("Watch path is outside its saved root; catalog unchanged.".into());
        }
        // Saved roots use canonical prefixes. Notifications may omit Windows'
        // verbatim prefix; preserve the hinted relative spelling under that root.
        let relative: std::path::PathBuf =
            path.components().skip(root.components().count()).collect();
        *path = root.join(relative);
        // A notification is a hint, not authority to follow a junction/symlink.
        // Missing ancestors are allowed for a deleted subtree; every remaining
        // ancestor up to the validated root must still be an ordinary directory.
        let mut ancestor = path.parent();
        while let Some(parent) = ancestor {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled; catalog unchanged.".into());
            }
            if !crate::model::within(parent, &root) {
                break;
            }
            match fs::symlink_metadata(parent) {
                Ok(meta) if !meta.is_dir() || excluded(parent, &meta) => {
                    return Err(
                        "Watch path ancestor became a link or non-directory; catalog unchanged."
                            .into(),
                    );
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(format!(
                        "Watch ancestor cannot be read; catalog unchanged: {e}"
                    ));
                }
            }
            ancestor = parent.parent();
        }
        if path_key(path).strip_prefix(&key).is_some_and(|tail| {
            tail.split(if cfg!(windows) { '\\' } else { '/' })
                .any(|part| part.starts_with(".focusview-"))
        }) {
            return Err("Internal work paths cannot be library watch scopes.".into());
        }
    }
    scopes.sort_by_cached_key(|p| path_key(p));
    let mut selected: Vec<(String, std::path::PathBuf)> = Vec::new();
    for path in scopes {
        let path_key = path_key(&path);
        if !selected
            .iter()
            .any(|(parent, _)| key_within(&path_key, parent))
        {
            selected.push((path_key, path));
        }
    }
    let affected = |path: &Path| {
        let key = path_key(path);
        selected.iter().any(|(scope, _)| key_within(&key, scope))
    };
    for old in &catalog.roots {
        if path_key(old) != key
            && (crate::model::within(&root, old) || crate::model::within(old, &root))
        {
            return Err(
                "That folder overlaps an indexed root. Remove the existing root first.".into(),
            );
        }
    }
    let old: HashMap<_, _> = catalog
        .entries
        .iter()
        .filter(|e| path_key(&e.root) == key && affected(&e.path))
        .map(|e| (path_key(&e.path), e))
        .collect();
    let authorized = crate::metadata_replacement::observe(
        catalog,
        |path| old.contains_key(&path_key(path)),
        cancel,
    )?;
    let mut next = catalog.clone();
    // Settled change hints invalidate GPS even when a writer restores the size
    // and mtime. A full/manual rebuild retains only matching-stamp records.
    if incremental {
        next.places
            .retain(|path, _| !selected.iter().any(|(scope, _)| key_within(path, scope)));
    }
    next.entries
        .retain(|e| path_key(&e.root) != key || !affected(&e.path));
    if !next.roots.iter().any(|r| path_key(r) == key) {
        next.roots.push(root.clone());
    }
    if next.roots.len() > 64 {
        return Err("At most 64 library roots are supported.".into());
    }
    let mut text: usize = next
        .entries
        .iter()
        .map(|e| (e.path.as_os_str().len() + e.root.as_os_str().len()) * 2)
        .sum();
    // Depth-first iterators bound open directories and pending paths; never collect a whole tree.
    let mut stack: Vec<(fs::ReadDir, usize)> = Vec::new();
    let mut pending = selected.iter();
    let mut inspected = 0usize;
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled; catalog unchanged.".into());
        }
        let (path, depth, hint, enumerated) = if let Some((children, depth)) = stack.last_mut() {
            let Some(item) = children.next() else {
                stack.pop();
                continue;
            };
            let entry = item
                .map_err(|e| format!("Folder could not be fully read; catalog unchanged: {e}"))?;
            // Windows DirEntry supplies these fields without a second path
            // query. Keep fresh directory checks and validate every admitted
            // file against its owned identity handle before trusting the stamp.
            #[cfg(windows)]
            let enumerated = entry.metadata().ok().filter(|meta| meta.is_file());
            #[cfg(not(windows))]
            let enumerated = None;
            (entry.path(), *depth, false, enumerated)
        } else if let Some((_, path)) = pending.next() {
            let depth = path_key(path)
                .strip_prefix(&key)
                .unwrap_or_default()
                .split(if cfg!(windows) { '\\' } else { '/' })
                .filter(|part| !part.is_empty())
                .count();
            (path.clone(), depth, true, None)
        } else {
            break;
        };
        inspected += 1;
        progress.store(inspected, Ordering::Relaxed);
        if inspected > limits.visited {
            return Err("Folder scan entry limit reached; catalog unchanged.".into());
        }
        if path.to_str().is_none_or(|s| s.len() > 32767) {
            return Err("Unsupported or overlong path; catalog unchanged.".into());
        }
        let from_directory = enumerated.is_some();
        let meta = match enumerated
            .map(Ok)
            .unwrap_or_else(|| fs::symlink_metadata(&path))
        {
            Ok(meta) => meta,
            Err(e) if incremental && hint && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(format!(
                    "Folder changed or access failed; catalog unchanged: {e}"
                ));
            }
        };
        if excluded(&path, &meta) {
            continue;
        }
        if meta.is_dir() {
            if path.file_name().is_some_and(|n| {
                n.to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with(".focusview-")
            }) {
                continue;
            }
            if depth > limits.depth {
                return Err("Folder depth limit reached; catalog unchanged.".into());
            }
            let child_dir = match fs::read_dir(&path) {
                Ok(dir) => dir,
                Err(e)
                    if depth >= 1 && !hint && e.kind() == std::io::ErrorKind::PermissionDenied =>
                {
                    continue;
                }
                Err(e) => {
                    return Err(format!("Cannot read child folder; catalog unchanged: {e}"));
                }
            };
            stack.push((child_dir, depth + 1));
        } else if meta.is_file()
            && let Some(kind) = policy.classify(&path)
        {
            if next.entries.len() >= limits.items {
                return Err(format!(
                    "Library is limited to {} items; catalog unchanged.",
                    limits.items
                ));
            }
            text = text.saturating_add((path.as_os_str().len() + root.as_os_str().len()) * 2);
            if text > limits.text_bytes {
                return Err("Library path budget exceeded; catalog unchanged.".into());
            }
            let (meta, identity) = file_observation(&path, meta, from_directory)?;
            let path_id = path_key(&path);
            let observed_prior = old.get(&path_id);
            let metadata_edit = observed_prior.is_some_and(|prior| matches!((prior.identity, identity), (Some(a), Some(b)) if authorized.get(&path_id).is_some_and(|r| r.admits(a, b))));
            let replaced = observed_prior.is_some_and(
                |old| matches!((old.identity, identity), (Some(a), Some(b)) if a.proves_different_file(b)),
            );
            if replaced {
                // Even a replacement with restored length/mtime must not keep
                // the previous file's consented GPS cache during a full scan.
                next.places.remove(&path_id);
            }
            let prior = observed_prior.filter(|_| {
                // A proved replacement at the same pathname is a different
                // file. Legacy/unsupported keys retain path-based behavior.
                !replaced || metadata_edit
            });
            let (modified_ms, modified_subsec_ns) = modified(&meta);
            let unchanged = !metadata_edit
                && prior.is_some_and(|e| {
                    e.bytes == meta.len()
                        && e.modified_ms == modified_ms
                        && e.modified_subsec_ns == modified_subsec_ns
                });
            next.entries.push(Entry {
                path,
                root: root.clone(),
                bytes: meta.len(),
                modified_ms,
                modified_subsec_ns,
                created_ms: meta
                    .created()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64),
                metadata: if unchanged {
                    prior.unwrap().metadata.clone()
                } else {
                    Default::default()
                },
                identity,
                kind,
                rating: prior.map_or(0, |e| e.rating),
                tags: prior.map_or_else(Vec::new, |e| e.tags.clone()),
            });
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled; catalog unchanged.".into());
    }
    next.roots.sort_by_cached_key(|p| path_key(p));
    next.entries.sort_by_cached_key(|e| path_key(&e.path));
    crate::identities::relink(catalog, &mut next, &root, cancel)?;
    crate::metadata_replacement::consume(&mut next, &authorized)?;
    if next.entries.iter().any(|e| e.identity.is_some()) {
        next.schema = next.schema.max(4);
    }
    next.prune_albums();
    next.validate(limits)?;
    Ok(next)
}
