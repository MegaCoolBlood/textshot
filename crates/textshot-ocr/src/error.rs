use thiserror::Error;

#[derive(Debug, Error)]
pub enum OcrError {
    #[error("the image is empty or has an invalid size")]
    InvalidImage,
    #[error("Tesseract was not found ({0}); install it or set its path in the options")]
    TesseractMissing(String),
    #[error("Tesseract failed with exit code {code}: {message}")]
    TesseractFailed { code: i32, message: String },
    #[error("no Windows OCR language is available: {0}")]
    NoLanguage(String),
    #[error("Windows OCR failed: {0}")]
    Windows(String),
    #[error("{0}")]
    Io(String),
    #[error("this OCR engine is not available on this platform")]
    Unsupported,
}
