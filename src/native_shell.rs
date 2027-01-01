//! Small Windows-only boundary for the Shell and clipboard. No command strings,
//! no permanent-delete fallback, and clipboard allocations transfer ownership
//! only after SetClipboardData succeeds. Called on the file-operation worker.
#![cfg(windows)]
use std::{
    ffi::c_void,
    marker::PhantomData,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Shell::{
            FILEOPERATION_FLAGS, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
            FOFX_ADDUNDORECORD, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
            IFileOperation, IShellItem, SHCreateItemFromParsingName,
        },
    },
    core::PCWSTR,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn GetClipboardSequenceNumber() -> u32;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> *mut c_void;
    fn DestroyWindow(window: *mut c_void) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(memory: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(memory: *mut c_void) -> i32;
    fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    fn GlobalSize(memory: *mut c_void) -> usize;
    fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    fn ReplaceFileW(
        target: *const u16,
        replacement: *const u16,
        backup: *const u16,
        flags: u32,
        exclude: *const c_void,
        reserved: *const c_void,
    ) -> i32;
    fn CopyFileExW(
        from: *const u16,
        to: *const u16,
        progress: Option<
            unsafe extern "system" fn(
                i64,
                i64,
                i64,
                i64,
                u32,
                u32,
                *mut c_void,
                *mut c_void,
                *mut c_void,
            ) -> u32,
        >,
        data: *mut c_void,
        cancel: *mut i32,
        flags: u32,
    ) -> i32;
    fn MoveFileWithProgressW(
        from: *const u16,
        to: *const u16,
        progress: Option<
            unsafe extern "system" fn(
                i64,
                i64,
                i64,
                i64,
                u32,
                u32,
                *mut c_void,
                *mut c_void,
                *mut c_void,
            ) -> u32,
        >,
        data: *mut c_void,
        flags: u32,
    ) -> i32;
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn DragQueryFileW(drop: *mut c_void, index: u32, buffer: *mut u16, count: u32) -> u32;
    fn SHParseDisplayName(
        name: *const u16,
        bind: *mut c_void,
        list: *mut *mut c_void,
        flags: u32,
        out_flags: *mut u32,
    ) -> i32;
    fn SHOpenFolderAndSelectItems(
        list: *const c_void,
        count: u32,
        children: *const *const c_void,
        flags: u32,
    ) -> i32;
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *const c_void);
}

fn error(action: &str) -> String {
    format!("{action}: {}", std::io::Error::last_os_error())
}
fn wide(path: &Path) -> Result<Vec<u16>, String> {
    let mut value: Vec<u16> = path.as_os_str().encode_wide().collect();
    if value.contains(&0) || value.len() > 32760 {
        return Err("Invalid or overlong Windows path".into());
    }
    value.push(0);
    Ok(value)
}
// Shell parsing names/CF_HDROP use DOS or UNC paths, not Rust's extended
// filesystem spelling (\\?\). Keep all UTF-16 code units; no lossy conversion.
fn shell_wide(path: &Path) -> Result<Vec<u16>, String> {
    let value = wide(path)?;
    let extended: Vec<u16> = r"\\?\".encode_utf16().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    if value.starts_with(&unc) {
        let mut normalized = vec![b'\\' as u16, b'\\' as u16];
        normalized.extend_from_slice(&value[unc.len()..]);
        Ok(normalized)
    } else if value.starts_with(&extended) {
        Ok(value[extended.len()..].to_vec())
    } else {
        Ok(value)
    }
}

/// StorageFile and Shell accept DOS/UNC parsing names, unlike Win32 file I/O.
/// Preserve exact UTF-16 code units at this boundary, including Unicode paths.
pub(crate) fn storage_path(path: &Path) -> Result<windows::core::HSTRING, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let wide = shell_wide(&absolute)?;
    Ok(windows::core::HSTRING::from_wide(&wide[..wide.len() - 1]))
}
struct Apartment(PhantomData<*mut ()>);
impl Apartment {
    fn enter() -> Result<Self, String> {
        // SAFETY: per-call apartment on our dedicated worker; successful init
        // is balanced after every COM value has been dropped.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| e.to_string())?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    let a = wide(from)?;
    let b = wide(to)?;
    // MoveFileW, unlike std::fs::rename on Windows, never replaces a target.
    if unsafe { MoveFileW(a.as_ptr(), b.as_ptr()) } == 0 {
        Err(error("Move/rename failed; source retained"))
    } else {
        Ok(())
    }
}

/// Explicit editor overwrite only. ReplaceFile preserves the existing file's
/// security/attributes and fails if it disappeared; it never creates a target.
pub fn replace_existing_file(from: &Path, to: &Path) -> Result<(), String> {
    let a = wide(from)?;
    let b = wide(to)?;
    // SAFETY: synchronous API receives two live, terminated UTF-16 paths;
    // optional backup/exclusion/reserved pointers are null and flags are zero.
    if unsafe {
        ReplaceFileW(
            b.as_ptr(),
            a.as_ptr(),
            ptr::null(),
            0,
            ptr::null(),
            ptr::null(),
        )
    } == 0
    {
        Err(error("Overwrite failed"))
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn transfer_progress(
    _a: i64,
    _b: i64,
    _c: i64,
    _d: i64,
    _stream: u32,
    _reason: u32,
    _source: *mut c_void,
    _target: *mut c_void,
    data: *mut c_void,
) -> u32 {
    // SAFETY: synchronous CopyFileEx/MoveFileWithProgress receives a borrowed
    // AtomicBool whose lifetime covers the complete call and all callbacks.
    let cancel = unsafe { &*data.cast::<std::sync::atomic::AtomicBool>() };
    u32::from(cancel.load(std::sync::atomic::Ordering::Acquire)) // PROGRESS_CANCEL=1
}
pub fn copy_no_replace(
    from: &Path,
    to: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let a = wide(from)?;
    let b = wide(to)?;
    let data = std::ptr::from_ref(cancel).cast_mut().cast::<c_void>();
    if unsafe {
        CopyFileExW(
            a.as_ptr(),
            b.as_ptr(),
            Some(transfer_progress),
            data,
            ptr::null_mut(),
            1,
        )
    } == 0
    {
        Err(error("Copy failed; original retained"))
    } else {
        Ok(())
    }
}
pub fn move_no_replace(
    from: &Path,
    to: &Path,
    is_directory: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let a = wide(from)?;
    let b = wide(to)?;
    if is_directory && let Some(parent) = to.parent() {
        let destination = wide(parent)?;
        if matches!((volume_name(&a), volume_name(&destination)), (Some(a), Some(b)) if a != b) {
            return Err(
                "Moving folders between drives is not supported. Copy the folder instead.".into(),
            );
        }
    }
    let data = std::ptr::from_ref(cancel).cast_mut().cast::<c_void>();
    // WRITE_THROUGH and no replacement. Only files may use the system's
    // cross-volume copy-and-delete path.
    let flags = if is_directory { 8 } else { 2 | 8 };
    if unsafe {
        MoveFileWithProgressW(a.as_ptr(), b.as_ptr(), Some(transfer_progress), data, flags)
    } == 0
    {
        return Err(error("Move failed; inspect source and destination"));
    }
    if from.exists() {
        return Err(format!(
            "Windows copied to {} but retained the source; move not completed",
            to.display()
        ));
    }
    Ok(())
}

fn volume_name(path: &[u16]) -> Option<[u16; 64]> {
    let mut mount = vec![0u16; 32_768];
    let mut name = [0u16; 64];
    // SAFETY: the source is terminated and both output buffers are live for
    // the synchronous calls. A failed lookup leaves native move validation in place.
    unsafe {
        GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut mount).ok()?;
        GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut name).ok()?;
    }
    Some(name)
}

pub fn delete_held_file(file: &std::fs::File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
        },
    };
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // The confirmation owns this non-write/non-delete-sharing handle until the worker finishes.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|err| err.to_string())
}

pub fn recycle(path: &Path) -> Result<(), String> {
    let _apartment = Apartment::enter()?;
    let value = shell_wide(path)?;
    // SAFETY: local owned COM interfaces, valid UTF-16 path and Windows 8+
    // recycle-on-delete semantics. No remove_file/DeleteFile fallback exists.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(value.as_ptr()), None).map_err(|e| e.to_string())?;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
        let flags = FILEOPERATION_FLAGS(
            FOFX_RECYCLEONDELETE.0
                | FOFX_ADDUNDORECORD.0
                | FOFX_EARLYFAILURE.0
                | FOF_NOERRORUI.0
                | FOF_SILENT.0
                | FOF_WANTNUKEWARNING.0,
        );
        operation
            .SetOperationFlags(flags)
            .map_err(|e| e.to_string())?;
        operation
            .DeleteItem(&item, None)
            .map_err(|e| e.to_string())?;
        operation
            .PerformOperations()
            .map_err(|e| format!("Could not recycle; no permanent fallback: {e}"))?;
        if operation
            .GetAnyOperationsAborted()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err(
                "Recycle was cancelled or refused; nothing is permanently deleted by FocusView"
                    .into(),
            );
        }
    }
    if path
        .try_exists()
        .map_err(|e| format!("Could not verify recycle result: {e}"))?
    {
        return Err("Windows retained the item; recycle did not complete".into());
    }
    Ok(())
}
pub fn reveal(path: &Path) -> Result<(), String> {
    let _apartment = Apartment::enter()?;
    let value = shell_wide(path)?;
    let mut list = ptr::null_mut();
    // SAFETY: PIDL allocated by Shell; always freed with CoTaskMemFree.
    let result = unsafe {
        SHParseDisplayName(
            value.as_ptr(),
            ptr::null_mut(),
            &mut list,
            0,
            ptr::null_mut(),
        )
    };
    if result < 0 || list.is_null() {
        return Err(format!(
            "Could not resolve Shell path (0x{:08X})",
            result as u32
        ));
    }
    let result = unsafe { SHOpenFolderAndSelectItems(list, 0, ptr::null(), 0) };
    unsafe { CoTaskMemFree(list) };
    if result < 0 {
        Err(format!(
            "Windows Explorer refused selection (0x{:08X})",
            result as u32
        ))
    } else {
        Ok(())
    }
}

struct Clipboard {
    window: *mut c_void,
    _not_send_sync: PhantomData<*mut ()>,
}
impl Clipboard {
    fn open() -> Result<Self, String> {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "FocusView clipboard\0".encode_utf16().collect();
        // A non-visible message-only owner avoids the NULL-owner SetClipboardData
        // pitfall. It receives no arbitrary/user-selected class or command.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                -3isize as *mut c_void,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if window.is_null() {
            return Err(error("Clipboard owner window"));
        }
        for _ in 0..8 {
            if unsafe { OpenClipboard(window) } != 0 {
                return Ok(Self {
                    window,
                    _not_send_sync: PhantomData,
                });
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        unsafe { DestroyWindow(window) };
        Err("Clipboard is busy; try again".into())
    }
    fn clear(&self) -> Result<(), String> {
        if unsafe { EmptyClipboard() } == 0 {
            Err(error("Clear clipboard"))
        } else {
            Ok(())
        }
    }
    fn put(&self, format: u32, bytes: &[u8]) -> Result<(), String> {
        if format == 0
            || bytes.is_empty()
            || bytes.len() > crate::windows_imaging::FINAL_OUTPUT_LIMIT_BYTES + 124
        {
            return Err("Invalid clipboard payload".into());
        }
        let memory = unsafe { GlobalAlloc(0x0002, bytes.len()) };
        if memory.is_null() {
            return Err(error("Clipboard allocation"));
        }
        let buffer = unsafe { GlobalLock(memory) };
        if buffer.is_null() {
            unsafe { GlobalFree(memory) };
            return Err(error("Clipboard lock"));
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len());
            GlobalUnlock(memory);
        }
        if unsafe { SetClipboardData(format, memory) }.is_null() {
            unsafe { GlobalFree(memory) };
            return Err(error("Publish clipboard"));
        }
        // Ownership is now Windows'; never free on successful SetClipboardData.
        Ok(())
    }
    fn get_bytes(&self, format: u32, limit: usize) -> Result<Vec<u8>, String> {
        let handle = unsafe { GetClipboardData(format) };
        if handle.is_null() {
            return Err("Clipboard format unavailable".into());
        }
        let size = unsafe { GlobalSize(handle) };
        if size == 0 || size > limit {
            return Err("Clipboard format is not a bounded memory block".into());
        }
        let pointer = unsafe { GlobalLock(handle) };
        if pointer.is_null() {
            return Err(error("Read clipboard"));
        }
        let value = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec();
        unsafe { GlobalUnlock(handle) };
        Ok(value)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
            DestroyWindow(self.window);
        }
    }
}

fn drop_format() -> u32 {
    let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
    unsafe { RegisterClipboardFormatW(name.as_ptr()) }
}
pub fn copy_text(text: &str) -> Result<(), String> {
    if text.contains('\0') || text.len() > 65536 {
        return Err("Invalid clipboard text".into());
    }
    let data: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let clip = Clipboard::open()?;
    clip.clear()?;
    clip.put(13, &data)
}
pub fn read_text() -> Option<String> {
    let clip = Clipboard::open().ok()?;
    let bytes = clip.get_bytes(13, 131_072).ok()?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16(&units).ok()
}
pub fn file_list_payload(paths: &[PathBuf]) -> Result<Vec<u8>, String> {
    if paths.is_empty() || paths.len() > 128 {
        return Err("Clipboard supports 1–128 files/folders".into());
    }
    let mut payload = vec![0u8; 20];
    payload[..4].copy_from_slice(&20u32.to_le_bytes());
    payload[16..20].copy_from_slice(&1u32.to_le_bytes()); // DROPFILES.fWide
    for path in paths {
        for unit in shell_wide(path)? {
            payload.extend(unit.to_le_bytes());
        }
    }
    payload.extend([0, 0]); // double terminator
    Ok(payload)
}
pub fn copy_paths(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let payload = file_list_payload(paths)?;
    let effect = if cut { 2u32 } else { 1u32 };
    let clip = Clipboard::open()?;
    clip.clear()?;
    clip.put(15, &payload)?;
    clip.put(drop_format(), &effect.to_le_bytes())
}
#[derive(Debug)]
pub struct ClipboardFiles {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    pub sequence: u32,
}
pub fn read_paths() -> Result<ClipboardFiles, String> {
    let clip = Clipboard::open()?;
    read_paths_locked(&clip)
}
fn parse_hdrop_bytes(bytes: &[u8]) -> Result<Option<Vec<PathBuf>>, String> {
    use std::os::windows::ffi::OsStringExt;
    // DROPFILES header is 20 bytes: DWORD pFiles (0..4), POINT pt (4..12), BOOL fNC (12..16), BOOL fWide (16..20).
    if bytes.len() < 22 {
        return Err("Malformed clipboard file list header".into());
    }
    let offset = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let wide = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) != 0;
    if offset < 20 || offset >= bytes.len() {
        return Err("Malformed clipboard file list offset".into());
    }
    let tail = &bytes[offset..];
    if wide {
        let mut paths = Vec::new();
        let mut units = tail
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]));
        let mut current = Vec::new();
        let mut terminated = false;
        for u in &mut units {
            if u == 0 {
                if current.is_empty() {
                    terminated = true;
                    break;
                }
                if current.len() > 32760 || paths.len() >= 128 {
                    return Err("Clipboard file list exceeds bounds".into());
                }
                let p = PathBuf::from(std::ffi::OsString::from_wide(&current));
                let lower = p.as_os_str().to_string_lossy().to_ascii_lowercase();
                if lower.starts_with(r"\\.\") || lower.starts_with(r"\\?\globalroot") {
                    return Err("Device paths are not accepted from clipboard".into());
                }
                paths.push(p);
                current.clear();
            } else {
                current.push(u);
                if current.len() > 32760 {
                    return Err("Invalid clipboard path length".into());
                }
            }
        }
        if !terminated || paths.is_empty() {
            return Err("Unterminated or empty clipboard file list".into());
        }
        Ok(Some(paths))
    } else {
        // Legacy ANSI CF_HDROP: verify double-NUL termination exists inside `tail` before
        // allowing `DragQueryFileW` to convert codepage paths safely within `GlobalSize`.
        if !tail.windows(2).any(|w| w == [0, 0]) {
            return Err("Unterminated ANSI clipboard file list".into());
        }
        Ok(None)
    }
}

fn read_paths_locked(clip: &Clipboard) -> Result<ClipboardFiles, String> {
    use std::os::windows::ffi::OsStringExt;
    let sequence = unsafe { GetClipboardSequenceNumber() };
    // Validate `GlobalSize` and `DROPFILES` double-NUL termination BEFORE any Win32 read.
    let raw_bytes = clip
        .get_bytes(15, 4 * 1024 * 1024)
        .map_err(|_| String::from("The clipboard does not contain files or folders"))?;
    let paths = if let Some(parsed) = parse_hdrop_bytes(&raw_bytes)? {
        parsed
    } else {
        let handle = unsafe { GetClipboardData(15) };
        if handle.is_null() {
            return Err("The clipboard does not contain files or folders".into());
        }
        let count = unsafe { DragQueryFileW(handle, u32::MAX, ptr::null_mut(), 0) };
        if count == 0 || count > 128 {
            return Err("Clipboard file list exceeds 128 items".into());
        }
        let mut out = Vec::with_capacity(count as usize);
        for index in 0..count {
            let length = unsafe { DragQueryFileW(handle, index, ptr::null_mut(), 0) };
            if length == 0 || length > 32760 {
                return Err("Invalid clipboard path length".into());
            }
            let mut buffer = vec![0u16; length as usize + 1];
            if unsafe { DragQueryFileW(handle, index, buffer.as_mut_ptr(), length + 1) } != length {
                return Err("Clipboard path changed while reading".into());
            }
            let p = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length as usize]));
            let lower = p.as_os_str().to_string_lossy().to_ascii_lowercase();
            if lower.starts_with(r"\\.\") || lower.starts_with(r"\\?\globalroot") {
                return Err("Device paths are not accepted from clipboard".into());
            }
            out.push(p);
        }
        out
    };
    let cut = clip
        .get_bytes(drop_format(), 16)
        .ok()
        .filter(|b| b.len() >= 4)
        .is_some_and(|b| u32::from_le_bytes(b[..4].try_into().unwrap()) & 2 != 0);
    Ok(ClipboardFiles {
        paths,
        cut,
        sequence,
    })
}
pub fn clear_cut_if_unchanged(sequence: u32) -> Result<(), String> {
    let clip = Clipboard::open()?;
    if unsafe { GetClipboardSequenceNumber() } == sequence {
        clip.clear()?;
    }
    Ok(())
}

/// CF_DIBV5 with explicit BGRA masks, top-down rows and sRGB space. Alpha is
/// straight, matching decoded source pixels; no flattened black background.
pub fn bitmap_payload(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|n| n.checked_mul(4))
        .ok_or("Bitmap size overflow")?;
    if width == 0
        || height == 0
        || bytes > crate::windows_imaging::FINAL_OUTPUT_LIMIT_BYTES as u64
        || bytes as usize != rgba.len()
    {
        return Err("Invalid/oversized clipboard bitmap".into());
    }
    let mut data = vec![0u8; 124];
    let put = |data: &mut Vec<u8>, offset: usize, value: u32| {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes())
    };
    put(&mut data, 0, 124);
    put(&mut data, 4, width);
    put(&mut data, 8, (-(height as i32)) as u32);
    data[12..14].copy_from_slice(&1u16.to_le_bytes());
    data[14..16].copy_from_slice(&32u16.to_le_bytes());
    put(&mut data, 16, 3);
    put(&mut data, 20, bytes as u32);
    for (offset, value) in [
        (40, 0x00ff0000),
        (44, 0x0000ff00),
        (48, 0x000000ff),
        (52, 0xff000000),
        (56, 0x73524742),
        (108, 4),
    ] {
        put(&mut data, offset, value);
    }
    data.reserve(bytes as usize);
    for pixel in rgba.as_chunks::<4>().0 {
        data.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    Ok(data)
}
pub fn copy_image(
    path: &Path,
    orientation: focusview_edit::Orientation,
    expected: Option<crate::decoder::SourceStamp>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    if expected
        .is_some_and(|stamp| !crate::decoder::SourceStamp::read(path).is_ok_and(|now| now == stamp))
    {
        return Err("Displayed source changed; reload before copying the image.".into());
    }
    let source = focusview_image_output::Source::capture(path, cancel)?;
    let frame = crate::windows_imaging::decode_full(
        path,
        crate::windows_imaging::FINAL_MAX_EDGE,
        crate::decoder::MAX_SOURCE_PIXELS,
        || cancel.load(std::sync::atomic::Ordering::Acquire),
    )?
    .ok_or("Image decoding cancelled")?;
    let pixels = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)
        .ok_or("Invalid clipboard image buffer")?;
    let pixels =
        orientation.apply_owned(pixels, || cancel.load(std::sync::atomic::Ordering::Acquire))?;
    let data = bitmap_payload(pixels.width(), pixels.height(), pixels.as_raw())?;
    drop(pixels);
    source.verify(cancel)?;
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Image copy cancelled; clipboard unchanged".into());
    }
    let clip = Clipboard::open()?;
    clip.clear()?;
    clip.put(17, &data)
}

/// Bind FocusView's embedded multi-resolution `.ico` resource (`ID = 1`) to both
/// the Win32 window class (`GCLP_HICON` / `GCLP_HICONSM`) and the window instance
/// (`WM_SETICON` `ICON_BIG` / `ICON_SMALL`) *before* `ShowWindow` runs so the
/// Windows 11 taskbar never caches a generic default window icon on startup.
pub fn apply_window_icons(hwnd_raw: usize) {
    use windows::Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            GCLP_HICON, GCLP_HICONSM, GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON,
            LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW,
            SetClassLongPtrW, WM_SETICON,
        },
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    // SAFETY: Loads shared read-only HICONs from this executable's embedded resource ID 1
    // and attaches them to the main FocusView HWND prior to first show.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let hinst = HINSTANCE(module.0);
        let res_id = PCWSTR(ptr::without_provenance(1));
        let big_w = GetSystemMetrics(SM_CXICON).max(32);
        let big_h = GetSystemMetrics(SM_CYICON).max(32);
        let small_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let small_h = GetSystemMetrics(SM_CYSMICON).max(16);
        if let Ok(big) = LoadImageW(Some(hinst), res_id, IMAGE_ICON, big_w, big_h, LR_SHARED)
            && !big.0.is_null()
        {
            let _ = SetClassLongPtrW(hwnd, GCLP_HICON, big.0 as isize);
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(big.0 as isize)),
            );
        }
        if let Ok(small) = LoadImageW(Some(hinst), res_id, IMAGE_ICON, small_w, small_h, LR_SHARED)
            && !small.0.is_null()
        {
            let _ = SetClassLongPtrW(hwnd, GCLP_HICONSM, small.0 as isize);
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(small.0 as isize)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_paths_remove_extended_prefix_without_losing_unicode() {
        for (input, expected) in [
            (r"\\?\C:\photos\বাংলা.png", r"C:\photos\বাংলা.png"),
            (
                r"\\?\UNC\server\share\photo.png",
                r"\\server\share\photo.png",
            ),
            (r"C:\photos\a.png", r"C:\photos\a.png"),
        ] {
            let actual = shell_wide(Path::new(input)).unwrap();
            assert_eq!(
                String::from_utf16(&actual[..actual.len() - 1]).unwrap(),
                expected
            );
            assert_eq!(actual.last(), Some(&0));
        }
    }
    #[test]
    fn clipboard_paths_are_unicode_double_terminated_and_bounded() {
        let payload = file_list_payload(&[PathBuf::from("C:\\photos\\বাংলা.png")]).unwrap();
        assert_eq!(&payload[..4], &20u32.to_le_bytes());
        assert_eq!(&payload[16..20], &1u32.to_le_bytes());
        assert_eq!(&payload[payload.len() - 4..], &[0, 0, 0, 0]);
        assert!(file_list_payload(&[]).is_err());
    }
    #[test]
    fn clipboard_bitmap_keeps_alpha_and_top_down_bgra() {
        let data = bitmap_payload(2, 1, &[255, 10, 20, 127, 1, 2, 3, 0]).unwrap();
        assert_eq!(&data[124..], &[20, 10, 255, 127, 3, 2, 1, 0]);
        assert_eq!(&data[8..12], &(-1i32).to_le_bytes());
        assert!(bitmap_payload(0, 1, &[]).is_err());
    }
    #[test]
    #[ignore = "manual native clipboard acceptance; intentionally replaces clipboard with a disposable PNG"]
    fn clipboard_commands_roundtrip_disposable_data() {
        use image::{ImageFormat, Rgba, RgbaImage};
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("artifacts")
            .join(format!(
                "m3-clipboard-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("FocusView-disposable-clipboard-test.png");
        RgbaImage::from_pixel(2, 1, Rgba([245, 85, 26, 127]))
            .save_with_format(&path, ImageFormat::Png)
            .unwrap();
        let paths = vec![path.clone()];
        copy_paths(&paths, false).unwrap();
        let content = read_paths().unwrap();
        assert_eq!(content.paths, paths);
        assert!(!content.cut);
        copy_paths(&paths, true).unwrap();
        let content = read_paths().unwrap();
        assert!(content.cut);
        clear_cut_if_unchanged(content.sequence).unwrap();
        assert!(read_paths().is_err());
        copy_text("FocusView – Unicode clipboard বাংলা").unwrap();
        {
            let clip = Clipboard::open().unwrap();
            let bytes = clip.get_bytes(13, 4096).unwrap();
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .take_while(|v| *v != 0)
                .collect();
            assert_eq!(
                String::from_utf16(&units).unwrap(),
                "FocusView – Unicode clipboard বাংলা"
            );
        }
        copy_image(
            &path,
            Default::default(),
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        {
            let clip = Clipboard::open().unwrap();
            let bytes = clip.get_bytes(17, 4096).unwrap();
            assert_eq!(&bytes[4..8], &2u32.to_le_bytes());
            assert_eq!(&bytes[8..12], &(-1i32).to_le_bytes());
            assert_eq!(bytes[127], 127);
        }
        copy_paths(&paths, false).unwrap();
        assert_eq!(read_paths().unwrap().paths, paths);
        println!("CLIPBOARD_TEST_FILE={}", path.display());
    }
}
