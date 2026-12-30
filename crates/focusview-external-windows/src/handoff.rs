//! Explicit displayed-view Windows boundary. No image rendering or network
//! request. Call execute/prepare_clipboard_image on a worker; copy_clipboard_image on the owner UI.
use focusview_external_apps::Handoff;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Storage::StorageFile,
    System::UserProfile::UserProfilePersonalizationSettings,
    Win32::{
        Foundation::{E_INVALIDARG, HWND},
        System::WinRT::{
            RO_INIT_MULTITHREADED, RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{Error, HRESULT, HSTRING, Result as WResult},
};
#[path = "handoff_web.rs"]
mod web;
pub use web::{PreparedClipboardImage, copy_clipboard_image, prepare_clipboard_image};
pub struct Receipt {
    pub message: String,
    pub failed: bool,
}
pub(super) struct Runtime;
impl Runtime {
    fn new(sta: bool) -> WResult<Self> {
        unsafe {
            RoInitialize(if sta {
                RO_INIT_SINGLETHREADED
            } else {
                RO_INIT_MULTITHREADED
            })
        }?;
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}
fn check(cancel: &AtomicBool) -> WResult<()> {
    if cancel.load(Ordering::Acquire) {
        Err(Error::new(
            HRESULT(0x800704C7_u32 as i32),
            "Windows action cancelled.",
        ))
    } else {
        Ok(())
    }
}
fn source(path: &Path) -> WResult<HSTRING> {
    if !path.is_absolute() || !crate::available(path) {
        return Err(Error::new(
            E_INVALIDARG,
            "The captured media file is no longer available.",
        ));
    }
    crate::shell_path::source(path)
        .map(HSTRING::from)
        .map_err(|e| Error::new(E_INVALIDARG, e))
}
fn receipt(message: impl Into<String>) -> Receipt {
    Receipt {
        message: message.into(),
        failed: false,
    }
}
/// Synchronous explicit OS action. Cancellation is checked immediately before
/// each external effect. Once Windows accepts an effect it is reported, retained
/// and never undone during cancellation/shutdown.
pub fn execute(
    kind: Handoff,
    path: &Path,
    owner: Option<usize>,
    cancel: &AtomicBool,
) -> crate::Result<Receipt> {
    (|| -> WResult<Receipt> {
        check(cancel)?;
        let file = source(path)?;
        let _runtime = Runtime::new(kind == Handoff::Print)?;
        match kind {
            Handoff::Print => {
                let verb = HSTRING::from("print");
                let mut info = SHELLEXECUTEINFOW {
                    cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
                    hwnd: HWND(owner.unwrap_or(0) as *mut _),
                    lpVerb: windows::core::PCWSTR(verb.as_ptr()),
                    lpFile: windows::core::PCWSTR(file.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                check(cancel)?;
                unsafe { ShellExecuteExW(&mut info) }?;
                Ok(receipt("Opened the Windows print workflow."))
            }
            Handoff::CopyDisplayed => Err(Error::new(
                E_INVALIDARG,
                "This action requires the owner-window clipboard stage.",
            )),
            Handoff::Wallpaper | Handoff::LockScreen => {
                if !UserProfilePersonalizationSettings::IsSupported()? {
                    return Ok(Receipt {
                        message: "Windows personalization is not available for this account."
                            .into(),
                        failed: true,
                    });
                }
                let image = StorageFile::GetFileFromPathAsync(&file)?.join()?;
                let settings = UserProfilePersonalizationSettings::Current()?;
                check(cancel)?;
                let accepted = if kind == Handoff::LockScreen {
                    settings.TrySetLockScreenImageAsync(&image)?.join()?
                } else {
                    settings.TrySetWallpaperImageAsync(&image)?.join()?
                };
                Ok(Receipt {
                    message: if accepted {
                        if kind == Handoff::LockScreen {
                            "Lock-screen image updated."
                        } else {
                            "Desktop background updated."
                        }
                    } else {
                        "Windows did not accept the personalization change."
                    }
                    .into(),
                    failed: !accepted,
                })
            }
        }
    })()
    .map_err(|e| e.to_string())
}
/// Read-only capability query for acceptance; never changes wallpaper/lock screen.
pub fn personalization_supported() -> crate::Result<bool> {
    (|| -> WResult<bool> {
        let _runtime = Runtime::new(false)?;
        UserProfilePersonalizationSettings::IsSupported()
    })()
    .map_err(|e| e.to_string())
}
#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
