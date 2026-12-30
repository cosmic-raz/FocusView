//! Preserve source creation time on the private copy, independent of NTFS's
//! short-lived name-tunneling cache. Never opens the original for attribute write.
use crate::{Result, check};
use std::{
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{FILETIME, HANDLE},
    Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_WRITE_ATTRIBUTES, SetFileTime,
    },
};
pub(super) fn preserve_created(
    stage: &Path,
    created: SystemTime,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    let ticks = created
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos()
        / 100
        + 116_444_736_000_000_000;
    let ticks = u64::try_from(ticks)
        .map_err(|_| "Metadata stage creation time is outside the Windows range.")?;
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let file = OpenOptions::new()
        .write(true)
        .access_mode(FILE_WRITE_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(stage)
        .map_err(|e| e.to_string())?;
    // SAFETY: live owned stage handle with WRITE_ATTRIBUTES and an initialized
    // FILETIME. Null access/write fields leave those two timestamps unchanged.
    unsafe { SetFileTime(HANDLE(file.as_raw_handle()), Some(&time), None, None) }
        .map_err(|e| format!("Cannot preserve metadata stage creation time: {e}"))?;
    check(cancel)
}
