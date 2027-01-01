//! Copy-only Windows Shell drag from a single Explorer or Filmstrip item.
#![cfg(windows)]

use std::{marker::PhantomData, path::Path};
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::IDataObject,
            Ole::{DROPEFFECT_COPY, IDropSource, OleInitialize, OleUninitialize},
            Threading::{GetCurrentProcessId, GetCurrentThreadId},
        },
        UI::{
            Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
            WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow},
        },
    },
    core::PCWSTR,
};

struct Apartment(PhantomData<*mut ()>);

impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        // SAFETY: balanced on the same UI thread, after the drag data is released.
        unsafe { OleInitialize(None) }?;
        Ok(Self(PhantomData))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: this guard represents one successful OleInitialize call.
        unsafe { OleUninitialize() };
    }
}

fn owns_ui_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    tid != 0 && tid == unsafe { GetCurrentThreadId() } && pid == unsafe { GetCurrentProcessId() }
}

fn data_object(path: &Path) -> Result<IDataObject, String> {
    let name = crate::native_shell::storage_path(path)?;
    // SAFETY: name owns its terminated UTF-16 buffer for the Shell call, and the
    // returned COM interfaces are scoped to the initialized calling thread.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
        .map_err(|error| error.to_string())?;
    unsafe { item.BindToHandler(None, &BHID_DataObject) }.map_err(|error| error.to_string())
}

pub(crate) fn start(owner: usize, path: &Path) -> Result<(), String> {
    let hwnd = HWND(owner as *mut _);
    if !owns_ui_window(hwnd) {
        return Err("Drag owner window is unavailable.".into());
    }
    let _apartment = Apartment::enter().map_err(|error| error.to_string())?;
    let data = data_object(path)?;
    // SAFETY: `hwnd` is verified live and owned by this UI thread. The Shell owns the
    // modal drag loop and its default drop source. Only Copy is advertised.
    unsafe { SHDoDragDrop(Some(hwnd), &data, None::<&IDropSource>, DROPEFFECT_COPY) }
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::{
        Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
        Ole::{CF_HDROP, ReleaseStgMedium},
    };
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    #[test]
    fn shell_drag_object_exports_one_exact_unicode_path() {
        let _apartment = Apartment::enter().unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fixture =
            std::env::temp_dir().join(format!("fv-shell-drag-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&fixture).unwrap();
        let path = fixture.join("নমুনা & [copy].png");
        std::fs::write(&path, b"owned drag fixture").unwrap();
        let data = data_object(&path).unwrap();
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        // SAFETY: GetData supplies a CF_HDROP block owned by this medium.
        let mut medium = unsafe { data.GetData(&format) }.unwrap();
        let handle = unsafe { HDROP(medium.u.hGlobal.0) };
        let count = unsafe { DragQueryFileW(handle, u32::MAX, None) };
        let length = unsafe { DragQueryFileW(handle, 0, None) };
        let mut name = vec![0u16; length as usize + 1];
        let copied = unsafe { DragQueryFileW(handle, 0, Some(&mut name)) };
        unsafe { ReleaseStgMedium(&mut medium) };

        assert_eq!(count, 1);
        assert_eq!(copied, length);
        let name = std::ffi::OsString::from_wide(&name[..copied as usize]);
        assert_eq!(Path::new(&name), path);
        assert_eq!(std::fs::read(&path).unwrap(), b"owned drag fixture");
        drop(data);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(fixture).unwrap();
    }
}
