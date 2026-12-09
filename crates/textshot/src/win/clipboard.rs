//! Clipboard access: images (DIB now, PNG on demand) and text.

use crate::image::Image;
use crate::win::{util, wic};
use anyhow::{bail, Context, Result};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use textshot_core::naming::ImageFormat;
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};

/// The image whose PNG representation is rendered lazily when another program pastes.
static PENDING_PNG: Mutex<Option<Arc<Image>>> = Mutex::new(None);

fn png_format() -> u32 {
    static FORMAT: OnceLock<u32> = OnceLock::new();
    // SAFETY: registering a clipboard format has no preconditions.
    *FORMAT.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("PNG")) })
}

struct Open;

impl Open {
    /// Opens the clipboard, retrying briefly because other programs hold it for short periods.
    fn new(hwnd: Option<HWND>) -> Result<Open> {
        for attempt in 0..20 {
            // SAFETY: the clipboard is closed again in Drop.
            if unsafe { OpenClipboard(hwnd) }.is_ok() {
                return Ok(Open);
            }
            if attempt < 19 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        bail!("the clipboard is locked by another program")
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: matches the successful OpenClipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn global_from_bytes(bytes: &[u8]) -> Result<HGLOBAL> {
    // SAFETY: the block is locked only while it is written; ownership passes to the clipboard
    // on success, otherwise it is freed here.
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).context("GlobalAlloc failed")?;
        let p = GlobalLock(h);
        if p.is_null() {
            let _ = GlobalFree(Some(h));
            bail!("GlobalLock failed");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

fn set_global(format: u32, bytes: &[u8]) -> Result<()> {
    let h = global_from_bytes(bytes)?;
    // SAFETY: `h` is a valid moveable block; on success the clipboard owns it.
    unsafe {
        if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
            let _ = GlobalFree(Some(h));
            bail!("SetClipboardData failed");
        }
    }
    Ok(())
}

/// Puts `image` on the clipboard as DIB and as a lazily encoded PNG.
pub fn set_image(hwnd: HWND, image: Arc<Image>) -> Result<()> {
    let started = std::time::Instant::now();
    let image_size = (image.width, image.height);
    let dib = image.to_dib24();
    let _open = Open::new(Some(hwnd))?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() }.context("EmptyClipboard failed")?;
    set_global(CF_DIB.0.into(), &dib)?;
    *PENDING_PNG.lock().unwrap_or_else(|e| e.into_inner()) = Some(image);
    // A null handle announces delayed rendering; WM_RENDERFORMAT supplies the data. The call
    // then "fails" with a success error code, which only a real error code must not hide.
    // SAFETY: the clipboard is open and owned by `hwnd`.
    if let Err(e) = unsafe { SetClipboardData(png_format(), None) } {
        if e.code().is_err() {
            return Err(e).context("cannot announce the PNG format");
        }
    }
    log::debug!(
        "image of {}x{} copied to the clipboard in {:?}",
        image_size.0,
        image_size.1,
        started.elapsed()
    );
    Ok(())
}

pub fn set_text(hwnd: HWND, text: &str) -> Result<()> {
    let wide = util::wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    // SAFETY: reinterpreting the UTF-16 buffer as bytes of the same length.
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let _open = Open::new(Some(hwnd))?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() }.context("EmptyClipboard failed")?;
    set_global(CF_UNICODETEXT.0.into(), bytes)
}

/// Reads the text on the clipboard, if there is any.
pub fn get_text(hwnd: HWND) -> Option<String> {
    let _open = Open::new(Some(hwnd)).ok()?;
    // SAFETY: the clipboard is open; the data handle is only read while locked and the text
    // is copied before the lock is released.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0.into()).is_err() {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT.0.into()).ok()?;
        let g = HGLOBAL(h.0);
        let p = GlobalLock(g);
        if p.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(p.cast::<u16>(), GlobalSize(g) / 2);
        let len = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..len]);
        let _ = GlobalUnlock(g);
        Some(text)
    }
}

/// Whether the clipboard currently holds a bitmap.
pub fn has_image() -> bool {
    // SAFETY: querying a format needs no open clipboard.
    unsafe { IsClipboardFormatAvailable(CF_DIB.0.into()).is_ok() }
}

/// Reads an image from the clipboard (DIB or PNG), if there is one.
pub fn get_image(hwnd: HWND) -> Option<Image> {
    let _open = Open::new(Some(hwnd)).ok()?;
    // SAFETY: the clipboard is open; the data handle is only read while locked.
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB.0.into()).is_ok() {
            let h = GetClipboardData(CF_DIB.0.into()).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g);
            if p.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), GlobalSize(g));
            let img = Image::from_dib(bytes);
            let _ = GlobalUnlock(g);
            return img;
        }
    }
    None
}

/// Handles `WM_RENDERFORMAT`: the clipboard is already open.
pub fn on_render_format(format: u32) {
    if format != png_format() {
        return;
    }
    let image = PENDING_PNG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(image) = image else { return };
    match wic::encode(&image, ImageFormat::Png, 100).and_then(|png| set_global(format, &png)) {
        Ok(()) => {}
        Err(e) => log::warn!("cannot render the PNG clipboard format: {e:#}"),
    }
}

/// Handles `WM_RENDERALLFORMATS` when the owner window is about to disappear.
pub fn on_render_all_formats(hwnd: HWND) {
    let pending = PENDING_PNG
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some();
    if !pending {
        return;
    }
    if let Ok(_open) = Open::new(Some(hwnd)) {
        on_render_format(png_format());
    }
}

/// Handles `WM_DESTROYCLIPBOARD`: another program took the clipboard over.
pub fn on_destroy_clipboard() {
    *PENDING_PNG.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
