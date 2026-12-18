//! Screen capture: DXGI desktop duplication on the GPU, GDI as the fallback.

use std::time::Instant;

use crate::gfx::{graphics_loss, Frame, Gfx};
use crate::image::Image;
use crate::win::duplication;
use anyhow::{bail, Context, Result};
use textshot_core::geometry::{PointI, RectI};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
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
    let started = Instant::now();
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
        let created = started.elapsed();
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
        let blitted = started.elapsed();

        let len = w as usize * h as usize * 4;
        let mut pixels = Vec::<u8>::with_capacity(len);
        std::ptr::copy_nonoverlapping(bits as *const u8, pixels.as_mut_ptr(), len);
        pixels.set_len(len);
        log::debug!(
            "capture {w}x{h}: bitmap {created:?}, blit {:?}, copy {:?}",
            blitted - created,
            started.elapsed() - blitted
        );
        Ok(Image::new(w as u32, h as u32, pixels))
    }
}

pub fn capture_virtual_screen() -> Result<Image> {
    capture(virtual_screen())
}

/// Freezes the virtual screen on the GPU: by desktop duplication when the system allows it,
/// otherwise by GDI followed by an upload.
pub fn freeze(gfx: &Gfx) -> Result<Frame> {
    let screen = virtual_screen();
    let origin = PointI::new(screen.left, screen.top);
    let started = Instant::now();
    match freeze_on_gpu(gfx, screen) {
        Ok(bitmap) => {
            log::debug!(
                "froze the screen by desktop duplication in {:?}",
                started.elapsed()
            );
            Ok(Frame { bitmap, origin })
        }
        // The GDI fallback would still upload to the lost device.
        Err(e) if graphics_loss(&e).is_some() => Err(e),
        Err(e) => {
            log::info!("desktop duplication is not available ({e:#}), using GDI");
            let image = capture(screen)?;
            Ok(Frame {
                bitmap: gfx.bitmap_from_image(&image)?,
                origin,
            })
        }
    }
}

fn freeze_on_gpu(gfx: &Gfx, screen: RectI) -> Result<ID2D1Bitmap1> {
    gfx.bitmap_from_texture(&duplication::capture(gfx.device(), screen)?)
}

/// Copies `rect` (virtual-screen coordinates) into memory. With graphics devices at hand the
/// picture is taken on the GPU, which is much faster than GDI on large or several monitors.
pub fn grab(gfx: Option<&Gfx>, rect: RectI) -> Result<Image> {
    let screen = virtual_screen();
    if let Some(gfx) = gfx.filter(|_| rect.intersect(&screen) == Some(rect)) {
        let on_gpu = freeze_on_gpu(gfx, screen)
            .and_then(|bitmap| gfx.read_back(&bitmap, rect.translate(-screen.left, -screen.top)));
        match on_gpu {
            Ok(image) => return Ok(image),
            Err(e) => log::info!("desktop duplication is not available ({e:#}), using GDI"),
        }
    }
    capture(rect)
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{w, BOOL};
    use windows::Win32::Foundation::{COLORREF, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, EnumDisplayMonitors, HMONITOR};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassExW, ShowWindow, PM_REMOVE, SW_SHOWNA, WNDCLASSEXW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const SWATCH_W: i32 = 200;
    const SWATCH_H: i32 = 100;

    unsafe extern "system" fn swatch_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: forwarding the arguments of the window procedure unchanged.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn monitors() -> Vec<RectI> {
        unsafe extern "system" fn collect(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
            // SAFETY: `data` is the vector passed below and `r` is valid during the callback.
            unsafe {
                let list = &mut *(data.0 as *mut Vec<RectI>);
                list.push(RectI::new((*r).left, (*r).top, (*r).right, (*r).bottom));
            }
            BOOL(1)
        }
        let mut list: Vec<RectI> = Vec::new();
        // SAFETY: the callback only runs during the call and `list` outlives it.
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut list as isize));
        }
        list
    }

    /// A magenta window that is on screen as long as the value lives.
    struct Swatch(HWND);

    impl Swatch {
        fn show(rect: RectI) -> Swatch {
            // SAFETY: standard class registration and window creation on the test thread.
            let hwnd = unsafe {
                let hinst = GetModuleHandleW(None).unwrap().into();
                let _ = RegisterClassExW(&WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(swatch_proc),
                    hInstance: hinst,
                    hbrBackground: CreateSolidBrush(COLORREF(0x00FF_00FF)),
                    lpszClassName: w!("TextShot.TestSwatch"),
                    ..Default::default()
                });
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("TextShot.TestSwatch"),
                    w!(""),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    None,
                    None,
                    Some(hinst),
                    None,
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNA);
                hwnd
            };
            // Give the compositor time to put the window on screen.
            let until = Instant::now() + std::time::Duration::from_millis(400);
            while Instant::now() < until {
                // SAFETY: draining the messages of windows owned by this thread.
                unsafe {
                    let mut msg = Default::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Swatch(hwnd)
        }
    }

    impl Drop for Swatch {
        fn drop(&mut self) {
            // SAFETY: destroying the window created in `show`.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    fn magenta(image: &Image) -> usize {
        image
            .bgra
            .chunks_exact(4)
            .filter(|p| p[0] == 255 && p[1] == 0 && p[2] == 255)
            .count()
    }

    /// Every monitor shows the swatch at exactly the same place in the GDI and the GPU picture.
    #[test]
    fn gpu_capture_agrees_with_gdi() {
        let gfx = Gfx::new().unwrap();
        let screen = virtual_screen();
        let expected = (SWATCH_W * SWATCH_H) as usize;
        for monitor in monitors() {
            let swatch = RectI::from_size(monitor.left + 40, monitor.top + 40, SWATCH_W, SWATCH_H);
            let _window = Swatch::show(swatch);
            let around = swatch.inflate(8);

            let gdi = capture(around).unwrap();
            assert_eq!(magenta(&gdi), expected, "GDI, monitor {monitor:?}");

            let grabbed = grab(Some(&gfx), around).unwrap();
            assert_eq!(magenta(&grabbed), expected, "grab, monitor {monitor:?}");

            match freeze_on_gpu(&gfx, screen) {
                Ok(bitmap) => {
                    let (w, h) = (screen.width() as u32, screen.height() as u32);
                    let all = gfx
                        .read_back(&bitmap, RectI::from_size(0, 0, w as i32, h as i32))
                        .unwrap();
                    assert_eq!((all.width, all.height), (w, h));
                    let part = all
                        .crop(&around.translate(-screen.left, -screen.top))
                        .unwrap();
                    assert_eq!(magenta(&part), expected, "GPU, monitor {monitor:?}");
                }
                Err(e) => {
                    eprintln!("no desktop duplication here, GPU path not checked: {e:#}");
                    return;
                }
            }
        }
    }
}
