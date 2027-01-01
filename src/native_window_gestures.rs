//! Native hit testing for this viewer's UI-thread window only.
//! Windows starts move/resize from the real non-client pointer messages. No
//! synthetic messages, global hooks, borrowed event payloads or workers.
use std::{
    cell::RefCell,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, GetWindowThreadProcessId, HTBOTTOM, HTBOTTOMLEFT,
        HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, WM_CHAR,
        WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WS_CAPTION,
        WS_CHILD,
    },
};

static SWALLOW_QUICKVIEW_SPACE_CHAR: AtomicBool = AtomicBool::new(false);
static SWALLOW_QUICKVIEW_SPACE_UP: AtomicBool = AtomicBool::new(false);

type Procedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;
#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(window: HWND, procedure: Option<Procedure>, id: usize, data: usize)
    -> i32;
    fn RemoveWindowSubclass(window: HWND, procedure: Option<Procedure>, id: usize) -> i32;
    fn DefSubclassProc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
}
const SUBCLASS_ID: usize = 0x4656_5247;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Caption,
    West,
    East,
    North,
    South,
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}
impl Gesture {
    fn hit(self) -> u32 {
        match self {
            Self::Caption => HTCAPTION,
            Self::West => HTLEFT,
            Self::East => HTRIGHT,
            Self::North => HTTOP,
            Self::South => HTBOTTOM,
            Self::NorthWest => HTTOPLEFT,
            Self::NorthEast => HTTOPRIGHT,
            Self::SouthWest => HTBOTTOMLEFT,
            Self::SouthEast => HTBOTTOMRIGHT,
        }
    }
}
#[derive(Clone, Copy, Default)]
pub struct Bounds([i32; 4]);
impl Bounds {
    pub fn from_points(rect: [f32; 4], scale: f32) -> Self {
        if !scale.is_finite() || scale <= 0. || rect.iter().any(|v| !v.is_finite()) {
            return Self::default();
        }
        Self([
            (rect[0] * scale).floor() as i32,
            (rect[1] * scale).floor() as i32,
            (rect[2] * scale).ceil() as i32,
            (rect[3] * scale).ceil() as i32,
        ])
    }
    fn contains(self, point: POINT) -> bool {
        let [left, top, right, bottom] = self.0;
        point.x >= left && point.x < right && point.y >= top && point.y < bottom
    }
}
#[derive(Default)]
struct Regions {
    captions: Vec<Bounds>,
    edges: Vec<(Bounds, Gesture)>,
}
impl Regions {
    fn hit(&self, point: POINT) -> Option<Gesture> {
        self.edges
            .iter()
            .find(|(bounds, _)| bounds.contains(point))
            .map(|(_, hit)| *hit)
            .or_else(|| {
                self.captions
                    .iter()
                    .any(|bounds| bounds.contains(point))
                    .then_some(Gesture::Caption)
            })
    }
}
#[derive(Default)]
struct State(RefCell<Regions>);
fn screen_point(lparam: LPARAM) -> POINT {
    POINT {
        x: lparam.0 as u16 as i16 as i32,
        y: (lparam.0 >> 16) as u16 as i16 as i32,
    }
}
fn owns_ui_window(hwnd: HWND) -> bool {
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    !hwnd.is_invalid()
        && thread != 0
        && thread == unsafe { GetCurrentThreadId() }
        && process == unsafe { GetCurrentProcessId() }
}
unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        procedure_inner(hwnd, message, wparam, lparam, id, data)
    }))
    .unwrap_or(LRESULT(0))
}

unsafe fn procedure_inner(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if message == WM_NCHITTEST && data != 0 {
        let state_ptr = data as *const State;
        let mut point = screen_point(lparam);
        if state_ptr.is_aligned() && unsafe { ScreenToClient(hwnd, &mut point) }.as_bool() {
            // SAFETY: the UI-thread owner retains this stable Box until removing
            // our subclass. `try_borrow()` avoids any RefCell panic if re-entered.
            let hit = unsafe { &*state_ptr }
                .0
                .try_borrow()
                .ok()
                .and_then(|regions| regions.hit(point));
            if let Some(hit) = hit {
                return LRESULT(hit.hit() as isize);
            }
        }
    } else if message == WM_NCCALCSIZE {
        // winit keeps WS_CAPTION on undecorated top-level windows and clears
        // WS_OVERLAPPEDWINDOW (removing WS_CAPTION) exclusively while fullscreen.
        // Returning 0 directly makes the client area fill 100% of the fullscreen
        // monitor rect instead of letting winit's WM_NCCALCSIZE clamp a previously
        // maximized window to monitorInfo.rcWork (which left an unpainted Win32
        // non-client frame over the taskbar region) or shift by 1 px for shadow.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        if (style & (WS_CAPTION.0 | WS_CHILD.0)) == 0 {
            return LRESULT(0);
        }
    } else if message == WM_KEYDOWN && wparam.0 == 0x20 {
        let is_repeat = (lparam.0 & (1 << 30)) != 0;
        if !is_repeat && crate::quicklook::try_subclass_dismiss_space() {
            SWALLOW_QUICKVIEW_SPACE_CHAR.store(true, Ordering::Release);
            SWALLOW_QUICKVIEW_SPACE_UP.store(true, Ordering::Release);
            return LRESULT(0);
        }
    } else if message == WM_CHAR && wparam.0 == 0x20 {
        if SWALLOW_QUICKVIEW_SPACE_CHAR.swap(false, Ordering::AcqRel) {
            return LRESULT(0);
        }
    } else if message == WM_KEYUP && wparam.0 == 0x20 {
        if SWALLOW_QUICKVIEW_SPACE_UP.swap(false, Ordering::AcqRel) {
            return LRESULT(0);
        }
    } else if message == WM_KILLFOCUS {
        SWALLOW_QUICKVIEW_SPACE_CHAR.store(false, Ordering::Release);
        SWALLOW_QUICKVIEW_SPACE_UP.store(false, Ordering::Release);
    } else if message == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(hwnd, Some(procedure), id);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub struct Window {
    hwnd: HWND,
    state: Option<Box<State>>,
    _ui_only: PhantomData<Rc<()>>,
}
impl Window {
    pub fn new(owner: usize) -> Option<Self> {
        let hwnd = HWND(owner as *mut _);
        if !owns_ui_window(hwnd) {
            return None;
        }
        let state = Box::<State>::default();
        // This is a subclass of the captured viewer window, not a global hook.
        if unsafe {
            SetWindowSubclass(
                hwnd,
                Some(procedure),
                SUBCLASS_ID,
                (&*state as *const State) as usize,
            )
        } == 0
        {
            tracing::warn!("Own-window native hit testing could not attach");
            return None;
        }
        Some(Self {
            hwnd,
            state: Some(state),
            _ui_only: PhantomData,
        })
    }
    pub fn set_captions(&self, mut captions: Vec<Bounds>) {
        captions.truncate(2);
        self.state.as_ref().unwrap().0.borrow_mut().captions = captions;
    }
    pub fn set_edges(&self, mut edges: Vec<(Bounds, Gesture)>) {
        edges.truncate(8);
        self.state.as_ref().unwrap().0.borrow_mut().edges = edges;
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        if owns_ui_window(self.hwnd)
            && unsafe { RemoveWindowSubclass(self.hwnd, Some(procedure), SUBCLASS_ID) } == 0
        {
            // If a live window refuses removal, retain this small state rather
            // than leave a dangling callback. No worker/window is kept alive.
            if let Some(state) = self.state.take() {
                let _ = Box::leak(state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_screen_coordinates_keep_negative_monitor_positions() {
        for (encoded, x, y) in [
            (0_u32, 0, 0),
            (0x01c8007b, 123, 456),
            (0xffb0f880, -1920, -80),
            (0x80007fff, 32767, -32768),
        ] {
            let point = screen_point(LPARAM(encoded as i32 as isize));
            assert_eq!((point.x, point.y), (x, y));
        }
    }
    #[test]
    fn scaled_edges_win_over_caption_and_client_controls_are_excluded() {
        let state = Regions {
            captions: vec![Bounds::from_points([0., 0., 610., 32.], 1.25)],
            edges: vec![(Bounds::from_points([0., 8., 4., 570.], 1.25), Gesture::West)],
        };
        assert_eq!(state.hit(POINT { x: 2, y: 15 }), Some(Gesture::West));
        assert_eq!(state.hit(POINT { x: 300, y: 20 }), Some(Gesture::Caption));
        assert_eq!(
            state.hit(POINT { x: 800, y: 20 }),
            None,
            "caption controls stay client input"
        );
        assert_eq!(
            state.hit(POINT { x: 300, y: 200 }),
            None,
            "image remains client input"
        );
    }
    #[test]
    fn absent_and_foreign_windows_are_refused_without_installing_a_subclass() {
        assert!(Window::new(0).is_none());
        assert!(Window::new(1).is_none());
        let desktop = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert!(Window::new(desktop.0 as usize).is_none());
    }

    #[test]
    fn fullscreen_nccalcsize_preserves_full_monitor_rect_while_maximized_and_restores_work_area_on_exit()
     {
        use windows::{
            Win32::{
                Foundation::{HINSTANCE, RECT},
                System::LibraryLoader::GetModuleHandleW,
                UI::WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, NCCALCSIZE_PARAMS,
                    RegisterClassW, SendMessageW, SetWindowLongPtrW, WNDCLASSW, WS_BORDER,
                    WS_CLIPSIBLINGS, WS_EX_WINDOWEDGE, WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
                    WS_OVERLAPPEDWINDOW, WS_SIZEBOX, WS_SYSMENU,
                },
            },
            core::PCWSTR,
        };

        // Emulates winit's undecorated WM_NCCALCSIZE handler when SW_MAXIMIZE is active:
        // clamps rgrc[0] to monitorInfo.rcWork (excluding the 48 px taskbar).
        unsafe extern "system" fn mock_winit_wndproc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if msg == WM_NCCALCSIZE && wparam.0 != 0 {
                let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                params.rgrc[0] = RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1032,
                };
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        let class_name: Vec<u16> = "FocusViewFullscreenNccalcsizeTest\0"
            .encode_utf16()
            .collect();
        let hinstance = HINSTANCE(unsafe { GetModuleHandleW(None) }.unwrap().0);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(mock_winit_wndproc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let maximized_windowed_style = WS_CAPTION
            | WS_BORDER
            | WS_CLIPSIBLINGS
            | WS_SYSMENU
            | WS_SIZEBOX
            | WS_MAXIMIZEBOX
            | WS_MINIMIZEBOX
            | WS_MAXIMIZE;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_WINDOWEDGE,
                PCWSTR(class_name.as_ptr()),
                PCWSTR::null(),
                maximized_windowed_style,
                0,
                0,
                1920,
                1032,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .expect("create test HWND");

        struct DestroyOnDrop(HWND);
        impl Drop for DestroyOnDrop {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _cleanup = DestroyOnDrop(hwnd);
        let _subclass = Window::new(hwnd.0 as usize).expect("attach subclass");

        let full_monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work_area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };

        let calc_client = |proposed: RECT| -> RECT {
            let mut params = NCCALCSIZE_PARAMS {
                rgrc: [proposed, RECT::default(), RECT::default()],
                lppos: std::ptr::null_mut(),
            };
            let res = unsafe {
                SendMessageW(
                    hwnd,
                    WM_NCCALCSIZE,
                    Some(WPARAM(1)),
                    Some(LPARAM((&mut params as *mut NCCALCSIZE_PARAMS) as isize)),
                )
            };
            assert_eq!(res, LRESULT(0));
            params.rgrc[0]
        };

        // 1. Maximized windowed (WS_CAPTION retained by winit): delegates to winit -> rcWork.
        assert_eq!(calc_client(full_monitor), work_area);

        // 2. Enter fullscreen from maximized (winit strips WS_OVERLAPPEDWINDOW, leaving WS_MAXIMIZE):
        // subclass short-circuits WM_NCCALCSIZE -> full 1920x1080 monitor client area, zero non-client bar.
        let fullscreen_from_maximized = maximized_windowed_style & !WS_OVERLAPPEDWINDOW;
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, fullscreen_from_maximized.0 as isize);
        }
        assert_eq!(calc_client(full_monitor), full_monitor);

        // 3. Exit fullscreen back to maximized (winit restores WS_OVERLAPPEDWINDOW):
        // delegates back to winit -> rcWork cleanly restored.
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, maximized_windowed_style.0 as isize);
        }
        assert_eq!(calc_client(full_monitor), work_area);
    }
}
