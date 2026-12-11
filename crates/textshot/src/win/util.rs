//! Small helpers shared by the Win32 wrappers.

use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

/// Waits until process `pid` has exited; `false` if it still runs after `timeout`. A process
/// that cannot be opened is taken as gone.
pub fn wait_for_process(pid: u32, timeout: Duration) -> bool {
    // SAFETY: the handle is only used for waiting and closed right after.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let exited = WaitForSingleObject(process, ms) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        exited
    }
}

/// Null-terminated UTF-16 copy of `s`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Converts a UTF-16 buffer up to the first NUL into a `String`.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Copies `s` into a fixed-size, NUL-terminated UTF-16 field, truncating if needed.
pub fn copy_to_fixed(dst: &mut [u16], s: &str) {
    let mut n = 0;
    for (i, u) in s
        .encode_utf16()
        .take(dst.len().saturating_sub(1))
        .enumerate()
    {
        dst[i] = u;
        n = i + 1;
    }
    if let Some(slot) = dst.get_mut(n) {
        *slot = 0;
    }
}

/// Borrows a `wide()` buffer as `PCWSTR`; the buffer must outlive the call.
pub fn pcwstr(buf: &[u16]) -> PCWSTR {
    PCWSTR(buf.as_ptr())
}

pub fn loword(v: usize) -> u16 {
    (v & 0xFFFF) as u16
}

pub fn hiword(v: usize) -> u16 {
    ((v >> 16) & 0xFFFF) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_round_trip() {
        let w = wide("Grüße €");
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(from_wide(&w), "Grüße €");
    }

    #[test]
    fn fixed_copy_truncates_and_terminates() {
        let mut buf = [0xFFFFu16; 4];
        copy_to_fixed(&mut buf, "abcdef");
        assert_eq!(from_wide(&buf), "abc");
        copy_to_fixed(&mut buf, "");
        assert_eq!(from_wide(&buf), "");
    }

    #[test]
    fn waits_for_a_process_to_exit() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 2 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        assert!(!wait_for_process(child.id(), Duration::from_millis(50)));
        assert!(wait_for_process(child.id(), Duration::from_secs(10)));
        let _ = child.wait();
        assert!(wait_for_process(u32::MAX - 3, Duration::from_millis(10)));
    }
}
