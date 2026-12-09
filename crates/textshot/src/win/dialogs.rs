//! The system color, font, save and open-file dialogs.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use textshot_core::color::Rgba;
use textshot_core::config::FontConfig;
use textshot_core::naming::ImageFormat;
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{COLORREF, ERROR_CANCELLED, HWND};
use windows::Win32::Graphics::Gdi::{DEFAULT_CHARSET, LOGFONTW};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Controls::Dialogs::{
    ChooseColorW, ChooseFontW, CC_FULLOPEN, CC_RGBINIT, CF_EFFECTS, CF_INITTOLOGFONTSTRUCT,
    CF_SCREENFONTS, CHOOSECOLORW, CHOOSEFONTW,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH,
};

use crate::win::util::{copy_to_fixed, from_wide, wide};

thread_local! {
    /// The custom colors of the dialog survive between invocations.
    static CUSTOM_COLORS: Cell<[COLORREF; 16]> = const { Cell::new([COLORREF(0x00FF_FFFF); 16]) };
}

/// Lets the user pick a color; the alpha channel of `initial` is kept.
pub fn choose_color(owner: HWND, initial: Rgba) -> Option<Rgba> {
    let mut custom = CUSTOM_COLORS.with(Cell::get);
    let mut cc = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: COLORREF(initial.to_colorref()),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    // SAFETY: `cc` and the custom color table outlive the modal call.
    let ok = unsafe { ChooseColorW(&mut cc) }.as_bool();
    CUSTOM_COLORS.with(|c| c.set(custom));
    ok.then(|| Rgba::from_colorref(cc.rgbResult.0).with_alpha(initial.a))
}

/// Lets the user pick a font, size, style and color.
pub fn choose_font(owner: HWND, current: &FontConfig) -> Option<FontConfig> {
    let mut lf = LOGFONTW {
        lfHeight: -(current.size.round() as i32),
        lfWeight: i32::from(current.weight),
        lfItalic: u8::from(current.italic),
        lfUnderline: u8::from(current.underline),
        lfStrikeOut: u8::from(current.strikeout),
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    copy_to_fixed(&mut lf.lfFaceName, &current.name);
    let mut cf = CHOOSEFONTW {
        lStructSize: size_of::<CHOOSEFONTW>() as u32,
        hwndOwner: owner,
        lpLogFont: &mut lf,
        Flags: CF_SCREENFONTS | CF_EFFECTS | CF_INITTOLOGFONTSTRUCT,
        rgbColors: COLORREF(current.color.to_colorref()),
        ..Default::default()
    };
    // SAFETY: `cf` and the LOGFONT outlive the modal call.
    if !unsafe { ChooseFontW(&mut cf) }.as_bool() {
        return None;
    }
    // A negative height is the em size in pixels; a positive one is a cell height, then the
    // point size reported by the dialog is the better source.
    let size = if lf.lfHeight < 0 {
        -lf.lfHeight as f32
    } else {
        cf.iPointSize as f32 / 10.0 * 96.0 / 72.0
    };
    Some(FontConfig {
        name: from_wide(&lf.lfFaceName),
        size: size.max(1.0),
        weight: lf.lfWeight.clamp(1, 1000) as u16,
        italic: lf.lfItalic != 0,
        underline: lf.lfUnderline != 0,
        strikeout: lf.lfStrikeOut != 0,
        color: Rgba::from_colorref(cf.rgbColors.0).with_alpha(current.color.a),
    })
}

/// The file chosen in the save dialog and the format it will be written in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveChoice {
    pub path: PathBuf,
    pub format: ImageFormat,
}

/// Shows an "Open" dialog for one existing file, e.g. `("Program", "*.exe")`. `current` is the
/// path to start at when it exists. Returns `None` if the user cancels.
pub fn open_file(
    owner: HWND,
    title: &str,
    filter: (&str, &str),
    current: &Path,
) -> Result<Option<PathBuf>> {
    let name = wide(&format!("{} ({})", filter.0, filter.1));
    let pattern = wide(filter.1);
    let spec = COMDLG_FILTERSPEC {
        pszName: PCWSTR(name.as_ptr()),
        pszSpec: PCWSTR(pattern.as_ptr()),
    };

    // SAFETY: the COM objects follow their documented call sequence; the wide strings
    // outlive the calls that read them.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .context("cannot create the open dialog")?;
        dialog.SetTitle(PCWSTR(wide(title).as_ptr()))?;
        dialog.SetFileTypes(&[spec])?;
        if let Some(folder) = current.parent().filter(|p| p.is_dir()) {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                PCWSTR(wide(&folder.to_string_lossy()).as_ptr()),
                None,
            ) {
                let _ = dialog.SetFolder(&item);
            }
        }
        let options = dialog.GetOptions()?;
        dialog.SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;

        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e).context("the open dialog failed");
        }
        let item = dialog.GetResult()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(
            text.context("the chosen path is not valid text")?,
        )))
    }
}

/// Shows the "Save Image" dialog in `folder` with `file_name` preselected. Returns `None` if
/// the user cancels. The format follows an extension typed by the user, else the selected
/// file type, which is then appended to the name.
pub fn save_image(
    owner: HWND,
    folder: &Path,
    file_name: &str,
    format: ImageFormat,
) -> Result<Option<SaveChoice>> {
    let names: Vec<Vec<u16>> = ImageFormat::ALL
        .iter()
        .map(|f| wide(&format!("{} (*{})", f.description(), f.extension())))
        .collect();
    let patterns: Vec<Vec<u16>> = ImageFormat::ALL
        .iter()
        .map(|f| match f {
            ImageFormat::Jpeg => wide("*.jpg;*.jpeg"),
            ImageFormat::Tiff => wide("*.tif;*.tiff"),
            other => wide(&format!("*{}", other.extension())),
        })
        .collect();
    let specs: Vec<COMDLG_FILTERSPEC> = names
        .iter()
        .zip(&patterns)
        .map(|(name, pattern)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(name.as_ptr()),
            pszSpec: PCWSTR(pattern.as_ptr()),
        })
        .collect();
    let index = ImageFormat::ALL
        .iter()
        .position(|f| *f == format)
        .unwrap_or(0);

    // SAFETY: the COM objects follow their documented call sequence; the wide strings in
    // `specs` and the file name outlive the calls that read them.
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
            .context("cannot create the save dialog")?;
        dialog.SetTitle(PCWSTR(wide("Save Image").as_ptr()))?;
        dialog.SetFileTypes(&specs)?;
        dialog.SetFileTypeIndex(index as u32 + 1)?;
        dialog.SetDefaultExtension(PCWSTR(wide(&format.extension()[1..]).as_ptr()))?;
        dialog.SetFileName(PCWSTR(wide(file_name).as_ptr()))?;
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            PCWSTR(wide(&folder.to_string_lossy()).as_ptr()),
            None,
        ) {
            let _ = dialog.SetFolder(&item);
        }
        let options = dialog.GetOptions()?;
        dialog
            .SetOptions(options | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM)?;

        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(e).context("the save dialog failed");
        }
        let item = dialog.GetResult()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        let mut path = PathBuf::from(text.context("the chosen path is not valid text")?);

        let selected = dialog
            .GetFileTypeIndex()
            .ok()
            .and_then(|i| ImageFormat::ALL.get((i as usize).checked_sub(1)?).copied())
            .unwrap_or(format);
        let format = match ImageFormat::from_path(&path) {
            Some(typed) => typed,
            None => {
                let mut full = path.into_os_string();
                full.push(selected.extension());
                path = PathBuf::from(full);
                selected
            }
        };
        Ok(Some(SaveChoice { path, format }))
    }
}
