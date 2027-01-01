//! Reviewed system API leaf; read-only discovery and an explicitly requested picker.
use crate::{Result, check};
use std::{
    path::{Path, PathBuf},
    ptr,
    sync::atomic::AtomicBool,
};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        Environment::ExpandEnvironmentStringsW,
        Registry::*,
        SystemInformation::GetSystemDirectoryW,
    },
    UI::Shell::*,
};
const LIMIT: usize = 32767;
#[path = "synced_native.rs"]
mod synced;
pub(super) use synced::inputs as synced_inputs;
#[path = "icons.rs"]
mod icons;
pub(super) use icons::load as icon;
fn wide(value: &str) -> Result<Vec<u16>> {
    let mut result: Vec<_> = value.encode_utf16().take(LIMIT + 1).collect();
    if result.len() > LIMIT || result.contains(&0) {
        return Err("External-app path exceeds the Windows text budget.".into());
    }
    result.push(0);
    Ok(result)
}
struct Apartment(std::marker::PhantomData<*mut ()>);
impl Apartment {
    fn new() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if hr < 0 {
            Err(format!(
                "Windows application service could not initialize:0x{:08X}",
                hr as u32
            ))
        } else {
            Ok(Self(std::marker::PhantomData))
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct ShellText(*mut u16);
impl Drop for ShellText {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(self.0.cast());
        }
    }
}
fn folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    let mut pointer = ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut pointer) };
    if hr < 0 || pointer.is_null() {
        return None;
    }
    let owned = ShellText(pointer);
    let mut length = 0;
    while length <= LIMIT && unsafe { *owned.0.add(length) } != 0 {
        length += 1;
    }
    if length > LIMIT {
        return None;
    }
    let text = String::from_utf16(unsafe { std::slice::from_raw_parts(owned.0, length) }).ok()?;
    Some(PathBuf::from(text))
}
pub(super) fn roots() -> Result<crate::discovery::Roots> {
    let _apartment = Apartment::new()?;
    let mut system = vec![0; LIMIT + 1];
    let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    let system = if length > 0 && length < system.len() {
        String::from_utf16(&system[..length])
            .ok()
            .map(PathBuf::from)
    } else {
        None
    };
    Ok(crate::discovery::Roots {
        program_files: folder(&FOLDERID_ProgramFiles),
        local_app_data: folder(&FOLDERID_LocalAppData),
        system,
    })
}
fn expanded(text: &str) -> Option<PathBuf> {
    let input = wide(text.trim().trim_matches('"')).ok()?;
    let needed = unsafe { ExpandEnvironmentStringsW(input.as_ptr(), ptr::null_mut(), 0) } as usize;
    if needed == 0 || needed > LIMIT + 1 {
        return None;
    }
    let mut buffer = vec![0; needed];
    let got = unsafe {
        ExpandEnvironmentStringsW(input.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
    } as usize;
    if got == 0 || got > buffer.len() {
        return None;
    }
    let text = String::from_utf16(&buffer[..got - 1]).ok()?;
    focusview_external_apps::executable(Path::new(&text)).ok()
}
pub(super) fn registered(names: &[&str], cancel: &AtomicBool) -> Result<Option<PathBuf>> {
    for name in names {
        let key = wide(&format!(
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"
        ))?;
        for (hive, view) in [
            (HKEY_CURRENT_USER, RRF_SUBKEY_WOW6464KEY),
            (HKEY_CURRENT_USER, RRF_SUBKEY_WOW6432KEY),
            (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6464KEY),
            (HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY),
        ] {
            check(cancel)?;
            let mut bytes = 0;
            let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND | view;
            let rc = unsafe {
                RegGetValueW(
                    hive,
                    key.as_ptr(),
                    ptr::null(),
                    flags,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut bytes,
                )
            };
            if rc != ERROR_SUCCESS
                || bytes < 2
                || bytes as usize > 2 * (LIMIT + 1)
                || bytes % 2 != 0
            {
                continue;
            }
            let mut buffer = vec![0u16; bytes as usize / 2];
            let rc = unsafe {
                RegGetValueW(
                    hive,
                    key.as_ptr(),
                    ptr::null(),
                    flags,
                    ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            if rc != ERROR_SUCCESS || bytes as usize > buffer.len() * 2 || bytes % 2 != 0 {
                continue;
            }
            buffer.truncate(bytes as usize / 2);
            let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            if let Ok(text) = String::from_utf16(&buffer[..end])
                && let Some(path) = expanded(&text)
                && crate::available(&path)
            {
                return Ok(Some(path));
            }
        }
    }
    Ok(None)
}
pub(super) fn choose(owner: usize, source: &Path, cancel: &AtomicBool) -> Result<bool> {
    let text = crate::shell_path::source(source)?;
    let path = wide(&text)?;
    let _apartment = Apartment::new()?;
    check(cancel)?;
    let options = OPENASINFO {
        pcszFile: path.as_ptr(),
        pcszClass: ptr::null(),
        oaifInFlags: OAIF_EXEC,
    };
    let result = unsafe { SHOpenWithDialog(owner as *mut _, &options) };
    if result == 0 {
        Ok(true)
    } else if result as u32 == 0x800704C7 {
        Ok(false)
    } else {
        Err(format!(
            "Windows could not open the app picker:0x{:08X}",
            result as u32
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_windows_text_expansion_keeps_names_and_refuses_nuls() {
        assert!(wide("bad\0path").is_err());
        assert!(wide(&"😀".repeat(16384)).is_err());
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(
            expanded(r#""%SystemRoot%\System32\mspaint.exe""#),
            Some(PathBuf::from(root).join("System32/mspaint.exe"))
        );
        let roots = roots().unwrap();
        assert!(roots.system.is_some());
        assert!(roots.program_files.is_some());
        let none = format!("focusview-owned-unregistered-{}.exe", std::process::id());
        assert!(
            registered(&[&none], &AtomicBool::new(false))
                .unwrap()
                .is_none()
        );
    }
}
