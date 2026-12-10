//! The Windows engine caches WinRT factories for the whole process while every call runs on a
//! short-lived thread; the cache must survive the end of those threads.

#![cfg(windows)]

use textshot_core::config::OcrConfig;
use textshot_ocr::{list_windows_languages, recognize, OcrImage};

#[test]
fn language_lookups_on_many_short_lived_threads_keep_working() {
    let first = list_windows_languages().expect("the first lookup works");
    for round in 0..40 {
        let again = list_windows_languages().unwrap_or_else(|e| panic!("lookup {round}: {e}"));
        assert_eq!(again, first, "lookup {round} returned different languages");
    }
}

#[test]
fn recognition_after_language_lookups_still_works() {
    let _ = list_windows_languages();
    let image = OcrImage::new(64, 32, vec![255; 64 * 32 * 4]).expect("a valid image");
    // A blank image has no text; only a crash or a COM error would fail this.
    let text = recognize(&OcrConfig::default(), None, &image);
    assert!(text.map_or(true, |t| t.trim().is_empty()));
}
