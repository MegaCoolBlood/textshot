//! Screen capture with GDI.

use crate::image::Image;
use anyhow::{bail, Context, Result};
use textshot_core::geometry::RectI;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsIconic, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// The bounding rectangle of all monitors in physical pixels.
pub fn virtual_screen() -> RectI {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        RectI::from_size(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: the DC was obtained from GetDC(None).
        unsafe { ReleaseDC(None, self.0) };
    }
}

struct MemDc(HDC);

impl Drop for MemDc {
    fn drop(&mut self) {
        // SAFETY: the DC was created by CreateCompatibleDC.
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: the bitmap was created by CreateDIBSection and is no longer selected.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

/// Copies `rect` (virtual-screen coordinates) from the screen, including layered windows.
pub fn capture(rect: RectI) -> Result<Image> {
    if rect.is_empty() {
        bail!("cannot capture an empty rectangle");
    }
    let (w, h) = (rect.width(), rect.height());
    // SAFETY: all handles are checked and released by the guards above; the DIB bits stay valid
    // while `bitmap` is alive and are copied before it is dropped.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            bail!("GetDC failed");
        }
        let screen = ScreenDc(screen);
        let mem = CreateCompatibleDC(Some(screen.0));
        if mem.is_invalid() {
            bail!("CreateCompatibleDC failed");
        }
        let mem = MemDc(mem);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = Bitmap(
            CreateDIBSection(Some(screen.0), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .context("CreateDIBSection failed")?,
        );
        let old = SelectObject(mem.0, HGDIOBJ(bitmap.0 .0));
        let blt = BitBlt(
            mem.0,
            0,
            0,
            w,
            h,
            Some(screen.0),
            rect.left,
            rect.top,
            SRCCOPY | CAPTUREBLT,
        );
        SelectObject(mem.0, old);
        blt.context("BitBlt failed")?;

        let len = w as usize * h as usize * 4;
        let mut pixels = Vec::<u8>::with_capacity(len);
        std::ptr::copy_nonoverlapping(bits as *const u8, pixels.as_mut_ptr(), len);
        pixels.set_len(len);
        Ok(Image::new(w as u32, h as u32, pixels))
    }
}

pub fn capture_virtual_screen() -> Result<Image> {
    capture(virtual_screen())
}

/// The visible bounds of `hwnd` (without the invisible resize border of Windows 10/11).
pub fn window_bounds(hwnd: HWND) -> Option<RectI> {
    let mut r = RECT::default();
    // SAFETY: `r` is a valid RECT of the size passed to DWM.
    unsafe {
        let ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !ok {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
    }
    Some(RectI::new(r.left, r.top, r.right, r.bottom))
}

/// The visible bounds of the foreground window clipped to the screen, if there is one.
pub fn foreground_window_rect() -> Option<RectI> {
    // SAFETY: plain Win32 queries on a window handle that may become invalid at any time; the
    // functions fail gracefully in that case.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || IsIconic(hwnd).as_bool() {
            return None;
        }
        window_bounds(hwnd)?.intersect(&virtual_screen())
    }
}
