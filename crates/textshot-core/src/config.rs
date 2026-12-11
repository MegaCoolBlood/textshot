//! Application settings (TOML) and import of the legacy AutoIt `settings.ini`.

use crate::annotation::FontSpec;
use crate::color::Rgba;
use crate::hotkey::{self, Hotkey, Modifiers};
use crate::naming::ImageFormat;
use crate::search::DEFAULT_SEARCH_TEMPLATE;
use crate::tesseract::TesseractOptions;
use crate::update::{Version, DEFAULT_MANIFEST_URL};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_TESSERACT_PATH: &str = r"C:\Program Files\Tesseract-OCR\tesseract.exe";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid configuration: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("cannot serialize configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub pen: Pen,
    pub font: FontConfig,
    pub hotkeys: Hotkeys,
    pub ocr: OcrConfig,
    pub save: SaveConfig,
    pub search: SearchConfig,
    pub update: UpdateConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// Start with Windows (per-user `Run` key).
    pub autostart: bool,
    /// Create the GPU resources at startup so the first capture is instant.
    pub prewarm: bool,
    /// Opacity of the dimming layer over the frozen screen, 0..=255.
    pub dim_alpha: u8,
    pub last_save_folder: String,
    pub last_extension: String,
    /// The list of drawings was open when the last capture ended; it opens again with the next one.
    pub layers_open: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            autostart: false,
            prewarm: true,
            dim_alpha: 100,
            last_save_folder: String::new(),
            last_extension: ".jpg".into(),
            layers_open: false,
        }
    }
}

impl General {
    pub fn last_format(&self) -> ImageFormat {
        ImageFormat::from_extension(&self.last_extension).unwrap_or(ImageFormat::Jpeg)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pen {
    pub color: Rgba,
    pub width: f32,
    pub blur_radius: f32,
    pub pixelate_block: f32,
}

impl Default for Pen {
    fn default() -> Self {
        Self {
            color: Rgba::RED,
            width: 2.0,
            blur_radius: 10.0,
            pixelate_block: 10.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontConfig {
    pub name: String,
    /// Em size in pixels.
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub color: Rgba,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            name: "Arial".into(),
            size: 18.0,
            weight: 400,
            italic: false,
            underline: false,
            strikeout: false,
            color: Rgba::RED,
        }
    }
}

impl FontConfig {
    /// The configuration for a font that is already drawn, with the text color `color`.
    pub fn from_spec(spec: &FontSpec, color: Rgba) -> Self {
        Self {
            name: spec.family.clone(),
            size: spec.size,
            weight: spec.weight,
            italic: spec.italic,
            underline: spec.underline,
            strikeout: spec.strikeout,
            color,
        }
    }
}

impl From<&FontConfig> for FontSpec {
    fn from(font: &FontConfig) -> Self {
        Self {
            family: font.name.clone(),
            size: font.size,
            weight: font.weight,
            italic: font.italic,
            underline: font.underline,
            strikeout: font.strikeout,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlobalAction {
    MakeScreenshot,
    FullScreenshot,
    WindowScreenshot,
    LastScreenshot,
    OpenFolder,
}

impl GlobalAction {
    pub const ALL: [GlobalAction; 5] = [
        GlobalAction::MakeScreenshot,
        GlobalAction::FullScreenshot,
        GlobalAction::WindowScreenshot,
        GlobalAction::LastScreenshot,
        GlobalAction::OpenFolder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GlobalAction::MakeScreenshot => "Make screenshot",
            GlobalAction::FullScreenshot => "Full screen to clipboard",
            GlobalAction::WindowScreenshot => "Active window to clipboard",
            GlobalAction::LastScreenshot => "Show last screenshot",
            GlobalAction::OpenFolder => "Open screenshot folder",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalHotkeys {
    pub make_screenshot: Hotkey,
    pub full_screenshot: Hotkey,
    pub window_screenshot: Hotkey,
    pub last_screenshot: Hotkey,
    pub open_folder: Hotkey,
}

impl Default for GlobalHotkeys {
    fn default() -> Self {
        use hotkey::VK_SNAPSHOT as PRTSC;
        Self {
            make_screenshot: Hotkey::plain(PRTSC),
            full_screenshot: Hotkey::ctrl(PRTSC),
            window_screenshot: Hotkey::new(Modifiers::SHIFT, PRTSC),
            last_screenshot: Hotkey::new(Modifiers::CTRL.union(Modifiers::SHIFT), PRTSC),
            open_folder: Hotkey::new(Modifiers::CTRL.union(Modifiers::ALT), PRTSC),
        }
    }
}

impl GlobalHotkeys {
    pub fn get(&self, a: GlobalAction) -> Hotkey {
        match a {
            GlobalAction::MakeScreenshot => self.make_screenshot,
            GlobalAction::FullScreenshot => self.full_screenshot,
            GlobalAction::WindowScreenshot => self.window_screenshot,
            GlobalAction::LastScreenshot => self.last_screenshot,
            GlobalAction::OpenFolder => self.open_folder,
        }
    }

    pub fn set(&mut self, a: GlobalAction, hk: Hotkey) {
        match a {
            GlobalAction::MakeScreenshot => self.make_screenshot = hk,
            GlobalAction::FullScreenshot => self.full_screenshot = hk,
            GlobalAction::WindowScreenshot => self.window_screenshot = hk,
            GlobalAction::LastScreenshot => self.last_screenshot = hk,
            GlobalAction::OpenFolder => self.open_folder = hk,
        }
    }

    /// Another action that already uses `hk`.
    pub fn conflict(&self, hk: Hotkey, except: GlobalAction) -> Option<GlobalAction> {
        GlobalAction::ALL
            .into_iter()
            .find(|a| *a != except && self.get(*a) == hk)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureAction {
    Cancel,
    ChangeTool,
    Undo,
    Redo,
    TextToClipboard,
    TextWithOptions,
    ScreenshotToClipboard,
    SaveScreenshot,
    OpenScreenshot,
    SearchText,
    SearchImage,
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    DeleteAnnotation,
    DuplicateAnnotation,
    EditText,
    ToggleLayers,
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
}

impl CaptureAction {
    pub const ALL: [CaptureAction; 23] = [
        CaptureAction::Cancel,
        CaptureAction::ChangeTool,
        CaptureAction::Undo,
        CaptureAction::Redo,
        CaptureAction::TextToClipboard,
        CaptureAction::TextWithOptions,
        CaptureAction::ScreenshotToClipboard,
        CaptureAction::SaveScreenshot,
        CaptureAction::OpenScreenshot,
        CaptureAction::SearchText,
        CaptureAction::SearchImage,
        CaptureAction::MoveUp,
        CaptureAction::MoveDown,
        CaptureAction::MoveLeft,
        CaptureAction::MoveRight,
        CaptureAction::DeleteAnnotation,
        CaptureAction::DuplicateAnnotation,
        CaptureAction::EditText,
        CaptureAction::ToggleLayers,
        CaptureAction::BringToFront,
        CaptureAction::BringForward,
        CaptureAction::SendBackward,
        CaptureAction::SendToBack,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CaptureAction::Cancel => "Cancel",
            CaptureAction::ChangeTool => "Next tool",
            CaptureAction::Undo => "Undo",
            CaptureAction::Redo => "Redo",
            CaptureAction::TextToClipboard => "Copy recognized text",
            CaptureAction::TextWithOptions => "Recognize text with options",
            CaptureAction::ScreenshotToClipboard => "Copy screenshot",
            CaptureAction::SaveScreenshot => "Save screenshot",
            CaptureAction::OpenScreenshot => "Open screenshot",
            CaptureAction::SearchText => "Search text on the web",
            CaptureAction::SearchImage => "Search image with Google Lens",
            CaptureAction::MoveUp => "Move selection up",
            CaptureAction::MoveDown => "Move selection down",
            CaptureAction::MoveLeft => "Move selection left",
            CaptureAction::MoveRight => "Move selection right",
            CaptureAction::DeleteAnnotation => "Delete selected drawing",
            CaptureAction::DuplicateAnnotation => "Duplicate selected drawing",
            CaptureAction::EditText => "Edit selected text",
            CaptureAction::ToggleLayers => "Show or hide the list of drawings",
            CaptureAction::BringToFront => "Bring selected drawing to front",
            CaptureAction::BringForward => "Bring selected drawing forward",
            CaptureAction::SendBackward => "Send selected drawing backward",
            CaptureAction::SendToBack => "Send selected drawing to back",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureHotkeys {
    pub cancel: Hotkey,
    pub change_tool: Hotkey,
    pub undo: Hotkey,
    pub redo: Hotkey,
    pub text_to_clipboard: Hotkey,
    pub text_with_options: Hotkey,
    pub screenshot_to_clipboard: Hotkey,
    pub save_screenshot: Hotkey,
    pub open_screenshot: Hotkey,
    pub search_text: Hotkey,
    pub search_image: Hotkey,
    pub move_up: Hotkey,
    pub move_down: Hotkey,
    pub move_left: Hotkey,
    pub move_right: Hotkey,
    pub delete_annotation: Hotkey,
    pub duplicate_annotation: Hotkey,
    pub edit_text: Hotkey,
    pub toggle_layers: Hotkey,
    pub bring_to_front: Hotkey,
    pub bring_forward: Hotkey,
    pub send_backward: Hotkey,
    pub send_to_back: Hotkey,
}

impl Default for CaptureHotkeys {
    fn default() -> Self {
        Self {
            cancel: Hotkey::plain(hotkey::VK_ESCAPE),
            change_tool: Hotkey::plain(hotkey::VK_TAB),
            undo: Hotkey::ctrl(b'Z'.into()),
            redo: Hotkey::ctrl(b'Y'.into()),
            text_to_clipboard: Hotkey::ctrl(b'X'.into()),
            text_with_options: Hotkey::ctrl(b'T'.into()),
            screenshot_to_clipboard: Hotkey::ctrl(b'C'.into()),
            save_screenshot: Hotkey::ctrl(b'S'.into()),
            open_screenshot: Hotkey::ctrl(b'O'.into()),
            search_text: Hotkey::ctrl(b'F'.into()),
            search_image: Hotkey::ctrl(b'G'.into()),
            move_up: Hotkey::plain(hotkey::VK_UP),
            move_down: Hotkey::plain(hotkey::VK_DOWN),
            move_left: Hotkey::plain(hotkey::VK_LEFT),
            move_right: Hotkey::plain(hotkey::VK_RIGHT),
            delete_annotation: Hotkey::plain(hotkey::VK_DELETE),
            duplicate_annotation: Hotkey::ctrl(b'D'.into()),
            edit_text: Hotkey::plain(hotkey::VK_RETURN),
            toggle_layers: Hotkey::plain(b'L'.into()),
            bring_to_front: Hotkey::plain(hotkey::VK_HOME),
            bring_forward: Hotkey::plain(hotkey::VK_PRIOR),
            send_backward: Hotkey::plain(hotkey::VK_NEXT),
            send_to_back: Hotkey::plain(hotkey::VK_END),
        }
    }
}

impl CaptureHotkeys {
    pub fn get(&self, a: CaptureAction) -> Hotkey {
        match a {
            CaptureAction::Cancel => self.cancel,
            CaptureAction::ChangeTool => self.change_tool,
            CaptureAction::Undo => self.undo,
            CaptureAction::Redo => self.redo,
            CaptureAction::TextToClipboard => self.text_to_clipboard,
            CaptureAction::TextWithOptions => self.text_with_options,
            CaptureAction::ScreenshotToClipboard => self.screenshot_to_clipboard,
            CaptureAction::SaveScreenshot => self.save_screenshot,
            CaptureAction::OpenScreenshot => self.open_screenshot,
            CaptureAction::SearchText => self.search_text,
            CaptureAction::SearchImage => self.search_image,
            CaptureAction::MoveUp => self.move_up,
            CaptureAction::MoveDown => self.move_down,
            CaptureAction::MoveLeft => self.move_left,
            CaptureAction::MoveRight => self.move_right,
            CaptureAction::DeleteAnnotation => self.delete_annotation,
            CaptureAction::DuplicateAnnotation => self.duplicate_annotation,
            CaptureAction::EditText => self.edit_text,
            CaptureAction::ToggleLayers => self.toggle_layers,
            CaptureAction::BringToFront => self.bring_to_front,
            CaptureAction::BringForward => self.bring_forward,
            CaptureAction::SendBackward => self.send_backward,
            CaptureAction::SendToBack => self.send_to_back,
        }
    }

    pub fn set(&mut self, a: CaptureAction, hk: Hotkey) {
        match a {
            CaptureAction::Cancel => self.cancel = hk,
            CaptureAction::ChangeTool => self.change_tool = hk,
            CaptureAction::Undo => self.undo = hk,
            CaptureAction::Redo => self.redo = hk,
            CaptureAction::TextToClipboard => self.text_to_clipboard = hk,
            CaptureAction::TextWithOptions => self.text_with_options = hk,
            CaptureAction::ScreenshotToClipboard => self.screenshot_to_clipboard = hk,
            CaptureAction::SaveScreenshot => self.save_screenshot = hk,
            CaptureAction::OpenScreenshot => self.open_screenshot = hk,
            CaptureAction::SearchText => self.search_text = hk,
            CaptureAction::SearchImage => self.search_image = hk,
            CaptureAction::MoveUp => self.move_up = hk,
            CaptureAction::MoveDown => self.move_down = hk,
            CaptureAction::MoveLeft => self.move_left = hk,
            CaptureAction::MoveRight => self.move_right = hk,
            CaptureAction::DeleteAnnotation => self.delete_annotation = hk,
            CaptureAction::DuplicateAnnotation => self.duplicate_annotation = hk,
            CaptureAction::EditText => self.edit_text = hk,
            CaptureAction::ToggleLayers => self.toggle_layers = hk,
            CaptureAction::BringToFront => self.bring_to_front = hk,
            CaptureAction::BringForward => self.bring_forward = hk,
            CaptureAction::SendBackward => self.send_backward = hk,
            CaptureAction::SendToBack => self.send_to_back = hk,
        }
    }

    /// The action bound to the pressed key combination.
    pub fn action_for(&self, vk: u16, mods: Modifiers) -> Option<CaptureAction> {
        CaptureAction::ALL
            .into_iter()
            .find(|a| self.get(*a).matches(vk, mods))
    }

    /// Another action that already uses `hk`.
    pub fn conflict(&self, hk: Hotkey, except: CaptureAction) -> Option<CaptureAction> {
        CaptureAction::ALL
            .into_iter()
            .find(|a| *a != except && self.get(*a) == hk)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub global: GlobalHotkeys,
    pub capture: CaptureHotkeys,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OcrEngineKind {
    /// Windows.Media.Ocr: no installation, fast, language packs of the user profile.
    #[default]
    Windows,
    Tesseract,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrConfig {
    pub engine: OcrEngineKind,
    /// BCP-47 tag such as `de-DE`; empty uses the user-profile languages.
    pub windows_language: String,
    /// Upscale small crops and invert light-on-dark text before recognition.
    pub auto_enhance: bool,
    pub tesseract_path: String,
    /// Options used for every Tesseract run.
    pub tesseract: TesseractOptions,
    /// Options last used in "Recognize text with options"; empty fields fall back to `tesseract`.
    pub tesseract_preset: TesseractOptions,
    /// Engine last chosen in "Recognize text with options"; `None` keeps `engine`.
    pub preset_engine: Option<OcrEngineKind>,
    /// Windows OCR language last chosen in "Recognize text with options"; `None` keeps
    /// `windows_language`.
    pub preset_windows_language: Option<String>,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            engine: OcrEngineKind::Windows,
            windows_language: String::new(),
            auto_enhance: true,
            tesseract_path: DEFAULT_TESSERACT_PATH.into(),
            tesseract: TesseractOptions::default(),
            tesseract_preset: TesseractOptions::default(),
            preset_engine: None,
            preset_windows_language: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveConfig {
    /// Also put the recognized text on the clipboard when saving (a quirk of the original).
    pub copy_ocr_text: bool,
    pub reveal_in_explorer: bool,
    pub jpeg_quality: u8,
}

impl Default for SaveConfig {
    fn default() -> Self {
        Self {
            copy_ocr_text: false,
            reveal_in_explorer: true,
            jpeg_quality: 92,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchConfig {
    /// URL with a `{query}` placeholder.
    pub url_template: String,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            url_template: DEFAULT_SEARCH_TEMPLATE.into(),
        }
    }
}

/// How TextShot handles new releases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    /// Download a new release in the background and restart into it when TextShot is idle.
    #[default]
    Auto,
    /// Only offer the new release in the tray menu.
    Notify,
    /// Never contact the update server on its own; the tray menu can still check.
    Off,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub mode: UpdateMode,
    /// Address of the `update.toml` manifest; empty uses the GitHub releases of TextShot.
    pub url: String,
    /// Version whose installation last restarted TextShot; keeps a broken release from being
    /// installed over and over. Managed by the program.
    pub attempted_version: String,
}

impl UpdateConfig {
    pub fn manifest_url(&self) -> &str {
        match self.url.trim() {
            "" => DEFAULT_MANIFEST_URL,
            url => url,
        }
    }

    pub fn attempted(&self) -> Option<Version> {
        self.attempted_version.parse().ok()
    }
}

impl Config {
    pub fn to_toml(&self) -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn from_toml(s: &str) -> Result<Config, ConfigError> {
        Ok(toml::from_str(s)?)
    }

    /// Loads settings, falling back to the defaults (and returning the error) for a broken file.
    pub fn from_toml_or_default(s: &str) -> (Config, Option<ConfigError>) {
        match Config::from_toml(s) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e)),
        }
    }

    /// Clamps values to the ranges the UI and the renderer support.
    pub fn sanitize(&mut self) {
        self.pen.width = self.pen.width.clamp(1.0, 100.0);
        self.pen.blur_radius = self.pen.blur_radius.clamp(1.0, 100.0);
        self.pen.pixelate_block = self.pen.pixelate_block.clamp(2.0, 100.0);
        self.font.size = self.font.size.clamp(4.0, 400.0);
        self.font.weight = self.font.weight.clamp(100, 900);
        self.save.jpeg_quality = self.save.jpeg_quality.clamp(1, 100);
    }

    /// Settings translated from the legacy AutoIt `settings.ini`; unknown or invalid values keep
    /// their defaults.
    pub fn from_legacy_ini(text: &str) -> Config {
        let ini = Ini::parse(text);
        let mut c = Config::default();

        let get = |s: &str, k: &str| ini.get(s, k).filter(|v| !v.is_empty());
        let num = |s: &str, k: &str| get(s, k).and_then(|v| v.parse::<f32>().ok());
        let color = |s: &str, k: &str| get(s, k).and_then(Rgba::parse);

        if let Some(v) = color("Pen", "Color") {
            c.pen.color = v;
        }
        if let Some(v) = num("Pen", "Width") {
            c.pen.width = v;
        }
        if let Some(v) = num("Pen", "BlurRadius") {
            c.pen.blur_radius = v;
        }

        if let Some(v) = get("Font", "Name") {
            c.font.name = v.to_string();
        }
        if let Some(v) = num("Font", "Size") {
            c.font.size = v;
        }
        if let Some(v) = num("Font", "Weight").filter(|w| *w >= 100.0) {
            c.font.weight = v as u16;
        }
        if let Some(v) = color("Font", "Color") {
            c.font.color = v;
        }
        if let Some(attr) = get("Font", "Attributes").and_then(|v| v.parse::<u32>().ok()) {
            c.font.italic = attr & 2 != 0;
            c.font.underline = attr & 4 != 0;
            c.font.strikeout = attr & 8 != 0;
        }

        let hk = |s: &str, k: &str, target: &mut Hotkey| {
            if let Some(v) = get(s, k).and_then(|v| v.parse::<Hotkey>().ok()) {
                *target = v;
            }
        };
        let g = &mut c.hotkeys.global;
        hk("GlobalHotKey", "MakeScreenshot", &mut g.make_screenshot);
        hk("GlobalHotKey", "FullScreenshot", &mut g.full_screenshot);
        hk("GlobalHotKey", "WinScreenshot", &mut g.window_screenshot);
        hk("GlobalHotKey", "LastScreenshot", &mut g.last_screenshot);
        hk("GlobalHotKey", "OpenFolder", &mut g.open_folder);
        let k = &mut c.hotkeys.capture;
        hk("CaptureHotKey", "Cancel", &mut k.cancel);
        hk("CaptureHotKey", "ChangeTool", &mut k.change_tool);
        hk("CaptureHotKey", "Undo", &mut k.undo);
        hk("CaptureHotKey", "TextToClipboard", &mut k.text_to_clipboard);
        hk("CaptureHotKey", "TextWithOptions", &mut k.text_with_options);
        hk(
            "CaptureHotKey",
            "ScreenshotToClipboard",
            &mut k.screenshot_to_clipboard,
        );
        hk("CaptureHotKey", "SaveScreenshot", &mut k.save_screenshot);
        hk("CaptureHotKey", "OpenScreenshot", &mut k.open_screenshot);
        hk("CaptureHotKey", "SearchText", &mut k.search_text);
        hk("CaptureHotKey", "SearchImg", &mut k.search_image);
        hk("CaptureHotKey", "MoveUp", &mut k.move_up);
        hk("CaptureHotKey", "MoveDown", &mut k.move_down);
        hk("CaptureHotKey", "MoveLeft", &mut k.move_left);
        hk("CaptureHotKey", "MoveRight", &mut k.move_right);

        let tess = |section: &str| TesseractOptions {
            language: ini.get(section, "Language").unwrap_or_default().to_string(),
            psm: ini.get(section, "PSM").unwrap_or_default().to_string(),
            oem: ini.get(section, "OSD").unwrap_or_default().to_string(),
            config_file: ini
                .get(section, "ConfigFile")
                .unwrap_or_default()
                .to_string(),
            command_line: ini
                .get(section, "Commandline")
                .unwrap_or_default()
                .to_string(),
        };
        c.ocr.tesseract = tess("Tesseract");
        c.ocr.tesseract_preset = tess("TesseractPreset");
        if let Some(v) = get("Tesseract", "path") {
            c.ocr.tesseract_path = v.to_string();
        }

        if let Some(v) = get("General", "LastSaveFolder") {
            c.general.last_save_folder = v.to_string();
        }
        if let Some(v) =
            get("General", "LastExtension").filter(|v| ImageFormat::from_extension(v).is_some())
        {
            c.general.last_extension = v.to_string();
        }

        c.sanitize();
        c
    }
}

/// Directory holding `config.toml`: next to the executable in portable mode, else
/// `%APPDATA%\TextShot`.
pub fn config_dir(portable: bool, exe_dir: &Path, appdata: Option<&Path>) -> PathBuf {
    match (portable, appdata) {
        (false, Some(a)) => a.join("TextShot"),
        _ => exe_dir.to_path_buf(),
    }
}

/// Decodes the bytes of an INI file written by AutoIt: UTF-16 LE with BOM, UTF-8 or ANSI.
pub fn decode_ini_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

/// Minimal INI reader: `[section]`, `key=value`, `;` comments; names are case-insensitive.
#[derive(Debug, Default)]
struct Ini {
    entries: Vec<(String, String, String)>,
}

impl Ini {
    fn parse(text: &str) -> Ini {
        let mut ini = Ini::default();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_lowercase();
            } else if let Some((k, v)) = line.split_once('=') {
                ini.entries.push((
                    section.clone(),
                    k.trim().to_ascii_lowercase(),
                    v.trim().to_string(),
                ));
            }
        }
        ini
    }

    /// The last value wins, like in the Windows profile API.
    fn get(&self, section: &str, key: &str) -> Option<&str> {
        let (section, key) = (section.to_ascii_lowercase(), key.to_ascii_lowercase());
        self.entries
            .iter()
            .rev()
            .find(|(s, k, _)| *s == section && *k == key)
            .map(|(_, _, v)| v.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = "[Pen]\nColor=0xFF00FF00\nBlurRadius=20\n[Font]\nAttributes=6\nName=Consolas\nSize=18\nWeight=0\nColor=0x0000FF\n\
[CaptureHotKey]\nSearchText=^k\nUndo=^z\n[GlobalHotKey]\nMakeScreenshot={PrintScreen}\nOpenFolder=^!{PrintScreen}\n\
[Tesseract]\nLanguage=  \nPSM=\nOSD=1\npath=D:\\Tess\\tesseract.exe\n[TesseractPreset]\nConfigFile=digits\n\
[General]\nLastSaveFolder=C:\\Users\\me\\Downloads\nLastExtension=.png\n";

    #[test]
    fn default_config_round_trips_through_toml() {
        let c = Config::default();
        let text = c.to_toml().unwrap();
        assert_eq!(Config::from_toml(&text).unwrap(), c);
        assert!(text.contains("make_screenshot = \"PrintScreen\""));
    }

    #[test]
    fn partial_toml_keeps_defaults() {
        let c = Config::from_toml("[pen]\nwidth = 5.0\n\n[hotkeys.capture]\nundo = \"Ctrl+Q\"\n")
            .unwrap();
        assert_eq!(c.pen.width, 5.0);
        assert_eq!(c.pen.blur_radius, 10.0);
        assert_eq!(c.hotkeys.capture.undo, "Ctrl+Q".parse().unwrap());
        assert_eq!(
            c.hotkeys.capture.redo,
            Config::default().hotkeys.capture.redo
        );
    }

    #[test]
    fn the_list_of_drawings_is_closed_by_default_and_remembered_in_the_file() {
        assert!(!Config::default().general.layers_open);
        let old = Config::from_toml("[general]\nprewarm = false\n").unwrap();
        assert!(
            !old.general.layers_open,
            "files from older versions stay valid"
        );

        let mut c = Config::default();
        c.general.layers_open = true;
        let text = c.to_toml().unwrap();
        assert!(text.contains("layers_open = true"));
        assert!(Config::from_toml(&text).unwrap().general.layers_open);
    }

    #[test]
    fn updates_install_automatically_from_github_unless_configured() {
        let c = Config::from_toml("[general]\nprewarm = false\n").unwrap();
        assert_eq!(c.update.mode, UpdateMode::Auto);
        assert_eq!(c.update.manifest_url(), DEFAULT_MANIFEST_URL);
        assert_eq!(c.update.attempted(), None);

        let c = Config::from_toml(
            "[update]\nmode = \"notify\"\nurl = \" http://127.0.0.1:9/u.toml \"\nattempted_version = \"1.2.3\"\n",
        )
        .unwrap();
        assert_eq!(c.update.mode, UpdateMode::Notify);
        assert_eq!(c.update.manifest_url(), "http://127.0.0.1:9/u.toml");
        assert_eq!(c.update.attempted(), Some("1.2.3".parse().unwrap()));
        assert!(Config::from_toml("[update]\nmode = \"sometimes\"\n").is_err());

        let mut off = Config::default();
        off.update.mode = UpdateMode::Off;
        assert!(off.to_toml().unwrap().contains("mode = \"off\""));
    }

    #[test]
    fn broken_toml_falls_back_to_defaults_with_error() {
        let (c, err) = Config::from_toml_or_default("pen = [");
        assert_eq!(c, Config::default());
        assert!(err.is_some());
        let (_, err) =
            Config::from_toml_or_default("[hotkeys.global]\nopen_folder = \"Bogus+Nope\"");
        assert!(err.is_some());
    }

    #[test]
    fn legacy_ini_import() {
        let c = Config::from_legacy_ini(LEGACY);
        assert_eq!(c.pen.color, Rgba::new(0, 255, 0, 255));
        assert_eq!(c.pen.blur_radius, 20.0);
        assert_eq!(c.pen.width, 2.0);
        assert_eq!(c.font.name, "Consolas");
        assert_eq!(c.font.size, 18.0);
        assert_eq!(c.font.weight, 400, "weight 0 means regular");
        assert_eq!(c.font.color, Rgba::new(0, 0, 255, 255));
        assert!(c.font.italic && c.font.underline && !c.font.strikeout);
        assert_eq!(c.hotkeys.capture.search_text, "Ctrl+K".parse().unwrap());
        assert_eq!(
            c.hotkeys.global.open_folder,
            "Ctrl+Alt+PrintScreen".parse().unwrap()
        );
        assert_eq!(c.ocr.tesseract.language, "");
        assert_eq!(c.ocr.tesseract.oem, "1");
        assert_eq!(c.ocr.tesseract_preset.config_file, "digits");
        assert_eq!(c.ocr.tesseract_path, r"D:\Tess\tesseract.exe");
        assert_eq!(c.general.last_save_folder, r"C:\Users\me\Downloads");
        assert_eq!(c.general.last_format(), ImageFormat::Png);
        assert_eq!(c.ocr.engine, OcrEngineKind::Windows);
        assert!(!c.save.copy_ocr_text);
    }

    #[test]
    fn legacy_ini_ignores_garbage() {
        let c = Config::from_legacy_ini("[Pen]\nColor=banana\nWidth=-5\n[CaptureHotKey]\nUndo={Nope}\n[General]\nLastExtension=.xyz\n");
        let d = Config::default();
        assert_eq!(c.pen.color, d.pen.color);
        assert_eq!(c.pen.width, 1.0, "clamped");
        assert_eq!(c.hotkeys.capture.undo, d.hotkeys.capture.undo);
        assert_eq!(c.general.last_extension, ".jpg");
    }

    #[test]
    fn ini_lookup_is_case_insensitive_and_last_wins() {
        let ini = Ini::parse("; c\n[Pen]\nwidth=3\nWIDTH=4\n");
        assert_eq!(ini.get("pen", "Width"), Some("4"));
        assert_eq!(ini.get("pen", "nope"), None);
    }

    #[test]
    fn decodes_ini_encodings() {
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("[a]\nb=ü".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode_ini_bytes(&utf16), "[a]\nb=ü");
        assert_eq!(decode_ini_bytes(b"\xEF\xBB\xBF[a]"), "[a]");
        assert_eq!(decode_ini_bytes(b"b=\xFC"), "b=ü");
    }

    #[test]
    fn config_dir_modes() {
        let exe = Path::new(r"C:\Apps\TextShot");
        let appdata = Path::new(r"C:\Users\me\AppData\Roaming");
        assert_eq!(
            config_dir(false, exe, Some(appdata)),
            appdata.join("TextShot")
        );
        assert_eq!(config_dir(true, exe, Some(appdata)), exe);
        assert_eq!(config_dir(false, exe, None), exe);
    }

    #[test]
    fn capture_hotkey_lookup_and_conflicts() {
        let k = CaptureHotkeys::default();
        assert_eq!(
            k.action_for(0x53, Modifiers::CTRL),
            Some(CaptureAction::SaveScreenshot)
        );
        assert_eq!(k.action_for(0x53, Modifiers::NONE), None);
        assert_eq!(
            k.conflict(Hotkey::ctrl(0x53), CaptureAction::Undo),
            Some(CaptureAction::SaveScreenshot)
        );
        assert_eq!(
            k.conflict(Hotkey::ctrl(0x53), CaptureAction::SaveScreenshot),
            None
        );
        let mut k = k;
        k.set(CaptureAction::Undo, Hotkey::ctrl(0x51));
        assert_eq!(k.get(CaptureAction::Undo), Hotkey::ctrl(0x51));
    }

    #[test]
    fn drawings_are_edited_with_delete_ctrl_d_and_enter_by_default() {
        let k = CaptureHotkeys::default();
        assert_eq!(
            k.action_for(hotkey::VK_DELETE, Modifiers::NONE),
            Some(CaptureAction::DeleteAnnotation)
        );
        assert_eq!(
            k.action_for(0x44, Modifiers::CTRL),
            Some(CaptureAction::DuplicateAnnotation)
        );
        assert_eq!(
            k.action_for(hotkey::VK_RETURN, Modifiers::NONE),
            Some(CaptureAction::EditText)
        );
        let mut k = k;
        k.set(CaptureAction::DeleteAnnotation, Hotkey::plain(0x71));
        assert_eq!(k.action_for(hotkey::VK_DELETE, Modifiers::NONE), None);
        assert_eq!(
            k.action_for(0x71, Modifiers::NONE),
            Some(CaptureAction::DeleteAnnotation)
        );
    }

    #[test]
    fn the_list_of_drawings_is_toggled_with_l_by_default() {
        let k = CaptureHotkeys::default();
        assert_eq!(
            k.action_for(0x4C, Modifiers::NONE),
            Some(CaptureAction::ToggleLayers)
        );
        assert_eq!(k.action_for(0x4C, Modifiers::CTRL), None);
    }

    #[test]
    fn the_stacking_order_is_changed_with_home_page_up_page_down_and_end_by_default() {
        let k = CaptureHotkeys::default();
        for (vk, action) in [
            (hotkey::VK_HOME, CaptureAction::BringToFront),
            (hotkey::VK_PRIOR, CaptureAction::BringForward),
            (hotkey::VK_NEXT, CaptureAction::SendBackward),
            (hotkey::VK_END, CaptureAction::SendToBack),
        ] {
            assert_eq!(k.action_for(vk, Modifiers::NONE), Some(action));
            assert_eq!(k.get(action), Hotkey::plain(vk));
            assert_eq!(k.action_for(vk, Modifiers::CTRL), None);
        }
        let mut k = k;
        k.set(CaptureAction::SendToBack, Hotkey::ctrl(0x42));
        assert_eq!(
            k.action_for(0x42, Modifiers::CTRL),
            Some(CaptureAction::SendToBack)
        );
        assert_eq!(k.action_for(hotkey::VK_END, Modifiers::NONE), None);
    }

    #[test]
    fn a_font_spec_and_a_font_config_convert_into_each_other() {
        let config = FontConfig {
            name: "Consolas".into(),
            size: 31.0,
            weight: 700,
            italic: true,
            underline: true,
            strikeout: true,
            color: Rgba::new(1, 2, 3, 4),
        };
        let spec = FontSpec::from(&config);
        assert_eq!(
            (spec.family.as_str(), spec.size, spec.weight),
            ("Consolas", 31.0, 700)
        );
        assert!(spec.italic && spec.underline && spec.strikeout);
        assert_eq!(FontConfig::from_spec(&spec, config.color), config);
    }

    #[test]
    fn global_hotkeys_are_distinct_by_default() {
        let g = GlobalHotkeys::default();
        for a in GlobalAction::ALL {
            assert_eq!(g.conflict(g.get(a), a), None, "{a:?}");
        }
    }

    #[test]
    fn default_capture_hotkeys_are_distinct() {
        let k = CaptureHotkeys::default();
        for a in CaptureAction::ALL {
            assert_eq!(k.conflict(k.get(a), a), None, "{a:?}");
        }
    }
}
