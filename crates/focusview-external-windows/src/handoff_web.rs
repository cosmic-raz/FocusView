//! Prepare file references off-thread; publish clipboard only on the focused
//! owner UI thread.
use super::*;
use windows::{
    ApplicationModel::DataTransfer::{Clipboard, ClipboardContentOptions, DataPackage},
    Storage::Streams::RandomAccessStreamReference,
    Win32::{
        System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
};
pub struct PreparedClipboardImage {
    bitmap: windows::core::AgileReference<RandomAccessStreamReference>,
}
fn owner_ui(owner: usize) -> WResult<HWND> {
    let hwnd = HWND(owner as *mut _);
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    if owner == 0
        || thread == 0
        || thread != unsafe { GetCurrentThreadId() }
        || process != unsafe { GetCurrentProcessId() }
    {
        return Err(Error::new(
            E_INVALIDARG,
            "Clipboard copy must run on the captured viewer window's UI thread.",
        ));
    }
    Ok(hwnd)
}
pub fn prepare_clipboard_image(
    path: &Path,
    cancel: &AtomicBool,
) -> crate::Result<PreparedClipboardImage> {
    (|| -> WResult<PreparedClipboardImage> {
        check(cancel)?;
        let _runtime = Runtime::new(false)?;
        let file = StorageFile::GetFileFromPathAsync(&source(path)?)?.join()?;
        let bitmap = RandomAccessStreamReference::CreateFromFile(&file)?;
        check(cancel)?;
        Ok(PreparedClipboardImage {
            bitmap: windows::core::AgileReference::new(&bitmap)?,
        })
    })()
    .map_err(|e| e.to_string())
}
pub fn copy_clipboard_image(
    owner: usize,
    prepared: PreparedClipboardImage,
    cancel: &AtomicBool,
) -> crate::Result<Receipt> {
    (|| -> WResult<Receipt> {
        let hwnd = owner_ui(owner)?;
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err(Error::new(
                E_INVALIDARG,
                "Bring the viewer to the foreground before copying the displayed image.",
            ));
        }
        let _runtime = Runtime::new(true)?;
        check(cancel)?;
        let data = DataPackage::new()?;
        data.SetBitmap(&prepared.bitmap.resolve()?)?;
        // The explicit manual copy must not opt the image into Windows
        // clipboard roaming/history. Normal manual paste remains available.
        let options = ClipboardContentOptions::new()?;
        options.SetIsAllowedInHistory(false)?;
        options.SetIsRoamable(false)?;
        check(cancel)?;
        if !Clipboard::SetContentWithOptions(&data, &options)? {
            return Err(Error::new(
                E_INVALIDARG,
                "Windows could not copy the displayed image to the clipboard.",
            ));
        }
        Clipboard::Flush()?;
        Ok(receipt("The displayed image was copied for manual paste."))
    })()
    .map_err(|e| e.to_string())
}
