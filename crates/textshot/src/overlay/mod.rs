//! The full-screen overlay: the frozen desktop with the selection on top of it.

mod paint;
mod selection;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use textshot_core::color::Rgba;
use textshot_core::config::{CaptureAction, CaptureHotkeys, Config};
use textshot_core::geometry::{CursorKind, PointI, RectI};
use textshot_core::hotkey::Modifiers;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    InvalidateRect, MonitorFromPoint, ValidateRect, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, GetKeyState, ReleaseCapture, SetCapture, SetFocus, KEYEVENTF_KEYUP, VK_CONTROL,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow, LoadCursorW,
    RegisterClassExW, SetCursor, SetForegroundWindow, ShowWindow, HTCLIENT, IDC_ARROW, IDC_CROSS,
    IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, SW_SHOW, WM_CLOSE,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP,
    WM_SETCURSOR, WM_SYSKEYDOWN, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{Gfx, Surface};
use crate::image::Image;
use crate::win::util::loword;
use paint::{LabelAnchor, Painter, Scene};
use selection::Selection;

const CLASS_NAME: PCWSTR = w!("TextShot.Overlay");

/// How the overlay ended.
pub enum Outcome {
    Cancelled,
    /// The user chose `action`; `image` holds the selected region.
    Finished {
        action: CaptureAction,
        image: Image,
    },
}

pub type DoneFn = Box<dyn FnOnce(Outcome)>;

struct Overlay {
    hwnd: HWND,
    gfx: Rc<Gfx>,
    surface: Surface,
    painter: Painter,
    shot: windows::Win32::Graphics::Direct2D::ID2D1Bitmap1,
    size: (i32, i32),
    selection: Selection,
    /// Pointer position in overlay coordinates (top-left of the virtual screen is 0,0).
    cursor: PointI,
    hotkeys: CaptureHotkeys,
    dim: Rgba,
    done: Option<DoneFn>,
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the window procedure has to do after a message was handled.
struct Step {
    result: Option<LRESULT>,
    end: Option<End>,
}

enum End {
    Cancel,
    Action(CaptureAction),
}

impl Step {
    const UNHANDLED: Step = Step {
        result: None,
        end: None,
    };

    fn handled(v: isize) -> Step {
        Step {
            result: Some(LRESULT(v)),
            end: None,
        }
    }

    fn end(end: End) -> Step {
        Step {
            result: Some(LRESULT(0)),
            end: Some(end),
        }
    }
}

/// Shows the overlay for `image`, whose top-left pixel lies at `origin` on the virtual screen.
/// `done` runs once the window is gone.
pub fn open(gfx: Rc<Gfx>, image: &Image, origin: PointI, cfg: &Config, done: DoneFn) -> Result<()> {
    if OVERLAY.with(|o| o.borrow().is_some()) {
        return Ok(());
    }
    let started = Instant::now();
    let size = (image.width as i32, image.height as i32);
    let hwnd = create_window(origin, size)?;
    let built = build(&gfx, hwnd, image, origin, size, cfg, done);
    let overlay = match built {
        Ok(o) => o,
        Err(e) => {
            // SAFETY: destroying the window created above.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(e);
        }
    };
    // The first frame is on screen before the window becomes visible.
    if let Err(e) = overlay.render() {
        // SAFETY: as above.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return Err(e.context("cannot draw the overlay"));
    }
    OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));
    // SAFETY: the window belongs to this thread; the thread-local borrow is released, so the
    // messages sent by these calls can be handled.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        force_foreground(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
    log::info!("overlay ready in {:?}", started.elapsed());
    Ok(())
}

fn build(
    gfx: &Rc<Gfx>,
    hwnd: HWND,
    image: &Image,
    origin: PointI,
    size: (i32, i32),
    cfg: &Config,
    done: DoneFn,
) -> Result<Overlay> {
    let cursor = cursor_position(origin);
    let surface = Surface::new(gfx, hwnd, size.0 as u32, size.1 as u32)?;
    let shot = gfx.bitmap_from_image(image)?;
    let painter = Painter::new(gfx, dpi_scale_at(origin, cursor))?;
    Ok(Overlay {
        hwnd,
        gfx: gfx.clone(),
        surface,
        painter,
        shot,
        size,
        selection: Selection::new(RectI::from_size(0, 0, size.0, size.1)),
        cursor,
        hotkeys: cfg.hotkeys.capture.clone(),
        dim: Rgba::BLACK.with_alpha(cfg.general.dim_alpha),
        done: Some(done),
    })
}

fn create_window(origin: PointI, size: (i32, i32)) -> Result<HWND> {
    // SAFETY: standard class registration and window creation.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        if !CLASS_REGISTERED.with(|r| r.get()) {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                bail!("cannot register the overlay window class");
            }
            CLASS_REGISTERED.with(|r| r.set(true));
        }
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            CLASS_NAME,
            w!("TextShot overlay"),
            WS_POPUP,
            origin.x,
            origin.y,
            size.0,
            size.1,
            None,
            None,
            Some(hinst),
            None,
        )
        .context("cannot create the overlay window")
    }
}

/// Brings the window to the foreground; Windows refuses that for background processes unless
/// the last input event reached us, which a tapped Alt key simulates.
unsafe fn force_foreground(hwnd: HWND) {
    // SAFETY: plain Win32 calls; the caller guarantees `hwnd` is a live window.
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn cursor_position(origin: PointI) -> PointI {
    let mut p = POINT::default();
    // SAFETY: `p` is a valid out parameter.
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    PointI::new(p.x - origin.x, p.y - origin.y)
}

/// UI scale factor of the monitor under the pointer (1.0 = 96 dpi).
fn dpi_scale_at(origin: PointI, cursor: PointI) -> f32 {
    let screen = POINT {
        x: cursor.x + origin.x,
        y: cursor.y + origin.y,
    };
    let (mut x, mut y) = (96u32, 96u32);
    // SAFETY: the out parameters are valid; failure leaves the 96 dpi default.
    unsafe {
        let monitor = MonitorFromPoint(screen, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32 / 96.0
}

fn cursor_id(kind: CursorKind) -> PCWSTR {
    match kind {
        CursorKind::Arrow => IDC_ARROW,
        CursorKind::Cross => IDC_CROSS,
        CursorKind::SizeAll => IDC_SIZEALL,
        CursorKind::SizeNS => IDC_SIZENS,
        CursorKind::SizeWE => IDC_SIZEWE,
        CursorKind::SizeNWSE => IDC_SIZENWSE,
        CursorKind::SizeNESW => IDC_SIZENESW,
        CursorKind::Text => IDC_IBEAM,
    }
}

fn point_from_lparam(lparam: LPARAM) -> PointI {
    PointI::new(
        i32::from(lparam.0 as u16 as i16),
        i32::from((lparam.0 >> 16) as u16 as i16),
    )
}

fn key_down(vk: u16) -> bool {
    // SAFETY: GetKeyState has no preconditions.
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

fn modifiers(include_shift: bool) -> Modifiers {
    Modifiers::from_flags(
        key_down(VK_CONTROL.0),
        key_down(VK_MENU.0),
        include_shift && key_down(VK_SHIFT.0),
        key_down(VK_LWIN.0) || key_down(VK_RWIN.0),
    )
}

impl Overlay {
    fn render(&self) -> Result<()> {
        let sel = self.selection.rect();
        let label = sel.map(|s| {
            let anchor = if self.selection.is_dragging() {
                LabelAnchor::Cursor(self.cursor)
            } else {
                LabelAnchor::Selection
            };
            (format!("{} \u{d7} {}", s.width(), s.height()), anchor)
        });
        self.painter.render(
            &self.gfx,
            &self.surface,
            &Scene {
                shot: &self.shot,
                size: self.size,
                selection: sel,
                dim: self.dim,
                label,
            },
        )
    }

    fn invalidate(&self) {
        // SAFETY: invalidating our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// The selected region as an image.
    fn export(&self) -> Result<Image> {
        let rect = self.selection.rect().context("nothing is selected")?;
        self.gfx.read_back(&self.shot, rect)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Step {
        match msg {
            WM_PAINT => {
                // SAFETY: validating our own window.
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                match self.render() {
                    Ok(()) => Step::handled(0),
                    Err(e) => {
                        log::error!("drawing the overlay failed: {e:#}");
                        Step::end(End::Cancel)
                    }
                }
            }
            WM_ERASEBKGND => Step::handled(1),
            WM_SETCURSOR if loword(lparam.0 as usize) == HTCLIENT as u16 => {
                let kind = self.selection.cursor(self.cursor);
                // SAFETY: loading a system cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cursor_id(kind)) {
                        SetCursor(Some(c));
                    }
                }
                Step::handled(1)
            }
            WM_LBUTTONDOWN => {
                self.cursor = point_from_lparam(lparam);
                self.selection.press(self.cursor);
                // SAFETY: capturing the mouse for our own window.
                unsafe {
                    SetCapture(self.hwnd);
                }
                Step::handled(0)
            }
            WM_MOUSEMOVE => {
                self.cursor = point_from_lparam(lparam);
                if self.selection.is_dragging() {
                    self.selection.drag_to(self.cursor);
                    self.invalidate();
                }
                Step::handled(0)
            }
            WM_LBUTTONUP => {
                self.cursor = point_from_lparam(lparam);
                self.selection.drag_to(self.cursor);
                self.selection.release();
                // SAFETY: releasing the capture taken on button down.
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.invalidate();
                Step::handled(0)
            }
            WM_RBUTTONUP | WM_CLOSE => Step::end(End::Cancel),
            WM_KEYDOWN | WM_SYSKEYDOWN => self.on_key(wparam.0 as u16),
            _ => Step::UNHANDLED,
        }
    }

    fn on_key(&mut self, vk: u16) -> Step {
        let shift = key_down(VK_SHIFT.0);
        let mut action = self.hotkeys.action_for(vk, modifiers(true));
        let is_move = |a: Option<CaptureAction>| {
            matches!(
                a,
                Some(
                    CaptureAction::MoveUp
                        | CaptureAction::MoveDown
                        | CaptureAction::MoveLeft
                        | CaptureAction::MoveRight
                )
            )
        };
        // Shift turns the one-pixel nudge into a ten-pixel one.
        let mut step = 1;
        if action.is_none() && shift {
            let plain = self.hotkeys.action_for(vk, modifiers(false));
            if is_move(plain) {
                action = plain;
                step = 10;
            }
        }
        let Some(action) = action else {
            return Step::UNHANDLED;
        };
        match action {
            CaptureAction::Cancel => Step::end(End::Cancel),
            CaptureAction::MoveUp => self.nudge(0, -step),
            CaptureAction::MoveDown => self.nudge(0, step),
            CaptureAction::MoveLeft => self.nudge(-step, 0),
            CaptureAction::MoveRight => self.nudge(step, 0),
            CaptureAction::ChangeTool | CaptureAction::Undo | CaptureAction::Redo => {
                Step::handled(0)
            }
            _ if self.selection.rect().is_some() => Step::end(End::Action(action)),
            _ => Step::handled(0),
        }
    }

    fn nudge(&mut self, dx: i32, dy: i32) -> Step {
        if self.selection.nudge(dx, dy) {
            self.invalidate();
        }
        Step::handled(0)
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Messages that arrive while the overlay is borrowed (nested calls) or does not exist yet
    // (window creation) get the default processing.
    let step = OVERLAY.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let overlay = guard.as_mut().filter(|o| o.hwnd == hwnd)?;
        Some(overlay.handle(msg, wparam, lparam))
    });
    let Some(step) = step else {
        // SAFETY: default processing.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    if let Some(end) = step.end {
        finish(end);
    }
    match step.result {
        Some(r) => r,
        // SAFETY: default processing.
        None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Tears the overlay down and reports the outcome to its owner.
fn finish(end: End) {
    let Some(mut overlay) = OVERLAY.with(|o| o.borrow_mut().take()) else {
        return;
    };
    let outcome = match end {
        End::Cancel => Outcome::Cancelled,
        End::Action(action) => match overlay.export() {
            Ok(image) => Outcome::Finished { action, image },
            Err(e) => {
                log::error!("cannot read the selection back: {e:#}");
                Outcome::Cancelled
            }
        },
    };
    let done = overlay.done.take();
    let hwnd = overlay.hwnd;
    drop(overlay);
    // SAFETY: destroying the overlay window after its resources were released.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if let Some(done) = done {
        done(outcome);
    }
}

#[allow(dead_code)]
/// Whether an overlay is currently shown.
pub fn is_open() -> bool {
    OVERLAY.with(|o| o.try_borrow().map_or(true, |o| o.is_some()))
}
