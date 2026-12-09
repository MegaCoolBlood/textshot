//! Modal dialogs built from in-memory templates, and small helpers for their controls.
//!
//! The dialog manager supplies tab navigation, default and cancel buttons and DPI-correct
//! layout (positions are in dialog units, which follow the dialog font).

use crate::win::hotkey_edit;
use crate::win::util::{from_wide, wide};
use std::cell::Cell;
use std::sync::Once;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DialogBoxIndirectParamW, EndDialog, GetDlgCtrlID, GetDlgItem, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, SendDlgItemMessageW, SetWindowLongPtrW, SetWindowTextW,
    ShowWindow, DLGTEMPLATE, GWLP_USERDATA, SW_HIDE, SW_SHOW, WM_COMMAND, WM_HSCROLL,
    WM_INITDIALOG,
};

pub const IDOK: u16 = 1;
pub const IDCANCEL: u16 = 2;

/// Notification codes of the standard controls.
pub mod notify {
    /// A button was clicked.
    pub const CLICKED: u16 = 0;
    /// The selection of a list box or combo box changed.
    pub const SELECTION_CHANGED: u16 = 1;
    /// The text of an edit box changed.
    pub const TEXT_CHANGED: u16 = 0x0300;
}
/// First id handed out for controls added with id 0.
const FIRST_AUTO_ID: u16 = 5000;

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;
const CB_ADDSTRING: u32 = 0x0143;
const CB_RESETCONTENT: u32 = 0x014B;
const CB_GETCURSEL: u32 = 0x0147;
const CB_SETCURSEL: u32 = 0x014E;
const CB_SETDROPPEDWIDTH: u32 = 0x0160;
const LB_ADDSTRING: u32 = 0x0180;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_SETSEL: u32 = 0x0185;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETSEL: u32 = 0x0187;
const LB_GETCURSEL: u32 = 0x0188;
const LB_GETCOUNT: u32 = 0x018B;
const TBM_GETPOS: u32 = 0x0400;
const TBM_SETPOS: u32 = 0x0405;
const TBM_SETRANGE: u32 = 0x0406;

/// Window and control style bits.
pub mod style {
    pub const WS_CHILD: u32 = 0x4000_0000;
    pub const WS_VISIBLE: u32 = 0x1000_0000;
    pub const WS_TABSTOP: u32 = 0x0001_0000;
    pub const WS_GROUP: u32 = 0x0002_0000;
    pub const WS_BORDER: u32 = 0x0080_0000;
    pub const WS_VSCROLL: u32 = 0x0020_0000;
    pub const WS_POPUP: u32 = 0x8000_0000;
    pub const WS_CAPTION: u32 = 0x00C0_0000;
    pub const WS_SYSMENU: u32 = 0x0008_0000;
    pub const DS_SETFONT: u32 = 0x40;
    pub const DS_MODALFRAME: u32 = 0x80;
    pub const DS_CENTER: u32 = 0x0800;
    pub const BS_DEFPUSHBUTTON: u32 = 1;
    pub const BS_AUTOCHECKBOX: u32 = 3;
    pub const BS_GROUPBOX: u32 = 7;
    pub const ES_AUTOHSCROLL: u32 = 0x80;
    pub const SS_NOPREFIX: u32 = 0x80;
    pub const SS_CENTERIMAGE: u32 = 0x200;
    pub const LBS_NOTIFY: u32 = 1;
    pub const LBS_MULTIPLESEL: u32 = 8;
    pub const LBS_NOINTEGRALHEIGHT: u32 = 0x100;
    pub const CBS_DROPDOWN: u32 = 2;
    pub const CBS_DROPDOWNLIST: u32 = 3;
    pub const CBS_AUTOHSCROLL: u32 = 0x40;
    pub const TBS_NOTICKS: u32 = 0x10;
    pub const WS_EX_CLIENTEDGE: u32 = 0x200;
}
use style::*;

/// A control rectangle in dialog units: x, y, width, height.
pub type Rect = (i16, i16, i16, i16);

#[derive(Clone, Copy)]
enum Class {
    Button,
    Edit,
    Static,
    ListBox,
    ComboBox,
    Named(&'static str),
}

struct Item {
    class: Class,
    text: String,
    id: u16,
    style: u32,
    ex_style: u32,
    rect: Rect,
    tag: u8,
}

/// The layout of a dialog. Controls added with id 0 get an automatic id.
pub struct Template {
    title: String,
    size: (i16, i16),
    items: Vec<Item>,
    next_id: u16,
    tag: u8,
}

impl Template {
    pub fn new(title: &str, width: i16, height: i16) -> Self {
        Self {
            title: title.into(),
            size: (width, height),
            items: Vec::new(),
            next_id: FIRST_AUTO_ID,
            tag: 0,
        }
    }

    pub fn set_height(&mut self, height: i16) {
        self.size.1 = height;
    }

    /// Controls added from now on belong to group `tag` (see `ids_with_tag`).
    pub fn set_tag(&mut self, tag: u8) {
        self.tag = tag;
    }

    pub fn ids_with_tag(&self, tag: u8) -> Vec<u16> {
        self.items
            .iter()
            .filter(|i| i.tag == tag)
            .map(|i| i.id)
            .collect()
    }

    fn add(
        &mut self,
        class: Class,
        id: u16,
        text: &str,
        style: u32,
        ex_style: u32,
        rect: Rect,
    ) -> u16 {
        let id = if id == 0 {
            self.next_id += 1;
            self.next_id
        } else {
            id
        };
        self.items.push(Item {
            class,
            text: text.into(),
            id,
            style: WS_CHILD | WS_VISIBLE | style,
            ex_style,
            rect,
            tag: self.tag,
        });
        id
    }

    pub fn label(&mut self, id: u16, text: &str, rect: Rect) -> u16 {
        self.add(Class::Static, id, text, SS_NOPREFIX, 0, rect)
    }

    /// A label whose text is centered vertically, to sit next to an edit box or a combo box.
    pub fn row_label(&mut self, id: u16, text: &str, rect: Rect) -> u16 {
        self.add(
            Class::Static,
            id,
            text,
            SS_NOPREFIX | SS_CENTERIMAGE,
            0,
            rect,
        )
    }

    pub fn group(&mut self, text: &str, rect: Rect) -> u16 {
        self.add(Class::Button, 0, text, BS_GROUPBOX, 0, rect)
    }

    pub fn check(&mut self, id: u16, text: &str, rect: Rect) -> u16 {
        self.add(
            Class::Button,
            id,
            text,
            BS_AUTOCHECKBOX | WS_TABSTOP,
            0,
            rect,
        )
    }

    pub fn button(&mut self, id: u16, text: &str, rect: Rect) -> u16 {
        self.add(Class::Button, id, text, WS_TABSTOP, 0, rect)
    }

    pub fn default_button(&mut self, id: u16, text: &str, rect: Rect) -> u16 {
        self.add(
            Class::Button,
            id,
            text,
            BS_DEFPUSHBUTTON | WS_TABSTOP,
            0,
            rect,
        )
    }

    pub fn edit(&mut self, id: u16, rect: Rect) -> u16 {
        self.add(
            Class::Edit,
            id,
            "",
            ES_AUTOHSCROLL | WS_TABSTOP,
            WS_EX_CLIENTEDGE,
            rect,
        )
    }

    /// A drop-down list; `rect.3` is the height including the opened list.
    pub fn combo_list(&mut self, id: u16, rect: Rect) -> u16 {
        self.add(
            Class::ComboBox,
            id,
            "",
            CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP,
            0,
            rect,
        )
    }

    /// A drop-down list whose text can also be typed.
    pub fn combo_edit(&mut self, id: u16, rect: Rect) -> u16 {
        self.add(
            Class::ComboBox,
            id,
            "",
            CBS_DROPDOWN | CBS_AUTOHSCROLL | WS_VSCROLL | WS_TABSTOP,
            0,
            rect,
        )
    }

    pub fn list(&mut self, id: u16, multi_select: bool, rect: Rect) -> u16 {
        let multi = if multi_select { LBS_MULTIPLESEL } else { 0 };
        self.add(
            Class::ListBox,
            id,
            "",
            LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | multi | WS_VSCROLL | WS_BORDER | WS_TABSTOP,
            0,
            rect,
        )
    }

    pub fn slider(&mut self, id: u16, rect: Rect) -> u16 {
        self.add(
            Class::Named("msctls_trackbar32"),
            id,
            "",
            TBS_NOTICKS | WS_TABSTOP,
            0,
            rect,
        )
    }

    pub fn hotkey(&mut self, id: u16, rect: Rect) -> u16 {
        self.add(
            Class::Named(hotkey_edit::CLASS_NAME),
            id,
            "",
            WS_TABSTOP,
            WS_EX_CLIENTEDGE,
            rect,
        )
    }

    /// The binary `DLGTEMPLATE`, aligned for the dialog manager.
    fn build(&self) -> Vec<u32> {
        let mut b = Bytes::default();
        let dialog_style =
            WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME | DS_CENTER | DS_SETFONT;
        b.u32(dialog_style);
        b.u32(0);
        b.u16(self.items.len() as u16);
        for v in [0, 0, self.size.0, self.size.1] {
            b.u16(v as u16);
        }
        b.u16(0); // no menu
        b.u16(0); // default dialog class
        b.text(&self.title);
        b.u16(9);
        b.text("Segoe UI");
        for item in &self.items {
            b.align4();
            b.u32(item.style);
            b.u32(item.ex_style);
            for v in [item.rect.0, item.rect.1, item.rect.2, item.rect.3] {
                b.u16(v as u16);
            }
            b.u16(item.id);
            match item.class {
                Class::Button => b.atom(0x0080),
                Class::Edit => b.atom(0x0081),
                Class::Static => b.atom(0x0082),
                Class::ListBox => b.atom(0x0083),
                Class::ComboBox => b.atom(0x0085),
                Class::Named(name) => b.text(name),
            }
            b.text(&item.text);
            b.u16(0); // no creation data
        }
        b.into_words()
    }
}

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn text(&mut self, s: &str) {
        for unit in s.encode_utf16() {
            self.u16(unit);
        }
        self.u16(0);
    }

    /// A predefined window class, given by its atom.
    fn atom(&mut self, atom: u16) {
        self.u16(0xFFFF);
        self.u16(atom);
    }

    fn align4(&mut self) {
        while self.0.len() % 4 != 0 {
            self.0.push(0);
        }
    }

    fn into_words(self) -> Vec<u32> {
        self.0
            .chunks(4)
            .map(|c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                u32::from_le_bytes(w)
            })
            .collect()
    }
}

/// The behaviour of a dialog. Notifications that the handler itself causes by changing
/// controls are not delivered again.
pub trait Handler {
    fn init(&mut self, dlg: Dlg);

    /// A control notification (`id`, notification `code`); `true` when handled.
    fn command(&mut self, _dlg: Dlg, _id: u16, _code: u16) -> bool {
        false
    }

    /// A slider moved.
    fn scroll(&mut self, _dlg: Dlg, _id: u16) {}

    /// OK was pressed; return `true` to close the dialog.
    fn accept(&mut self, _dlg: Dlg) -> bool {
        true
    }
}

struct Context<H> {
    handler: *mut H,
    busy: Cell<bool>,
}

/// Shows the dialog and returns `true` when it was closed with OK.
pub fn run<H: Handler>(owner: HWND, template: &Template, handler: &mut H) -> bool {
    prepare_classes();
    let words = template.build();
    let context = Context {
        handler: handler as *mut H,
        busy: Cell::new(false),
    };
    // SAFETY: the template and the context outlive the modal call; the template is DWORD
    // aligned because it is stored in a `Vec<u32>`.
    let result = unsafe {
        let hinst = GetModuleHandleW(None).ok().map(Into::into);
        DialogBoxIndirectParamW(
            hinst,
            words.as_ptr().cast::<DLGTEMPLATE>(),
            Some(owner),
            Some(dialog_proc::<H>),
            LPARAM(&raw const context as isize),
        )
    };
    #[cfg(test)]
    testing::rethrow();
    result == 1
}

/// Lets tests drive a dialog from inside the process by sending window messages to it.
#[cfg(test)]
pub mod testing {
    use super::*;
    use std::any::Any;
    use std::cell::RefCell;
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SendMessageW};

    type Script = Box<dyn FnOnce(Dlg)>;

    thread_local! {
        static NEXT: RefCell<Option<Script>> = const { RefCell::new(None) };
        static PANIC: RefCell<Option<Box<dyn Any + Send>>> = const { RefCell::new(None) };
    }

    /// Runs `script` once the next dialog of this thread is initialised. The script must end
    /// the dialog with [`press`]. A panic in the script closes the dialog and is rethrown by
    /// [`run`](super::run).
    pub fn script_next_dialog(script: impl FnOnce(Dlg) + 'static) {
        NEXT.with(|n| *n.borrow_mut() = Some(Box::new(script)));
    }

    pub(super) fn run_script(hwnd: HWND) {
        let Some(script) = NEXT.with(|n| n.borrow_mut().take()) else {
            return;
        };
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| script(Dlg(hwnd)))) {
            PANIC.with(|p| *p.borrow_mut() = Some(panic));
            Dlg(hwnd).close(false);
        }
    }

    pub(super) fn rethrow() {
        if let Some(panic) = PANIC.with(|p| p.borrow_mut().take()) {
            resume_unwind(panic);
        }
    }

    /// Delivers a control notification to the dialog and returns after it was handled.
    pub fn notify(dlg: Dlg, id: u16, code: u16) {
        // SAFETY: plain message to a window of this thread.
        unsafe {
            SendMessageW(
                dlg.hwnd(),
                WM_COMMAND,
                Some(WPARAM(usize::from(code) << 16 | usize::from(id))),
                None,
            );
        }
    }

    /// Reports that the slider `id` was moved.
    pub fn scroll(dlg: Dlg, id: u16) {
        // SAFETY: plain message to a window of this thread.
        unsafe {
            let slider = GetDlgItem(Some(dlg.hwnd()), i32::from(id)).unwrap();
            SendMessageW(
                dlg.hwnd(),
                WM_HSCROLL,
                None,
                Some(LPARAM(slider.0 as isize)),
            );
        }
    }

    /// Clicks a button of the dialog (`IDOK` and `IDCANCEL` close it) once the script is done.
    pub fn press(dlg: Dlg, id: u16) {
        // SAFETY: plain message to a window of this thread.
        unsafe {
            PostMessageW(
                Some(dlg.hwnd()),
                WM_COMMAND,
                WPARAM(usize::from(id)),
                LPARAM(0),
            )
            .unwrap();
        }
    }

    pub fn is_enabled(dlg: Dlg, id: u16) -> bool {
        // SAFETY: plain query of a child window.
        unsafe {
            GetDlgItem(Some(dlg.hwnd()), i32::from(id)).is_ok_and(|h| IsWindowEnabled(h).as_bool())
        }
    }
}

fn prepare_classes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        // SAFETY: plain initialisation of the common controls library.
        unsafe {
            let _ = InitCommonControlsEx(&icc);
        }
        hotkey_edit::register();
    });
}

/// Runs `f` with the handler unless a handler call is already in progress.
fn with_handler<H: Handler>(hwnd: HWND, f: impl FnOnce(&mut H, Dlg)) {
    // SAFETY: the pointer was stored by `dialog_proc` and stays valid for the modal call.
    let context = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Context<H>).as_ref() };
    let Some(context) = context else { return };
    if context.busy.replace(true) {
        return;
    }
    // SAFETY: `busy` guarantees exclusive access: nested calls return above, and the handler
    // outlives the modal call.
    f(unsafe { &mut *context.handler }, Dlg(hwnd));
    context.busy.set(false);
}

unsafe extern "system" fn dialog_proc<H: Handler>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    match msg {
        WM_INITDIALOG => {
            // SAFETY: `lparam` is the context passed to `DialogBoxIndirectParamW`.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam.0) };
            with_handler::<H>(hwnd, |h, dlg| h.init(dlg));
            #[cfg(test)]
            testing::run_script(hwnd);
            1
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u16;
            match id {
                IDOK if code == 0 => {
                    let mut accepted = false;
                    with_handler::<H>(hwnd, |h, dlg| accepted = h.accept(dlg));
                    if accepted {
                        // SAFETY: closes the dialog that owns this procedure.
                        unsafe {
                            let _ = EndDialog(hwnd, 1);
                        }
                    }
                }
                IDCANCEL if code == 0 => {
                    // SAFETY: as above.
                    unsafe {
                        let _ = EndDialog(hwnd, 0);
                    }
                }
                _ => with_handler::<H>(hwnd, |h, dlg| {
                    h.command(dlg, id, code);
                }),
            }
            1
        }
        WM_HSCROLL => {
            // SAFETY: `lparam` is the window handle of the slider that sent the message.
            let id = unsafe { GetDlgCtrlID(HWND(lparam.0 as *mut _)) } as u16;
            with_handler::<H>(hwnd, |h, dlg| h.scroll(dlg, id));
            1
        }
        _ => 0,
    }
}

/// A dialog window with helpers to read and change its controls.
#[derive(Clone, Copy)]
pub struct Dlg(pub HWND);

impl Dlg {
    pub fn hwnd(self) -> HWND {
        self.0
    }

    fn item(self, id: u16) -> Option<HWND> {
        // SAFETY: plain lookup of a child window.
        unsafe { GetDlgItem(Some(self.0), i32::from(id)).ok() }
    }

    fn send(self, id: u16, msg: u32, wparam: usize, lparam: isize) -> isize {
        // SAFETY: the messages used here take plain integers or pointers kept alive by the caller.
        unsafe { SendDlgItemMessageW(self.0, i32::from(id), msg, WPARAM(wparam), LPARAM(lparam)).0 }
    }

    pub fn dpi(self) -> u32 {
        // SAFETY: plain query.
        unsafe { GetDpiForWindow(self.0) }.max(96)
    }

    pub fn close(self, ok: bool) {
        // SAFETY: closes this dialog.
        unsafe {
            let _ = EndDialog(self.0, isize::from(ok));
        }
    }

    pub fn set_title(self, title: &str) {
        let title = wide(title);
        // SAFETY: the buffer is NUL-terminated and outlives the call.
        unsafe {
            let _ = SetWindowTextW(self.0, PCWSTR(title.as_ptr()));
        }
    }

    pub fn text(self, id: u16) -> String {
        let Some(h) = self.item(id) else {
            return String::new();
        };
        // SAFETY: the buffer is sized from the reported length.
        unsafe {
            let len = GetWindowTextLengthW(h).max(0) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = GetWindowTextW(h, &mut buf).max(0) as usize;
            from_wide(&buf[..n.min(buf.len())])
        }
    }

    pub fn set_text(self, id: u16, text: &str) {
        if let Some(h) = self.item(id) {
            let text = wide(text);
            // SAFETY: the buffer is NUL-terminated and outlives the call.
            unsafe {
                let _ = SetWindowTextW(h, PCWSTR(text.as_ptr()));
            }
        }
    }

    pub fn checked(self, id: u16) -> bool {
        self.send(id, BM_GETCHECK, 0, 0) == 1
    }

    pub fn set_checked(self, id: u16, on: bool) {
        self.send(id, BM_SETCHECK, usize::from(on), 0);
    }

    pub fn enable(self, id: u16, on: bool) {
        if let Some(h) = self.item(id) {
            // SAFETY: plain window state change.
            unsafe {
                let _ = EnableWindow(h, on);
            }
        }
    }

    pub fn show(self, id: u16, visible: bool) {
        if let Some(h) = self.item(id) {
            // SAFETY: plain window state change.
            unsafe {
                let _ = ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
            }
        }
    }

    pub fn show_all(self, ids: &[u16], visible: bool) {
        for id in ids {
            self.show(*id, visible);
        }
    }

    /// Replaces the entries of a combo box and selects `selected`.
    pub fn combo_set(self, id: u16, items: &[String], selected: Option<usize>) {
        self.send(id, CB_RESETCONTENT, 0, 0);
        for item in items {
            let w = wide(item);
            self.send(id, CB_ADDSTRING, 0, w.as_ptr() as isize);
        }
        self.combo_select(id, selected);
    }

    pub fn combo_select(self, id: u16, index: Option<usize>) {
        self.send(id, CB_SETCURSEL, index.unwrap_or(usize::MAX), 0);
    }

    pub fn combo_selected(self, id: u16) -> Option<usize> {
        usize::try_from(self.send(id, CB_GETCURSEL, 0, 0)).ok()
    }

    /// Makes the opened list at least `pixels` wide so long entries stay readable.
    pub fn combo_drop_width(self, id: u16, pixels: u32) {
        self.send(id, CB_SETDROPPEDWIDTH, pixels as usize, 0);
    }

    pub fn list_set(self, id: u16, items: &[String]) {
        self.send(id, LB_RESETCONTENT, 0, 0);
        for item in items {
            let w = wide(item);
            self.send(id, LB_ADDSTRING, 0, w.as_ptr() as isize);
        }
    }

    pub fn list_select(self, id: u16, index: Option<usize>) {
        self.send(id, LB_SETCURSEL, index.unwrap_or(usize::MAX), 0);
    }

    pub fn list_selected(self, id: u16) -> Option<usize> {
        usize::try_from(self.send(id, LB_GETCURSEL, 0, 0)).ok()
    }

    pub fn list_set_selected(self, id: u16, index: usize, on: bool) {
        self.send(id, LB_SETSEL, usize::from(on), index as isize);
    }

    /// Indexes of the selected entries of a multi-select list.
    pub fn list_selected_all(self, id: u16) -> Vec<usize> {
        let count = usize::try_from(self.send(id, LB_GETCOUNT, 0, 0)).unwrap_or(0);
        (0..count)
            .filter(|i| self.send(id, LB_GETSEL, *i, 0) > 0)
            .collect()
    }

    pub fn slider_setup(self, id: u16, min: i32, max: i32, pos: i32) {
        self.send(id, TBM_SETRANGE, 1, (max << 16 | (min & 0xFFFF)) as isize);
        self.send(id, TBM_SETPOS, 1, pos as isize);
    }

    pub fn slider_pos(self, id: u16) -> i32 {
        self.send(id, TBM_GETPOS, 0, 0) as i32
    }

    pub fn hotkey(self, id: u16) -> textshot_core::hotkey::Hotkey {
        textshot_core::hotkey::Hotkey::unpack(self.send(id, hotkey_edit::HKM_GET, 0, 0) as u32)
    }

    pub fn set_hotkey(self, id: u16, hk: textshot_core::hotkey::Hotkey) {
        self.send(id, hotkey_edit::HKM_SET, hk.pack() as usize, 0);
    }
}
