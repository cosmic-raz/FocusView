//! Native hit testing for this viewer's UI-thread window only.
//! Windows starts move/resize from the real non-client pointer messages. No
//! synthetic messages, global hooks, borrowed event payloads or workers.
use std::{
    cell::RefCell,
    marker::PhantomData,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::WindowsAndMessaging::{
        GetWindowThreadProcessId, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT,
        HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
        WM_NCDESTROY, WM_NCHITTEST,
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
    if message == WM_NCHITTEST && data != 0 {
        let mut point = screen_point(lparam);
        if unsafe { ScreenToClient(hwnd, &mut point) }.as_bool() {
            // SAFETY: the UI-thread owner retains this stable Box until removing
            // our subclass. No borrow survives a call into the original procedure.
            let hit = unsafe { &*(data as *const State) }.0.borrow().hit(point);
            if let Some(hit) = hit {
                return LRESULT(hit.hit() as isize);
            }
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
}
