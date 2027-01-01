//! Optional Windows QuickView component:
//! - Opt-in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` startup helper (`--tray`).
//! - Native Windows System Tray icon (`Shell_NotifyIconW`) + COM `IShellWindows` / `IFolderView2`
//!   selection worker on a dedicated tray/COM thread.
//! - Dedicated, zero-blocking `WH_KEYBOARD_LL` hook thread (never runs COM or modal menus so
//!   Windows' `LowLevelHooksTimeout` can never stall or unhook it).
//! - Supports both Tap mode (tap Space to open, tap Space or Esc to close) and Hold Space mode
//!   (press & hold Space to preview, release Space to close instantly).

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickLookEvent {
    TogglePreview(PathBuf, isize),
    DismissPreview,
    RestoreApp,
    ToggleQuickLookEnabled,
    QuitApp,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct QuickViewSync {
    pub enabled: bool,
    pub tray_visible: bool,
    pub allow_media: bool,
    pub hold_space: bool,
    pub preview_active: bool,
    pub preview_is_media: bool,
    pub main_hwnd: isize,
}

/// Formats the per-user Windows startup registry command line (`"<exe>" --tray`).
pub fn startup_command_for_exe(exe: &Path) -> String {
    format!("\"{}\" --tray", exe.display())
}

/// Returns true for Windows File Explorer and Desktop top-level window classes.
pub fn is_explorer_or_desktop_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    )
}

/// Returns true when the focused child control inside Explorer/Desktop is a text-entry
/// control (inline rename, address bar, search box, etc.) where Space must type a space.
pub fn is_text_input_control_class(class_name: &str) -> bool {
    if class_name.is_empty() {
        return false;
    }
    let lower = class_name.to_ascii_lowercase();
    lower == "edit"
        || lower.contains("richedit")
        || lower.contains("editbox")
        || lower.contains("textbox")
        || lower.contains("autosuggest")
        || lower.contains("combobox")
        || lower.contains("searchbox")
        || lower.contains("inputsite")
}

/// Returns true if FocusView can preview `path` in QuickView given whether Media Playback
/// is currently installed and enabled.
pub fn is_quicklook_previewable_path(path: &Path, allow_media: bool) -> bool {
    crate::m5_formats::image(path) || (allow_media && crate::m5_formats::playback(path))
}

/// Attempts to dismiss an active Tap-mode image QuickView directly from our own window
/// subclass on `WM_KEYDOWN(VK_SPACE)` before `winit`/`DefWindowProcW` sees the key,
/// eliminating any system beep while still letting video/audio Space play/pause through.
pub fn try_subclass_dismiss_space() -> bool {
    #[cfg(windows)]
    {
        win_impl::try_subclass_dismiss_space()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Returns true while a Hold-Space QuickView session is actively held down by the hook.
pub fn is_hold_session_active() -> bool {
    #[cfg(windows)]
    {
        win_impl::is_hold_active()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Registers or removes the opt-in per-user Windows startup entry (`FocusViewRust`).
#[cfg(windows)]
pub fn sync_run_at_startup(enabled: bool) -> Result<(), String> {
    use windows::{
        Win32::{
            Foundation::ERROR_FILE_NOT_FOUND,
            System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
                RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW,
            },
        },
        core::PCWSTR,
    };

    const SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "FocusView";
    const LEGACY_VALUE_NAME: &str = "FocusViewRust";

    let subkey_w: Vec<u16> = SUBKEY.encode_utf16().chain(Some(0)).collect();
    let value_w: Vec<u16> = VALUE_NAME.encode_utf16().chain(Some(0)).collect();
    let legacy_w: Vec<u16> = LEGACY_VALUE_NAME.encode_utf16().chain(Some(0)).collect();
    let mut hkey = HKEY::default();

    // SAFETY: Standard Win32 registry open/create under HKCU with NUL-terminated UTF-16 strings.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
    };
    if status.is_err() {
        return Err(format!(
            "Could not open Windows startup registry key ({status:?})."
        ));
    }

    // Always clean up legacy pre-1.0.2 `FocusViewRust` Run value so users never get two tray launches.
    unsafe {
        let _ = RegDeleteValueW(hkey, PCWSTR(legacy_w.as_ptr()));
    }

    let result = if enabled {
        let exe = std::env::current_exe()
            .map_err(|err| format!("Could not resolve FocusView executable path: {err}"))?;
        let command = startup_command_for_exe(&exe);
        let wide: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 slice; byte length matches `REG_SZ`.
        let bytes =
            unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
        let set_status =
            unsafe { RegSetValueExW(hkey, PCWSTR(value_w.as_ptr()), None, REG_SZ, Some(bytes)) };
        if set_status.is_err() {
            Err(format!(
                "Could not write Windows startup entry ({set_status:?})."
            ))
        } else {
            Ok(())
        }
    } else {
        // SAFETY: Deleting our own HKCU Run value; missing value is already clean.
        let del_status = unsafe { RegDeleteValueW(hkey, PCWSTR(value_w.as_ptr())) };
        if del_status.is_err() && del_status != ERROR_FILE_NOT_FOUND {
            Err(format!(
                "Could not remove Windows startup entry ({del_status:?})."
            ))
        } else {
            Ok(())
        }
    };

    // SAFETY: `hkey` was opened by `RegCreateKeyExW` above.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    result
}

#[cfg(not(windows))]
pub fn sync_run_at_startup(_enabled: bool) -> Result<(), String> {
    Ok(())
}

/// Returns true if `hwnd_raw` is currently the Win32 foreground top-level window.
#[cfg(windows)]
pub fn is_window_foreground(hwnd_raw: usize) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};
    if hwnd_raw == 0 {
        return false;
    }
    // SAFETY: Read-only OS query comparing foreground HWND against our own top-level HWND.
    unsafe { GetForegroundWindow() == HWND(hwnd_raw as *mut _) }
}

/// Captures current top-level window `(x, y, width, height, maximized)` so promoting
/// QuickView back to the full FocusView window restores the exact prior layout.
/// Ignores minimized or tiny bogus rects.
#[cfg(windows)]
pub fn capture_window_bounds(hwnd_raw: usize) -> Option<(i32, i32, i32, i32, bool)> {
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed},
    };
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    let mut r = RECT::default();
    // SAFETY: Read-only query on our own top-level HWND.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let maximized = IsZoomed(hwnd).as_bool();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            if maximized || (w >= 600 && h >= 400) {
                return Some((r.left, r.top, w, h, maximized));
            }
        }
        None
    }
}

/// Computes the physical `(x, y, width, height)` for the centered floating QuickView overlay
/// on the monitor containing `anchor_hwnd_raw` without mutating any window state.
#[cfg(windows)]
pub fn quickview_target_rect(anchor_hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
            MonitorFromPoint, MonitorFromWindow,
        },
    };
    // SAFETY: Read-only monitor work-area query.
    unsafe {
        let hmon = if anchor_hwnd_raw != 0 {
            MonitorFromWindow(HWND(anchor_hwnd_raw as *mut _), MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        if hmon.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return None;
        }
        let w = info.rcWork;
        let work_w = (w.right - w.left).max(640);
        let work_h = (w.bottom - w.top).max(480);
        let target_w = ((work_w as f32 * 0.66) as i32).clamp(720, (work_w - 64).max(640));
        let target_h = ((work_h as f32 * 0.76) as i32).clamp(520, (work_h - 64).max(480));
        let x = w.left + (work_w - target_w) / 2;
        let y = w.top + (work_h - target_h) / 2;
        Some((x, y, target_w, target_h))
    }
}

/// Computes the target `(x, y, width, height, maximized)` when restoring FocusView to a full
/// app window (either the previously captured bounds or a comfortable 80% × 82% centered window).
#[cfg(windows)]
pub fn normal_restore_bounds(
    hwnd_raw: usize,
    saved: Option<(i32, i32, i32, i32, bool)>,
) -> Option<(i32, i32, i32, i32, bool)> {
    if let Some((x, y, w, h, maximized)) = saved
        && (maximized || (w >= 600 && h >= 400))
    {
        return Some((x, y, w, h, maximized));
    }
    use windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            MonitorFromWindow,
        },
    };
    // SAFETY: Read-only monitor work-area query.
    unsafe {
        let hmon = if hwnd_raw != 0 {
            let m = MonitorFromWindow(HWND(hwnd_raw as *mut _), MONITOR_DEFAULTTOPRIMARY);
            if m.0.is_null() {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            } else {
                m
            }
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        if hmon.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return None;
        }
        let w = info.rcWork;
        let work_w = (w.right - w.left).max(800);
        let work_h = (w.bottom - w.top).max(600);
        let target_w = ((work_w as f32 * 0.80) as i32).clamp(1080, (work_w - 40).max(800));
        let target_h = ((work_h as f32 * 0.82) as i32).clamp(660, (work_h - 40).max(600));
        let x = w.left + (work_w - target_w) / 2;
        let y = w.top + (work_h - target_h) / 2;
        Some((x, y, target_w, target_h, false))
    }
}

/// Brings a Win32 top-level window to the foreground (even from background/tray) using
/// the standard Win32 input-thread attachment handoff so Windows never blocks focus.
#[cfg(windows)]
pub fn bring_window_to_foreground(hwnd_raw: usize) {
    use windows::Win32::{
        Foundation::HWND,
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow,
            IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        },
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    // SAFETY: Standard Win32 show/restore/foreground handoff on our own top-level HWND.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() && !IsHungAppWindow(fg).as_bool() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let our_tid = GetCurrentThreadId();
        let attached =
            fg_tid != 0 && fg_tid != our_tid && AttachThreadInput(our_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(our_tid, fg_tid, false);
        }
    }
}

/// Centers and sizes our top-level window as a compact floating QuickView overlay on the
/// monitor containing `anchor_hwnd` (the foreground Explorer/Desktop window), then brings it
/// to the front with keyboard focus. Returns the physical `(x, y, w, h)` applied.
#[cfg(windows)]
pub fn position_and_show_quickview(
    hwnd_raw: usize,
    anchor_hwnd_raw: isize,
) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_TOPMOST, SW_SHOWNORMAL, SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
        },
    };
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    let applied = quickview_target_rect(anchor_hwnd_raw);
    // SAFETY: Read-only monitor work-area lookup and SetWindowPos on our own top-level HWND.
    // Use `SW_SHOWNORMAL` (not `SW_RESTORE`) so a window that was previously hidden while
    // maximized always un-maximizes cleanly into our compact centered floating QuickView size.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if let Some((x, y, target_w, target_h)) = applied {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                target_w,
                target_h,
                SWP_SHOWWINDOW,
            );
        }
    }
    bring_window_to_foreground(hwnd_raw);
    applied
}

/// Synchronously hides our top-level window to the system tray (clearing `HWND_TOPMOST`)
/// and hands foreground focus back to `restore_anchor_hwnd` (e.g. Windows Explorer) when set.
#[cfg(windows)]
pub fn hide_window_to_tray(hwnd_raw: usize, restore_anchor_hwnd: isize) {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, IsWindow, SW_HIDE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SetForegroundWindow, SetWindowPos, ShowWindow,
        },
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    // SAFETY: Standard Win32 hide + z-order reset on our own top-level HWND.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_HIDEWINDOW,
        );
        let _ = ShowWindow(hwnd, SW_HIDE);
        if restore_anchor_hwnd != 0 {
            let anchor = HWND(restore_anchor_hwnd as *mut _);
            if IsWindow(Some(anchor)).as_bool() {
                let _ = SetForegroundWindow(anchor);
            }
        }
    }
}

/// Restores our window from floating QuickView back to normal FocusView bounds/z-order.
#[cfg(windows)]
pub fn restore_window_from_quickview(
    hwnd_raw: usize,
    saved: Option<(i32, i32, i32, i32, bool)>,
    keep_on_top: bool,
) {
    use windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            MonitorFromWindow,
        },
        UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SW_MAXIMIZE, SW_SHOWNORMAL, SWP_NOMOVE, SWP_NOSIZE,
            SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
        },
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    let z = if keep_on_top {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: Standard Win32 z-order and geometry restore on our own top-level HWND.
    unsafe {
        if let Some((x, y, w, h, maximized)) = saved {
            if maximized {
                let _ = SetWindowPos(
                    hwnd,
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetWindowPos(hwnd, Some(z), x, y, w, h, SWP_SHOWWINDOW);
            }
        } else {
            // No saved normal bounds (e.g. launched via `--tray`): open a comfortable full app window.
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            let hmon = if hmon.0.is_null() {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
            } else {
                hmon
            };
            let mut positioned = false;
            if !hmon.0.is_null() {
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut info).as_bool() {
                    let w = info.rcWork;
                    let work_w = (w.right - w.left).max(800);
                    let work_h = (w.bottom - w.top).max(600);
                    let target_w = ((work_w as f32 * 0.80) as i32).clamp(1080, work_w - 40);
                    let target_h = ((work_h as f32 * 0.82) as i32).clamp(660, work_h - 40);
                    let x = w.left + (work_w - target_w) / 2;
                    let y = w.top + (work_h - target_h) / 2;
                    let _ = SetWindowPos(hwnd, Some(z), x, y, target_w, target_h, SWP_SHOWWINDOW);
                    positioned = true;
                }
            }
            if !positioned {
                let _ = SetWindowPos(
                    hwnd,
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    bring_window_to_foreground(hwnd_raw);
}

#[cfg(not(windows))]
pub fn is_window_foreground(_hwnd_raw: usize) -> bool {
    false
}

#[cfg(not(windows))]
pub fn capture_window_bounds(_hwnd_raw: usize) -> Option<(i32, i32, i32, i32, bool)> {
    None
}

#[cfg(not(windows))]
pub fn quickview_target_rect(_anchor_hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    None
}

#[cfg(not(windows))]
pub fn normal_restore_bounds(
    _hwnd_raw: usize,
    saved: Option<(i32, i32, i32, i32, bool)>,
) -> Option<(i32, i32, i32, i32, bool)> {
    saved
}

#[cfg(not(windows))]
pub fn bring_window_to_foreground(_hwnd_raw: usize) {}

#[cfg(not(windows))]
pub fn position_and_show_quickview(
    _hwnd_raw: usize,
    _anchor_hwnd_raw: isize,
) -> Option<(i32, i32, i32, i32)> {
    None
}

#[cfg(not(windows))]
pub fn hide_window_to_tray(_hwnd_raw: usize, _restore_anchor_hwnd: isize) {}

#[cfg(not(windows))]
pub fn restore_window_from_quickview(
    _hwnd_raw: usize,
    _saved: Option<(i32, i32, i32, i32, bool)>,
    _keep_on_top: bool,
) {
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicUsize};
    use std::sync::mpsc;
    use std::thread::JoinHandle;
    use windows::{
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
            System::{
                Com::{
                    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                    CoTaskMemFree, CoUninitialize, IServiceProvider,
                },
                LibraryLoader::GetModuleHandleW,
                Threading::GetCurrentThreadId,
                Variant::VARIANT,
            },
            UI::{
                Input::KeyboardAndMouse::{
                    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
                    VK_SPACE,
                },
                Shell::{
                    CSIDL_DESKTOP, IFolderView2, IShellBrowser, IShellItem, IShellItemArray,
                    IShellWindows, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                    NOTIFYICONDATAW, SIGDN_FILESYSPATH, SWC_DESKTOP, SWFO_NEEDDISPATCH,
                    Shell_NotifyIconW, ShellWindows,
                },
                WindowsAndMessaging::{
                    AppendMenuW, CallNextHookEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowExW, GA_ROOT,
                    GUITHREADINFO, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow,
                    GetGUIThreadInfo, GetMessageW, GetWindowThreadProcessId, HC_ACTION, HHOOK,
                    HICON, IDI_APPLICATION, IsHungAppWindow, KBDLLHOOKSTRUCT, LoadIconW,
                    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PM_NOREMOVE,
                    PeekMessageW, PostMessageW, PostQuitMessage, PostThreadMessageW,
                    RegisterClassExW, SetForegroundWindow, SetWindowsHookExW, TPM_BOTTOMALIGN,
                    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
                    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_CONTEXTMENU,
                    WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCDESTROY,
                    WM_QUIT, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
                },
            },
        },
        core::{GUID, Interface, PCWSTR, w},
    };

    const WM_TRAY_CALLBACK: u32 = WM_APP + 10;
    const WM_APP_SYNC: u32 = WM_APP + 11;
    const WM_APP_QUERY_SELECTION: u32 = WM_APP + 12;
    const WM_APP_SHUTDOWN: u32 = WM_APP + 13;
    const WM_APP_DISMISS: u32 = WM_APP + 14;

    const TRAY_UID: u32 = 0xF0C5;
    const CMD_OPEN: u32 = 1001;
    const CMD_TOGGLE_QUICKLOOK: u32 = 1002;
    const CMD_QUIT: u32 = 1003;

    // `SID_STopLevelBrowser` = {4C96BE40-915C-11CF-99D3-00AA004AE837}
    const SID_STOPLEVELBROWSER: GUID = GUID::from_u128(0x4c96be40_915c_11cf_99d3_00aa004ae837);

    // Global atomics read by the ultra-fast dedicated `WH_KEYBOARD_LL` hook thread
    // (zero COM, zero modal menus, zero blocking -> <0.02ms per key event).
    static TRAY_HOST_HWND: AtomicIsize = AtomicIsize::new(0);
    static HOOK_ENABLED: AtomicBool = AtomicBool::new(false);
    static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
    static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);
    static PREVIEW_ACTIVE: AtomicBool = AtomicBool::new(false);
    static PREVIEW_IS_MEDIA: AtomicBool = AtomicBool::new(false);
    static HOLD_SPACE_MODE: AtomicBool = AtomicBool::new(false);
    static MAIN_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
    static HOLD_SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static HOLD_GENERATION: AtomicUsize = AtomicUsize::new(0);
    static SPACE_DOWN_MS: AtomicUsize = AtomicUsize::new(0);
    static LAST_TAP_MS: AtomicUsize = AtomicUsize::new(0);
    static SWALLOW_SPACE_UP: AtomicBool = AtomicBool::new(false);

    pub(super) fn is_hold_active() -> bool {
        HOLD_SESSION_ACTIVE.load(Ordering::Acquire)
    }

    pub(super) fn try_subclass_dismiss_space() -> bool {
        if !PREVIEW_ACTIVE.load(Ordering::Acquire)
            || PREVIEW_IS_MEDIA.load(Ordering::Acquire)
            || HOLD_SPACE_MODE.load(Ordering::Acquire)
        {
            return false;
        }
        let any_modifier = unsafe {
            GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                || GetAsyncKeyState(VK_LWIN.0 as i32) < 0
                || GetAsyncKeyState(VK_RWIN.0 as i32) < 0
        };
        if any_modifier {
            return false;
        }
        PREVIEW_ACTIVE.store(false, Ordering::Release);
        SWALLOW_SPACE_UP.store(true, Ordering::Release);
        post_tray(WM_APP_DISMISS, 0, 0);
        true
    }

    struct Shared {
        events: Mutex<VecDeque<QuickLookEvent>>,
        hook_wanted: AtomicBool,
        tray_wanted: AtomicBool,
        allow_media: AtomicBool,
        ctx: egui::Context,
    }

    impl Shared {
        fn push(&self, event: QuickLookEvent) {
            let mut guard = self
                .events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.len() < 32 {
                guard.push_back(event);
            }
            drop(guard);
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
            self.ctx.request_repaint();
        }
    }

    struct WorkerState {
        shared: Arc<Shared>,
        tray_added: Cell<bool>,
        icon: HICON,
    }

    pub struct QuickLookService {
        shared: Option<Arc<Shared>>,
        host_hwnd: Arc<AtomicIsize>,
        tray_stopping: Arc<AtomicBool>,
        hook_stopping: Arc<AtomicBool>,
        tray_thread: Option<JoinHandle<()>>,
        hook_thread: Option<JoinHandle<()>>,
        last_hook: bool,
        last_tray: bool,
    }

    impl Default for QuickLookService {
        fn default() -> Self {
            Self {
                shared: None,
                host_hwnd: Arc::new(AtomicIsize::new(0)),
                tray_stopping: Arc::new(AtomicBool::new(false)),
                hook_stopping: Arc::new(AtomicBool::new(false)),
                tray_thread: None,
                hook_thread: None,
                last_hook: false,
                last_tray: false,
            }
        }
    }

    impl QuickLookService {
        /// Updates live preview flags immediately without waiting for the next frame.
        pub fn set_preview_state(&self, active: bool, is_media: bool) {
            PREVIEW_ACTIVE.store(active, Ordering::Release);
            PREVIEW_IS_MEDIA.store(is_media, Ordering::Release);
            if !active {
                HOLD_SESSION_ACTIVE.store(false, Ordering::Release);
            }
        }

        /// Marks the next Space key-up over File Explorer/Desktop to be swallowed so
        /// dismissing QuickView on Space-down never leaks an orphaned `WM_KEYUP` into
        /// Explorer (which triggers the Windows default beep).
        pub fn swallow_next_space_up(&self) {
            SWALLOW_SPACE_UP.store(true, Ordering::Release);
        }

        /// Synchronizes tray icon + dedicated QuickView keyboard hook with current state.
        /// Spawns nothing when both `enabled` and `tray_visible` are false.
        pub fn sync(&mut self, ctx: &egui::Context, state: QuickViewSync) {
            if cfg!(test) {
                return;
            }
            HOLD_SPACE_MODE.store(state.hold_space, Ordering::Release);
            PREVIEW_ACTIVE.store(state.preview_active, Ordering::Release);
            PREVIEW_IS_MEDIA.store(state.preview_is_media, Ordering::Release);
            if state.main_hwnd != 0 {
                MAIN_HWND_RAW.store(state.main_hwnd, Ordering::Release);
            }
            let need_worker = state.enabled || state.tray_visible;
            if !need_worker {
                if self.tray_thread.is_some() || self.hook_thread.is_some() {
                    self.shutdown();
                }
                self.last_hook = false;
                self.last_tray = false;
                return;
            }

            if self.tray_thread.is_none() {
                self.tray_stopping.store(false, Ordering::Release);
                let shared = Arc::new(Shared {
                    events: Mutex::new(VecDeque::new()),
                    hook_wanted: AtomicBool::new(state.enabled),
                    tray_wanted: AtomicBool::new(state.tray_visible),
                    allow_media: AtomicBool::new(state.allow_media),
                    ctx: ctx.clone(),
                });
                let worker_shared = Arc::clone(&shared);
                let host_slot = Arc::clone(&self.host_hwnd);
                let stopping = Arc::clone(&self.tray_stopping);
                let (ready_tx, ready_rx) = mpsc::sync_channel(1);
                match std::thread::Builder::new()
                    .name("focusview-quickview-tray".into())
                    .spawn(move || run_tray_thread(worker_shared, host_slot, stopping, ready_tx))
                {
                    Ok(handle) => {
                        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
                        self.shared = Some(shared);
                        self.tray_thread = Some(handle);
                        self.last_hook = state.enabled;
                        self.last_tray = state.tray_visible;
                    }
                    Err(err) => {
                        tracing::warn!(%err, "Could not start QuickView tray thread");
                    }
                }
            }

            // Manage the dedicated pure WH_KEYBOARD_LL thread independently of COM/tray.
            HOOK_ENABLED.store(state.enabled, Ordering::Release);
            if state.enabled && self.hook_thread.is_none() {
                self.hook_stopping.store(false, Ordering::Release);
                let stopping = Arc::clone(&self.hook_stopping);
                let (ready_tx, ready_rx) = mpsc::sync_channel(1);
                match std::thread::Builder::new()
                    .name("focusview-quickview-hook".into())
                    .spawn(move || run_hook_thread(stopping, ready_tx))
                {
                    Ok(handle) => {
                        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
                        self.hook_thread = Some(handle);
                    }
                    Err(err) => tracing::warn!(%err, "Could not start QuickView hook thread"),
                }
            } else if !state.enabled && self.hook_thread.is_some() {
                self.stop_hook_thread();
            }

            if let Some(shared) = &self.shared {
                shared
                    .allow_media
                    .store(state.allow_media, Ordering::Release);
                if self.last_hook != state.enabled || self.last_tray != state.tray_visible {
                    shared.hook_wanted.store(state.enabled, Ordering::Release);
                    shared
                        .tray_wanted
                        .store(state.tray_visible, Ordering::Release);
                    self.last_hook = state.enabled;
                    self.last_tray = state.tray_visible;
                    let raw = self.host_hwnd.load(Ordering::Acquire);
                    if raw != 0 {
                        // SAFETY: Posting an application-private message to our own hidden window.
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(raw as *mut _)),
                                WM_APP_SYNC,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            }
        }

        fn stop_hook_thread(&mut self) {
            self.hook_stopping.store(true, Ordering::Release);
            HOOK_ENABLED.store(false, Ordering::Release);
            HOLD_SESSION_ACTIVE.store(false, Ordering::Release);
            let tid = HOOK_THREAD_ID.swap(0, Ordering::AcqRel);
            if tid != 0 {
                // SAFETY: Posting WM_QUIT to our own dedicated hook message loop thread.
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(handle) = self.hook_thread.take() {
                let _ = handle.join();
            }
        }

        pub fn drain(&self) -> Vec<QuickLookEvent> {
            let Some(shared) = &self.shared else {
                return Vec::new();
            };
            let mut guard = shared
                .events
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.drain(..).collect()
        }

        pub fn shutdown(&mut self) {
            self.stop_hook_thread();
            self.tray_stopping.store(true, Ordering::Release);
            let raw = self.host_hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                // SAFETY: Instruct our hidden tray window to clean up and exit its message loop.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(raw as *mut _)),
                        WM_APP_SHUTDOWN,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            if let Some(handle) = self.tray_thread.take() {
                let _ = handle.join();
            }
            self.shared = None;
            self.last_hook = false;
            self.last_tray = false;
        }
    }

    impl Drop for QuickLookService {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    /// Dedicated pure-hook message-pump thread. Never performs COM, disk I/O, or modal menus,
    /// guaranteeing `<0.02 ms` hook callbacks so Windows never times out `WH_KEYBOARD_LL`.
    fn run_hook_thread(stopping: Arc<AtomicBool>, ready_tx: mpsc::SyncSender<()>) {
        let mut msg = MSG::default();
        // Force Win32 to create this thread's message queue BEFORE publishing `HOOK_THREAD_ID`
        // so `PostThreadMessageW(tid, WM_QUIT)` can never fail with `ERROR_INVALID_THREAD_ID`.
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }
        let tid = unsafe { GetCurrentThreadId() };
        HOOK_THREAD_ID.store(tid, Ordering::Release);

        let hmod = unsafe { GetModuleHandleW(None).ok().map(HINSTANCE::from) };
        let hook =
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hmod, 0) };
        let Ok(hhook) = hook else {
            HOOK_THREAD_ID.store(0, Ordering::Release);
            let _ = ready_tx.send(());
            return;
        };
        HOOK_HANDLE.store(hhook.0 as isize, Ordering::Release);
        let _ = ready_tx.send(());

        // SAFETY: Standard Win32 message loop required for WH_KEYBOARD_LL delivery.
        while !stopping.load(Ordering::Acquire)
            && unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool()
        {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        HOOK_HANDLE.store(0, Ordering::Release);
        HOOK_THREAD_ID.store(0, Ordering::Release);
        // SAFETY: Unhooking the HHOOK installed on this exact thread.
        unsafe {
            let _ = UnhookWindowsHookEx(hhook);
        }
    }

    fn run_tray_thread(
        shared: Arc<Shared>,
        host_slot: Arc<AtomicIsize>,
        stopping: Arc<AtomicBool>,
        ready_tx: mpsc::SyncSender<()>,
    ) {
        // SAFETY: STA COM initialization for IShellWindows queries on this dedicated thread.
        let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();

        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
        let class_name = w!("FocusViewQuickLookHost");

        if !CLASS_REGISTERED.swap(true, Ordering::AcqRel) {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            // SAFETY: Valid `WNDCLASSEXW` registered once per process.
            unsafe {
                let _ = RegisterClassExW(&wc);
            }
        }

        // Load FocusView's own embedded resource icon (ID 1 from `build.rs` .rc), fallback to default.
        let icon = unsafe {
            LoadIconW(Some(hinstance), PCWSTR(std::ptr::without_provenance(1)))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                .unwrap_or_default()
        };

        let state = Box::new(WorkerState {
            shared,
            tray_added: Cell::new(false),
            icon,
        });
        let state_ptr: *const WorkerState = Box::into_raw(state);

        // SAFETY: Hidden top-level helper window for `Shell_NotifyIconW` & COM selection dispatch.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                class_name,
                w!("FocusView Tray Host"),
                Default::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                Some(state_ptr as *const std::ffi::c_void),
            )
        };

        let Ok(hwnd) = hwnd else {
            let _ = ready_tx.send(());
            unsafe {
                drop(Box::from_raw(state_ptr.cast_mut()));
                if com_ok {
                    CoUninitialize();
                }
            }
            return;
        };

        host_slot.store(hwnd.0 as isize, Ordering::Release);
        TRAY_HOST_HWND.store(hwnd.0 as isize, Ordering::Release);
        let _ = ready_tx.send(());

        if !stopping.load(Ordering::Acquire) {
            // SAFETY: Shared immutable borrow (`&WorkerState`); `tray_added` uses `Cell<bool>`
            // so re-entrant `wnd_proc` invocations can never violate stacked borrows.
            unsafe {
                apply_tray_sync(hwnd, &*state_ptr);
            }
        }

        let mut msg = MSG::default();
        while !stopping.load(Ordering::Acquire)
            && unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool()
        {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        TRAY_HOST_HWND.store(0, Ordering::Release);
        host_slot.store(0, Ordering::Release);

        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
            let state = Box::from_raw(state_ptr.cast_mut());
            if state.tray_added.get() {
                remove_tray(hwnd);
                state.tray_added.set(false);
            }
            drop(state);
            if com_ok {
                CoUninitialize();
            }
        }
    }

    unsafe fn apply_tray_sync(hwnd: HWND, state: &WorkerState) {
        let want_hook = state.shared.hook_wanted.load(Ordering::Acquire);
        let want_tray = state.shared.tray_wanted.load(Ordering::Acquire) || want_hook;
        let was_added = state.tray_added.get();

        if want_tray && !was_added {
            unsafe { add_or_update_tray(hwnd, state.icon, want_hook, false) };
            state.tray_added.set(true);
        } else if want_tray && was_added {
            unsafe { add_or_update_tray(hwnd, state.icon, want_hook, true) };
        } else if !want_tray && was_added {
            unsafe { remove_tray(hwnd) };
            state.tray_added.set(false);
        }
    }

    unsafe fn add_or_update_tray(hwnd: HWND, icon: HICON, quicklook_on: bool, modify: bool) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        let tip = if quicklook_on {
            "FocusView — QuickView (Space) active"
        } else {
            "FocusView"
        };
        for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        unsafe {
            let _ = Shell_NotifyIconW(if modify { NIM_MODIFY } else { NIM_ADD }, &nid);
        }
    }

    unsafe fn remove_tray(hwnd: HWND) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    unsafe fn show_tray_menu(hwnd: HWND, state: &WorkerState) {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let ql_on = state.shared.hook_wanted.load(Ordering::Acquire);
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN as usize, w!("Open FocusView"));
            let _ = AppendMenuW(
                menu,
                MF_STRING | if ql_on { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_QUICKLOOK as usize,
                w!("QuickView (Space)"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Quit FocusView"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenuEx(
                menu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
                pt.x,
                pt.y,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);

            match cmd.0 as u32 {
                CMD_OPEN => state.shared.push(QuickLookEvent::RestoreApp),
                CMD_TOGGLE_QUICKLOOK => state.shared.push(QuickLookEvent::ToggleQuickLookEnabled),
                CMD_QUIT => state.shared.push(QuickLookEvent::QuitApp),
                _ => {}
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        catch_unwind(AssertUnwindSafe(|| unsafe {
            wnd_proc_inner(hwnd, msg, wparam, lparam)
        }))
        .unwrap_or(LRESULT(0))
    }

    unsafe fn wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        use windows::Win32::UI::WindowsAndMessaging::{
            CREATESTRUCTW, GWLP_USERDATA, GetWindowLongPtrW, SetWindowLongPtrW, WM_NCCREATE,
        };

        if msg == WM_NCCREATE {
            let cs_ptr = lparam.0 as *const CREATESTRUCTW;
            if !cs_ptr.is_null() && cs_ptr.is_aligned() {
                let cs = unsafe { &*cs_ptr };
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                }
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }

        if msg == WM_NCDESTROY {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }

        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WorkerState };
        if ptr.is_null() || !ptr.is_aligned() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        // SAFETY: Shared immutable `&WorkerState` valid for the window's entire lifetime
        // until `WM_NCDESTROY` clears `GWLP_USERDATA` before `Box::from_raw`.
        let state = unsafe { &*ptr };

        match msg {
            WM_APP_SYNC => {
                unsafe { apply_tray_sync(hwnd, state) };
                LRESULT(0)
            }
            WM_APP_QUERY_SELECTION => {
                let fg = HWND(wparam.0 as *mut _);
                let hold_gen = lparam.0 as usize;
                let allow_media = state.shared.allow_media.load(Ordering::Acquire);
                if let Some(path) = query_selected_file(fg)
                    && is_quicklook_previewable_path(&path, allow_media)
                {
                    let is_unc = path.as_os_str().to_string_lossy().starts_with(r"\\");
                    if !is_unc && !path.is_file() {
                        return LRESULT(0);
                    }
                    // Guard against fast Space release in Hold mode before COM query returned.
                    if hold_gen != 0
                        && (!HOLD_SESSION_ACTIVE.load(Ordering::Acquire)
                            || HOLD_GENERATION.load(Ordering::Acquire) != hold_gen)
                    {
                        return LRESULT(0);
                    }
                    state
                        .shared
                        .push(QuickLookEvent::TogglePreview(path, fg.0 as isize));
                }
                LRESULT(0)
            }
            WM_APP_DISMISS => {
                state.shared.push(QuickLookEvent::DismissPreview);
                LRESULT(0)
            }
            WM_TRAY_CALLBACK => {
                let event = (lparam.0 & 0xFFFF) as u32;
                match event {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        state.shared.push(QuickLookEvent::RestoreApp);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        unsafe { show_tray_menu(hwnd, state) };
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_APP_SHUTDOWN => {
                unsafe {
                    if state.tray_added.replace(false) {
                        remove_tray(hwnd);
                    }
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe {
                    if state.tray_added.replace(false) {
                        remove_tray(hwnd);
                    }
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn read_class_name(hwnd: HWND) -> Option<String> {
        if hwnd.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
        if len == 0 || len > buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    fn is_text_focused_in(fg: HWND) -> bool {
        let tid = unsafe { GetWindowThreadProcessId(fg, None) };
        if tid == 0 {
            return false;
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok()
            && read_class_name(gui.hwndFocus).is_some_and(|c| is_text_input_control_class(&c))
    }

    fn post_tray(msg: u32, wparam: usize, lparam: isize) {
        let host = TRAY_HOST_HWND.load(Ordering::Acquire);
        if host != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(host as *mut _)),
                    msg,
                    WPARAM(wparam),
                    LPARAM(lparam),
                );
            }
        }
    }

    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let hhook = HHOOK(HOOK_HANDLE.load(Ordering::Relaxed) as *mut _);
        catch_unwind(AssertUnwindSafe(|| unsafe {
            low_level_keyboard_inner(hhook, code, wparam, lparam)
        }))
        .unwrap_or_else(|_| unsafe { CallNextHookEx(Some(hhook), code, wparam, lparam) })
    }

    unsafe fn low_level_keyboard_inner(
        hhook: HHOOK,
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let kb_ptr = lparam.0 as *const KBDLLHOOKSTRUCT;
        if code == HC_ACTION as i32
            && HOOK_ENABLED.load(Ordering::Relaxed)
            && !kb_ptr.is_null()
            && kb_ptr.is_aligned()
        {
            let msg = wparam.0 as u32;
            let info = unsafe { &*kb_ptr };
            // `LLKHF_INJECTED` = 0x10; ignore synthetic/injected keys.
            if (info.flags.0 & 0x10) == 0 {
                // Space release: clear keydown state and immediately close Hold-to-Preview sessions.
                if (msg == WM_KEYUP || msg == WM_SYSKEYUP) && info.vkCode == VK_SPACE.0 as u32 {
                    SPACE_DOWN_MS.store(0, Ordering::Release);
                    let swallow_up = SWALLOW_SPACE_UP.swap(false, Ordering::AcqRel);
                    let was_hold = HOLD_SESSION_ACTIVE.swap(false, Ordering::AcqRel);
                    if was_hold
                        || (HOLD_SPACE_MODE.load(Ordering::Acquire)
                            && PREVIEW_ACTIVE.load(Ordering::Acquire))
                    {
                        HOLD_GENERATION.fetch_add(1, Ordering::AcqRel);
                        post_tray(WM_APP_DISMISS, 0, 0);
                    }
                    if swallow_up || was_hold {
                        let fg = unsafe { GetForegroundWindow() };
                        if read_class_name(fg).is_some_and(|c| is_explorer_or_desktop_class(&c)) {
                            return LRESULT(1);
                        }
                    }
                    return unsafe { CallNextHookEx(Some(hhook), code, wparam, lparam) };
                }

                if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                    let any_modifier = unsafe {
                        GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                            || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                            || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                            || GetAsyncKeyState(VK_LWIN.0 as i32) < 0
                            || GetAsyncKeyState(VK_RWIN.0 as i32) < 0
                    };
                    if !any_modifier {
                        let preview_open = PREVIEW_ACTIVE.load(Ordering::Acquire);

                        // Escape ALWAYS dismisses an open QuickView overlay immediately.
                        if info.vkCode == VK_ESCAPE.0 as u32 && preview_open {
                            PREVIEW_ACTIVE.store(false, Ordering::Release);
                            HOLD_SESSION_ACTIVE.store(false, Ordering::Release);
                            HOLD_GENERATION.fetch_add(1, Ordering::AcqRel);
                            post_tray(WM_APP_DISMISS, 0, 0);
                            return LRESULT(1);
                        }

                        if info.vkCode == VK_SPACE.0 as u32 {
                            let now_ms = (info.time as usize).max(1);
                            let prev_down = SPACE_DOWN_MS.load(Ordering::Acquire);
                            let hold_mode = HOLD_SPACE_MODE.load(Ordering::Acquire);
                            let is_repeat = prev_down != 0
                                && (HOLD_SESSION_ACTIVE.load(Ordering::Acquire)
                                    || now_ms.wrapping_sub(prev_down) < 600);
                            if !is_repeat {
                                SPACE_DOWN_MS.store(now_ms, Ordering::Release);
                            }

                            if hold_mode {
                                if is_repeat {
                                    if HOLD_SESSION_ACTIVE.load(Ordering::Acquire) || preview_open {
                                        return LRESULT(1);
                                    }
                                    return unsafe {
                                        CallNextHookEx(Some(hhook), code, wparam, lparam)
                                    };
                                }
                                let fg = unsafe { GetForegroundWindow() };
                                if read_class_name(fg)
                                    .is_some_and(|c| is_explorer_or_desktop_class(&c))
                                    && !is_text_focused_in(fg)
                                {
                                    SWALLOW_SPACE_UP.store(true, Ordering::Release);
                                    HOLD_SESSION_ACTIVE.store(true, Ordering::Release);
                                    let hold_gen = HOLD_GENERATION
                                        .fetch_add(1, Ordering::AcqRel)
                                        .wrapping_add(1);
                                    post_tray(
                                        WM_APP_QUERY_SELECTION,
                                        fg.0 as usize,
                                        hold_gen as isize,
                                    );
                                    return LRESULT(1);
                                }
                            } else {
                                // Tap mode: debounce autorepeat without any sticky boolean.
                                let now_ms = info.time as usize;
                                let prev_ms = LAST_TAP_MS.load(Ordering::Relaxed);
                                if is_repeat || now_ms.wrapping_sub(prev_ms) < 160 {
                                    if SWALLOW_SPACE_UP.load(Ordering::Acquire) || preview_open {
                                        return LRESULT(1);
                                    }
                                    return unsafe {
                                        CallNextHookEx(Some(hhook), code, wparam, lparam)
                                    };
                                }
                                let fg = unsafe { GetForegroundWindow() };
                                let main_raw = MAIN_HWND_RAW.load(Ordering::Acquire);
                                let is_ours = main_raw != 0 && fg.0 as isize == main_raw;

                                if preview_open {
                                    // For video/audio with QuickView focused, let Space pause/play.
                                    if is_ours && PREVIEW_IS_MEDIA.load(Ordering::Acquire) {
                                        return unsafe {
                                            CallNextHookEx(Some(hhook), code, wparam, lparam)
                                        };
                                    }
                                    // Otherwise pressing Space while QuickView is open ALWAYS
                                    // dismisses immediately (no COM re-query race).
                                    LAST_TAP_MS.store(now_ms, Ordering::Relaxed);
                                    SWALLOW_SPACE_UP.store(true, Ordering::Release);
                                    PREVIEW_ACTIVE.store(false, Ordering::Release);
                                    post_tray(WM_APP_DISMISS, 0, 0);
                                    return LRESULT(1);
                                } else if read_class_name(fg)
                                    .is_some_and(|c| is_explorer_or_desktop_class(&c))
                                    && !is_text_focused_in(fg)
                                {
                                    LAST_TAP_MS.store(now_ms, Ordering::Relaxed);
                                    SWALLOW_SPACE_UP.store(true, Ordering::Release);
                                    post_tray(WM_APP_QUERY_SELECTION, fg.0 as usize, 0);
                                    return LRESULT(1);
                                }
                            }
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(Some(hhook), code, wparam, lparam) }
    }

    /// Queries the single currently selected filesystem path in a foreground File Explorer
    /// or Desktop window using `IShellWindows` -> `IShellBrowser` -> `IFolderView2`.
    fn query_selected_file(fg: HWND) -> Option<PathBuf> {
        if fg.0.is_null() || unsafe { IsHungAppWindow(fg) }.as_bool() {
            return None;
        }
        let fg_class = read_class_name(fg)?;
        let is_desktop = matches!(fg_class.as_str(), "Progman" | "WorkerW");

        let windows: IShellWindows =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;

        let dispatch = if is_desktop {
            let loc = VARIANT::from(CSIDL_DESKTOP as i32);
            let empty = VARIANT::default();
            let mut hwnd_out = 0i32;
            unsafe {
                windows.FindWindowSW(&loc, &empty, SWC_DESKTOP, &mut hwnd_out, SWFO_NEEDDISPATCH)
            }
            .ok()?
        } else {
            // On Windows 11 tabbed Explorer, multiple tabs share the same `CabinetWClass`
            // top-level HWND AND all report `IsWindowVisible == true`! The active tab is
            // ALWAYS the FIRST `ShellTabWindowClass` child in Z-order returned by `FindWindowExW`.
            let active_tab = unsafe {
                FindWindowExW(Some(fg), None, w!("ShellTabWindowClass"), PCWSTR::null())
                    .unwrap_or_default()
            };
            let count = unsafe { windows.Count() }.ok()?;
            let mut found = None;
            let mut fallback = None;
            for idx in 0..count {
                let index_v = VARIANT::from(idx);
                let Ok(disp) = (unsafe { windows.Item(&index_v) }) else {
                    continue;
                };
                if let Ok(sp) = disp.cast::<IServiceProvider>()
                    && let Ok(browser) =
                        unsafe { sp.QueryService::<IShellBrowser>(&SID_STOPLEVELBROWSER) }
                    && let Ok(browser_hwnd) = unsafe { browser.GetWindow() }
                {
                    if !active_tab.0.is_null() {
                        if browser_hwnd == active_tab {
                            found = Some(disp);
                            break;
                        }
                    } else if browser_hwnd == fg {
                        found = Some(disp);
                        break;
                    }
                    if fallback.is_none() && unsafe { GetAncestor(browser_hwnd, GA_ROOT) } == fg {
                        fallback = Some(disp);
                    }
                }
            }
            found.or(fallback)?
        };

        let sp: IServiceProvider = dispatch.cast().ok()?;
        let browser: IShellBrowser = unsafe { sp.QueryService(&SID_STOPLEVELBROWSER) }.ok()?;
        let shell_view = unsafe { browser.QueryActiveShellView() }.ok()?;
        let folder_view: IFolderView2 = shell_view.cast().ok()?;
        let selection: IShellItemArray = unsafe { folder_view.GetSelection(false) }.ok()?;
        let count = unsafe { selection.GetCount() }.ok()?;
        if count == 0 {
            return None;
        }
        let item: IShellItem = unsafe { selection.GetItemAt(0) }.ok()?;
        let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
        let path_str = unsafe { pwstr.to_string() }.ok();
        unsafe {
            CoTaskMemFree(Some(pwstr.0 as *const std::ffi::c_void));
        }
        path_str.map(PathBuf::from)
    }
}

#[cfg(not(windows))]
mod win_impl {
    use super::*;

    #[derive(Default)]
    pub struct QuickLookService;

    impl QuickLookService {
        pub fn set_preview_state(&self, _active: bool, _is_media: bool) {}

        pub fn swallow_next_space_up(&self) {}

        pub fn sync(&mut self, _ctx: &egui::Context, _state: QuickViewSync) {}

        pub fn drain(&self) -> Vec<QuickLookEvent> {
            Vec::new()
        }

        pub fn shutdown(&mut self) {}
    }
}

pub use win_impl::QuickLookService;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_command_quotes_executable_and_appends_tray_flag() {
        let cmd =
            startup_command_for_exe(Path::new(r"C:\Program Files\FocusView\focusview-rust.exe"));
        assert_eq!(
            cmd,
            "\"C:\\Program Files\\FocusView\\focusview-rust.exe\" --tray"
        );
    }

    #[test]
    fn explorer_and_desktop_window_class_filter_matches_only_shell_hosts() {
        for ok in ["CabinetWClass", "ExploreWClass", "Progman", "WorkerW"] {
            assert!(is_explorer_or_desktop_class(ok), "{ok} should match");
        }
        for nope in [
            "Chrome_WidgetWin_1",
            "Notepad",
            "FocusView",
            "Shell_TrayWnd",
            "",
        ] {
            assert!(!is_explorer_or_desktop_class(nope), "{nope} must not match");
        }
    }

    #[test]
    fn text_input_filter_blocks_rename_and_search_controls_but_allows_file_list() {
        for edit in [
            "Edit",
            "RichEdit20W",
            "RichEditD2DPT",
            "SearchEditBoxWrapperClass",
            "ComboBox",
            "Windows.UI.Input.InputSite.WindowClass",
        ] {
            assert!(
                is_text_input_control_class(edit),
                "{edit} must block QuickView Space"
            );
        }
        for list in ["DirectUIHWND", "SysListView32", "SHELLDLL_DefView", ""] {
            assert!(
                !is_text_input_control_class(list),
                "{list} should allow QuickView Space"
            );
        }
    }

    #[test]
    fn quicklook_previewable_path_respects_media_playback_gate() {
        assert!(is_quicklook_previewable_path(Path::new("photo.jpg"), false));
        assert!(is_quicklook_previewable_path(Path::new("photo.png"), true));
        assert!(!is_quicklook_previewable_path(Path::new("clip.mp4"), false));
        assert!(is_quicklook_previewable_path(Path::new("clip.mp4"), true));
        assert!(!is_quicklook_previewable_path(
            Path::new("song.flac"),
            false
        ));
        assert!(is_quicklook_previewable_path(Path::new("song.flac"), true));
        assert!(!is_quicklook_previewable_path(Path::new("notes.txt"), true));
    }
}
