//! Scoped shell/GDI icon extraction. The fixed32px surfaces never cross threads as handles.
use super::{Apartment, wide};
use crate::Icon;
use std::{path::Path, ptr};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    UI::{
        Shell::{SHFILEINFOW, SHGFI_ICON, SHGetFileInfoW},
        WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, HICON},
    },
};
const EDGE: usize = 32;
const BYTES: usize = EDGE * EDGE * 4;
struct OwnedIcon(HICON);
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
}
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
}
impl Surface {
    fn new() -> Option<Self> {
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        if dc.is_null() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: EDGE as i32,
                biHeight: -(EDGE as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            unsafe {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
            }
            return None;
        }
        let previous = unsafe { SelectObject(dc, bitmap) };
        if previous.is_null() || previous as isize == -1 {
            unsafe {
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
            return None;
        }
        Some(Self {
            dc,
            bitmap,
            previous,
            bits: bits.cast(),
        })
    }
    fn draw(&mut self, icon: HICON, background: u8) -> Option<Vec<u8>> {
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, BYTES) };
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[background, background, background, 255]);
        }
        if unsafe {
            DrawIconEx(
                self.dc,
                0,
                0,
                icon,
                EDGE as i32,
                EDGE as i32,
                0,
                ptr::null_mut(),
                DI_NORMAL,
            )
        } == 0
            || unsafe { GdiFlush() } == 0
        {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(self.bits, BYTES) }.to_vec())
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
pub(crate) fn load(path: &Path) -> Option<Icon> {
    let text = path.to_str()?;
    let path = wide(text).ok()?;
    let _apartment = Apartment::new().ok()?;
    let mut info = SHFILEINFOW::default();
    let success = unsafe {
        SHGetFileInfoW(
            path.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        )
    };
    let icon = OwnedIcon(info.hIcon);
    if success == 0 || icon.0.is_null() {
        return None;
    }
    let mut surface = Surface::new()?;
    // Two opaque backgrounds recover coverage for both ARGB and legacy mask
    // icons without leaking GetIconInfo's extra color/mask bitmap handles.
    let black = surface.draw(icon.0, 0)?;
    let white = surface.draw(icon.0, 255)?;
    let mut rgba = Vec::with_capacity(BYTES);
    for (black, white) in black
        .as_chunks::<4>()
        .0
        .iter()
        .zip(white.as_chunks::<4>().0)
    {
        let difference = (0..3)
            .map(|i| white[i].saturating_sub(black[i]))
            .max()
            .unwrap();
        let alpha = 255 - difference;
        let straight = |v: u8| {
            if alpha == 0 {
                0
            } else {
                ((u32::from(v) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255) as u8
            }
        };
        rgba.extend_from_slice(&[
            straight(black[2]),
            straight(black[1]),
            straight(black[0]),
            alpha,
        ]);
    }
    Some(Icon {
        width: EDGE,
        height: EDGE,
        rgba,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources,
    };
    #[test]
    fn native_executable_icons_are_bounded_and_release_owned_gdi_surfaces() {
        let path = std::env::current_exe().unwrap();
        for _ in 0..4 {
            assert!(load(&path).is_some());
        }
        let before = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        let probe = Surface::new().unwrap();
        let during = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        assert!(
            during >= before + 2,
            "The native GDI counter must observe the owned DC/bitmap:{before}->{during}"
        );
        drop(probe);
        for _ in 0..64 {
            let icon = load(&path).unwrap();
            assert_eq!((icon.width, icon.height, icon.rgba.len()), (32, 32, 4096));
            assert!(icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        }
        let after = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        println!("Owned executable icon GDI objects:{before}->{after}; live surface:{during}");
        assert!(after <= before + 2, "GDI objects grew:{before}->{after}");
        assert!(load(&path.with_file_name("focusview-owned-missing.exe")).is_none());
    }
}
