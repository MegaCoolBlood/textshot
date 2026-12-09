//! The text recognition dialog: the Tesseract defaults, or the choices for a single run.

use crate::win::form::{self, notify, Dlg, Handler, Template, IDCANCEL, IDOK};
use textshot_core::config::OcrEngineKind;
use textshot_core::tesseract::{NumberedOption, TesseractOptions};
use textshot_ocr::LanguageInfo;
use windows::Win32::Foundation::HWND;

const ID_ENGINE: u16 = 101;
const ID_WINDOWS_LANGUAGE: u16 = 102;
pub(super) const ID_LANGUAGE: u16 = 103;
const ID_LANGUAGE_LIST: u16 = 104;
const ID_PSM: u16 = 105;
const ID_OEM: u16 = 106;
const ID_CONFIG: u16 = 107;
const ID_COMMAND_LINE: u16 = 108;
const ID_HINT: u16 = 109;

/// Controls that only matter when Tesseract does the work.
const TAG_TESSERACT: u8 = 1;

const DEFAULT_ENTRY: &str = "(default)";
const AUTOMATIC_LANGUAGE: &str = "Automatic (languages of your profile)";

/// Used when Tesseract cannot be asked for its own lists.
const FALLBACK_PSM: [(u8, &str); 14] = [
    (0, "Orientation and script detection (OSD) only."),
    (1, "Automatic page segmentation with OSD."),
    (2, "Automatic page segmentation, but no OSD, or OCR."),
    (
        3,
        "Fully automatic page segmentation, but no OSD. (Default)",
    ),
    (4, "Assume a single column of text of variable sizes."),
    (
        5,
        "Assume a single uniform block of vertically aligned text.",
    ),
    (6, "Assume a single uniform block of text."),
    (7, "Treat the image as a single text line."),
    (8, "Treat the image as a single word."),
    (9, "Treat the image as a single word in a circle."),
    (10, "Treat the image as a single character."),
    (
        11,
        "Sparse text. Find as much text as possible in no particular order.",
    ),
    (12, "Sparse text with OSD."),
    (13, "Raw line. Treat the image as a single text line."),
];
const FALLBACK_OEM: [(u8, &str); 4] = [
    (0, "Legacy engine only."),
    (1, "Neural nets LSTM engine only."),
    (2, "Legacy + LSTM engines."),
    (3, "Default, based on what is available."),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The defaults for every Tesseract run (engine and Windows language are not shown).
    Defaults,
    /// The choices for one run.
    PerRun,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub engine: OcrEngineKind,
    /// BCP-47 tag; empty means automatic.
    pub windows_language: String,
    pub tesseract: TesseractOptions,
}

/// What Tesseract and Windows report as available.
#[derive(Default)]
struct Discovery {
    tesseract_found: bool,
    languages: Vec<String>,
    psm: Vec<NumberedOption>,
    oem: Vec<NumberedOption>,
    configs: Vec<String>,
    windows_languages: Vec<LanguageInfo>,
}

fn discover(tesseract_path: &str, with_windows_languages: bool) -> Discovery {
    std::thread::scope(|scope| {
        let languages = scope.spawn(|| textshot_ocr::list_tesseract_languages(tesseract_path));
        let psm = scope.spawn(|| textshot_ocr::list_page_segmentation_modes(tesseract_path));
        let oem = scope.spawn(|| textshot_ocr::list_engine_modes(tesseract_path));
        let windows = with_windows_languages
            .then(|| scope.spawn(|| textshot_ocr::list_windows_languages().unwrap_or_default()));

        let languages = languages.join().ok().and_then(Result::ok);
        let psm = psm.join().ok().and_then(Result::ok).unwrap_or_default();
        let oem = oem.join().ok().and_then(Result::ok).unwrap_or_default();
        Discovery {
            tesseract_found: languages.is_some(),
            languages: languages.unwrap_or_default(),
            psm,
            oem,
            configs: textshot_ocr::list_config_files(tesseract_path),
            windows_languages: windows.and_then(|h| h.join().ok()).unwrap_or_default(),
        }
    })
}

fn fallback(entries: &[(u8, &str)]) -> Vec<NumberedOption> {
    entries
        .iter()
        .map(|(value, description)| NumberedOption {
            value: *value,
            description: (*description).into(),
        })
        .collect()
}

/// Shows the dialog. Returns the new settings, or `None` when cancelled.
pub fn show(owner: HWND, mode: Mode, tesseract_path: &str, initial: Settings) -> Option<Settings> {
    let mut discovery = discover(tesseract_path, mode == Mode::PerRun);
    if discovery.psm.is_empty() {
        discovery.psm = fallback(&FALLBACK_PSM);
    }
    if discovery.oem.is_empty() {
        discovery.oem = fallback(&FALLBACK_OEM);
    }
    let template = template(mode);
    let mut dialog = Dialog {
        mode,
        tesseract_ids: template.ids_with_tag(TAG_TESSERACT),
        discovery,
        initial,
        psm_values: Vec::new(),
        oem_values: Vec::new(),
        result: None,
    };
    if !form::run(owner, &template, &mut dialog) {
        return None;
    }
    dialog.result
}

fn template(mode: Mode) -> Template {
    let per_run = mode == Mode::PerRun;
    let top: i16 = if per_run { 40 } else { 0 };
    let title = if per_run {
        "Recognize text with options"
    } else {
        "Tesseract default options"
    };
    let mut t = Template::new(title, 300, top + 194);
    if per_run {
        t.row_label(0, "Engine", (6, 8, 82, 12));
        t.combo_list(ID_ENGINE, (92, 7, 202, 60));
        t.row_label(0, "Windows language", (6, 24, 82, 12));
        t.combo_list(ID_WINDOWS_LANGUAGE, (92, 23, 202, 120));
    }

    t.set_tag(TAG_TESSERACT);
    t.group("Tesseract", (6, top + 4, 288, 144));
    t.row_label(0, "Languages", (14, top + 17, 76, 12));
    t.edit(ID_LANGUAGE, (94, top + 17, 188, 13));
    t.label(0, "Installed", (14, top + 34, 76, 12));
    t.list(ID_LANGUAGE_LIST, true, (94, top + 34, 188, 42));
    t.row_label(0, "Page segmentation", (14, top + 82, 76, 12));
    t.combo_list(ID_PSM, (94, top + 81, 188, 120));
    t.row_label(0, "Engine mode", (14, top + 98, 76, 12));
    t.combo_list(ID_OEM, (94, top + 97, 188, 120));
    t.row_label(0, "Pre-configuration", (14, top + 114, 76, 12));
    t.combo_edit(ID_CONFIG, (94, top + 113, 188, 120));
    t.row_label(0, "Command line", (14, top + 130, 76, 12));
    t.edit(ID_COMMAND_LINE, (94, top + 130, 188, 13));
    t.set_tag(0);

    t.label(ID_HINT, "", (6, top + 152, 288, 18));
    t.default_button(IDOK, "OK", (188, top + 176, 50, 14));
    t.button(IDCANCEL, "Cancel", (244, top + 176, 50, 14));
    t
}

struct Dialog {
    mode: Mode,
    tesseract_ids: Vec<u16>,
    discovery: Discovery,
    initial: Settings,
    /// The value behind each entry of the page segmentation and engine mode lists.
    psm_values: Vec<String>,
    oem_values: Vec<String>,
    result: Option<Settings>,
}

/// Fills a list of numbered options; the first entry stands for "not set".
fn numbered_entries(dlg: Dlg, id: u16, options: &[NumberedOption], current: &str) -> Vec<String> {
    let mut values = vec![String::new()];
    let mut labels = vec![DEFAULT_ENTRY.to_string()];
    for option in options {
        values.push(option.value.to_string());
        labels.push(option.label());
    }
    let current = current.trim();
    let mut selected = values.iter().position(|v| v == current);
    if selected.is_none() {
        values.push(current.to_string());
        labels.push(current.to_string());
        selected = Some(values.len() - 1);
    }
    dlg.combo_set(id, &labels, selected);
    dlg.combo_drop_width(id, 420);
    values
}

impl Dialog {
    fn per_run(&self) -> bool {
        self.mode == Mode::PerRun
    }

    fn selected_languages(&self, dlg: Dlg) -> String {
        dlg.list_selected_all(ID_LANGUAGE_LIST)
            .into_iter()
            .filter_map(|i| self.discovery.languages.get(i))
            .cloned()
            .collect::<Vec<_>>()
            .join("+")
    }

    /// Selects the installed languages named in the text field.
    fn select_listed_languages(&self, dlg: Dlg) {
        let typed = dlg.text(ID_LANGUAGE);
        let names: Vec<&str> = typed.split('+').map(str::trim).collect();
        for (i, language) in self.discovery.languages.iter().enumerate() {
            dlg.list_set_selected(ID_LANGUAGE_LIST, i, names.contains(&language.as_str()));
        }
    }

    fn update_enabled(&self, dlg: Dlg) {
        if !self.per_run() {
            return;
        }
        let tesseract = dlg.combo_selected(ID_ENGINE) == Some(1);
        dlg.enable(ID_WINDOWS_LANGUAGE, !tesseract);
        for id in &self.tesseract_ids {
            dlg.enable(*id, tesseract);
        }
    }

    fn hint(&self) -> String {
        if !self.discovery.tesseract_found {
            "Tesseract was not found; the lists show the standard values. Set its path under \
             Text recognition in the options."
                .into()
        } else if self.per_run() {
            "Empty fields use the default options from the settings.".into()
        } else {
            "Empty fields use the defaults of Tesseract itself.".into()
        }
    }
}

impl Handler for Dialog {
    fn init(&mut self, dlg: Dlg) {
        let options = self.initial.tesseract.clone();
        if self.per_run() {
            dlg.combo_set(
                ID_ENGINE,
                &["Windows OCR".to_string(), "Tesseract".to_string()],
                Some(usize::from(self.initial.engine == OcrEngineKind::Tesseract)),
            );
            let mut names = vec![AUTOMATIC_LANGUAGE.to_string()];
            names.extend(
                self.discovery
                    .windows_languages
                    .iter()
                    .map(|l| l.display_name.clone()),
            );
            let selected = self
                .discovery
                .windows_languages
                .iter()
                .position(|l| l.tag.eq_ignore_ascii_case(&self.initial.windows_language))
                .map_or(0, |i| i + 1);
            dlg.combo_set(ID_WINDOWS_LANGUAGE, &names, Some(selected));
        }

        dlg.set_text(ID_LANGUAGE, &options.language);
        dlg.list_set(ID_LANGUAGE_LIST, &self.discovery.languages);
        self.select_listed_languages(dlg);
        self.psm_values = numbered_entries(dlg, ID_PSM, &self.discovery.psm, &options.psm);
        self.oem_values = numbered_entries(dlg, ID_OEM, &self.discovery.oem, &options.oem);
        let mut configs = vec![String::new()];
        configs.extend(self.discovery.configs.iter().cloned());
        dlg.combo_set(ID_CONFIG, &configs, None);
        dlg.set_text(ID_CONFIG, &options.config_file);
        dlg.set_text(ID_COMMAND_LINE, &options.command_line);
        dlg.set_text(ID_HINT, &self.hint());
        self.update_enabled(dlg);
    }

    fn command(&mut self, dlg: Dlg, id: u16, code: u16) -> bool {
        match (id, code) {
            (ID_ENGINE, notify::SELECTION_CHANGED) => self.update_enabled(dlg),
            (ID_LANGUAGE_LIST, notify::SELECTION_CHANGED) => {
                dlg.set_text(ID_LANGUAGE, &self.selected_languages(dlg));
            }
            (ID_LANGUAGE, notify::TEXT_CHANGED) => self.select_listed_languages(dlg),
            _ => return false,
        }
        true
    }

    fn accept(&mut self, dlg: Dlg) -> bool {
        let mut settings = self.initial.clone();
        if self.per_run() {
            settings.engine = if dlg.combo_selected(ID_ENGINE) == Some(1) {
                OcrEngineKind::Tesseract
            } else {
                OcrEngineKind::Windows
            };
            settings.windows_language = dlg
                .combo_selected(ID_WINDOWS_LANGUAGE)
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| self.discovery.windows_languages.get(i))
                .map(|l| l.tag.clone())
                .unwrap_or_default();
        }
        let value = |values: &[String], id| {
            dlg.combo_selected(id)
                .and_then(|i| values.get(i))
                .cloned()
                .unwrap_or_default()
        };
        settings.tesseract = TesseractOptions {
            language: dlg.text(ID_LANGUAGE).trim().to_string(),
            psm: value(&self.psm_values, ID_PSM),
            oem: value(&self.oem_values, ID_OEM),
            config_file: dlg.text(ID_CONFIG).trim().to_string(),
            command_line: dlg.text(ID_COMMAND_LINE).trim().to_string(),
        };
        self.result = Some(settings);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::form::testing::{
        is_enabled, notify as send_notification, press, script_next_dialog,
    };

    fn initial(engine: OcrEngineKind) -> Settings {
        Settings {
            engine,
            windows_language: String::new(),
            tesseract: TesseractOptions {
                language: "eng".into(),
                psm: "6".into(),
                oem: "1".into(),
                config_file: "digits".into(),
                command_line: "--dpi 300".into(),
            },
        }
    }

    #[test]
    fn unchanged_settings_are_returned_as_they_were() {
        let before = initial(OcrEngineKind::Tesseract);
        script_next_dialog(|dlg| press(dlg, IDOK));
        let after = show(HWND::default(), Mode::PerRun, "", before.clone());
        assert_eq!(after, Some(before));
    }

    #[test]
    fn cancelling_returns_nothing() {
        script_next_dialog(|dlg| {
            dlg.set_text(ID_LANGUAGE, "deu");
            press(dlg, IDCANCEL);
        });
        let result = show(
            HWND::default(),
            Mode::Defaults,
            "",
            initial(OcrEngineKind::Windows),
        );
        assert_eq!(result, None);
    }

    #[test]
    fn edited_defaults_keep_engine_and_language_of_the_caller() {
        script_next_dialog(|dlg| {
            dlg.set_text(ID_LANGUAGE, " eng+deu ");
            send_notification(dlg, ID_LANGUAGE, notify::TEXT_CHANGED);
            // The first numbered entry follows "(default)" in both lists.
            dlg.combo_select(ID_PSM, Some(1));
            dlg.combo_select(ID_OEM, Some(0));
            dlg.set_text(ID_CONFIG, "");
            dlg.set_text(ID_COMMAND_LINE, "-c preserve_interword_spaces=1");
            press(dlg, IDOK);
        });
        let before = initial(OcrEngineKind::Tesseract);
        let after = show(HWND::default(), Mode::Defaults, "", before.clone()).unwrap();
        assert_eq!(after.engine, before.engine);
        assert_eq!(after.tesseract.language, "eng+deu");
        assert_eq!(after.tesseract.psm, "0");
        assert_eq!(after.tesseract.oem, "");
        assert_eq!(after.tesseract.config_file, "");
        assert_eq!(
            after.tesseract.command_line,
            "-c preserve_interword_spaces=1"
        );
    }

    #[test]
    fn a_value_the_lists_do_not_know_is_kept() {
        let mut before = initial(OcrEngineKind::Tesseract);
        before.tesseract.psm = "42".into();
        script_next_dialog(|dlg| press(dlg, IDOK));
        let after = show(HWND::default(), Mode::Defaults, "", before.clone());
        assert_eq!(after, Some(before));
    }

    #[test]
    fn the_engine_decides_which_controls_are_usable() {
        script_next_dialog(|dlg| {
            assert!(!is_enabled(dlg, ID_LANGUAGE));
            assert!(is_enabled(dlg, ID_WINDOWS_LANGUAGE));

            dlg.combo_select(ID_ENGINE, Some(1));
            send_notification(dlg, ID_ENGINE, notify::SELECTION_CHANGED);
            assert!(is_enabled(dlg, ID_LANGUAGE));
            assert!(is_enabled(dlg, ID_COMMAND_LINE));
            assert!(!is_enabled(dlg, ID_WINDOWS_LANGUAGE));
            press(dlg, IDOK);
        });
        let result = show(
            HWND::default(),
            Mode::PerRun,
            "",
            initial(OcrEngineKind::Windows),
        )
        .unwrap();
        assert_eq!(result.engine, OcrEngineKind::Tesseract);
        assert_eq!(result.windows_language, "");
    }
}
