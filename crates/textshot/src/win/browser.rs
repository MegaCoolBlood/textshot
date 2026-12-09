//! Hands an image from the clipboard to a web page: waits for the page and pastes.

use crate::win::util::from_wide;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow,
    ShowWindow, SW_RESTORE,
};

const POLL: Duration = Duration::from_millis(100);

/// The foreground window and its title, as a snapshot that can move between threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreground {
    hwnd: isize,
    title: String,
}

impl Foreground {
    pub fn now() -> Foreground {
        // SAFETY: plain queries; the window may vanish at any time, which only yields an
        // empty title.
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut title = [0u16; 256];
            let len = GetWindowTextW(hwnd, &mut title).max(0) as usize;
            Foreground {
                hwnd: hwnd.0 as isize,
                title: from_wide(&title[..len]),
            }
        }
    }

    fn window(&self) -> HWND {
        HWND(self.hwnd as *mut c_void)
    }
}

/// Waits until the foreground window shows a page whose title satisfies `is_page`.
///
/// A matching page that was already in front in the `before` snapshot counts only after the
/// window or its title changed, or after `grace` has passed, so an unrelated old page is not
/// mistaken for the page that is still loading.
pub fn wait_for_foreground_page(
    before: &Foreground,
    is_page: impl Fn(&str) -> bool,
    timeout: Duration,
    grace: Duration,
) -> Option<HWND> {
    let start = Instant::now();
    let mut changed = false;
    while start.elapsed() < timeout {
        let now = Foreground::now();
        changed |= now != *before;
        if is_page(&now.title) && (changed || start.elapsed() >= grace) {
            return Some(now.window());
        }
        std::thread::sleep(POLL);
    }
    None
}

/// Makes `hwnd` the foreground window. Returns whether it is now in front.
pub fn bring_to_front(hwnd: HWND) -> bool {
    // SAFETY: input queues are attached only for the duration of the call.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() != hwnd {
            let current = GetCurrentThreadId();
            let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let attached =
                front != 0 && front != current && AttachThreadInput(current, front, true).as_bool();
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(current, front, false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        GetForegroundWindow() == hwnd
    }
}

fn key(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

/// Types Ctrl+V into the foreground window.
pub fn send_ctrl_v() {
    let inputs = [
        key(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        key(VK_V, KEYBD_EVENT_FLAGS(0)),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    // SAFETY: the slice and the structure size describe the same INPUT array.
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}
