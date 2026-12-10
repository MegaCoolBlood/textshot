//! Windows built-in OCR (`Windows.Media.Ocr`): no installation, runs locally.
//!
//! Language data comes from the language packs of the user profile. WinRT async calls are
//! awaited on a short-lived multithreaded-apartment thread so the caller's COM state does not
//! matter.

use std::sync::Once;

use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::Com::CoIncrementMTAUsage;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::error::OcrError;
use crate::image::OcrImage;

/// A recognition language the engine can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageInfo {
    /// BCP-47 tag such as `en-US`.
    pub tag: String,
    pub display_name: String,
}

fn windows_error(e: windows::core::Error) -> OcrError {
    OcrError::Windows(e.message())
}

/// Keeps the multithreaded apartment alive until the process ends.
///
/// The `windows` crate caches WinRT factories in process-wide statics. Without this, the
/// apartment was destroyed together with the short-lived thread that created it, and the next
/// call used a dangling factory (access violation).
fn keep_mta_alive() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: no preconditions; the cookie is deliberately never released.
        if let Err(e) = unsafe { CoIncrementMTAUsage() } {
            log::warn!("cannot keep the COM apartment alive: {e}");
        }
    });
}

/// Runs `f` on a fresh thread that is initialised for the multithreaded apartment.
fn on_mta_thread<T: Send>(f: impl FnOnce() -> Result<T, OcrError> + Send) -> Result<T, OcrError> {
    keep_mta_alive();
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: plain apartment initialisation of the current, fresh thread.
                let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                f()
            })
            .join()
            .unwrap_or_else(|_| Err(OcrError::Windows("the OCR thread panicked".into())))
    })
}

/// Languages for which a recognizer is installed.
pub fn available_languages() -> Result<Vec<LanguageInfo>, OcrError> {
    on_mta_thread(|| {
        let languages = OcrEngine::AvailableRecognizerLanguages().map_err(windows_error)?;
        let mut result = Vec::new();
        for language in languages {
            result.push(LanguageInfo {
                tag: language.LanguageTag().map_err(windows_error)?.to_string(),
                display_name: language.DisplayName().map_err(windows_error)?.to_string(),
            });
        }
        Ok(result)
    })
}

/// The largest side of an image the engine accepts.
pub fn max_image_dimension() -> u32 {
    keep_mta_alive();
    OcrEngine::MaxImageDimension().unwrap_or(10_000)
}

fn create_engine(language: &str) -> Result<OcrEngine, OcrError> {
    let language = language.trim();
    if language.is_empty() {
        return OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| {
            OcrError::NoLanguage(
                "install an OCR language pack in the Windows language settings".into(),
            )
        });
    }
    let lang = Language::CreateLanguage(&HSTRING::from(language)).map_err(windows_error)?;
    if !OcrEngine::IsLanguageSupported(&lang).map_err(windows_error)? {
        return Err(OcrError::NoLanguage(format!(
            "{language} is not installed as an OCR language pack"
        )));
    }
    OcrEngine::TryCreateFromLanguage(&lang)
        .map_err(|_| OcrError::NoLanguage(format!("cannot create a recognizer for {language}")))
}

/// Recognizes `image`. An empty `language` uses the languages of the user profile.
pub fn recognize(image: &OcrImage, language: &str) -> Result<String, OcrError> {
    on_mta_thread(|| {
        let engine = create_engine(language)?;
        let writer = DataWriter::new().map_err(windows_error)?;
        writer.WriteBytes(image.bgra()).map_err(windows_error)?;
        let buffer = writer.DetachBuffer().map_err(windows_error)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            image.width() as i32,
            image.height() as i32,
        )
        .map_err(windows_error)?;
        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(windows_error)?
            .get()
            .map_err(windows_error)?;

        let mut text = String::new();
        for line in result.Lines().map_err(windows_error)? {
            text.push_str(&line.Text().map_err(windows_error)?.to_string());
            text.push('\n');
        }
        Ok(text)
    })
}
