//! Console attachment so command-line output is visible although the app is a GUI program.

use windows::core::w;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE,
};

/// Attaches to the parent's console (if any) and points stdout/stderr at it unless they were
/// already redirected to a file or pipe.
pub fn attach() {
    // SAFETY: plain Win32 calls; the opened handle is intentionally kept for the process lifetime.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return;
        }
        let Ok(console) = CreateFileW(
            w!("CONOUT$"),
            GENERIC_WRITE.0,
            FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        ) else {
            return;
        };
        for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let redirected =
                GetStdHandle(std_handle).is_ok_and(|h| !h.is_invalid() && !h.0.is_null());
            if !redirected {
                let _ = SetStdHandle(std_handle, console);
            }
        }
    }
}
