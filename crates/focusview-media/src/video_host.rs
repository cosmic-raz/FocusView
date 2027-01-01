//! Zero-copy Win32 child `HWND` video viewport (`--wid`) and native always-on-top
//! Picture-in-Picture (`PipWindow`) host.
//!
//! - When docked inside FocusView's main window, the child `HWND` returns `HTTRANSPARENT`
//!   for `WM_NCHITTEST`, seamlessly passing mouse clicks, double-clicks, right-clicks,
//!   wheel events, hover coordinates, and keyboard focus directly to the same-thread
//!   `eframe` parent `HWND` while DWM composites `libmpv`'s D3D11 swapchain at full hardware FPS.
//! - Entering Picture-in-Picture reparents the exact same `libmpv` child `HWND` (`SetParent`)
//!   into a native `WS_OVERLAPPEDWINDOW | WS_EX_TOPMOST` `PipWindow` so video continues
//!   playing at full hardware FPS even when the main FocusView window is minimized.
//! - Closing PiP reparents the child `HWND` back to the main window BEFORE destroying or
//!   hiding `PipWindow` so `libmpv`'s `wid` is never destroyed mid-playback.

use std::{
    collections::VecDeque,
    marker::PhantomData,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DockedRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl DockedRect {
    pub fn is_non_empty(self) -> bool {
        self.width > 0 && self.height > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipAction {
    TogglePause,
    ToggleMute,
    ClosedByUser,
}

#[derive(Default)]
struct PipBridge {
    actions: Mutex<VecDeque<PipAction>>,
    main_hwnd: usize,
    child_hwnd: usize,
    on_wake: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl PipBridge {
    fn push(&self, action: PipAction) {
        let mut q = self
            .actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if q.len() < 32 {
            q.push_back(action);
        }
        drop(q);
        if let Some(wake) = self
            .on_wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            wake();
        }
    }
}

/// UI-thread owned Win32 child `HWND` for `libmpv` (`--wid`) plus optional floating `PipWindow`.
pub struct VideoHost {
    main_hwnd: usize,
    child_hwnd: usize,
    pip_hwnd: Option<usize>,
    in_pip: bool,
    last_docked: Option<(DockedRect, bool)>,
    bridge: Arc<PipBridge>,
    _not_send_sync: PhantomData<*mut ()>,
}

impl VideoHost {
    /// Creates a hidden Win32 child `HWND` parented to `main_hwnd`.
    /// Must be called on the UI thread that owns `main_hwnd`.
    pub fn new(
        main_hwnd: usize,
        on_wake: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            windows_impl::create_video_host(main_hwnd, on_wake)
        }
        #[cfg(not(windows))]
        {
            let _ = (main_hwnd, on_wake);
            Err("Win32 video child HWND requires Windows.".into())
        }
    }

    /// Integer `--wid` value to pass to `libmpv` (`wid` option).
    pub fn wid(&self) -> i64 {
        self.child_hwnd as isize as i64
    }

    pub fn is_in_pip(&self) -> bool {
        self.in_pip
    }

    /// Drains user interactions originating from the native `PipWindow` (`Space`, `M`, `Escape`, window close).
    pub fn drain_pip_actions(&mut self) -> Vec<PipAction> {
        let actions: Vec<PipAction> = self
            .bridge
            .actions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
            .collect();
        if actions.contains(&PipAction::ClosedByUser) {
            self.in_pip = false;
            self.last_docked = None;
        }
        actions
    }

    /// Positions and shows/hides the docked child `HWND` inside `main_hwnd`.
    /// Calls `SetWindowPos` / `ShowWindow` ONLY when `(rect, visible)` actually changes.
    /// Does nothing while reparented into `PipWindow`.
    pub fn sync_docked(&mut self, rect: DockedRect, visible: bool) {
        if self.in_pip {
            return;
        }
        let effective_visible = visible && rect.is_non_empty();
        if self.last_docked == Some((rect, effective_visible)) {
            return;
        }
        self.last_docked = Some((rect, effective_visible));
        #[cfg(windows)]
        windows_impl::apply_docked_rect(self.child_hwnd, rect, effective_visible);
    }

    /// Immediately hides the docked child `HWND` (no-op if currently in PiP).
    pub fn hide_docked(&mut self) {
        let rect = self.last_docked.map_or(DockedRect::default(), |(r, _)| r);
        self.sync_docked(rect, false);
    }

    /// Opens (or focuses) the always-on-top native `PipWindow` sized to `aspect_ratio`
    /// and reparents `child_hwnd` into it.
    pub fn enter_pip(&mut self, video_width: u32, video_height: u32) -> Result<(), String> {
        #[cfg(windows)]
        {
            windows_impl::enter_pip(self, video_width, video_height)
        }
        #[cfg(not(windows))]
        {
            let _ = (video_width, video_height);
            Err("Picture-in-Picture requires Windows.".into())
        }
    }

    /// Reparents `child_hwnd` back to `main_hwnd` and hides/closes `PipWindow` without
    /// interrupting `libmpv` playback.
    pub fn exit_pip(&mut self) {
        if !self.in_pip && self.pip_hwnd.is_none() {
            return;
        }
        #[cfg(windows)]
        windows_impl::exit_pip(self);
        self.in_pip = false;
        self.last_docked = None;
    }
}

impl Drop for VideoHost {
    fn drop(&mut self) {
        #[cfg(windows)]
        windows_impl::destroy_video_host(self);
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Once;
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
            Graphics::Gdi::{
                BLACK_BRUSH, BeginPaint, EndPaint, FillRect, GetStockObject, HBRUSH, HDC,
                PAINTSTRUCT,
            },
            System::{
                LibraryLoader::GetModuleHandleW,
                Threading::{GetCurrentProcessId, GetCurrentThreadId},
            },
            UI::WindowsAndMessaging::{
                AdjustWindowRectEx, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW,
                DefWindowProcW, DestroyWindow, GWL_STYLE, GWLP_USERDATA, GetClientRect,
                GetWindowLongPtrW, GetWindowThreadProcessId, HTTRANSPARENT, HWND_TOP, IDC_ARROW,
                IsWindow, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW, SW_SHOWNA,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetParent, SetWindowLongPtrW,
                SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_ERASEBKGND,
                WM_KEYDOWN, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_CHILD,
                WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DISABLED, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
            },
        },
        core::PCWSTR,
    };

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDpiForWindow(hwnd: *mut std::ffi::c_void) -> u32;
    }

    const CHILD_CLASS_NAME: &[u16] = &[
        b'F' as u16,
        b'o' as u16,
        b'c' as u16,
        b'u' as u16,
        b's' as u16,
        b'V' as u16,
        b'i' as u16,
        b'e' as u16,
        b'w' as u16,
        b'M' as u16,
        b'p' as u16,
        b'v' as u16,
        b'C' as u16,
        b'h' as u16,
        b'i' as u16,
        b'l' as u16,
        b'd' as u16,
        0,
    ];
    const PIP_CLASS_NAME: &[u16] = &[
        b'F' as u16,
        b'o' as u16,
        b'c' as u16,
        b'u' as u16,
        b's' as u16,
        b'V' as u16,
        b'i' as u16,
        b'e' as u16,
        b'w' as u16,
        b'M' as u16,
        b'p' as u16,
        b'v' as u16,
        b'P' as u16,
        b'i' as u16,
        b'p' as u16,
        0,
    ];

    static REGISTER_CLASSES: Once = Once::new();

    fn owns_current_thread_window(hwnd: HWND) -> bool {
        if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return false;
        }
        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        tid != 0
            && tid == unsafe { GetCurrentThreadId() }
            && pid == unsafe { GetCurrentProcessId() }
    }

    unsafe extern "system" fn child_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        catch_unwind(AssertUnwindSafe(|| unsafe {
            match msg {
                // Pass all mouse hit-testing through to our same-thread parent window
                // (either main eframe HWND when docked, or PipWindow HWND when in PiP).
                WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
                WM_ERASEBKGND => {
                    let hdc = HDC(wparam.0 as *mut _);
                    let mut rc = RECT::default();
                    if GetClientRect(hwnd, &mut rc).is_ok() {
                        let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                        let _ = FillRect(hdc, &rc, brush);
                    }
                    LRESULT(1)
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let hdc = BeginPaint(hwnd, &mut ps);
                    if !hdc.is_invalid() {
                        let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                        let _ = FillRect(hdc, &ps.rcPaint, brush);
                        let _ = EndPaint(hwnd, &ps);
                    }
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }))
        .unwrap_or(LRESULT(0))
    }

    unsafe extern "system" fn pip_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        catch_unwind(AssertUnwindSafe(|| unsafe {
            if msg == WM_NCDESTROY {
                let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if raw != 0 {
                    let ptr = raw as *mut Arc<PipBridge>;
                    if ptr.is_aligned() {
                        drop(Box::from_raw(ptr));
                    }
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Arc<PipBridge>;
            let valid_ptr = !ptr.is_null() && ptr.is_aligned();
            match msg {
                WM_SIZE => {
                    if valid_ptr {
                        // SAFETY: `ptr` points to a live `Arc<PipBridge>` allocated in `enter_pip`
                        // and freed exclusively in `WM_NCDESTROY`.
                        let bridge = &*ptr;
                        let child = HWND(bridge.child_hwnd as *mut _);
                        if IsWindow(Some(child)).as_bool() {
                            let width = (lparam.0 & 0xFFFF) as i16 as i32;
                            let height = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                            if width > 0 && height > 0 {
                                let _ = SetWindowPos(
                                    child,
                                    Some(HWND_TOP),
                                    0,
                                    0,
                                    width,
                                    height,
                                    SWP_NOZORDER | SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                    LRESULT(0)
                }
                WM_KEYDOWN => {
                    if valid_ptr {
                        let bridge = &*ptr;
                        let vk = wparam.0 as u32;
                        let is_repeat = (lparam.0 & (1 << 30)) != 0;
                        if !is_repeat {
                            match vk {
                                0x20 => {
                                    bridge.push(PipAction::TogglePause);
                                    return LRESULT(0);
                                }
                                0x4D => {
                                    bridge.push(PipAction::ToggleMute);
                                    return LRESULT(0);
                                }
                                0x1B => {
                                    reparent_child_to_main(hwnd, bridge);
                                    bridge.push(PipAction::ClosedByUser);
                                    return LRESULT(0);
                                }
                                _ => {}
                            }
                        }
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_CLOSE => {
                    // CRITICAL: Reparent `child_hwnd` back to `main_hwnd` BEFORE hiding/closing
                    // `PipWindow` so Win32 never destroys `libmpv`'s active `wid` child HWND!
                    if valid_ptr {
                        let bridge = &*ptr;
                        reparent_child_to_main(hwnd, bridge);
                        bridge.push(PipAction::ClosedByUser);
                    } else {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }))
        .unwrap_or(LRESULT(0))
    }

    fn reparent_child_to_main(pip_hwnd: HWND, bridge: &PipBridge) {
        let child = HWND(bridge.child_hwnd as *mut _);
        let main = HWND(bridge.main_hwnd as *mut _);
        if unsafe { IsWindow(Some(child)) }.as_bool() {
            let _ = unsafe { ShowWindow(child, SW_HIDE) };
            if unsafe { IsWindow(Some(main)) }.as_bool() {
                let _ = unsafe { SetParent(child, Some(main)) };
            }
        }
        let _ = unsafe { ShowWindow(pip_hwnd, SW_HIDE) };
    }

    fn ensure_window_classes() {
        REGISTER_CLASSES.call_once(|| unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let black_brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

            let child_cls = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(child_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                hbrBackground: black_brush,
                lpszClassName: PCWSTR(CHILD_CLASS_NAME.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&child_cls);

            let pip_cls = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(pip_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                hbrBackground: black_brush,
                lpszClassName: PCWSTR(PIP_CLASS_NAME.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&pip_cls);
        });
    }

    pub(super) fn create_video_host(
        main_hwnd: usize,
        on_wake: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Result<VideoHost, String> {
        let parent = HWND(main_hwnd as *mut _);
        if !owns_current_thread_window(parent) {
            return Err("Main window handle is invalid or owned by another thread.".into());
        }
        ensure_window_classes();

        // Ensure parent clips child window airspace cleanly.
        unsafe {
            let style = GetWindowLongPtrW(parent, GWL_STYLE);
            if (style as u32) & WS_CLIPCHILDREN.0 == 0 {
                let _ = SetWindowLongPtrW(parent, GWL_STYLE, style | (WS_CLIPCHILDREN.0 as isize));
            }
        }

        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        // Create hidden 1x1 disabled child window; `WS_DISABLED` makes Win32 `WindowFromPoint`
        // skip both `child` AND `libmpv`'s internal child HWND so mouse move, right-click,
        // double-click, and wheel events ALWAYS reach `main_hwnd` in windowed and fullscreen modes.
        let child = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(CHILD_CLASS_NAME.as_ptr()),
                PCWSTR::null(),
                WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_DISABLED,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .map_err(|e| format!("Could not create video child HWND: {e}"))?;

        let child_usize = child.0 as usize;
        let bridge = Arc::new(PipBridge {
            actions: Mutex::new(VecDeque::new()),
            main_hwnd,
            child_hwnd: child_usize,
            on_wake: Mutex::new(on_wake),
        });

        Ok(VideoHost {
            main_hwnd,
            child_hwnd: child_usize,
            pip_hwnd: None,
            in_pip: false,
            last_docked: None,
            bridge,
            _not_send_sync: PhantomData,
        })
    }

    pub(super) fn apply_docked_rect(child_hwnd: usize, rect: DockedRect, visible: bool) {
        let child = HWND(child_hwnd as *mut _);
        if !unsafe { IsWindow(Some(child)) }.as_bool() {
            return;
        }
        unsafe {
            // Always keep `child` sized to the real stage dimensions (even while hidden)
            // so `libmpv` initializes its D3D11 swapchain at the final resolution instead
            // of stretching/flashing a 1x1 surface when `ShowWindow(SW_SHOWNA)` reveals it.
            if rect.is_non_empty() {
                let flags = if visible {
                    SWP_NOACTIVATE
                } else {
                    SWP_NOACTIVATE | SWP_NOZORDER
                };
                let _ = SetWindowPos(
                    child,
                    Some(HWND_TOP),
                    rect.x,
                    rect.y,
                    rect.width.max(1),
                    rect.height.max(1),
                    flags,
                );
            }
            if visible && rect.is_non_empty() {
                let _ = ShowWindow(child, SW_SHOWNA);
            } else {
                let _ = ShowWindow(child, SW_HIDE);
            }
        }
    }

    pub(super) fn enter_pip(
        host: &mut VideoHost,
        video_width: u32,
        video_height: u32,
    ) -> Result<(), String> {
        let child = HWND(host.child_hwnd as *mut _);
        if !owns_current_thread_window(child) {
            return Err("Video child HWND is unavailable.".into());
        }
        let aspect = if video_width > 0 && video_height > 0 {
            (video_width as f64 / video_height as f64).clamp(0.35, 3.5)
        } else {
            16.0 / 9.0
        };
        let dpi = unsafe { GetDpiForWindow(host.main_hwnd as *mut _) }.clamp(96, 384) as f64;
        let scale = dpi / 96.0;
        let client_w = (480.0 * scale).round() as i32;
        let client_h = ((client_w as f64 / aspect).round() as i32).clamp(
            (180.0 * scale).round() as i32,
            (720.0 * scale).round() as i32,
        );
        let style: WINDOW_STYLE = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let ex_style: WINDOW_EX_STYLE = WS_EX_TOPMOST;
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        let _ = unsafe { AdjustWindowRectEx(&mut wr, style, false, ex_style) };
        let outer_w = (wr.right - wr.left).max((240.0 * scale).round() as i32);
        let outer_h = (wr.bottom - wr.top).max((160.0 * scale).round() as i32);

        let pip_hwnd = if let Some(existing) = host.pip_hwnd
            && unsafe { IsWindow(Some(HWND(existing as *mut _))) }.as_bool()
        {
            let existing_hwnd = HWND(existing as *mut _);
            unsafe {
                let _ = SetWindowPos(
                    existing_hwnd,
                    None,
                    0,
                    0,
                    outer_w,
                    outer_h,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            existing_hwnd
        } else {
            ensure_window_classes();
            let title: Vec<u16> = "FocusView — Picture in Picture"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            let created = unsafe {
                CreateWindowExW(
                    ex_style,
                    PCWSTR(PIP_CLASS_NAME.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    style,
                    120,
                    120,
                    outer_w,
                    outer_h,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
            }
            .map_err(|e| format!("Could not create Picture-in-Picture window: {e}"))?;

            let boxed_arc = Box::into_raw(Box::new(Arc::clone(&host.bridge)));
            unsafe {
                let _ = SetWindowLongPtrW(created, GWLP_USERDATA, boxed_arc as isize);
            }
            host.pip_hwnd = Some(created.0 as usize);
            created
        };

        unsafe {
            let _ = SetParent(child, Some(pip_hwnd));
            let mut cr = RECT::default();
            let _ = GetClientRect(pip_hwnd, &mut cr);
            let w = (cr.right - cr.left).max(1);
            let h = (cr.bottom - cr.top).max(1);
            let cur_style = GetWindowLongPtrW(child, GWL_STYLE);
            let _ = SetWindowLongPtrW(
                child,
                GWL_STYLE,
                cur_style | ((WS_CHILD.0 | WS_DISABLED.0) as isize),
            );
            let _ = SetWindowPos(
                child,
                Some(HWND_TOP),
                0,
                0,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(child, SW_SHOWNA);
            let _ = ShowWindow(pip_hwnd, SW_SHOW);
            let _ = SetWindowPos(
                pip_hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        host.in_pip = true;
        host.last_docked = None;
        Ok(())
    }

    pub(super) fn exit_pip(host: &mut VideoHost) {
        let child = HWND(host.child_hwnd as *mut _);
        let main = HWND(host.main_hwnd as *mut _);
        unsafe {
            if IsWindow(Some(child)).as_bool() {
                let _ = ShowWindow(child, SW_HIDE);
                if IsWindow(Some(main)).as_bool() {
                    let _ = SetParent(child, Some(main));
                }
            }
            if let Some(pip) = host.pip_hwnd {
                let pip_hwnd = HWND(pip as *mut _);
                if IsWindow(Some(pip_hwnd)).as_bool() {
                    let _ = ShowWindow(pip_hwnd, SW_HIDE);
                }
            }
        }
    }

    pub(super) fn destroy_video_host(host: &mut VideoHost) {
        exit_pip(host);
        let child = HWND(host.child_hwnd as *mut _);
        unsafe {
            if IsWindow(Some(child)).as_bool() {
                let _ = DestroyWindow(child);
            }
            host.child_hwnd = 0;

            if let Some(pip) = host.pip_hwnd.take() {
                let pip_hwnd = HWND(pip as *mut _);
                if IsWindow(Some(pip_hwnd)).as_bool() {
                    // `WM_NCDESTROY` inside `pip_wnd_proc` clears and frees `GWLP_USERDATA`.
                    let _ = DestroyWindow(pip_hwnd);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::UI::WindowsAndMessaging::{GetParent, IsWindowVisible, SendMessageW};

        #[test]
        fn child_hwnd_and_pip_reparenting_preserve_child_on_pip_close() {
            ensure_window_classes();
            let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            let main_parent = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(PIP_CLASS_NAME.as_ptr()),
                    PCWSTR::null(),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    640,
                    480,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
            }
            .expect("dummy parent HWND");

            let mut host = create_video_host(main_parent.0 as usize, None).expect("VideoHost");
            let child = HWND(host.child_hwnd as *mut _);
            assert!(unsafe { IsWindow(Some(child)) }.as_bool());
            assert_eq!(unsafe { GetParent(child) }.unwrap(), main_parent);

            // Hit-test must return HTTRANSPARENT AND WS_DISABLED must be set so Win32
            // mouse move / right-click / double-click / wheel always reach the parent HWND.
            let hit =
                unsafe { SendMessageW(child, WM_NCHITTEST, Some(WPARAM(0)), Some(LPARAM(0))) };
            assert_eq!(hit.0, HTTRANSPARENT as isize);
            let child_style = unsafe { GetWindowLongPtrW(child, GWL_STYLE) } as u32;
            assert_ne!(child_style & WS_DISABLED.0, 0);

            // Enter PiP and verify reparenting.
            host.enter_pip(1920, 1080).expect("enter PiP");
            assert!(host.is_in_pip());
            let pip_hwnd = HWND(host.pip_hwnd.unwrap() as *mut _);
            assert_eq!(unsafe { GetParent(child) }.unwrap(), pip_hwnd);

            // Simulate user pressing Space, M, and clicking [X] (WM_CLOSE) on PiP window!
            unsafe {
                let _ = SendMessageW(pip_hwnd, WM_KEYDOWN, Some(WPARAM(0x20)), Some(LPARAM(0)));
                let _ = SendMessageW(pip_hwnd, WM_KEYDOWN, Some(WPARAM(0x4D)), Some(LPARAM(0)));
                let _ = SendMessageW(pip_hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
            }

            // Child HWND MUST remain alive and reparented back to `main_parent`!
            assert!(unsafe { IsWindow(Some(child)) }.as_bool());
            assert_eq!(unsafe { GetParent(child) }.unwrap(), main_parent);
            assert!(!unsafe { IsWindowVisible(pip_hwnd) }.as_bool());

            let actions = host.drain_pip_actions();
            assert_eq!(
                actions,
                vec![
                    PipAction::TogglePause,
                    PipAction::ToggleMute,
                    PipAction::ClosedByUser
                ]
            );
            assert!(!host.is_in_pip());

            drop(host);
            assert!(!unsafe { IsWindow(Some(child)) }.as_bool());
            unsafe {
                let _ = DestroyWindow(main_parent);
            }
        }
    }
}
