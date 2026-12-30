//! Native resource inspection only. No shutdown/restart, process termination,
//! file-association registration, UI operation or viewer/profile modification.
use crate::Result;
use std::{os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS},
    System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    },
};
struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: A successful RmStartSession created this uniquely owned handle.
        unsafe {
            RmEndSession(self.0);
        }
    }
}
pub(crate) fn inspect(root: &Path) -> Result<Option<String>> {
    let mut handle = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: Both output buffers have the documented fixed capacities and live
    // through the call. Only the successful returned handle becomes owned.
    let status = unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "Cannot inspect installed-file usage; nothing changed (Windows {status})."
        ));
    }
    let session = Session(handle);
    let names: Vec<Vec<u16>> = [
        "focusview-rust.exe",
        "focusview_filmstrip_component.dll",
        "vcruntime140.dll",
    ]
    .into_iter()
    .chain(
        root.join("libmpv-2.dll")
            .is_file()
            .then_some("libmpv-2.dll"),
    )
    .map(|name| {
        root.join(name)
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == u16::from(b'/') {
                    u16::from(b'\\')
                } else {
                    unit
                }
            })
            .chain(Some(0))
            .collect()
    })
    .collect();
    let pointers: Vec<_> = names.iter().map(|name| name.as_ptr()).collect();
    // SAFETY: The NUL-terminated, live UTF16 file names are provided.
    // No service or process action is registered or requested.
    let status = unsafe {
        RmRegisterResources(
            session.0,
            pointers.len() as u32,
            pointers.as_ptr(),
            0,
            ptr::null(),
            0,
            ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!(
            "Cannot inspect installed-file usage; files preserved (Windows {status})."
        ));
    }
    let mut needed = 0;
    let mut provided = 0;
    let mut reasons = 0;
    // SAFETY: This is the documented zero-capacity size query. We need only
    // whether any process uses these resources; detailed diagnostics below are
    // capped at128 records. No shutdown/restart APIs are called.
    let status = unsafe {
        RmGetList(
            session.0,
            &mut needed,
            &mut provided,
            ptr::null_mut(),
            &mut reasons,
        )
    };
    if status == ERROR_MORE_DATA || needed != 0 || reasons != 0 {
        if needed > 128 {
            return Err(format!(
                "Installed resources have {needed} users; inspection limit128 reached. Files preserved."
            ));
        }
        let mut processes = vec![RM_PROCESS_INFO::default(); needed as usize];
        let mut capacity = needed;
        // SAFETY: The size query above bounds this array to128 records. The
        // advertised capacity equals its initialized length. Growth returns
        // ERROR_MORE_DATA; no retry, shutdown or termination is requested.
        let details = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut capacity,
                if processes.is_empty() {
                    ptr::null_mut()
                } else {
                    processes.as_mut_ptr()
                },
                &mut reasons,
            )
        };
        let users = processes
            .iter()
            .take((capacity as usize).min(processes.len()))
            .map(|p| format!("{}:status{}", p.Process.dwProcessId, p.AppStatus))
            .collect::<Vec<_>>()
            .join(",");
        if details != ERROR_SUCCESS {
            return Err(format!(
                "Resource inspection changed or failed (Windows {details}); files preserved."
            ));
        }
        return Ok(Some(format!(
            "Close FocusView and other applications using this installation before updating or removing it. No process was stopped. Resource users [{users}]; reason flags {reasons:#x}; query {details}."
        )));
    }
    if status != ERROR_SUCCESS {
        return Err(format!(
            "Installed-file usage could not be confirmed; files preserved (Windows {status})."
        ));
    }
    Ok(None)
}
