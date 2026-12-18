//! The full-screen overlay: the frozen desktop with the selection, annotations and toolbar on
//! top of it.

mod annot;
mod flyout;
mod interact;
mod layers;
mod paint;
mod restyle;
mod selection;
mod text;
mod toolbar;
mod tools;
mod ui_paint;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use textshot_core::annotation::{Annotation, AreaForm, Document, Style, Tool};
use textshot_core::color::Rgba;
use textshot_core::config::{CaptureAction, CaptureHotkeys, Config, FontConfig, Pen};
use textshot_core::geometry::{CursorKind, PointF, PointI, RectI};
use textshot_core::hotkey::Modifiers;
use textshot_core::layers::LayerButton;
use textshot_core::pick::MoveDrag;
use textshot_core::reshape::{self, ReshapeDrag};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1Image};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, InvalidateRect, MonitorFromPoint, ValidateRect, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, GetKeyState, SetFocus, KEYEVENTF_KEYUP, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetForegroundWindow, LoadCursorW,
    RegisterClassExW, SetCursor, SetForegroundWindow, ShowWindow, CS_DBLCLKS, HTCLIENT, IDC_ARROW,
    IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, SW_SHOW, WM_CHAR, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{graphics_loss, Frame, Gfx, Surface};
use crate::image::Image;
use crate::win::dialogs;
use crate::win::util::loword;
use interact::Press;
use paint::{LabelAnchor, Painter, Scene};
use selection::Selection;
use toolbar::Button;
use tools::Gesture;
use ui_paint::{FlyoutView, ToolbarView};

const CLASS_NAME: PCWSTR = w!("TextShot.Overlay");
const MK_CONTROL: usize = 0x0008;

/// How the overlay ended.
pub enum Outcome {
    Cancelled,
    /// The user chose `action`; `image` holds the selected region.
    Finished {
        action: CaptureAction,
        image: Image,
    },
}

/// The pen, font and list state as the user left them, to be remembered for the next capture.
pub struct ToolSettings {
    pub pen: Pen,
    pub font: FontConfig,
    pub layers_open: bool,
}

pub type DoneFn = Box<dyn FnOnce(Result<Outcome>, ToolSettings)>;

struct Overlay {
    hwnd: HWND,
    gfx: Rc<Gfx>,
    surface: Surface,
    painter: Painter,
    /// The screenshot as it was taken.
    shot: ID2D1Bitmap1,
    /// The screenshot with all committed annotations; created with the first annotation.
    composite: Option<ID2D1Bitmap1>,
    /// How many annotations of `doc` are drawn into `composite`.
    applied: usize,
    /// `composite` has to be redrawn from scratch (after undo or redo).
    stale: bool,
    size: (i32, i32),
    selection: Selection,
    /// Pointer position in overlay coordinates (top-left of the virtual screen is 0,0).
    cursor: PointI,
    hotkeys: CaptureHotkeys,
    dim: Rgba,
    done: Option<DoneFn>,
    tool: Tool,
    area_form: AreaForm,
    doc: Document,
    pen: Pen,
    font: FontConfig,
    gesture: Option<Gesture>,
    text: Option<text::Session>,
    press: Press,
    /// The annotation picked for moving (shown with an outline); arrow keys move it.
    selected: Option<u64>,
    /// The annotation being dragged with the mouse.
    grab: Option<MoveDrag>,
    /// The point of the picked annotation being dragged to change its shape.
    reshape: Option<ReshapeDrag>,
    /// The picked annotation as it was before the style changes that have not been recorded
    /// yet (a slider is being dragged).
    restyling: Option<Annotation>,
    /// Where the settings button was last logged.
    settings_logged: Option<RectI>,
    hover: Option<Button>,
    flyout_open: bool,
    /// The list of drawings.
    layers: layers::State,
    /// Bounds (overlay coordinates) and UI scale of every monitor.
    monitors: Vec<(RectI, f32)>,
}

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A system dialog the overlay needs; it runs once the overlay is no longer borrowed.
#[derive(Clone, Copy)]
enum Modal {
    Color,
    Font,
}

/// What the window procedure has to do after a message was handled.
struct Step {
    result: Option<LRESULT>,
    end: Option<End>,
    modal: Option<Modal>,
}

enum End {
    Cancel,
    Action(CaptureAction),
    Failed(anyhow::Error),
}

impl Step {
    const UNHANDLED: Step = Step {
        result: None,
        end: None,
        modal: None,
    };

    fn handled(v: isize) -> Step {
        Step {
            result: Some(LRESULT(v)),
            ..Step::UNHANDLED
        }
    }

    fn end(end: End) -> Step {
        Step {
            end: Some(end),
            ..Step::handled(0)
        }
    }

    fn modal(modal: Modal) -> Step {
        Step {
            modal: Some(modal),
            ..Step::handled(0)
        }
    }
}

/// Shows the overlay for the frozen screen `frame`. `done` runs once the window is gone.
pub fn open(gfx: Rc<Gfx>, frame: &Frame, cfg: &Config, done: DoneFn) -> Result<()> {
    if OVERLAY.with(|o| o.borrow().is_some()) {
        return Ok(());
    }
    let started = Instant::now();
    let origin = frame.origin;
    let (width, height) = frame.size();
    let size = (width as i32, height as i32);
    let hwnd = create_window(origin, size)?;
    let window_created = started.elapsed();
    let built = build(&gfx, hwnd, &frame.bitmap, origin, size, cfg, done);
    let built_at = started.elapsed();
    let mut overlay = match built {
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
    let rendered_at = started.elapsed();
    OVERLAY.with(|o| *o.borrow_mut() = Some(overlay));
    let (shown, foregrounded);
    // SAFETY: the window belongs to this thread; the thread-local borrow is released, so the
    // messages sent by these calls can be handled.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        shown = started.elapsed();
        force_foreground(hwnd);
        foregrounded = started.elapsed();
        let _ = SetFocus(Some(hwnd));
    }
    log::info!("overlay ready in {:?}", started.elapsed());
    log::debug!(
        "overlay stages: window {window_created:?}, resources {:?}, first frame {:?}, show {:?}, foreground {:?}, focus {:?}",
        built_at - window_created,
        rendered_at - built_at,
        shown - rendered_at,
        foregrounded - shown,
        started.elapsed() - foregrounded
    );
    Ok(())
}

fn build(
    gfx: &Rc<Gfx>,
    hwnd: HWND,
    shot: &ID2D1Bitmap1,
    origin: PointI,
    size: (i32, i32),
    cfg: &Config,
    done: DoneFn,
) -> Result<Overlay> {
    let cursor = cursor_position(origin);
    let surface = Surface::new(gfx, hwnd, size.0 as u32, size.1 as u32)?;
    let painter = Painter::new(gfx, dpi_scale_at(origin, cursor))?;
    Ok(Overlay {
        hwnd,
        gfx: gfx.clone(),
        surface,
        painter,
        shot: shot.clone(),
        composite: None,
        applied: 0,
        stale: true,
        size,
        selection: Selection::new(RectI::from_size(0, 0, size.0, size.1)),
        cursor,
        hotkeys: cfg.hotkeys.capture.clone(),
        dim: Rgba::BLACK.with_alpha(cfg.general.dim_alpha),
        done: Some(done),
        tool: Tool::Select,
        area_form: AreaForm::Rectangle,
        doc: Document::new(),
        pen: cfg.pen.clone(),
        font: cfg.font.clone(),
        gesture: None,
        text: None,
        press: Press::None,
        selected: None,
        grab: None,
        reshape: None,
        restyling: None,
        settings_logged: None,
        hover: None,
        flyout_open: false,
        layers: layers::State::new(cfg.general.layers_open),
        monitors: monitors(origin),
    })
}

/// Bounds (relative to `origin`) and UI scale of every monitor.
fn monitors(origin: PointI) -> Vec<(RectI, f32)> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let (mut x, mut y) = (96u32, 96u32);
        // SAFETY: `data` points to the vector passed to EnumDisplayMonitors below, `rect` is
        // valid for the duration of the callback and the DPI out parameters are valid.
        unsafe {
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            let list = &mut *(data.0 as *mut Vec<(RECT, f32)>);
            list.push((*rect, x as f32 / 96.0));
        }
        BOOL(1)
    }
    let mut raw: Vec<(RECT, f32)> = Vec::new();
    // SAFETY: the callback only runs during this call and `raw` outlives it.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut raw as isize));
    }
    raw.into_iter()
        .map(|(r, scale)| {
            let bounds = RectI::new(
                r.left - origin.x,
                r.top - origin.y,
                r.right - origin.x,
                r.bottom - origin.y,
            );
            (bounds, scale)
        })
        .collect()
}

fn create_window(origin: PointI, size: (i32, i32)) -> Result<HWND> {
    // SAFETY: standard class registration and window creation.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        if !CLASS_REGISTERED.with(|r| r.get()) {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                // Double-clicking a text edits it.
                style: CS_DBLCLKS,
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
        CursorKind::Hand => IDC_HAND,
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
    /// After the window is visible, recapturing would include the overlay itself. Rebuild
    /// from the frozen bitmap and document instead, if the underlying device survived.
    fn with_target_retry<T>(&mut self, mut draw: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        let error = match draw(self) {
            Err(e) if graphics_loss(&e) == Some(D2DERR_RECREATE_TARGET) => e,
            result => return result,
        };
        log::warn!("recreating the overlay target: {error:#}");
        self.recreate_target()
            .and_then(|()| draw(self))
            .map_err(|e| error.context(format!("cannot recover the overlay: {e:#}")))
    }

    fn recreate_target(&mut self) -> Result<()> {
        self.composite = None;
        self.applied = 0;
        self.stale = true;
        self.surface.recreate_target(&self.gfx)?;
        self.painter = Painter::new(&self.gfx, self.painter.scale)?;
        Ok(())
    }

    /// Brings `composite` up to date with the committed annotations.
    fn sync_composite(&mut self) -> Result<()> {
        if self.doc.is_empty() {
            self.applied = 0;
            self.stale = true;
            return Ok(());
        }
        let composite = match &self.composite {
            Some(c) => c.clone(),
            None => {
                let c = self
                    .gfx
                    .target_bitmap(self.size.0 as u32, self.size.1 as u32)?;
                self.composite = Some(c.clone());
                self.stale = true;
                c
            }
        };
        let dc = &self.gfx.dc;
        if self.stale {
            // SAFETY: both bitmaps belong to the same device and have the same size.
            unsafe { composite.CopyFromBitmap(None, &self.shot, None)? };
            self.applied = 0;
            self.stale = false;
        }
        let hidden = self.editing_id();
        let items = self.doc.items();
        for a in &items[self.applied.min(items.len())..] {
            // The text being edited is drawn by the preview instead.
            if Some(a.id) == hidden {
                continue;
            }
            // Blur and pixelate read the picture, which is only possible outside a draw session.
            let baked = self.painter.annot.bake(&self.gfx, &composite, a)?;
            // SAFETY: the draw calls are bracketed by BeginDraw/EndDraw, which also runs when
            // drawing fails half way.
            let (drawn, ended) = unsafe {
                dc.SetTarget(&composite);
                dc.BeginDraw();
                let drawn = self.painter.annot.draw(&self.gfx, a, baked.as_ref());
                let ended = dc.EndDraw(None, None);
                dc.SetTarget(None::<&ID2D1Image>);
                (drawn, ended)
            };
            drawn?;
            ended?;
        }
        self.applied = items.len();
        Ok(())
    }

    /// The bitmap showing the screenshot with all committed annotations.
    fn base(&self) -> &ID2D1Bitmap1 {
        match &self.composite {
            Some(c) if !self.doc.is_empty() => c,
            _ => &self.shot,
        }
    }

    fn render(&mut self) -> Result<()> {
        self.sync_composite()?;
        self.sync_layers();
        let sel = self.selection.rect();
        let label = sel.map(|s| {
            let anchor = if self.selection.is_dragging() {
                LabelAnchor::Cursor(self.cursor)
            } else {
                LabelAnchor::Selection
            };
            (format!("{} \u{d7} {}", s.width(), s.height()), anchor)
        });

        let pen_style = Style {
            color: self.pen.color,
            width: self.pen.width,
        };
        let (preview, caret) = match (&self.gesture, self.text_preview()) {
            (_, Some((a, caret))) => (Some(a), caret),
            (Some(g), None) => (
                g.shape(&self.pen).map(|shape| Annotation {
                    id: 0,
                    form: if shape.tool().is_area() {
                        self.area_form
                    } else {
                        AreaForm::Rectangle
                    },
                    rotation: 0,
                    shape,
                    style: pen_style,
                }),
                None,
            ),
            (None, None) => (None, None),
        };

        let layout = self.toolbar_layout();
        self.log_settings_button(layout.as_ref());
        let flyout = layout.as_ref().and_then(|l| self.flyout_layout(l));
        let panel = self.layers_layout();
        let tooltip = layout
            .as_ref()
            .and_then(|l| self.tooltip(l))
            .or_else(|| panel.as_ref().and_then(|p| self.layers_tooltip(p)));
        let hovered = panel.as_ref().and_then(|p| self.hovered_row_bounds(p));
        let layers_view = panel.as_ref().map(|p| self.layers_view(p));
        let selected = self.selected_annotation().and_then(|id| self.doc.get(id));
        let rotation_handle = self.rotation_handle();
        let handles: Vec<PointF> = selected
            .map(|a| reshape::anchors(a).iter().map(|h| h.pos).collect())
            .unwrap_or_default();
        let toolbar = layout.as_ref().map(|layout| ToolbarView {
            layout,
            active: self.effective_tool(),
            area_form: self.area_form,
            hover: self.hover,
            pen_color: self.shown_color(),
            font_color: self.shown_font_color(),
            can_undo: self.doc.can_undo(),
            can_redo: self.doc.can_redo(),
            flyout_open: flyout.is_some(),
            layers_open: self.layers.open,
        });
        let flyout_view = flyout.as_ref().map(|flyout| FlyoutView {
            flyout,
            values: flyout::Slider::ALL.map(|s| (s, self.slider_value(s))),
        });

        self.painter.render(
            &self.gfx,
            &self.surface,
            &Scene {
                base: self.base(),
                size: self.size,
                selection: sel,
                dim: self.dim,
                label,
                preview: preview.as_ref(),
                caret,
                highlight: selected,
                hovered,
                handles: &handles,
                rotation_handle,
                toolbar,
                layers: layers_view,
                flyout: flyout_view,
                tooltip,
            },
        )
    }

    fn invalidate(&self) {
        // SAFETY: invalidating our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// The selected region with its annotations as an image.
    fn export(&mut self) -> Result<Image> {
        self.commit_text();
        self.sync_composite()?;
        let rect = self.selection.rect().context("nothing is selected")?;
        self.gfx.read_back(self.base(), rect)
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Step {
        match msg {
            WM_PAINT => {
                // SAFETY: validating our own window.
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                match self.with_target_retry(Self::render) {
                    Ok(()) => Step::handled(0),
                    Err(e) => Step::end(End::Failed(e.context("cannot draw the overlay"))),
                }
            }
            WM_ERASEBKGND => Step::handled(1),
            WM_SETCURSOR if loword(lparam.0 as usize) == HTCLIENT as u16 => {
                let kind = self.cursor_kind();
                // SAFETY: loading a system cursor.
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cursor_id(kind)) {
                        SetCursor(Some(c));
                    }
                }
                Step::handled(1)
            }
            WM_LBUTTONDOWN => self.on_button_down(point_from_lparam(lparam)),
            WM_LBUTTONDBLCLK => self.on_double_click(point_from_lparam(lparam)),
            WM_MOUSEMOVE => {
                self.on_mouse_move(point_from_lparam(lparam), wparam.0 & MK_CONTROL != 0)
            }
            WM_LBUTTONUP => {
                self.on_button_up(point_from_lparam(lparam), wparam.0 & MK_CONTROL != 0)
            }
            WM_MOUSEWHEEL => {
                let delta = (wparam.0 >> 16) as u16 as i16;
                self.on_wheel(i32::from(delta) / 120)
            }
            // The right button does nothing: it used to cancel the capture, which threw the
            // drawings away by accident.
            WM_RBUTTONDOWN | WM_RBUTTONUP => Step::handled(0),
            WM_CLOSE => Step::end(End::Cancel),
            WM_KEYDOWN | WM_SYSKEYDOWN => self.on_key(wparam.0 as u16),
            WM_KEYUP | WM_SYSKEYUP => {
                if [VK_SHIFT.0, VK_CONTROL.0].contains(&(wparam.0 as u16)) {
                    self.refresh_gesture();
                }
                Step::UNHANDLED
            }
            WM_CHAR => self.on_char(wparam.0 as u16),
            WM_TIMER if wparam.0 == text::CARET_TIMER => self.on_caret_timer(),
            _ => Step::UNHANDLED,
        }
    }

    fn on_key(&mut self, vk: u16) -> Step {
        if [VK_SHIFT.0, VK_CONTROL.0].contains(&vk) && self.gesture.is_some() {
            self.refresh_gesture();
        }
        if let Some(step) = self.on_text_key(vk) {
            return step;
        }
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
        if matches!(self.press, Press::Rotate(_)) {
            self.on_button_up(self.cursor, false);
        }
        match action {
            CaptureAction::Cancel if self.flyout_open => {
                self.flyout_open = false;
                self.invalidate();
                Step::handled(0)
            }
            CaptureAction::Cancel if self.selected_annotation().is_some() => {
                self.selected = None;
                self.invalidate();
                Step::handled(0)
            }
            CaptureAction::Cancel => Step::end(End::Cancel),
            CaptureAction::MoveUp => self.nudge(0, -step),
            CaptureAction::MoveDown => self.nudge(0, step),
            CaptureAction::MoveLeft => self.nudge(-step, 0),
            CaptureAction::MoveRight => self.nudge(step, 0),
            CaptureAction::ChangeTool => {
                self.flyout_open = false;
                self.set_tool(self.tool.next());
                Step::handled(0)
            }
            CaptureAction::Undo => {
                self.undo();
                Step::handled(0)
            }
            CaptureAction::Redo => {
                self.redo();
                Step::handled(0)
            }
            CaptureAction::DeleteAnnotation => {
                self.delete_selected();
                Step::handled(0)
            }
            CaptureAction::DuplicateAnnotation => {
                self.duplicate_selected();
                Step::handled(0)
            }
            CaptureAction::EditText => {
                self.edit_selected_text();
                Step::handled(0)
            }
            CaptureAction::ToggleLayers => {
                self.toggle_layers();
                Step::handled(0)
            }
            CaptureAction::BringToFront
            | CaptureAction::BringForward
            | CaptureAction::SendBackward
            | CaptureAction::SendToBack => {
                if let Some(button) = LayerButton::of(action) {
                    self.layers_button(button);
                }
                Step::handled(0)
            }
            _ if self.selection.rect().is_some() => Step::end(End::Action(action)),
            _ => Step::handled(0),
        }
    }

    /// Moves the picked annotation, or the selection if none is picked.
    fn nudge(&mut self, dx: i32, dy: i32) -> Step {
        match self.selected_annotation() {
            Some(id) => self.nudge_annotation(id, dx, dy),
            None => {
                if self.selection.nudge(dx, dy) {
                    self.invalidate();
                }
            }
        }
        Step::handled(0)
    }
}

/// Runs `f` on the overlay unless it is gone or currently borrowed.
fn with_overlay<R>(f: impl FnOnce(&mut Overlay) -> R) -> Option<R> {
    OVERLAY.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

/// Shows a system dialog owned by the overlay. The overlay is not borrowed meanwhile, so it
/// keeps painting.
fn run_modal(hwnd: HWND, modal: Modal) {
    match modal {
        Modal::Color => {
            let Some(current) = with_overlay(|o| o.shown_color()) else {
                return;
            };
            let picked = dialogs::choose_color(hwnd, current);
            with_overlay(|o| {
                if let Some(c) = picked {
                    o.apply_color(c);
                }
            });
        }
        Modal::Font => {
            let Some(current) = with_overlay(|o| o.shown_font()) else {
                return;
            };
            let picked = dialogs::choose_font(hwnd, &current);
            with_overlay(|o| {
                if let Some(f) = picked {
                    o.apply_font(f);
                }
            });
        }
    }
    // SAFETY: the window is still ours; the dialog is closed.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        let _ = InvalidateRect(Some(hwnd), None, false);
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
    } else if let Some(modal) = step.modal {
        run_modal(hwnd, modal);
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
        End::Cancel => Ok(Outcome::Cancelled),
        End::Failed(e) => Err(e),
        End::Action(action) => overlay
            .with_target_retry(Overlay::export)
            .context("cannot read the selection back")
            .map(|image| Outcome::Finished { action, image }),
    };
    let settings = ToolSettings {
        pen: overlay.pen.clone(),
        font: overlay.font.clone(),
        layers_open: overlay.layers.open,
    };
    let done = overlay.done.take();
    let hwnd = overlay.hwnd;
    drop(overlay);
    // SAFETY: destroying the overlay window after its resources were released.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    if let Some(done) = done {
        done(outcome, settings);
    }
}

/// Whether an overlay is currently shown.
pub fn is_open() -> bool {
    OVERLAY.with(|o| o.try_borrow().map_or(true, |o| o.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use textshot_core::annotation::Shape;
    use textshot_core::geometry::RectF;

    #[test]
    fn lost_target_redraws_selection_and_annotations_from_the_frozen_frame() -> Result<()> {
        let gfx = Rc::new(Gfx::new()?);
        let shot = gfx.bitmap_from_image(&Image::new(128, 128, vec![255; 128 * 128 * 4]))?;
        let origin = PointI::new(0, 0);
        let size = (128, 128);
        let hwnd = create_window(origin, size)?;
        let mut overlay = build(
            &gfx,
            hwnd,
            &shot,
            origin,
            size,
            &Config::default(),
            Box::new(|_, _| {}),
        )?;
        overlay.selection.set(RectI::from_size(10, 10, 80, 80));
        overlay.doc.push(
            Shape::Block(RectF::new(20.0, 20.0, 40.0, 40.0)),
            Style {
                color: Rgba::RED,
                width: 1.0,
            },
        );
        overlay.render()?;
        let old_target = overlay.surface.target.clone();
        let mut attempts = 0;
        overlay.with_target_retry(|overlay| {
            attempts += 1;
            if attempts == 1 {
                // Simulate an incomplete composite still marked up to date.
                overlay.composite = Some(shot.clone());
                return Err(windows::core::Error::from_hresult(D2DERR_RECREATE_TARGET).into());
            }
            overlay.render()
        })?;
        assert_eq!(attempts, 2);
        assert_ne!(overlay.surface.target, old_target);
        let image = overlay.export()?;
        assert_eq!((image.width, image.height), (80, 80));
        assert_eq!(&image.bgra[..3], &[255, 255, 255]);
        let inside = (20 * 80 + 20) * 4;
        assert_eq!(&image.bgra[inside..inside + 3], &[0, 0, 255]);
        drop(overlay);
        // SAFETY: this thread created the hidden window above.
        unsafe { DestroyWindow(hwnd)? };
        Ok(())
    }
}
