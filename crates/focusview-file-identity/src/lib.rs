//! Attribute-only file identity and Windows reparse-tag classification.
//! Call explicitly during an admitted scan/check. No media contents, catalog,
//! watcher, decoder, model or GUI work.
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, Metadata},
    path::Path,
};

pub const FILE_ATTRIBUTE_REPARSE_POINT_BIT: u32 = 0x0000_0400;
pub const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
pub const IO_REPARSE_TAG_APPEXECLINK: u32 = 0x8000_001B;
pub const IO_REPARSE_TAG_ONEDRIVE: u32 = 0x8000_0021;
pub const IO_REPARSE_TAG_CLOUD: u32 = 0x9000_001A;
pub const IO_REPARSE_TAG_CLOUD_MASK: u32 = 0x0000_F000;

/// Returns `true` for genuine Microsoft Cloud Files (`IO_REPARSE_TAG_CLOUD`..`IO_REPARSE_TAG_CLOUD_F`)
/// and OneDrive (`IO_REPARSE_TAG_ONEDRIVE`) placeholder/hydration reparse tags.
pub const fn is_cloud_reparse_tag(tag: u32) -> bool {
    (tag & !IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD || tag == IO_REPARSE_TAG_ONEDRIVE
}

/// Returns `true` when `tag` is a redirection reparse point (symlink, mount point/junction,
/// app execution alias) or any unknown non-cloud reparse point that FocusView must refuse to follow.
pub const fn is_disallowed_reparse_tag(tag: u32) -> bool {
    !is_cloud_reparse_tag(tag)
}

/// Returns `true` if `path`/`metadata` is a symbolic link, directory junction/mount point,
/// app execution link, or any unknown non-cloud reparse point, while allowing Microsoft
/// Cloud Files / OneDrive placeholder and hydrated reparse tags.
pub fn is_reparse_or_link(path: &Path, metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        native::is_reparse_or_link(path, metadata)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// Same as [`is_reparse_or_link`], inspecting an already-opened [`File`] handle directly.
pub fn is_file_reparse_or_link(file: &File, metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        native::is_file_reparse_or_link(file, metadata)
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        false
    }
}

/// Atomically moves `staged` to `target` without replacing an existing destination file.
pub fn move_file_no_replace(staged: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        native::move_file_no_replace(staged, target)
    }
    #[cfg(not(windows))]
    {
        let _ = (staged, target);
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    volume: u64,
    file: [u8; 16],
    format: u8,
    birth_ns: u64,
}
impl FileIdentity {
    /// Exact OS object key, excluding editable/tunneled creation time. Unlike
    /// negating proves_different_file, incomparable API formats never match.
    /// Callers still own liveness/content checks; this is not a path reservation.
    pub fn same_file_object(self, other: Self) -> bool {
        self.valid()
            && other.valid()
            && self.format == other.format
            && self.volume == other.volume
            && self.file == other.file
    }
    /// Editable creation time cannot prove replacement at an unchanged path.
    /// Different API formats are incomparable and retain path behavior.
    /// Full-key equality still includes birth time for conservative rename joins.
    pub fn proves_different_file(self, other: Self) -> bool {
        self.format == other.format && (self.volume != other.volume || self.file != other.file)
    }

    pub fn valid(&self) -> bool {
        match self.format {
            1 => self.file != [0; 16] && self.file != [255; 16],
            2 => {
                self.file[8..] == [0; 8]
                    && self.file[..8] != [0; 8]
                    && self.file[..8] != [255; 8]
                    && self.volume <= u32::MAX as u64
            }
            _ => false,
        }
    }
}

/// Unavailable/unsupported/racing identities retain ordinary path-based behavior.
/// The expected lstat prevents associating the key with a different scan stamp.
pub fn capture(path: &Path, expected: &Metadata) -> Option<FileIdentity> {
    if !path.is_absolute() || !expected.is_file() || expected.file_type().is_symlink() {
        return None;
    }
    #[cfg(windows)]
    return native::capture(path, expected);
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        fs::OpenOptions,
        mem::MaybeUninit,
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::{AsRawHandle, RawHandle},
        },
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo, FileIdInfo, FindClose,
            FindFirstFileW, GetFileInformationByHandle, GetFileInformationByHandleEx, MoveFileW,
            WIN32_FIND_DATAW,
        },
    };

    pub(super) fn move_file_no_replace(staged: &Path, target: &Path) -> std::io::Result<()> {
        let encode = |p: &Path| -> std::io::Result<Vec<u16>> {
            let mut wide: Vec<u16> = p.as_os_str().encode_wide().collect();
            if wide.is_empty() || wide.contains(&0) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Path contains interior NUL",
                ));
            }
            wide.push(0);
            Ok(wide)
        };
        let from = encode(staged)?;
        let to = encode(target)?;
        // SAFETY: NUL-terminated UTF-16 paths; MoveFileW never replaces an existing file.
        if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn handle_disallowed_reparse(handle: RawHandle) -> Option<bool> {
        let mut info = MaybeUninit::<FILE_ATTRIBUTE_TAG_INFO>::uninit();
        // SAFETY: live handle and correctly sized/aligned writable output structure.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileAttributeTagInfo,
                info.as_mut_ptr().cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        };
        if ok == 0 {
            return None;
        }
        // SAFETY: `GetFileInformationByHandleEx` reported non-zero success.
        let info = unsafe { info.assume_init() };
        if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
            Some(false)
        } else {
            Some(is_disallowed_reparse_tag(info.ReparseTag))
        }
    }

    pub(super) fn is_file_reparse_or_link(file: &File, metadata: &Metadata) -> bool {
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
            return false;
        }
        handle_disallowed_reparse(file.as_raw_handle()).unwrap_or(true)
    }

    pub(super) fn is_reparse_or_link(path: &Path, metadata: &Metadata) -> bool {
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
            return false;
        }
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            && let Some(disallowed) = handle_disallowed_reparse(file.as_raw_handle())
        {
            return disallowed;
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) {
            return true;
        }
        // Trim trailing directory separator (except drive root like `C:\`) so FindFirstFileW targets the entry itself.
        while wide.len() > 3 && matches!(wide.last().copied(), Some(92 | 47)) {
            wide.pop();
        }
        wide.push(0);
        let mut data = MaybeUninit::<WIN32_FIND_DATAW>::uninit();
        // SAFETY: NUL-terminated UTF-16 path and valid writable WIN32_FIND_DATAW buffer.
        let find = unsafe { FindFirstFileW(wide.as_ptr(), data.as_mut_ptr()) };
        if find == INVALID_HANDLE_VALUE {
            return true;
        }
        // SAFETY: valid search handle returned by FindFirstFileW.
        unsafe {
            let _ = FindClose(find);
        }
        // SAFETY: FindFirstFileW succeeded and initialized WIN32_FIND_DATAW.
        let data = unsafe { data.assume_init() };
        if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT_BIT == 0 {
            false
        } else {
            is_disallowed_reparse_tag(data.dwReserved0)
        }
    }

    pub(super) fn capture(path: &Path, expected: &Metadata) -> Option<FileIdentity> {
        if expected.file_attributes() & 0x4 != 0 || is_reparse_or_link(path, expected) {
            return None;
        }
        // access_mode overrides GENERIC_READ: this requests attributes, not photo
        // data. OPEN_REPARSE_POINT plus the reparse-tag check rejects links while
        // permitting cloud-sync files without triggering hydration.
        let file = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let actual = file.metadata().ok()?;
        if !actual.is_file()
            || actual.file_attributes() & 0x4 != 0
            || is_file_reparse_or_link(&file, &actual)
            || actual.len() != expected.len()
            || actual.modified().ok()? != expected.modified().ok()?
            || actual.created().ok()? != expected.created().ok()?
        {
            return None;
        }
        let birth_ns = actual
            .created()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos()
            .try_into()
            .ok()?;
        let handle = file.as_raw_handle();
        let mut info = MaybeUninit::<FILE_ID_INFO>::uninit();
        // SAFETY: live owned handle, correctly sized/aligned writable output;
        // the initialized structure is read only after the API reports success.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                info.as_mut_ptr().cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        let identity = if ok != 0 {
            // SAFETY: the successful call filled the complete output structure.
            let info = unsafe { info.assume_init() };
            FileIdentity {
                volume: info.VolumeSerialNumber,
                file: info.FileId.Identifier,
                format: 1,
                birth_ns,
            }
        } else {
            // Only unsupported filesystem/API errors allow the older 64-bit
            // form; access/race failures must not manufacture a different key.
            if !matches!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(1 | 50 | 87)
            ) {
                return None;
            }
            let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
            // SAFETY: same live handle and fully sized/aligned output as above.
            if unsafe { GetFileInformationByHandle(handle, info.as_mut_ptr()) } == 0 {
                return None;
            }
            // SAFETY: the successful call filled the complete output structure.
            let info = unsafe { info.assume_init() };
            let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            let mut file = [0; 16];
            file[..8].copy_from_slice(&id.to_le_bytes());
            FileIdentity {
                volume: u64::from(info.dwVolumeSerialNumber),
                file,
                format: 2,
                birth_ns,
            }
        };
        identity.valid().then_some(identity)
    }
}

#[cfg(test)]
mod tests;
