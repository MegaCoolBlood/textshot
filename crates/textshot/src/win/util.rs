//! Small helpers shared by the Win32 wrappers.

use windows::core::PCWSTR;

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
}
