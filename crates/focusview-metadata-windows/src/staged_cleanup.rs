//! Handle-based disposal of an unpublished, owned stage. No recursive deletion
//! and no pathname-only check/delete race. Extra/changed objects are retained.
use crate::{
    Result, check,
    info::{Proof, source::Guard},
};
use std::{
    fs::{self, File, OpenOptions},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{ERROR_DIR_NOT_EMPTY, HANDLE},
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FileDispositionInfo, SetFileInformationByHandle,
        },
    },
    core::HRESULT,
};

#[derive(Debug)]
pub(crate) struct Directory(File);
impl Directory {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .access_mode((FILE_READ_ATTRIBUTES | DELETE).0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(path)
            .map_err(|e| e.to_string())?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_dir()
            || metadata.file_attributes() & 4 != 0
            || focusview_file_identity::is_file_reparse_or_link(&file, &metadata)
        {
            return Err("Metadata stage directory became a link or excluded object.".into());
        }
        Ok(Self(file))
    }
    pub(crate) fn discard(
        &self,
        root: &Path,
        source_parent: &Path,
        proof: &Proof,
        cancel: &AtomicBool,
    ) -> Result<()> {
        check(cancel)?;
        if proof.path().parent() != Some(root)
            || !root
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.starts_with(".focusview-metadata-stage-"))
            || root.parent() != Some(source_parent)
        {
            return Err("Metadata stage cleanup refused an unexpected path.".into());
        }
        let mut entries = fs::read_dir(root).map_err(|e| e.to_string())?;
        let only = entries
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .ok_or("Metadata stage is missing; nothing was deleted.")?;
        if only.path() != proof.path() || entries.next().is_some() {
            return Err(
                "Metadata stage contains an unexpected object; everything was retained.".into(),
            );
        }
        drop(entries);
        let file = OpenOptions::new()
            .read(true)
            .access_mode((FILE_GENERIC_READ | DELETE).0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(proof.path())
            .map_err(|e| e.to_string())?;
        // This DELETE-capable handle denies further write/delete sharing. The
        // strong reader is compatible with it and proves the current contents.
        let mut guard = Guard::open(proof.path(), cancel)?;
        if guard.finish(cancel)? != *proof {
            return Err("Metadata stage changed; nothing was deleted.".into());
        }
        drop(guard);
        check(cancel)?;
        disposition(&file)?;
        drop(file);
        self.discard_after_file(cancel)
    }
    fn discard_after_file(&self, cancel: &AtomicBool) -> Result<()> {
        let not_empty = HRESULT::from_win32(ERROR_DIR_NOT_EMPTY.0);
        let mut delays = [8, 16, 32, 64, 128].into_iter();
        loop {
            match mark_for_deletion(&self.0) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let Some(delay) = delays.next().filter(|_| error.code() == not_empty) else {
                        return Err(format!("Cannot discard the owned metadata stage: {error}"));
                    };
                    // A reader can hold the already deleted file in the directory
                    // until its last handle closes. The held directory can only
                    // be removed when empty, so any late extra object is retained.
                    std::thread::sleep(Duration::from_millis(delay));
                    check(cancel)?;
                }
            }
        }
    }
    pub(crate) fn discard_empty(&self, root: &Path) -> Result<()> {
        if fs::read_dir(root)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
        {
            return Err(
                "Metadata recovery directory is not empty; its contents were retained.".into(),
            );
        }
        disposition(&self.0)
    }
}
pub(crate) fn disposition(file: &File) -> Result<()> {
    mark_for_deletion(file).map_err(|e| format!("Cannot discard the owned metadata stage: {e}"))
}

fn mark_for_deletion(file: &File) -> windows::core::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: a live DELETE-capable owned handle and the matching, fully sized
    // initialized structure. The API marks this held object, not a raced path.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
}
