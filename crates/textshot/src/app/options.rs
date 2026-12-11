//! The options dialog: general settings, hotkeys and text recognition.

use super::ocr_options::{self, Mode, Settings};
use crate::win::form::{self, notify, Dlg, Handler, Template, IDCANCEL, IDOK};
use crate::win::hotkey_edit::HKN_CHANGED;
use crate::win::{dialogs, shell};
use std::path::{Path, PathBuf};
use textshot_core::config::{CaptureAction, Config, GlobalAction, OcrEngineKind, UpdateMode};
use textshot_core::hotkey::{Hotkey, VK_SNAPSHOT};
use textshot_core::tesseract::TesseractOptions;
use textshot_ocr::LanguageInfo;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};

const ID_NAV: u16 = 100;
const ID_RESTORE: u16 = 101;
const ID_STATUS: u16 = 102;

const ID_AUTOSTART: u16 = 110;
const ID_PREWARM: u16 = 111;
const ID_DIM: u16 = 112;
const ID_DIM_VALUE: u16 = 113;
const ID_JPEG: u16 = 114;
const ID_JPEG_VALUE: u16 = 115;
const ID_REVEAL: u16 = 116;
const ID_COPY_TEXT: u16 = 117;
const ID_SEARCH_URL: u16 = 118;
const ID_OPEN_SETTINGS: u16 = 119;
const ID_UPDATE_MODE: u16 = 120;

const ID_ENGINE: u16 = 130;
const ID_WINDOWS_LANGUAGE: u16 = 131;
const ID_ENHANCE: u16 = 132;
const ID_TESSERACT_PATH: u16 = 133;
const ID_BROWSE: u16 = 134;
const ID_TESSERACT_STATUS: u16 = 135;
const ID_TESSERACT_DEFAULTS: u16 = 136;
const ID_TESSERACT_SUMMARY: u16 = 137;

/// The hotkey box of the n-th action is `BASE + n`.
const ID_GLOBAL_BASE: u16 = 200;
const ID_CAPTURE_BASE: u16 = 300;

const PAGE_NAMES: [&str; 4] = [
    "General",
    "Global hotkeys",
    "Capture hotkeys",
    "Text recognition",
];
const PAGE_GENERAL: usize = 0;
const PAGE_GLOBAL: usize = 1;
const PAGE_CAPTURE: usize = 2;
const PAGE_TEXT: usize = 3;

const AUTOMATIC_LANGUAGE: &str = "Automatic (languages of your profile)";
/// Choices of the update combo box, in the order of `UPDATE_MODES`.
const UPDATE_MODE_NAMES: [&str; 3] = ["Install automatically", "Notify only", "Off"];
const UPDATE_MODES: [UpdateMode; 3] = [UpdateMode::Auto, UpdateMode::Notify, UpdateMode::Off];
/// Id of the temporary registration that tests whether a hotkey is free.
const PROBE_HOTKEY_ID: i32 = 0x7F01;

fn page_tag(page: usize) -> u8 {
    page as u8 + 1
}

fn template() -> Template {
    let mut t = Template::new("TextShot options", 372, 366);
    t.list(ID_NAV, false, (6, 6, 84, 334));
    t.label(ID_STATUS, "", (98, 332, 268, 10));
    t.button(ID_RESTORE, "Restore page defaults", (98, 346, 92, 14));
    t.default_button(IDOK, "OK", (262, 346, 50, 14));
    t.button(IDCANCEL, "Cancel", (316, 346, 50, 14));

    t.set_tag(page_tag(PAGE_GENERAL));
    t.group("Startup", (98, 6, 268, 44));
    t.check(
        ID_AUTOSTART,
        "Start TextShot with Windows",
        (106, 18, 252, 12),
    );
    t.check(
        ID_PREWARM,
        "Keep graphics ready for instant capture (uses memory)",
        (106, 32, 252, 12),
    );
    t.group("Capture and saving", (98, 54, 268, 84));
    t.row_label(0, "Dimming of the screen", (106, 68, 90, 12));
    t.slider(ID_DIM, (198, 66, 118, 16));
    t.row_label(ID_DIM_VALUE, "", (320, 68, 38, 12));
    t.row_label(0, "JPEG quality", (106, 86, 90, 12));
    t.slider(ID_JPEG, (198, 84, 118, 16));
    t.row_label(ID_JPEG_VALUE, "", (320, 86, 38, 12));
    t.check(
        ID_REVEAL,
        "Show saved files in Explorer",
        (106, 104, 252, 12),
    );
    t.check(
        ID_COPY_TEXT,
        "Also copy the recognized text when saving",
        (106, 118, 252, 12),
    );
    t.group("Web search", (98, 142, 268, 44));
    t.label(
        0,
        "Address; {query} stands for the recognized text",
        (106, 154, 252, 10),
    );
    t.edit(ID_SEARCH_URL, (106, 166, 252, 13));
    t.group("Updates", (98, 190, 268, 46));
    t.row_label(0, "New versions", (106, 204, 66, 12));
    t.combo_list(ID_UPDATE_MODE, (176, 203, 182, 60));
    t.label(
        0,
        &format!(
            "Installed version: {}. Updates come from the GitHub releases.",
            env!("CARGO_PKG_VERSION")
        ),
        (106, 221, 252, 10),
    );
    t.button(ID_OPEN_SETTINGS, "Open settings folder", (98, 242, 100, 14));

    t.set_tag(page_tag(PAGE_GLOBAL));
    t.group("Global hotkeys", (98, 6, 268, 104));
    for (i, action) in GlobalAction::ALL.iter().enumerate() {
        let y = 20 + 18 * i as i16;
        t.row_label(0, action.label(), (106, y, 120, 12));
        t.hotkey(ID_GLOBAL_BASE + i as u16, (232, y - 1, 126, 14));
    }
    t.label(
        0,
        "Click a box, then press the new key combination. A global hotkey needs Ctrl, Alt, \
         Shift or Win, except for F keys and Print Screen.",
        (98, 116, 268, 30),
    );

    t.set_tag(page_tag(PAGE_CAPTURE));
    t.group("While capturing", (98, 6, 268, 318));
    for (i, action) in CaptureAction::ALL.iter().enumerate() {
        let y = 18 + 13 * i as i16;
        t.row_label(0, action.label(), (106, y, 120, 12));
        t.hotkey(ID_CAPTURE_BASE + i as u16, (232, y, 126, 12));
    }

    t.set_tag(page_tag(PAGE_TEXT));
    t.group("Recognition engine", (98, 6, 268, 66));
    t.row_label(0, "Engine", (106, 19, 66, 12));
    t.combo_list(ID_ENGINE, (176, 18, 182, 60));
    t.row_label(0, "Windows language", (106, 35, 66, 12));
    t.combo_list(ID_WINDOWS_LANGUAGE, (176, 34, 182, 120));
    t.check(
        ID_ENHANCE,
        "Enlarge small images and fix light text on dark",
        (106, 52, 252, 12),
    );
    t.group("Tesseract (optional)", (98, 78, 268, 92));
    t.row_label(0, "Program", (106, 91, 36, 12));
    t.edit(ID_TESSERACT_PATH, (146, 91, 164, 13));
    t.button(ID_BROWSE, "Browse...", (314, 90, 44, 14));
    t.label(ID_TESSERACT_STATUS, "", (106, 108, 252, 10));
    t.button(
        ID_TESSERACT_DEFAULTS,
        "Default options...",
        (106, 122, 90, 14),
    );
    t.label(ID_TESSERACT_SUMMARY, "", (106, 142, 252, 24));
    t.label(
        0,
        "While capturing, \"Recognize text with options\" chooses the engine and the Tesseract \
         options for a single run.",
        (98, 176, 268, 24),
    );
    t.set_tag(0);
    t
}

/// Shows the dialog on a copy of `cfg`. Returns the edited settings, or `None` when cancelled.
pub fn show(owner: HWND, config_dir: &Path, cfg: Config) -> Option<Config> {
    let template = template();
    let mut dialog = Dialog {
        cfg,
        config_dir: config_dir.to_path_buf(),
        page_ids: std::array::from_fn(|page| template.ids_with_tag(page_tag(page))),
        windows_languages: textshot_ocr::list_windows_languages().unwrap_or_default(),
        page: PAGE_GENERAL,
        result: None,
    };
    if !form::run(owner, &template, &mut dialog) {
        return None;
    }
    dialog.result
}

struct Dialog {
    cfg: Config,
    config_dir: PathBuf,
    page_ids: [Vec<u16>; 4],
    windows_languages: Vec<LanguageInfo>,
    page: usize,
    result: Option<Config>,
}

/// Slider position (percent) of a dimming opacity.
fn dim_percent(alpha: u8) -> i32 {
    (i32::from(alpha) * 100 + 127) / 255
}

fn dim_alpha(percent: i32) -> u8 {
    ((percent.clamp(0, 100) * 255 + 50) / 100) as u8
}

fn tesseract_summary(options: &TesseractOptions) -> String {
    let parts: Vec<String> = [
        ("Languages", &options.language),
        ("Page segmentation", &options.psm),
        ("Engine mode", &options.oem),
        ("Pre-configuration", &options.config_file),
        ("Command line", &options.command_line),
    ]
    .into_iter()
    .filter(|(_, value)| !value.trim().is_empty())
    .map(|(name, value)| format!("{name}: {}", value.trim()))
    .collect();
    if parts.is_empty() {
        "No default options: Tesseract uses its own defaults.".into()
    } else {
        parts.join("; ")
    }
}

/// Keys that may be used as a global hotkey without a modifier.
fn is_standalone_key(vk: u16) -> bool {
    (0x70..=0x87).contains(&vk) || vk == VK_SNAPSHOT
}

/// Why `hk` cannot be used for the global `action`, judged from the settings alone.
fn global_problem(cfg: &Config, hk: Hotkey, action: GlobalAction) -> Option<String> {
    if let Some(other) = cfg.hotkeys.global.conflict(hk, action) {
        return Some(format!("{hk} is already used for \"{}\".", other.label()));
    }
    if hk.mods.is_empty() && !is_standalone_key(hk.vk) {
        return Some(format!(
            "{hk} alone would block normal typing. Add Ctrl, Alt, Shift or Win."
        ));
    }
    None
}

/// Whether no other program holds `hk`. The application's own hotkeys must be unregistered.
fn is_free(hk: Hotkey) -> bool {
    // SAFETY: a thread-level registration that is removed again right away.
    unsafe {
        let ok = RegisterHotKey(
            None,
            PROBE_HOTKEY_ID,
            super::modifiers(hk.mods),
            u32::from(hk.vk),
        )
        .is_ok();
        if ok {
            let _ = UnregisterHotKey(None, PROBE_HOTKEY_ID);
        }
        ok
    }
}

impl Dialog {
    fn status(&self, dlg: Dlg, text: &str) {
        dlg.set_text(ID_STATUS, text);
    }

    fn show_page(&mut self, dlg: Dlg, page: usize) {
        self.page = page;
        for (i, ids) in self.page_ids.iter().enumerate() {
            if i != page {
                dlg.show_all(ids, false);
            }
        }
        dlg.show_all(&self.page_ids[page], true);
        dlg.list_select(ID_NAV, Some(page));
        self.status(dlg, "");
    }

    fn load_page(&self, dlg: Dlg, page: usize) {
        let cfg = &self.cfg;
        match page {
            PAGE_GENERAL => {
                dlg.set_checked(ID_AUTOSTART, cfg.general.autostart);
                dlg.set_checked(ID_PREWARM, cfg.general.prewarm);
                dlg.set_checked(ID_REVEAL, cfg.save.reveal_in_explorer);
                dlg.set_checked(ID_COPY_TEXT, cfg.save.copy_ocr_text);
                dlg.slider_setup(ID_DIM, 0, 100, dim_percent(cfg.general.dim_alpha));
                dlg.slider_setup(ID_JPEG, 1, 100, i32::from(cfg.save.jpeg_quality));
                self.update_slider_labels(dlg);
                dlg.set_text(ID_SEARCH_URL, &cfg.search.url_template);
                let names: Vec<String> = UPDATE_MODE_NAMES.iter().map(|n| n.to_string()).collect();
                let selected = UPDATE_MODES.iter().position(|m| *m == cfg.update.mode);
                dlg.combo_set(ID_UPDATE_MODE, &names, selected);
            }
            PAGE_GLOBAL => {
                for (i, action) in GlobalAction::ALL.iter().enumerate() {
                    dlg.set_hotkey(ID_GLOBAL_BASE + i as u16, cfg.hotkeys.global.get(*action));
                }
            }
            PAGE_CAPTURE => {
                for (i, action) in CaptureAction::ALL.iter().enumerate() {
                    dlg.set_hotkey(ID_CAPTURE_BASE + i as u16, cfg.hotkeys.capture.get(*action));
                }
            }
            _ => {
                dlg.combo_set(
                    ID_ENGINE,
                    &["Windows OCR".to_string(), "Tesseract".to_string()],
                    Some(usize::from(cfg.ocr.engine == OcrEngineKind::Tesseract)),
                );
                let mut names = vec![AUTOMATIC_LANGUAGE.to_string()];
                names.extend(
                    self.windows_languages
                        .iter()
                        .map(|l| l.display_name.clone()),
                );
                let selected = self
                    .windows_languages
                    .iter()
                    .position(|l| l.tag.eq_ignore_ascii_case(&cfg.ocr.windows_language))
                    .map_or(0, |i| i + 1);
                dlg.combo_set(ID_WINDOWS_LANGUAGE, &names, Some(selected));
                dlg.enable(
                    ID_WINDOWS_LANGUAGE,
                    cfg.ocr.engine == OcrEngineKind::Windows,
                );
                dlg.set_checked(ID_ENHANCE, cfg.ocr.auto_enhance);
                dlg.set_text(ID_TESSERACT_PATH, &cfg.ocr.tesseract_path);
                self.update_tesseract_status(dlg);
                dlg.set_text(ID_TESSERACT_SUMMARY, &tesseract_summary(&cfg.ocr.tesseract));
            }
        }
    }

    fn update_slider_labels(&self, dlg: Dlg) {
        dlg.set_text(
            ID_DIM_VALUE,
            &format!("{} %", dim_percent(self.cfg.general.dim_alpha)),
        );
        dlg.set_text(ID_JPEG_VALUE, &self.cfg.save.jpeg_quality.to_string());
    }

    fn update_tesseract_status(&self, dlg: Dlg) {
        let path = dlg.text(ID_TESSERACT_PATH);
        let text = if Path::new(path.trim()).is_file() {
            "Found."
        } else {
            "Not found here. TextShot will try \"tesseract\" from the PATH instead."
        };
        dlg.set_text(ID_TESSERACT_STATUS, text);
    }

    fn restore_page(&mut self, dlg: Dlg) {
        let defaults = Config::default();
        match self.page {
            PAGE_GENERAL => {
                self.cfg.general.autostart = defaults.general.autostart;
                self.cfg.general.prewarm = defaults.general.prewarm;
                self.cfg.general.dim_alpha = defaults.general.dim_alpha;
                self.cfg.save = defaults.save;
                self.cfg.search = defaults.search;
                self.cfg.update.mode = defaults.update.mode;
            }
            PAGE_GLOBAL => self.cfg.hotkeys.global = defaults.hotkeys.global,
            PAGE_CAPTURE => self.cfg.hotkeys.capture = defaults.hotkeys.capture,
            _ => self.cfg.ocr = defaults.ocr,
        }
        self.load_page(dlg, self.page);
        self.status(
            dlg,
            "Defaults restored on this page. Press OK to keep them.",
        );
    }

    fn hotkey_changed(&mut self, dlg: Dlg, id: u16) {
        let hk = dlg.hotkey(id);
        if let Some(action) = id
            .checked_sub(ID_GLOBAL_BASE)
            .and_then(|i| GlobalAction::ALL.get(usize::from(i)))
            .copied()
        {
            let old = self.cfg.hotkeys.global.get(action);
            let problem = if hk == old {
                None
            } else {
                global_problem(&self.cfg, hk, action).or_else(|| {
                    (!is_free(hk))
                        .then(|| format!("{hk} is already in use by Windows or another program."))
                })
            };
            match problem {
                Some(text) => {
                    dlg.set_hotkey(id, old);
                    self.status(dlg, &text);
                }
                None => {
                    self.cfg.hotkeys.global.set(action, hk);
                    self.status(dlg, "");
                }
            }
        } else if let Some(action) = id
            .checked_sub(ID_CAPTURE_BASE)
            .and_then(|i| CaptureAction::ALL.get(usize::from(i)))
            .copied()
        {
            match self.cfg.hotkeys.capture.conflict(hk, action) {
                Some(other) => {
                    dlg.set_hotkey(id, self.cfg.hotkeys.capture.get(action));
                    self.status(
                        dlg,
                        &format!("{hk} is already used for \"{}\".", other.label()),
                    );
                }
                None => {
                    self.cfg.hotkeys.capture.set(action, hk);
                    self.status(dlg, "");
                }
            }
        }
    }

    fn edit_tesseract_defaults(&mut self, dlg: Dlg) {
        let initial = Settings {
            engine: self.cfg.ocr.engine,
            windows_language: self.cfg.ocr.windows_language.clone(),
            tesseract: self.cfg.ocr.tesseract.clone(),
        };
        let path = dlg.text(ID_TESSERACT_PATH);
        if let Some(chosen) = ocr_options::show(dlg.hwnd(), Mode::Defaults, path.trim(), initial) {
            self.cfg.ocr.tesseract = chosen.tesseract;
            dlg.set_text(
                ID_TESSERACT_SUMMARY,
                &tesseract_summary(&self.cfg.ocr.tesseract),
            );
        }
    }

    fn browse_tesseract(&self, dlg: Dlg) {
        let current = dlg.text(ID_TESSERACT_PATH);
        match dialogs::open_file(
            dlg.hwnd(),
            "Select tesseract.exe",
            ("Programs", "*.exe"),
            Path::new(current.trim()),
        ) {
            Ok(Some(path)) => dlg.set_text(ID_TESSERACT_PATH, &path.to_string_lossy()),
            Ok(None) => {}
            Err(e) => self.status(dlg, &format!("{e:#}")),
        }
        self.update_tesseract_status(dlg);
    }
}

impl Handler for Dialog {
    fn init(&mut self, dlg: Dlg) {
        let names: Vec<String> = PAGE_NAMES.iter().map(|n| (*n).to_string()).collect();
        dlg.list_set(ID_NAV, &names);
        for page in 0..PAGE_NAMES.len() {
            self.load_page(dlg, page);
        }
        self.show_page(dlg, PAGE_GENERAL);
    }

    fn command(&mut self, dlg: Dlg, id: u16, code: u16) -> bool {
        if code == HKN_CHANGED
            && (id >= ID_GLOBAL_BASE && usize::from(id - ID_GLOBAL_BASE) < GlobalAction::ALL.len()
                || id >= ID_CAPTURE_BASE
                    && usize::from(id - ID_CAPTURE_BASE) < CaptureAction::ALL.len())
        {
            self.hotkey_changed(dlg, id);
            return true;
        }
        match (id, code) {
            (ID_NAV, notify::SELECTION_CHANGED) => {
                if let Some(page) = dlg.list_selected(ID_NAV) {
                    self.show_page(dlg, page);
                }
            }
            (ID_RESTORE, notify::CLICKED) => self.restore_page(dlg),
            (ID_OPEN_SETTINGS, notify::CLICKED) => {
                if let Err(e) = shell::open_path(&self.config_dir) {
                    self.status(dlg, &format!("{e:#}"));
                }
            }
            (ID_ENGINE, notify::SELECTION_CHANGED) => {
                dlg.enable(
                    ID_WINDOWS_LANGUAGE,
                    dlg.combo_selected(ID_ENGINE) != Some(1),
                );
            }
            (ID_TESSERACT_PATH, notify::TEXT_CHANGED) => self.update_tesseract_status(dlg),
            (ID_BROWSE, notify::CLICKED) => self.browse_tesseract(dlg),
            (ID_TESSERACT_DEFAULTS, notify::CLICKED) => self.edit_tesseract_defaults(dlg),
            _ => return false,
        }
        true
    }

    fn scroll(&mut self, dlg: Dlg, id: u16) {
        match id {
            ID_DIM => self.cfg.general.dim_alpha = dim_alpha(dlg.slider_pos(ID_DIM)),
            ID_JPEG => {
                self.cfg.save.jpeg_quality = dlg.slider_pos(ID_JPEG).clamp(1, 100) as u8;
            }
            _ => return,
        }
        self.update_slider_labels(dlg);
    }

    fn accept(&mut self, dlg: Dlg) -> bool {
        let url = dlg.text(ID_SEARCH_URL).trim().to_string();
        if !url.contains("{query}") {
            self.show_page(dlg, PAGE_GENERAL);
            self.status(dlg, "The search address must contain {query}.");
            return false;
        }
        let mut cfg = self.cfg.clone();
        cfg.search.url_template = url;
        cfg.general.autostart = dlg.checked(ID_AUTOSTART);
        cfg.general.prewarm = dlg.checked(ID_PREWARM);
        cfg.save.reveal_in_explorer = dlg.checked(ID_REVEAL);
        cfg.save.copy_ocr_text = dlg.checked(ID_COPY_TEXT);
        if let Some(mode) = dlg
            .combo_selected(ID_UPDATE_MODE)
            .and_then(|i| UPDATE_MODES.get(i))
        {
            cfg.update.mode = *mode;
        }
        cfg.ocr.engine = if dlg.combo_selected(ID_ENGINE) == Some(1) {
            OcrEngineKind::Tesseract
        } else {
            OcrEngineKind::Windows
        };
        if !self.windows_languages.is_empty() {
            cfg.ocr.windows_language = dlg
                .combo_selected(ID_WINDOWS_LANGUAGE)
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| self.windows_languages.get(i))
                .map(|l| l.tag.clone())
                .unwrap_or_default();
        }
        cfg.ocr.auto_enhance = dlg.checked(ID_ENHANCE);
        cfg.ocr.tesseract_path = dlg.text(ID_TESSERACT_PATH).trim().to_string();
        self.result = Some(cfg);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::form::testing::{
        is_enabled, notify as send_notification, press, script_next_dialog, scroll as send_scroll,
    };
    use textshot_core::hotkey::{Modifiers, VK_ESCAPE};

    #[test]
    fn dimming_percent_round_trips_for_the_default() {
        let default = Config::default().general.dim_alpha;
        assert_eq!(dim_alpha(dim_percent(default)).abs_diff(default), 1);
        assert_eq!(dim_alpha(0), 0);
        assert_eq!(dim_alpha(100), 255);
    }

    #[test]
    fn global_hotkeys_need_a_modifier_unless_they_cannot_type() {
        let cfg = Config::default();
        let action = GlobalAction::OpenFolder;
        assert!(global_problem(&cfg, Hotkey::plain(0x41), action).is_some());
        assert!(global_problem(&cfg, Hotkey::plain(VK_ESCAPE), action).is_some());
        assert!(global_problem(&cfg, Hotkey::plain(0x7B), action).is_none());
        assert!(global_problem(&cfg, Hotkey::new(Modifiers::CTRL, 0x41), action).is_none());
    }

    #[test]
    fn global_hotkeys_must_be_unique() {
        let cfg = Config::default();
        let taken = cfg.hotkeys.global.make_screenshot;
        let problem = global_problem(&cfg, taken, GlobalAction::OpenFolder).unwrap();
        assert!(problem.contains("Make screenshot"), "{problem}");
        assert!(global_problem(&cfg, taken, GlobalAction::MakeScreenshot).is_none());
    }

    #[test]
    fn summary_lists_only_the_set_options() {
        let options = TesseractOptions {
            language: "eng+deu".into(),
            psm: "6".into(),
            ..Default::default()
        };
        assert_eq!(
            tesseract_summary(&options),
            "Languages: eng+deu; Page segmentation: 6"
        );
        assert!(tesseract_summary(&TesseractOptions::default()).starts_with("No default"));
    }

    fn run(cfg: Config, script: impl FnOnce(Dlg) + 'static) -> Option<Config> {
        script_next_dialog(script);
        show(HWND::default(), Path::new("."), cfg)
    }

    fn global_box(action: GlobalAction) -> u16 {
        ID_GLOBAL_BASE + GlobalAction::ALL.iter().position(|a| *a == action).unwrap() as u16
    }

    fn capture_box(action: CaptureAction) -> u16 {
        ID_CAPTURE_BASE
            + CaptureAction::ALL
                .iter()
                .position(|a| *a == action)
                .unwrap() as u16
    }

    #[test]
    fn untouched_settings_are_returned_unchanged() {
        let cfg = Config::default();
        assert_eq!(run(cfg.clone(), |dlg| press(dlg, IDOK)), Some(cfg));
    }

    #[test]
    fn cancelling_discards_all_edits() {
        let result = run(Config::default(), |dlg| {
            dlg.set_checked(ID_REVEAL, true);
            dlg.set_text(ID_SEARCH_URL, "https://example.org/?q={query}");
            press(dlg, IDCANCEL);
        });
        assert_eq!(result, None);
    }

    #[test]
    fn general_and_text_recognition_edits_are_returned() {
        let defaults = Config::default();
        let result = run(defaults.clone(), |dlg| {
            let d = Config::default();
            dlg.set_checked(ID_AUTOSTART, !d.general.autostart);
            dlg.set_checked(ID_PREWARM, !d.general.prewarm);
            dlg.set_checked(ID_REVEAL, !d.save.reveal_in_explorer);
            dlg.set_checked(ID_COPY_TEXT, !d.save.copy_ocr_text);
            dlg.set_checked(ID_ENHANCE, !d.ocr.auto_enhance);
            dlg.set_text(ID_SEARCH_URL, "  https://example.org/?q={query}  ");
            dlg.set_text(ID_TESSERACT_PATH, " C:\\tools\\tesseract.exe ");
            dlg.slider_setup(ID_DIM, 0, 100, 50);
            send_scroll(dlg, ID_DIM);
            dlg.slider_setup(ID_JPEG, 1, 100, 70);
            send_scroll(dlg, ID_JPEG);
            dlg.combo_select(ID_ENGINE, Some(1));
            send_notification(dlg, ID_ENGINE, notify::SELECTION_CHANGED);
            assert!(!is_enabled(dlg, ID_WINDOWS_LANGUAGE));
            assert_eq!(dlg.combo_selected(ID_UPDATE_MODE), Some(0));
            dlg.combo_select(ID_UPDATE_MODE, Some(2));
            assert_eq!(dlg.text(ID_DIM_VALUE), "50 %");
            assert_eq!(dlg.text(ID_JPEG_VALUE), "70");
            press(dlg, IDOK);
        })
        .unwrap();

        assert_eq!(result.general.autostart, !defaults.general.autostart);
        assert_eq!(result.general.prewarm, !defaults.general.prewarm);
        assert_eq!(result.general.dim_alpha, dim_alpha(50));
        assert_eq!(result.save.jpeg_quality, 70);
        assert_eq!(
            result.save.reveal_in_explorer,
            !defaults.save.reveal_in_explorer
        );
        assert_eq!(result.save.copy_ocr_text, !defaults.save.copy_ocr_text);
        assert_eq!(result.search.url_template, "https://example.org/?q={query}");
        assert_eq!(result.ocr.engine, OcrEngineKind::Tesseract);
        assert_eq!(result.ocr.auto_enhance, !defaults.ocr.auto_enhance);
        assert_eq!(result.ocr.tesseract_path, "C:\\tools\\tesseract.exe");
        assert_eq!(result.update.mode, UpdateMode::Off);
        assert_eq!(result.hotkeys, defaults.hotkeys);
    }

    #[test]
    fn a_search_address_without_the_query_placeholder_keeps_the_dialog_open() {
        let result = run(Config::default(), |dlg| {
            dlg.set_text(ID_SEARCH_URL, "https://example.org/");
            send_notification(dlg, IDOK, notify::CLICKED);
            assert!(dlg.text(ID_STATUS).contains("{query}"));
            dlg.set_text(ID_SEARCH_URL, "https://example.org/?q={query}");
            press(dlg, IDOK);
        })
        .unwrap();
        assert_eq!(result.search.url_template, "https://example.org/?q={query}");
    }

    #[test]
    fn a_recorded_hotkey_is_applied_when_it_is_free() {
        let action = GlobalAction::OpenFolder;
        let wanted = Hotkey::new(
            Modifiers::CTRL
                .union(Modifiers::ALT)
                .union(Modifiers::SHIFT),
            0x86,
        );
        let capture_action = CaptureAction::ALL[0];
        let capture_wanted = Hotkey::new(Modifiers::ALT, 0x86);
        let result = run(Config::default(), move |dlg| {
            dlg.set_hotkey(global_box(action), wanted);
            send_notification(dlg, global_box(action), HKN_CHANGED);
            assert_eq!(dlg.text(ID_STATUS), "");
            dlg.set_hotkey(capture_box(capture_action), capture_wanted);
            send_notification(dlg, capture_box(capture_action), HKN_CHANGED);
            assert_eq!(dlg.text(ID_STATUS), "");
            press(dlg, IDOK);
        })
        .unwrap();
        assert_eq!(result.hotkeys.global.get(action), wanted);
        assert_eq!(result.hotkeys.capture.get(capture_action), capture_wanted);
    }

    #[test]
    fn rejected_hotkeys_are_reverted_with_an_explanation() {
        let defaults = Config::default();
        let global = GlobalAction::OpenFolder;
        let (first, second) = (CaptureAction::ALL[0], CaptureAction::ALL[1]);
        let taken = defaults.hotkeys.capture.get(first);
        let result = run(defaults.clone(), move |dlg| {
            let d = Config::default();

            dlg.set_hotkey(global_box(global), Hotkey::plain(0x41));
            send_notification(dlg, global_box(global), HKN_CHANGED);
            assert_eq!(dlg.hotkey(global_box(global)), d.hotkeys.global.get(global));
            assert!(dlg.text(ID_STATUS).contains("alone would block"));

            dlg.set_hotkey(capture_box(second), taken);
            send_notification(dlg, capture_box(second), HKN_CHANGED);
            assert_eq!(
                dlg.hotkey(capture_box(second)),
                d.hotkeys.capture.get(second)
            );
            assert!(dlg.text(ID_STATUS).contains(first.label()));
            press(dlg, IDOK);
        });
        assert_eq!(result, Some(defaults));
    }

    #[test]
    fn restoring_defaults_only_affects_the_current_page() {
        let defaults = Config::default();
        let mut cfg = defaults.clone();
        cfg.save.reveal_in_explorer = !defaults.save.reveal_in_explorer;
        cfg.save.jpeg_quality = 33;
        cfg.search.url_template = "https://example.org/?q={query}".into();
        cfg.hotkeys.global.open_folder = Hotkey::new(Modifiers::CTRL, 0x41);
        cfg.ocr.auto_enhance = !defaults.ocr.auto_enhance;
        cfg.update.mode = UpdateMode::Notify;

        let result = run(cfg.clone(), |dlg| {
            assert_eq!(dlg.combo_selected(ID_UPDATE_MODE), Some(1));
            send_notification(dlg, ID_RESTORE, notify::CLICKED);
            let d = Config::default();
            assert_eq!(dlg.checked(ID_REVEAL), d.save.reveal_in_explorer);
            assert_eq!(dlg.slider_pos(ID_JPEG), i32::from(d.save.jpeg_quality));
            assert_eq!(dlg.text(ID_SEARCH_URL), d.search.url_template);
            assert_eq!(dlg.combo_selected(ID_UPDATE_MODE), Some(0));
            assert!(dlg.text(ID_STATUS).contains("Defaults restored"));
            press(dlg, IDOK);
        })
        .unwrap();

        let mut expected = cfg;
        expected.save = defaults.save;
        expected.search = defaults.search;
        expected.update.mode = defaults.update.mode;
        assert_eq!(result, expected);
    }

    #[test]
    fn the_tesseract_defaults_dialog_updates_the_summary() {
        let result = run(Config::default(), |dlg| {
            script_next_dialog(|nested| {
                nested.set_text(ocr_options::ID_LANGUAGE, "eng+deu");
                press(nested, IDOK);
            });
            send_notification(dlg, ID_TESSERACT_DEFAULTS, notify::CLICKED);
            assert!(dlg
                .text(ID_TESSERACT_SUMMARY)
                .contains("Languages: eng+deu"));
            press(dlg, IDOK);
        })
        .unwrap();
        assert_eq!(result.ocr.tesseract.language, "eng+deu");
    }
}
