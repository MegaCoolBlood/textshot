//! A control that records a key combination (the "press the keys" box of the options).
//!
//! Click the box (or press Space while it has the focus) to arm it, then press the new
//! combination. While armed every key is captured, including Esc and Tab. PrintScreen is
//! recognised on key release because Windows does not send its key-down message.

use std::cell::Cell;
use textshot_core::hotkey::{key_name, Hotkey, Modifiers, VK_SNAPSHOT, VK_SPACE};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DrawFocusRect, DrawTextW, EndPaint, FillRect, GetSysColor, GetSysColorBrush,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, HGDIOBJ, PAINTSTRUCT, SYS_COLOR_INDEX, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetDlgCtrlID, GetParent, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SendMessageW, SetWindowLongPtrW, GWLP_USERDATA, IDC_ARROW, WM_CHAR,
    WM_COMMAND, WM_DEADCHAR, WM_ERASEBKGND, WM_GETDLGCODE, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SETFONT, WM_SYSCHAR,
    WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER, WNDCLASSEXW,
};

pub const CLASS_NAME: &str = "TextShot.HotkeyEdit";
/// Notification code sent to the parent (in `WM_COMMAND`) when the user recorded a key.
pub const HKN_CHANGED: u16 = 0x0300;
/// `wParam` = packed hotkey (`Hotkey::pack`).
pub const HKM_SET: u32 = WM_USER + 1;
/// Returns the packed hotkey.
pub const HKM_GET: u32 = WM_USER + 2;

const DLGC_WANTALLKEYS: isize = 0x0004;
const DLGC_WANTCHARS: isize = 0x0080;
const COLOR_WINDOW: SYS_COLOR_INDEX = SYS_COLOR_INDEX(5);
const COLOR_WINDOWTEXT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(8);
const COLOR_HIGHLIGHT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(13);
const COLOR_HIGHLIGHTTEXT: SYS_COLOR_INDEX = SYS_COLOR_INDEX(14);

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;

/// State behind the window; interior mutability because notifications re-enter the control.
struct State {
    hotkey: Cell<Hotkey>,
    armed: Cell<bool>,
    font: Cell<isize>,
}

pub fn register() {
    // SAFETY: registers a window class with a static name and a valid procedure.
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else {
            return;
        };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("TextShot.HotkeyEdit"),
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
}

fn state<'a>(hwnd: HWND) -> Option<&'a State> {
    // SAFETY: the pointer is set in WM_NCCREATE and cleared in WM_NCDESTROY.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

fn key_down(vk: u16) -> bool {
    // SAFETY: plain keyboard state query.
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

fn is_modifier(vk: u16) -> bool {
    matches!(
        vk,
        VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN | 0xA0..=0xA5
    )
}

fn current_modifiers() -> Modifiers {
    Modifiers::from_flags(
        key_down(VK_CONTROL),
        key_down(VK_MENU),
        key_down(VK_SHIFT),
        key_down(VK_LWIN) || key_down(VK_RWIN),
    )
}

fn repaint(hwnd: HWND) {
    // SAFETY: plain repaint request.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn set_armed(hwnd: HWND, st: &State, armed: bool) {
    if st.armed.replace(armed) != armed {
        repaint(hwnd);
    }
}

/// Records `vk` with the held modifiers; keys that cannot be hotkeys are ignored.
fn capture(hwnd: HWND, st: &State, vk: u16) {
    if is_modifier(vk) || key_name(vk).is_none() {
        return;
    }
    st.hotkey.set(Hotkey::new(current_modifiers(), vk));
    set_armed(hwnd, st, false);
    repaint(hwnd);
    // SAFETY: notifies the parent dialog synchronously; `State` only uses `Cell`s.
    unsafe {
        if let Ok(parent) = GetParent(hwnd) {
            let id = GetDlgCtrlID(hwnd) as usize & 0xFFFF;
            SendMessageW(
                parent,
                WM_COMMAND,
                Some(WPARAM(usize::from(HKN_CHANGED) << 16 | id)),
                Some(LPARAM(hwnd.0 as isize)),
            );
        }
    }
}

fn paint(hwnd: HWND, st: &State) {
    // SAFETY: standard paint sequence on the window being painted.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        let _ = GetClientRect(hwnd, &mut rect);
        let armed = st.armed.get();
        FillRect(
            hdc,
            &rect,
            GetSysColorBrush(if armed { COLOR_HIGHLIGHT } else { COLOR_WINDOW }),
        );
        let old_font = SelectObject(hdc, HGDIOBJ(st.font.get() as *mut _));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(
            hdc,
            COLORREF(GetSysColor(if armed {
                COLOR_HIGHLIGHTTEXT
            } else {
                COLOR_WINDOWTEXT
            })),
        );
        let mut text: Vec<u16> = if armed {
            "Press the keys...".to_string()
        } else {
            st.hotkey.get().to_string()
        }
        .encode_utf16()
        .collect();
        DrawTextW(
            hdc,
            &mut text,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old_font);
        if !armed && GetFocus() == hwnd {
            let _ = DrawFocusRect(hdc, &rect);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let state = Box::new(State {
            hotkey: Cell::new(Hotkey::plain(0)),
            armed: Cell::new(false),
            font: Cell::new(0),
        });
        // SAFETY: the box is freed in WM_NCDESTROY.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize) };
        // SAFETY: default processing of the creation message.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_NCDESTROY {
        // SAFETY: reclaims the box created in WM_NCCREATE.
        unsafe {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let Some(st) = state(hwnd) else {
        // SAFETY: default processing before the state exists.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };
    let vk = wparam.0 as u16;
    match msg {
        WM_PAINT => {
            paint(hwnd, st);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SETFONT => {
            st.font.set(wparam.0 as isize);
            repaint(hwnd);
            LRESULT(0)
        }
        HKM_SET => {
            st.hotkey.set(Hotkey::unpack(wparam.0 as u32));
            repaint(hwnd);
            LRESULT(0)
        }
        HKM_GET => LRESULT(st.hotkey.get().pack() as isize),
        WM_GETDLGCODE => {
            if st.armed.get() {
                LRESULT(DLGC_WANTALLKEYS | DLGC_WANTCHARS)
            } else {
                LRESULT(0)
            }
        }
        WM_LBUTTONDOWN => {
            // SAFETY: focus change within the dialog.
            unsafe {
                let _ = SetFocus(Some(hwnd));
            }
            set_armed(hwnd, st, !st.armed.get());
            LRESULT(0)
        }
        WM_SETFOCUS => {
            repaint(hwnd);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            set_armed(hwnd, st, false);
            repaint(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if st.armed.get() {
                capture(hwnd, st, vk);
                LRESULT(0)
            } else if vk == VK_SPACE {
                set_armed(hwnd, st, true);
                LRESULT(0)
            } else {
                // SAFETY: default processing.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if st.armed.get() {
                if vk == VK_SNAPSHOT {
                    capture(hwnd, st, vk);
                }
                LRESULT(0)
            } else {
                // SAFETY: default processing.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR if st.armed.get() => LRESULT(0),
        // SAFETY: default processing for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Once;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HMENU, WINDOW_EX_STYLE, WS_CHILD, WS_POPUP,
    };

    const BOX_ID: usize = 7;
    const VK_F7: usize = 0x76;
    const VK_F8: usize = 0x77;

    thread_local! {
        /// Notification codes and control ids that reached the parent window of this thread.
        static RECEIVED: RefCell<Vec<(u16, usize)>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn parent_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_COMMAND {
            RECEIVED.with(|r| {
                r.borrow_mut()
                    .push(((wparam.0 >> 16) as u16, wparam.0 & 0xFFFF));
            });
            return LRESULT(0);
        }
        // SAFETY: default processing.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// A parent window with one hotkey box, destroyed on drop.
    struct Fixture {
        parent: HWND,
        hotkey_box: HWND,
    }

    impl Fixture {
        fn new() -> Self {
            static CLASSES: Once = Once::new();
            CLASSES.call_once(|| {
                register();
                // SAFETY: registers a window class with a static name and a valid procedure.
                unsafe {
                    let class = WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(parent_proc),
                        hInstance: GetModuleHandleW(None).unwrap().into(),
                        lpszClassName: w!("TextShot.TestParent"),
                        ..Default::default()
                    };
                    assert_ne!(RegisterClassExW(&class), 0);
                }
            });
            RECEIVED.with(|r| r.borrow_mut().clear());
            // SAFETY: creates two windows owned by this thread.
            unsafe {
                let hinst = GetModuleHandleW(None).unwrap();
                let parent = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("TextShot.TestParent"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    200,
                    100,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
                .unwrap();
                let hotkey_box = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("TextShot.HotkeyEdit"),
                    w!(""),
                    WS_CHILD,
                    0,
                    0,
                    100,
                    20,
                    Some(parent),
                    Some(HMENU(BOX_ID as *mut _)),
                    Some(hinst.into()),
                    None,
                )
                .unwrap();
                Fixture { parent, hotkey_box }
            }
        }

        fn send(&self, msg: u32, wparam: usize) -> isize {
            // SAFETY: the window belongs to this thread.
            unsafe { SendMessageW(self.hotkey_box, msg, Some(WPARAM(wparam)), None).0 }
        }

        fn recorded(&self) -> Hotkey {
            Hotkey::unpack(self.send(HKM_GET, 0) as u32)
        }

        fn arm(&self) {
            self.send(WM_LBUTTONDOWN, 0);
        }

        fn notifications(&self) -> Vec<(u16, usize)> {
            RECEIVED.with(|r| r.borrow().clone())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            // SAFETY: destroys the windows created in `new`.
            unsafe {
                let _ = DestroyWindow(self.parent);
            }
        }
    }

    #[test]
    fn keys_are_ignored_until_the_box_is_armed() {
        let f = Fixture::new();
        f.send(WM_KEYDOWN, VK_F7);
        assert!(f.notifications().is_empty());

        f.arm();
        f.send(WM_KEYDOWN, VK_F7);
        assert_eq!(f.recorded().vk, VK_F7 as u16);
        assert_eq!(f.notifications(), [(HKN_CHANGED, BOX_ID)]);

        // Recording ends after one key.
        f.send(WM_KEYDOWN, VK_F8);
        assert_eq!(f.recorded().vk, VK_F7 as u16);
        assert_eq!(f.notifications().len(), 1);
    }

    #[test]
    fn an_armed_box_captures_escape_and_skips_modifier_keys() {
        let f = Fixture::new();
        assert_eq!(f.send(WM_GETDLGCODE, 0), 0);
        f.arm();
        assert_ne!(f.send(WM_GETDLGCODE, 0) & DLGC_WANTALLKEYS, 0);

        f.send(WM_KEYDOWN, usize::from(VK_SHIFT));
        assert!(f.notifications().is_empty());
        f.send(WM_KEYDOWN, 0x1B);
        assert_eq!(f.recorded().vk, 0x1B);
        assert_eq!(f.send(WM_GETDLGCODE, 0), 0);
    }

    #[test]
    fn print_screen_is_recorded_when_released() {
        let f = Fixture::new();
        f.arm();
        f.send(WM_KEYUP, usize::from(VK_SNAPSHOT));
        assert_eq!(f.recorded().vk, VK_SNAPSHOT);
    }

    #[test]
    fn setting_the_hotkey_does_not_notify_the_parent() {
        let f = Fixture::new();
        let hk = Hotkey::new(Modifiers::CTRL, 0x41);
        f.send(HKM_SET, hk.pack() as usize);
        assert_eq!(f.recorded(), hk);
        assert!(f.notifications().is_empty());
    }

    #[test]
    fn losing_the_focus_disarms_the_box() {
        let f = Fixture::new();
        f.arm();
        f.send(WM_KILLFOCUS, 0);
        f.send(WM_KEYDOWN, VK_F7);
        assert!(f.notifications().is_empty());
    }
}
