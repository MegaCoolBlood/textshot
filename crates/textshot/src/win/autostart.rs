//! Start with Windows: a value in the per-user `Run` key.

use anyhow::{bail, Result};
use std::path::Path;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE_NAME: PCWSTR = w!("TextShot");

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Result<Key> {
    let mut key = HKEY::default();
    // SAFETY: `key` receives the opened handle.
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, access, &mut key) };
    if status != ERROR_SUCCESS {
        bail!("cannot open the Run registry key ({})", status.0);
    }
    Ok(Key(key))
}

/// The command stored for TextShot, if any.
pub fn registered_command() -> Option<String> {
    read(VALUE_NAME)
}

fn read(name: PCWSTR) -> Option<String> {
    let key = open(KEY_QUERY_VALUE).ok()?;
    let mut size = 0u32;
    // SAFETY: the first call only queries the size, the second fills a buffer of that size.
    unsafe {
        if RegQueryValueExW(key.0, name, None, None, None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if RegQueryValueExW(
            key.0,
            name,
            None,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        Some(crate::win::util::from_wide(&buf))
    }
}

/// The value that starts `exe` at sign-in.
fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Whether the registered command starts `exe`.
pub fn is_enabled_for(exe: &Path) -> bool {
    registered_command().is_some_and(|c| c == command_for(exe))
}

/// Adds or removes the start-with-Windows entry.
pub fn set(enabled: bool, exe: &Path) -> Result<()> {
    write(VALUE_NAME, enabled, exe)
}

fn write(name: PCWSTR, enabled: bool, exe: &Path) -> Result<()> {
    let key = open(KEY_SET_VALUE)?;
    // SAFETY: the buffers outlive the calls.
    unsafe {
        if enabled {
            let command = crate::win::util::wide(&command_for(exe));
            let bytes =
                std::slice::from_raw_parts(command.as_ptr().cast::<u8>(), command.len() * 2);
            let status = RegSetValueExW(key.0, name, None, REG_SZ, Some(bytes));
            if status != ERROR_SUCCESS {
                bail!("cannot write the autostart entry ({})", status.0);
            }
        } else {
            let status = RegDeleteValueW(key.0, name);
            if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
                bail!("cannot remove the autostart entry ({})", status.0);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value that is never the real entry, removed again even when the test fails.
    struct TestEntry;

    const TEST_VALUE: PCWSTR = w!("TextShot.UnitTest");

    impl Drop for TestEntry {
        fn drop(&mut self) {
            let _ = write(TEST_VALUE, false, Path::new(""));
        }
    }

    #[test]
    fn the_entry_holds_the_quoted_path_and_can_be_removed() {
        let _cleanup = TestEntry;
        let exe = Path::new(r"C:\Program Files\TextShot\textshot.exe");
        assert_eq!(read(TEST_VALUE), None);

        write(TEST_VALUE, true, exe).unwrap();
        assert_eq!(
            read(TEST_VALUE).as_deref(),
            Some(r#""C:\Program Files\TextShot\textshot.exe""#)
        );

        write(TEST_VALUE, false, exe).unwrap();
        assert_eq!(read(TEST_VALUE), None);
        write(TEST_VALUE, false, exe).unwrap();
    }
}
