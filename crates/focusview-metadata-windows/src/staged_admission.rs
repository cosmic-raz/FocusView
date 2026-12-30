//! Conservative layout inspection and exact permissions on an OWNED stage.
//! No source bytes, permissions, attributes or streams are changed here.
use crate::{
    Result, check,
    info::{Proof, source::Guard},
};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
    sync::atomic::AtomicBool,
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FindClose, FindFirstStreamW, FindNextStreamW,
            FindStreamInfoStandard, GetDriveTypeW, GetFileInformationByHandle,
            GetVolumeInformationByHandleW, WIN32_FIND_STREAM_DATA,
        },
    },
    core::PCWSTR,
};

// Exact read-only Windows ABI; avoids adding a broad Security feature closure.
// https://learn.microsoft.com/en-us/windows/win32/api/securitybaseapi/nf-securitybaseapi-getfilesecurityw
#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetFileSecurityW(
        path: *const u16,
        information: u32,
        descriptor: *mut c_void,
        bytes: u32,
        needed: *mut u32,
    ) -> i32;
    fn SetFileSecurityW(path: *const u16, information: u32, descriptor: *const c_void) -> i32;
}
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut value = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if value.contains(&0) || value.len() > 32767 {
        return Err("Metadata layout path is invalid.".into());
    }
    value.push(0);
    Ok(value)
}
fn security(path: &Path) -> Result<Vec<u32>> {
    let path = wide(path)?;
    let mut needed = 0;
    // OWNER | GROUP | DACL, with no privilege elevation or SACL request.
    // SAFETY: terminated path and live writable length; null/zero size query.
    let first = unsafe { GetFileSecurityW(path.as_ptr(), 7, std::ptr::null_mut(), 0, &mut needed) };
    if first != 0
        || std::io::Error::last_os_error().raw_os_error() != Some(122)
        || !(20..=65536).contains(&needed)
    {
        return Err("Metadata edit cannot inspect bounded file permissions.".into());
    }
    let mut descriptor = vec![0u32; (needed as usize).div_ceil(4)];
    let capacity = descriptor.len() as u32 * 4;
    // SAFETY: aligned initialized allocation, in bytes; native output and length
    // stay alive. No pointer into the descriptor is dereferenced by Rust.
    if unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            7,
            descriptor.as_mut_ptr().cast(),
            capacity,
            &mut needed,
        )
    } == 0
        || needed > capacity
    {
        return Err("Metadata edit cannot inspect current file permissions.".into());
    }
    descriptor.truncate((needed as usize).div_ceil(4));
    Ok(descriptor)
}

/// Preserve the source's complete owner/group/DACL descriptor on this proved
/// private copy, including explicit/inherited ACE flags and protection bits.
/// SetSecurityInfo automatically merges inherited ACEs; the older documented
/// SetFileSecurityW API is needed for an exact descriptor copy. The target is
/// held without write/delete sharing throughout the path-based call and proof.
/// No privilege is enabled, no SACL is read, and any refusal retains the stage.
pub(super) fn preserve_security(
    original: &Proof,
    stage: &Proof,
    cancel: &AtomicBool,
) -> Result<()> {
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ,
    };
    check(cancel)?;
    let mut source = Guard::open(original.path(), cancel)?;
    if source.proof() != original {
        return Err("Metadata permission source changed.".into());
    }
    let expected = security(original.path())?;
    if security(stage.path())? == expected {
        source.finish(cancel)?;
        return Ok(());
    }
    // WRITE_DAC|WRITE_OWNER are only requested on the newly owned stage. Share
    // rules concern data access; the setter can open security access while this
    // held file still prevents pathname replacement and concurrent data writes.
    let held = OpenOptions::new()
        .read(true)
        .access_mode(FILE_GENERIC_READ.0 | 0x0004_0000 | 0x0008_0000)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(stage.path())
        .map_err(|e| e.to_string())?;
    let mut copy = Guard::open(stage.path(), cancel)?;
    if copy.proof() != stage {
        return Err("Metadata permission stage changed.".into());
    }
    let target = wide(stage.path())?;
    check(cancel)?;
    // SAFETY: terminated path reserved by a live non-delete-sharing handle;
    // aligned complete OS-produced self-relative descriptor remains alive. Only
    // OWNER|GROUP|DACL of this private file are set; the source is read-only.
    if unsafe { SetFileSecurityW(target.as_ptr(), 7, expected.as_ptr().cast()) } == 0 {
        return Err(format!(
            "Cannot preserve permissions on the metadata copy: {}",
            std::io::Error::last_os_error()
        ));
    }
    if security(original.path())? != expected || security(stage.path())? != expected {
        return Err("Metadata permissions did not copy exactly; the original is unchanged.".into());
    }
    source.finish(cancel)?;
    copy.finish(cancel)?;
    drop(held);
    Ok(())
}
struct Streams(HANDLE);
impl Drop for Streams {
    fn drop(&mut self) {
        let _ = unsafe { FindClose(self.0) };
    }
}
fn only_default_stream(path: &Path) -> Result<()> {
    let path = wide(path)?;
    let mut data = WIN32_FIND_STREAM_DATA::default();
    // SAFETY: terminated path and correctly sized/aligned output, standard level.
    let handle = Streams(
        unsafe {
            FindFirstStreamW(
                PCWSTR(path.as_ptr()),
                FindStreamInfoStandard,
                (&mut data as *mut WIN32_FIND_STREAM_DATA).cast(),
                None,
            )
        }
        .map_err(|e| e.to_string())?,
    );
    let stream_name = |entry: &WIN32_FIND_STREAM_DATA| -> Result<String> {
        let end = entry
            .cStreamName
            .iter()
            .position(|v| *v == 0)
            .ok_or("Invalid native stream name.")?;
        String::from_utf16(&entry.cStreamName[..end])
            .map_err(|_| "Invalid native stream name.".into())
    };
    let mut saw_default = false;
    let first = stream_name(&data)?;
    if first == "::$DATA" {
        saw_default = true;
    } else if !first.eq_ignore_ascii_case(":Zone.Identifier:$DATA") {
        return Err("Metadata publication cannot yet preserve these file streams; the original is unchanged.".into());
    }
    loop {
        match unsafe {
            FindNextStreamW(handle.0, (&mut data as *mut WIN32_FIND_STREAM_DATA).cast())
        } {
            Ok(()) => {
                let next = stream_name(&data)?;
                if next == "::$DATA" && !saw_default {
                    saw_default = true;
                } else if !next.eq_ignore_ascii_case(":Zone.Identifier:$DATA") {
                    return Err("Metadata publication cannot yet preserve named file streams; the original is unchanged.".into());
                }
            }
            Err(error) if error.code().0 as u32 == 0x80070026 => {
                return if saw_default {
                    Ok(())
                } else {
                    Err("Metadata publication cannot yet preserve these file streams; the original is unchanged.".into())
                };
            }
            Err(error) => return Err(format!("Metadata stream inspection failed: {error}")),
        }
    }
}
fn ordinary(file: &File) -> Result<()> {
    let meta = file.metadata().map_err(|e| e.to_string())?;
    // Allow ARCHIVE (0x20), NORMAL (0x80), COMPRESSED (0x0800), and NOT_CONTENT_INDEXED (0x2000).
    if meta.file_attributes() & !(0x20 | 0x80 | 0x0800 | 0x2000) != 0 {
        return Err(
            "Metadata publication cannot yet preserve this file layout; the original is unchanged."
                .into(),
        );
    }
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    let mut filesystem = [0u16; 32];
    // SAFETY: live read handle and fully sized initialized native outputs.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information)
            .map_err(|e| e.to_string())?;
        GetVolumeInformationByHandleW(
            HANDLE(file.as_raw_handle()),
            None,
            None,
            None,
            None,
            Some(&mut filesystem),
        )
        .map_err(|e| e.to_string())?;
    }
    if information.nNumberOfLinks != 1 {
        return Err(
            "Metadata publication refuses hardlinked images; the original is unchanged.".into(),
        );
    }
    let end = filesystem
        .iter()
        .position(|v| *v == 0)
        .ok_or("Invalid filesystem name.")?;
    if filesystem[..end] != "NTFS".encode_utf16().collect::<Vec<_>>() {
        return Err("Metadata publication has not been qualified on this filesystem; the original is unchanged.".into());
    }
    Ok(())
}
pub(super) fn check_layout(original: &Proof, stage: &Proof, cancel: &AtomicBool) -> Result<()> {
    check(cancel)?;
    let drive = match original.path().components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => Some(drive),
            _ => None,
        },
        _ => None,
    };
    let Some(drive) = drive else {
        return Err(
            "Metadata publication needs a local disk path; the original is unchanged.".into(),
        );
    };
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    // SAFETY: a live terminated drive root. DRIVE_FIXED=3; mapped/removable/
    // unknown drives require separate storage qualification.
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 3 {
        return Err("Metadata publication has not been qualified on this drive type; the original is unchanged.".into());
    }
    let mut source = Guard::open(original.path(), cancel)?;
    let mut copy = Guard::open(stage.path(), cancel)?;
    if source.proof() != original || copy.proof() != stage {
        return Err("Metadata publication source or stage changed.".into());
    }
    ordinary(source.file())?;
    ordinary(copy.file())?;
    only_default_stream(original.path())?;
    only_default_stream(stage.path())?;
    if security(original.path())? != security(stage.path())? {
        return Err("Metadata publication cannot yet preserve these file permissions; the original is unchanged.".into());
    }
    source.finish(cancel)?;
    copy.finish(cancel)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        info,
        staged::{self, WriteValue},
    };
    include!("info_png_fixture.rs");
    #[test]
    fn explicit_source_acl_is_copied_exactly_and_real_changed_acl_still_refuses_publication() {
        let root = std::env::temp_dir().join(format!(
            "focusview-stage-acl-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("owned.png");
        std::fs::write(&path, PNG).unwrap();
        let mut descriptor = security(&path).unwrap();
        // Test-only transformation of a bounded OS-produced relative descriptor:
        // keep every SID/access mask, but make the source ACEs explicit.
        descriptor[0] &= !(0x0400u32 << 16);
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                descriptor.as_mut_ptr().cast::<u8>(),
                descriptor.len() * 4,
            )
        };
        let acl = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
        let count = u16::from_le_bytes(bytes[acl + 4..acl + 6].try_into().unwrap());
        let mut cursor = acl + 8;
        for _ in 0..count {
            let size =
                u16::from_le_bytes(bytes[cursor + 2..cursor + 4].try_into().unwrap()) as usize;
            assert!(size >= 4 && cursor + size <= bytes.len());
            bytes[cursor + 1] &= !0x10;
            cursor += size;
        }
        let name = wide(&path).unwrap();
        assert_ne!(
            unsafe { SetFileSecurityW(name.as_ptr(), 7, descriptor.as_ptr().cast()) },
            0
        );
        assert_eq!(security(&path).unwrap(), descriptor);
        let cancel = AtomicBool::new(false);
        let before = info::read(&path, &cancel, ".").unwrap();
        let stage =
            staged::prepare(&before, &WriteValue::Title("Exact ACL".into()), &cancel).unwrap();
        assert_eq!(security(stage.path()).unwrap(), descriptor);
        stage.check_publication_layout(&cancel).unwrap();
        // Change a non-owner ACE access mask on the owned stage; no tolerance of
        // inheritance/control bookkeeping may hide an actual permission change.
        let mut changed = descriptor.clone();
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(changed.as_mut_ptr().cast::<u8>(), changed.len() * 4)
        };
        bytes[acl + 8 + 4] ^= 1;
        let target = wide(stage.path()).unwrap();
        assert_ne!(
            unsafe { SetFileSecurityW(target.as_ptr(), 7, changed.as_ptr().cast()) },
            0
        );
        assert!(
            stage
                .check_publication_layout(&cancel)
                .unwrap_err()
                .contains("permissions")
        );
        assert!(before.source.still_matches(&cancel).unwrap());
        assert_eq!(security(&path).unwrap(), descriptor);
        stage.discard(&cancel).unwrap();
        let absolute = root.canonicalize().unwrap();
        assert_eq!(
            absolute.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        assert!(
            absolute
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("focusview-stage-acl-")
        );
        std::fs::remove_dir_all(absolute).unwrap();
    }
}
