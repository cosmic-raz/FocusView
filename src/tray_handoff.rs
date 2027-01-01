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
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Threading::{
                GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow,
            DispatchMessageW, FindWindowExW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
            GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW, PostQuitMessage,
            RegisterClassW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, SetWindowLongPtrW,
            TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
            WM_NCDESTROY, WNDCLASSW,
        },
    },
    core::{PCWSTR, PWSTR},
};

const CLASS_NAME: &str = "FocusViewTrayHandoffV1";
const HANDOFF_MAGIC: usize = 0x4656_5452; // "FVTR" (UTF-16LE path handoff to tray instance)
const HANDOFF_QUIT_MAGIC: usize = 0x4656_5154; // "FVQT" (installer/CLI graceful --quit request)
const MAX_HANDOFF_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub struct HandoffRequest {
    pub path: Option<PathBuf>,
    pub quit: bool,
}

struct SharedState {
    in_tray: AtomicBool,
    stopping: AtomicBool,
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
            stopping: AtomicBool::new(false),
            pending: Mutex::new(None),
            ctx,
        });
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let worker_shared = Arc::clone(&shared);
        let worker_hwnd = Arc::clone(&hwnd_slot);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("focusview-tray-handoff".into())
            .spawn(move || run_message_loop(worker_shared, worker_hwnd, ready_tx))
            .ok()?;
        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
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
        self.shared.stopping.store(true, Ordering::Release);
        let raw = self.hwnd.swap(0, Ordering::AcqRel);
        if raw != 0 {
            // SAFETY: Posting WM_CLOSE to our own message-only window cleanly exits GetMessageW.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn process_executable_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: Queries Win32 image path with limited-query handle and closes handle immediately.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 4096];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 || (len as usize) > buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
    }
}

fn is_same_executable_pid(other_pid: u32) -> bool {
    let self_pid = unsafe { GetCurrentProcessId() };
    if other_pid == 0 {
        return false;
    }
    if other_pid == self_pid {
        return true;
    }
    let Some(ours) = process_executable_path(self_pid) else {
        return false;
    };
    process_executable_path(other_pid).is_some_and(|theirs| theirs == ours)
}

fn is_rejected_device_path(path: &Path) -> bool {
    let s = path.as_os_str().to_string_lossy().to_ascii_lowercase();
    s.starts_with(r"\\.\") || s.starts_with(r"\\?\globalroot")
}

/// Sends a message-only sender `HWND` owned by this process so the receiver can
/// authenticate `wparam` (`sender_hwnd` -> `GetWindowThreadProcessId` -> `QueryFullProcessImageNameW`).
fn with_authenticated_sender_hwnd<T>(f: impl FnOnce(HWND) -> T) -> T {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: Temporary message-only `STATIC` HWND owned by this thread, destroyed before return.
    let sender = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .unwrap_or_default()
    };
    let out = f(sender);
    if !sender.0.is_null() {
        unsafe {
            let _ = DestroyWindow(sender);
        }
    }
    out
}

/// Signals any running FocusView instance(s) (tray or visible) belonging to the same executable
/// to shut down gracefully (used by installer/uninstaller `--quit`).
pub fn request_quit_existing_instances() -> bool {
    let self_pid = unsafe { GetCurrentProcessId() };
    let class_wide: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    let cds = COPYDATASTRUCT {
        dwData: HANDOFF_QUIT_MAGIC,
        cbData: 0,
        lpData: std::ptr::null_mut(),
    };
    with_authenticated_sender_hwnd(|sender_hwnd| {
        let mut any_notified = false;
        let mut prev: Option<HWND> = None;
        for _ in 0..16 {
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
            unsafe {
                let _ = GetWindowThreadProcessId(hwnd, Some(&mut owner_pid));
            }
            if owner_pid == 0 || owner_pid == self_pid || !is_same_executable_pid(owner_pid) {
                continue;
            }
            let mut result: usize = 0;
            let sent = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    WPARAM(sender_hwnd.0 as usize),
                    LPARAM(&cds as *const COPYDATASTRUCT as isize),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    1500,
                    Some(&mut result),
                )
            };
            if sent.0 != 0 && result == 1 {
                any_notified = true;
            }
        }
        any_notified
    })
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
            if is_rejected_device_path(&resolved) {
                return false;
            }
            let wide: Vec<u16> = resolved.as_os_str().encode_wide().collect();
            if wide.contains(&0) || wide.len() * 2 > MAX_HANDOFF_BYTES {
                return false;
            }
            wide.into_iter().flat_map(u16::to_le_bytes).collect()
        }
        None => Vec::new(),
    };
    let self_pid = unsafe { GetCurrentProcessId() };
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
    with_authenticated_sender_hwnd(|sender_hwnd| {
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
            if owner_pid == 0 || owner_pid == self_pid || !is_same_executable_pid(owner_pid) {
                continue;
            }
            // Grant foreground focus permission proactively so the tray instance can rise cleanly.
            unsafe {
                let _ = AllowSetForegroundWindow(owner_pid);
            }
            let mut result: usize = 0;
            // SAFETY: `cds` and `payload` remain alive for the entire synchronous timeout call.
            let sent = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    WPARAM(sender_hwnd.0 as usize),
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
    })
}

fn run_message_loop(
    shared: Arc<SharedState>,
    hwnd_slot: Arc<AtomicIsize>,
    ready_tx: mpsc::SyncSender<()>,
) {
    let class_wide: Vec<u16> = CLASS_NAME.encode_utf16().chain(Some(0)).collect();
    // SAFETY: Standard Win32 message-only window class registration and GetMessageW loop.
    unsafe {
        let Ok(hinstance) = GetModuleHandleW(PCWSTR::null()) else {
            let _ = ready_tx.send(());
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
            let _ = ready_tx.send(());
            return;
        };
        let stopping_flag = Arc::clone(&shared);
        let raw_ptr = Arc::into_raw(shared);
        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
        let _ = ready_tx.send(());

        let mut msg = MSG::default();
        while !stopping_flag.stopping.load(Ordering::Acquire)
            && GetMessageW(&mut msg, None, 0, 0).as_bool()
        {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd_slot.store(0, Ordering::Release);
        if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool() {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        drop(Arc::from_raw(raw_ptr));
    }
}

unsafe extern "system" fn handoff_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        handoff_wndproc_inner(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or(LRESULT(0))
}

unsafe fn handoff_wndproc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            let user_data = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            let state_ptr = user_data as *const SharedState;
            let cds_ptr = lparam.0 as *const COPYDATASTRUCT;
            if state_ptr.is_null()
                || !state_ptr.is_aligned()
                || cds_ptr.is_null()
                || !cds_ptr.is_aligned()
            {
                return LRESULT(0);
            }
            // Verify the sender HWND (`wparam`) belongs to a running instance of our own executable.
            let sender_hwnd = HWND(wparam.0 as *mut c_void);
            if sender_hwnd.0.is_null() {
                return LRESULT(0);
            }
            let mut sender_pid: u32 = 0;
            unsafe {
                let _ = GetWindowThreadProcessId(sender_hwnd, Some(&mut sender_pid));
            }
            if !is_same_executable_pid(sender_pid) {
                return LRESULT(0);
            }

            let shared = unsafe { &*state_ptr };
            let cds = unsafe { &*cds_ptr };
            if cds.dwData == HANDOFF_QUIT_MAGIC {
                if let Ok(mut slot) = shared.pending.lock() {
                    *slot = Some(HandoffRequest {
                        path: None,
                        quit: true,
                    });
                }
                shared.ctx.request_repaint();
                return LRESULT(1);
            }
            if !shared.in_tray.load(Ordering::Acquire) {
                return LRESULT(0);
            }
            if cds.dwData != HANDOFF_MAGIC
                || (cds.cbData as usize) > MAX_HANDOFF_BYTES
                || !(cds.cbData as usize).is_multiple_of(2)
            {
                return LRESULT(0);
            }
            let path = if cds.cbData == 0 || cds.lpData.is_null() {
                None
            } else {
                let slice = unsafe {
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                };
                let units: Vec<u16> = slice
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                if units.contains(&0) {
                    return LRESULT(0);
                }
                let candidate = PathBuf::from(OsString::from_wide(&units));
                if candidate.as_os_str().is_empty() || is_rejected_device_path(&candidate) {
                    return LRESULT(0);
                }
                Some(candidate)
            };
            if let Ok(mut slot) = shared.pending.lock() {
                *slot = Some(HandoffRequest { path, quit: false });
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
        WM_NCDESTROY => {
            unsafe {
                let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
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
