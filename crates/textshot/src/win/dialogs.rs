//! The system color and font dialogs.

use std::cell::Cell;

use textshot_core::color::Rgba;
use textshot_core::config::FontConfig;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Gdi::{DEFAULT_CHARSET, LOGFONTW};
use windows::Win32::UI::Controls::Dialogs::{
    ChooseColorW, ChooseFontW, CC_FULLOPEN, CC_RGBINIT, CF_EFFECTS, CF_INITTOLOGFONTSTRUCT,
    CF_SCREENFONTS, CHOOSECOLORW, CHOOSEFONTW,
};

use crate::win::util::{copy_to_fixed, from_wide};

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
