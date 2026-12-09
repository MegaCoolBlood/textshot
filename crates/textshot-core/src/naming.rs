//! Image formats and file naming for saved screenshots.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Jpeg,
    Bmp,
    Gif,
    Png,
    Tiff,
}

impl ImageFormat {
    /// Order of the entries in the save dialog (matches the original program).
    pub const ALL: [ImageFormat; 5] = [
        ImageFormat::Jpeg,
        ImageFormat::Bmp,
        ImageFormat::Gif,
        ImageFormat::Png,
        ImageFormat::Tiff,
    ];

    /// Canonical extension including the dot.
    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => ".jpg",
            ImageFormat::Bmp => ".bmp",
            ImageFormat::Gif => ".gif",
            ImageFormat::Png => ".png",
            ImageFormat::Tiff => ".tif",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ImageFormat::Jpeg => "JPEG",
            ImageFormat::Bmp => "BMP",
            ImageFormat::Gif => "GIF",
            ImageFormat::Png => "PNG",
            ImageFormat::Tiff => "TIFF",
        }
    }

    /// Parses an extension with or without the leading dot, case-insensitive.
    pub fn from_extension(ext: &str) -> Option<ImageFormat> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
            "bmp" => Some(ImageFormat::Bmp),
            "gif" => Some(ImageFormat::Gif),
            "png" => Some(ImageFormat::Png),
            "tif" | "tiff" => Some(ImageFormat::Tiff),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<ImageFormat> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(ImageFormat::from_extension)
    }
}

/// `ScreenShot_01.jpg`, `ScreenShot_02.jpg`, ...
pub fn screenshot_name(index: u32, extension: &str) -> String {
    format!("ScreenShot_{index:02}{extension}")
}

/// The first `ScreenShot_NN<extension>` for which `exists` returns false.
pub fn next_screenshot_name(extension: &str, exists: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|i| screenshot_name(i, extension))
        .find(|name| !exists(name))
        .expect("an unbounded range always yields a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_round_trip() {
        for f in ImageFormat::ALL {
            assert_eq!(ImageFormat::from_extension(f.extension()), Some(f));
        }
        assert_eq!(ImageFormat::from_extension("JPEG"), Some(ImageFormat::Jpeg));
        assert_eq!(
            ImageFormat::from_extension(".TIFF"),
            Some(ImageFormat::Tiff)
        );
        assert_eq!(ImageFormat::from_extension(".webp"), None);
    }

    #[test]
    fn format_from_path() {
        assert_eq!(
            ImageFormat::from_path(Path::new(r"C:\a\b.PNG")),
            Some(ImageFormat::Png)
        );
        assert_eq!(ImageFormat::from_path(Path::new("noext")), None);
    }

    #[test]
    fn picks_first_free_number() {
        let taken = [
            "ScreenShot_01.jpg",
            "ScreenShot_02.jpg",
            "ScreenShot_04.jpg",
        ];
        assert_eq!(
            next_screenshot_name(".jpg", |n| taken.contains(&n)),
            "ScreenShot_03.jpg"
        );
        assert_eq!(
            next_screenshot_name(".png", |n| taken.contains(&n)),
            "ScreenShot_01.png"
        );
    }

    #[test]
    fn numbers_beyond_99_keep_growing() {
        assert_eq!(screenshot_name(100, ".png"), "ScreenShot_100.png");
    }
}
