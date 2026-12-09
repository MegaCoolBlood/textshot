//! Shell integration: opening folders, files and URLs.

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Pictures, SHGetKnownFolderPath, ShellExecuteW, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Opens a file, folder or URL with its default handler.
pub fn open(target: &str) -> Result<()> {
    // SAFETY: both strings outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result.0 as isize <= 32 {
        bail!(
            "cannot open `{target}` (ShellExecute code {})",
            result.0 as isize
        );
    }
    Ok(())
}

pub fn open_path(path: &Path) -> Result<()> {
    open(&path.to_string_lossy())
}

/// The user's Pictures folder.
pub fn pictures_folder() -> Option<PathBuf> {
    // SAFETY: the returned string is copied and freed with CoTaskMemFree as documented.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}
