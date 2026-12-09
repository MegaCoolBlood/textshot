//! Notification-area icon and its context menu.

use crate::win::util::{copy_to_fixed, wide};
use anyhow::{bail, Result};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics, LoadImageW,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, IMAGE_ICON, LR_SHARED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN, TPM_RIGHTALIGN, WM_APP,
    WM_NULL,
};

/// Callback message of the tray icon (`lParam` carries the mouse message).
pub const WM_TRAY: u32 = WM_APP + 1;
const TRAY_ID: u32 = 1;
const TIP: &str = "TextShot";

fn load_icon() -> HICON {
    // SAFETY: icon resource 1 is embedded by build.rs; LR_SHARED icons must not be destroyed.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        LoadImageW(
            Some(hinst),
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    }
}

/// Adds the icon. Also used after Explorer restarts (`TaskbarCreated`).
pub fn add(hwnd: HWND) -> Result<()> {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = load_icon();
    copy_to_fixed(&mut nid.szTip, TIP);
    // SAFETY: `nid` is fully initialized.
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
        bail!("cannot add the tray icon");
    }
    Ok(())
}

pub fn remove(hwnd: HWND) {
    let nid = data(hwnd);
    // SAFETY: `nid` identifies the icon added by `add`.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Shows a balloon notification next to the icon.
pub fn balloon(hwnd: HWND, title: &str, text: &str, warning: bool) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
    copy_to_fixed(&mut nid.szInfoTitle, title);
    copy_to_fixed(&mut nid.szInfo, text);
    // SAFETY: `nid` is fully initialized.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub struct MenuItem {
    pub id: usize,
    pub label: String,
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(id: usize, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
        }
    }

    pub fn separator() -> Self {
        Self {
            id: 0,
            label: String::new(),
            enabled: true,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// Shows a popup menu at the cursor; the chosen command arrives as `WM_COMMAND`.
/// A zero id inserts a separator.
pub fn show_menu(hwnd: HWND, items: &[MenuItem]) {
    // SAFETY: the menu is destroyed before returning; labels are copied by AppendMenuW.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for item in items {
            if item.id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let flags = MF_STRING
                    | if item.enabled {
                        Default::default()
                    } else {
                        MF_GRAYED
                    };
                let label = wide(&item.label);
                let _ = AppendMenuW(menu, flags, item.id, PCWSTR(label.as_ptr()));
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this the menu would not close when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            menu,
            TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
    }
}
