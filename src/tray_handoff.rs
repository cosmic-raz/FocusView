//! Lightweight Windows WM_COPYDATA handoff for waking a hidden tray instance.
//!
//! When FocusView is sitting silently in the Windows system tray (`in_tray == true`),
//! double-clicking a photo in File Explorer or launching FocusView from the Start Menu
//! hands the optional file path directly to the hidden tray instance so it wakes
//! instantly with full writable settings and zero duplicate processes.
//!
//! If an existing FocusView window is already visible on screen (`in_tray == false`),
//! it declines the handoff so users can still intentionally open multiple side-by-side
//! FocusView windows.

use eframe::egui;
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering},
    },
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow,
            DispatchMessageW, FindWindowExW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
            GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, PostQuitMessage,
            RegisterClassW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, SetWindowLongPtrW,
            TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
            WNDCLASSW,
        },
    },
    core::PCWSTR,
};

const CLASS_NAME: &str = "FocusViewTrayHandoffV1";
const HANDOFF_MAGIC: usize = 0x4656_5452; // "FVTR"
const MAX_HANDOFF_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug)]
pub struct HandoffRequest {
    pub path: Option<PathBuf>,
}

struct SharedState {
    in_tray: AtomicBool,
    pending: Mutex<Option<HandoffRequest>>,
    ctx: egui::Context,
}

pub struct Receiver {
    shared: Arc<SharedState>,
    hwnd: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

impl Receiver {
    pub fn start(ctx: egui::Context, initially_in_tray: bool) -> Option<Self> {
        let shared = Arc::new(SharedState {
            in_tray: AtomicBool::new(initially_in_tray),
            pending: Mutex::new(None),
            ctx,
        });
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let worker_shared = Arc::clone(&shared);
        let worker_hwnd = Arc::clone(&hwnd_slot);
        let thread = thread::Builder::new()
            .name("focusview-tray-handoff".into())
            .spawn(move || run_message_loop(worker_shared, worker_hwnd))
            .ok()?;
        Some(Self {
            shared,
            hwnd: hwnd_slot,
            thread: Some(thread),
        })
    }

    pub fn set_in_tray(&self, in_tray: bool) {
        self.shared.in_tray.store(in_tray, Ordering::Release);
    }

    pub fn take_pending(&self) -> Option<HandoffRequest> {
        self.shared
            .pending
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            // SAFETY: Posting WM_CLOSE to our own message-only window cleanly exits GetMessageW.
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Attempts to hand off launch to an existing **hidden tray** FocusView instance.
/// Returns `true` only if a hidden tray instance accepted the handoff.
pub fn try_handoff_to_tray_instance(target_path: Option<&Path>) -> bool {
    let payload: Vec<u8> = match target_path {
        Some(path) => {
            let resolved = if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(path))
                    .unwrap_or_else(|_| path.to_path_buf())
            };
            let text = resolved.to_string_lossy();
            if text.len() > MAX_HANDOFF_BYTES {
                return false;
            }
            text.as_bytes().to_vec()
        }
        None => Vec::new(),
    };
    let class_wide: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    let cds = COPYDATASTRUCT {
        dwData: HANDOFF_MAGIC,
        cbData: payload.len() as u32,
        lpData: if payload.is_empty() {
            std::ptr::null_mut()
        } else {
            payload.as_ptr() as *mut c_void
        },
    };
    let mut prev: Option<HWND> = None;
    for _ in 0..16 {
        // SAFETY: Querying message-only windows matching our exact application class name.
        let found = unsafe {
            FindWindowExW(
                Some(HWND_MESSAGE),
                prev,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR::null(),
            )
        };
        let Ok(hwnd) = found else {
            break;
        };
        if hwnd.0.is_null() {
            break;
        }
        prev = Some(hwnd);
        let mut owner_pid: u32 = 0;
        // SAFETY: Read-only query of window owner PID.
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut owner_pid));
        }
        if owner_pid != 0 {
            // Grant foreground focus permission proactively so the tray instance can rise cleanly.
            unsafe {
                let _ = AllowSetForegroundWindow(owner_pid);
            }
        }
        let mut result: usize = 0;
        // SAFETY: `cds` and `payload` remain alive for the entire synchronous timeout call.
        let sent = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                WPARAM(0),
                LPARAM(&cds as *const COPYDATASTRUCT as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                1500,
                Some(&mut result),
            )
        };
        if sent.0 != 0 && result == 1 {
            return true;
        }
    }
    false
}

fn run_message_loop(shared: Arc<SharedState>, hwnd_slot: Arc<AtomicIsize>) {
    let class_wide: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: Standard Win32 message-only window class registration and GetMessageW loop.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(PCWSTR::null()) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(handoff_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_wide.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinstance.into()),
            None,
        ) else {
            return;
        };
        let raw_ptr = Arc::into_raw(shared);
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd_slot.store(0, Ordering::Release);
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Arc::from_raw(raw_ptr));
    }
}

unsafe extern "system" fn handoff_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let user_data = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if user_data == 0 || lparam.0 == 0 {
                return LRESULT(0);
            }
            let shared = unsafe { &*(user_data as *const SharedState) };
            if !shared.in_tray.load(Ordering::Acquire) {
                return LRESULT(0);
            }
            let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if cds.dwData != HANDOFF_MAGIC || (cds.cbData as usize) > MAX_HANDOFF_BYTES {
                return LRESULT(0);
            }
            let path = if cds.cbData == 0 || cds.lpData.is_null() {
                None
            } else {
                let slice =
                    unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
                std::str::from_utf8(slice)
                    .ok()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            };
            if let Ok(mut slot) = shared.pending.lock() {
                *slot = Some(HandoffRequest { path });
            }
            shared.ctx.request_repaint();
            LRESULT(1)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
