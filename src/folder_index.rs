//! Background, shallow, cancellable folder enumeration for the Windows viewer.
//! Never block the UI thread scanning large image directories or sorting names.
use crate::catalog::{is_supported, natural_cmp};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

/// Guard against unbounded memory use from adversarial/huge directories.
pub const MAX_SCAN_ENTRIES: usize = 250_000;

#[derive(Debug)]
pub struct FolderRequest {
    pub generation: u64,
    pub target: PathBuf,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileFacts {
    pub bytes: u64,
    pub modified: Option<std::time::SystemTime>,
    pub created: Option<std::time::SystemTime>,
}

#[derive(Clone, Copy, Debug)]
pub struct DriveSpace {
    pub letter: char,
    pub available: u64,
}

#[derive(Debug)]
pub struct FolderSnapshot {
    pub directory: PathBuf,
    pub directories: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Aligned with files; collected off the UI thread for metadata sorting.
    pub facts: Vec<FileFacts>,
    pub drive_space: Option<DriveSpace>,
    pub selected: Option<usize>,
    /// True only if the original open target was a file (not a directory).
    /// The UI uses this to reconcile the independently decoded first preview.
    pub explicit_file: bool,
}

#[derive(Debug)]
pub struct FolderResult {
    pub generation: u64,
    pub result: Result<FolderSnapshot, String>,
}

/// Shallow indexing can be cancelled at each filesystem entry and before/after
/// natural sort. Cancellation returns None rather than an error/toast.
fn scan_target<F, P>(
    target: &Path,
    mut cancelled: F,
    mut on_progress: P,
) -> Result<Option<FolderSnapshot>, String>
where
    F: FnMut() -> bool,
    P: FnMut(usize),
{
    if cancelled() {
        return Ok(None);
    }

    let (directory, requested_file) = if target.is_dir() {
        (target.canonicalize().map_err(|e| e.to_string())?, None)
    } else if target.is_file() && is_supported(target) {
        let absolute = target.canonicalize().map_err(|e| e.to_string())?;
        let parent = absolute.parent().ok_or("Image has no parent directory")?;
        (parent.to_path_buf(), Some(absolute))
    } else {
        return Err("Not a supported image or directory".into());
    };

    if cancelled() {
        return Ok(None);
    }
    let entries = std::fs::read_dir(&directory).map_err(|e| e.to_string())?;
    let mut directories = Vec::new();
    let mut images = Vec::new();
    let mut visited = 0usize;
    // Deterministic native acceptance aid. Only debug builds recognize this
    // explicitly opted-in worker delay; optimized release builds do not.
    #[cfg(debug_assertions)]
    let diagnostic_delay_ms = std::env::var("FOCUSVIEW_DEBUG_INDEX_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0)
        .min(40);

    for item in entries {
        if cancelled() {
            return Ok(None);
        }
        visited += 1;
        if visited > MAX_SCAN_ENTRIES {
            return Err(format!(
                "Directory contains more than {MAX_SCAN_ENTRIES} entries; bounded index refused"
            ));
        }
        let item = item.map_err(|e| e.to_string())?;
        // A save/rename may remove an entry while enumerating; a concurrent
        // notification schedules another scan. Never discard the whole folder
        // just because an unrelated file disappeared between these reads.
        let metadata = match item.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.to_string()),
        };
        let entry_path = item.path();
        if focusview_file_identity::is_reparse_or_link(&entry_path, &metadata) {
            continue;
        }
        let kind = metadata.file_type();
        if kind.is_file() {
            if is_supported(&entry_path) {
                images.push((
                    entry_path,
                    FileFacts {
                        bytes: metadata.len(),
                        modified: metadata.modified().ok(),
                        created: metadata.created().ok(),
                    },
                ));
            }
        } else if kind.is_dir()
            && !kind.is_symlink()
            && !item
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with(".focusview-")
        {
            directories.push(item.path());
        }
        if visited.is_multiple_of(128) {
            #[cfg(debug_assertions)]
            if diagnostic_delay_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(diagnostic_delay_ms));
            }
            on_progress(visited);
        }
    }
    on_progress(visited);
    if cancelled() {
        return Ok(None);
    }

    images.sort_by(|a, b| {
        natural_cmp(
            &a.0.file_name().unwrap_or_default().to_string_lossy(),
            &b.0.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
    let (images, facts): (Vec<PathBuf>, Vec<FileFacts>) = images.into_iter().unzip();

    if cancelled() {
        return Ok(None);
    }
    directories.sort_by(|a, b| {
        natural_cmp(
            &a.file_name().unwrap_or_default().to_string_lossy(),
            &b.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
    let explicit_file = requested_file.is_some();
    let selected = match requested_file {
        Some(requested) => {
            let position = images
                .iter()
                .position(|p| p == &requested)
                .ok_or_else(|| "The requested image disappeared during indexing".to_string())?;
            Some(position)
        }
        None => (!images.is_empty()).then_some(0),
    };
    let drive_space = drive_space(&directory);
    if cancelled() {
        return Ok(None);
    }
    Ok(Some(FolderSnapshot {
        directory,
        directories,
        files: images,
        facts,
        drive_space,
        selected,
        explicit_file,
    }))
}

#[cfg(windows)]
fn drive_space(directory: &Path) -> Option<DriveSpace> {
    use std::path::{Component, Prefix};
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
    use windows::core::PCWSTR;

    let Component::Prefix(prefix) = directory.components().next()? else {
        return None;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return None;
    };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    let root = PCWSTR(root.as_ptr());
    // DRIVE_FIXED is the Win32 drive-type value 3. Ignore mapped/network
    // drives and removable media to avoid extra I/O outside the folder scan.
    // SAFETY: root is a terminated local array kept alive for both calls.
    if unsafe { GetDriveTypeW(root) } != 3 {
        return None;
    }
    let mut available = 0;
    // SAFETY: the output lives through the call and the unused outputs are null.
    unsafe { GetDiskFreeSpaceExW(root, Some(&mut available), None, None) }.ok()?;
    Some(DriveSpace {
        letter: char::from(letter),
        available,
    })
}

#[cfg(not(windows))]
fn drive_space(_: &Path) -> Option<DriveSpace> {
    None
}

#[path = "folder_index_runtime.rs"]
mod runtime;
#[cfg(test)]
pub(crate) use runtime::controlled;
pub use runtime::{Requests, start_worker};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_folder_still_exposes_sorted_child_directories() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("fv-children-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(root.join("child10")).unwrap();
        std::fs::create_dir_all(root.join("child2")).unwrap();
        std::fs::write(root.join("not-an-image.txt"), b"ignored").unwrap();
        let result = scan_target(&root, || false, |_| {}).unwrap().unwrap();
        assert!(result.files.is_empty());
        assert_eq!(result.selected, None);
        assert!(result.directory.is_absolute());
        assert_eq!(result.directories.len(), 2);
        assert!(result.directories[0].ends_with("child2"));
        assert!(result.directories[1].ends_with("child10"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancellation_never_publishes_a_partial_folder() {
        let result = scan_target(Path::new("."), || true, |_| panic!("no progress expected"))
            .expect("cancellation is not an error");
        assert!(result.is_none());
    }

    #[test]
    fn directory_with_image_extension_is_still_a_directory() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "focusview-folder-ext-{}-{nonce}",
            std::process::id()
        ));
        let directory = root.join("collection.png");
        std::fs::create_dir_all(&directory).expect("fixture directory");
        std::fs::write(directory.join("image3.png"), b"test").expect("fixture image");
        let indexed = scan_target(&directory, || false, |_| {}).expect("index");
        std::fs::remove_dir_all(&root).expect("cleanup");
        let snapshot = indexed.expect("complete snapshot");
        assert_eq!(snapshot.files.len(), 1);
        assert_eq!(snapshot.selected, Some(0));
        assert!(!snapshot.explicit_file);
    }

    #[test]
    fn large_folder_is_naturally_sorted_and_tracks_target() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("focusview-folder-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).expect("fixture directory");
        for i in 0..1200 {
            std::fs::write(root.join(format!("image{i}.png")), b"fixture")
                .expect("fixture image path");
        }
        std::fs::write(root.join("not-an-image.txt"), b"ignored").expect("ignored fixture");
        let target = root.join("image1000.png");
        let indexed = scan_target(&target, || false, |_| {}).expect("index");
        std::fs::remove_dir_all(&root).expect("cleanup");
        let snapshot = indexed.expect("complete");
        assert_eq!(snapshot.files.len(), 1200);
        assert_eq!(snapshot.selected, Some(1000));
        assert!(snapshot.explicit_file);
        assert!(snapshot.files[0].ends_with("image0.png"));
        assert!(snapshot.files[11].ends_with("image11.png"));
        assert!(snapshot.files[1199].ends_with("image1199.png"));
    }

    #[test]
    fn newest_folder_generation_wins_in_background_worker() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "focusview-folder-gate-{}-{nonce}",
            std::process::id()
        ));
        let old = root.join("old");
        let newer = root.join("newer");
        std::fs::create_dir_all(&old).expect("old fixture");
        std::fs::create_dir_all(&newer).expect("new fixture");
        for i in 0..400 {
            std::fs::write(old.join(format!("image{i}.png")), b"fixture")
                .expect("old image fixture");
        }
        std::fs::write(newer.join("image1.png"), b"fixture").expect("new image fixture");

        let context = eframe::egui::Context::default();
        let (sender, receiver, ticket, _) = start_worker(context);
        ticket.store(1, Ordering::Release);
        sender
            .send(FolderRequest {
                generation: 1,
                target: old,
            })
            .expect("old queued");
        ticket.store(2, Ordering::Release);
        sender
            .send(FolderRequest {
                generation: 2,
                target: newer,
            })
            .expect("new queued");

        let mut found_newer = false;
        for _ in 0..3 {
            let result = receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("background result");
            if result.generation == 2 {
                let folder = result.result.expect("new folder index");
                assert_eq!(folder.files.len(), 1);
                assert_eq!(folder.selected, Some(0));
                assert!(!folder.explicit_file);
                found_newer = true;
                break;
            }
        }
        drop(sender);
        std::fs::remove_dir_all(root).expect("fixture cleanup");
        assert!(found_newer);
    }

    #[test]
    fn selected_preview_completes_while_folder_scan_is_deliberately_parked() {
        use crate::decoder::{self, DecodeRequest};
        use crate::model::Pane;
        use image::{ImageFormat, Rgba, RgbaImage};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("focusview-parallel-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).expect("fixture directory");
        for i in 0..128 {
            std::fs::write(root.join(format!("image{i}.png")), b"stub").expect("fixture path");
        }
        let selected = root.join("image64.png");
        RgbaImage::from_pixel(8, 8, Rgba([245, 85, 26, 255]))
            .save_with_format(&selected, ImageFormat::Png)
            .expect("valid selected image");

        let (parked_tx, parked_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let scan_path = selected.clone();
        let scan = std::thread::spawn(move || {
            let mut parked = false;
            scan_target(
                &scan_path,
                || false,
                |count| {
                    if count >= 128 && !parked {
                        parked = true;
                        parked_tx.send(()).expect("park signal");
                        release_rx.recv().expect("release scan");
                    }
                },
            )
        });
        parked_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("scan parked");

        let context = eframe::egui::Context::default();
        let (decode_tx, decode_rx, latest, _prefetch) = decoder::start_worker(context);
        latest[Pane::Primary.index()].store(1, Ordering::Release);
        decode_tx
            .send(DecodeRequest {
                pane: Pane::Primary,
                generation: 1,
                path: selected,
            })
            .expect("queue immediate selected preview");

        let result = decode_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("selected preview while folder scan is pending");
        assert!(result.frame.is_ok());
        assert_eq!(result.frame.expect("decoded preview").width, 8);

        release_tx.send(()).expect("release scanner");
        let snapshot = scan
            .join()
            .expect("scanner thread")
            .expect("scan successful")
            .expect("scan complete");
        assert_eq!(snapshot.files.len(), 128);
        assert!(snapshot.explicit_file);
        assert_eq!(snapshot.selected, Some(64));
        drop(decode_tx);
        std::fs::remove_dir_all(&root).expect("fixture cleanup");
    }

    #[test]
    fn mid_enumeration_cancellation_aborts_without_result() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "focusview-cancel-folder-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).expect("fixture directory");
        for i in 0..350 {
            std::fs::write(root.join(format!("image{i}.png")), b"fixture")
                .expect("fixture image path");
        }
        let mut checked = 0;
        let indexed = scan_target(
            &root,
            || {
                checked += 1;
                checked > 100
            },
            |_| {},
        )
        .expect("cancelled scan");
        std::fs::remove_dir_all(&root).expect("cleanup");
        assert!(indexed.is_none());
        assert!(checked > 100);
    }
}
