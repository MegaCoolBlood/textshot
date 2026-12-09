//! OCR for TextShot: Windows built-in OCR (default) and Tesseract.
//!
//! Every function here blocks; call them from a worker thread.

mod error;
mod image;
mod prepare;
mod tesseract_engine;
#[cfg(windows)]
mod windows_engine;

use textshot_core::config::{OcrConfig, OcrEngineKind};
use textshot_core::tesseract::TesseractOptions;

pub use error::OcrError;
pub use image::OcrImage;
pub use prepare::{prepare, PrepareOptions};
pub use tesseract_engine::{
    list_config_files, list_engine_modes, list_languages as list_tesseract_languages,
    list_page_segmentation_modes,
};
#[cfg(windows)]
pub use windows_engine::{available_languages as list_windows_languages, LanguageInfo};

/// Recognizes the text in `image` with the engine selected in `config`.
///
/// `run_options` are the Tesseract options of a single run ("Recognize text with options");
/// empty fields fall back to the defaults stored in `config`.
pub fn recognize(
    config: &OcrConfig,
    run_options: Option<&TesseractOptions>,
    image: &OcrImage,
) -> Result<String, OcrError> {
    let start = std::time::Instant::now();
    let text = match config.engine {
        OcrEngineKind::Windows => recognize_windows(config, image)?,
        OcrEngineKind::Tesseract => {
            let options =
                run_options.map_or_else(|| config.tesseract.clone(), |o| o.or(&config.tesseract));
            let prepared = prepare(
                image,
                PrepareOptions {
                    enhance: config.auto_enhance,
                    max_side: 0,
                },
            );
            tesseract_engine::recognize(&config.tesseract_path, &options, &prepared)?
        }
    };
    log::info!(
        "OCR with {:?} finished in {:?}",
        config.engine,
        start.elapsed()
    );
    Ok(normalize_text(&text))
}

#[cfg(windows)]
fn recognize_windows(config: &OcrConfig, image: &OcrImage) -> Result<String, OcrError> {
    let prepared = prepare(
        image,
        PrepareOptions {
            enhance: config.auto_enhance,
            max_side: windows_engine::max_image_dimension(),
        },
    );
    windows_engine::recognize(&prepared, &config.windows_language)
}

#[cfg(not(windows))]
fn recognize_windows(_config: &OcrConfig, _image: &OcrImage) -> Result<String, OcrError> {
    Err(OcrError::Unsupported)
}

/// Unifies line breaks, strips trailing blanks and the form feed Tesseract appends.
pub fn normalize_text(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace(['\r', '\u{c}'], "\n");
    let lines: Vec<&str> = unified.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizing_unifies_line_breaks_and_trims() {
        assert_eq!(normalize_text("a  \r\nb\r\n\u{c}"), "a\nb");
        assert_eq!(normalize_text("  hello \n"), "hello");
        assert_eq!(normalize_text("\n\n"), "");
    }
}
