//! RGBA color with parsing and formatting compatible with the legacy AutoIt settings.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// An 8-bit-per-channel, non-premultiplied color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const RED: Rgba = Rgba::new(255, 0, 0, 255);
    pub const BLACK: Rgba = Rgba::new(0, 0, 0, 255);
    pub const WHITE: Rgba = Rgba::new(255, 255, 255, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Builds a color from `0xAARRGGBB`.
    pub const fn from_argb(v: u32) -> Self {
        Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8)
    }

    /// Builds an opaque color from `0xRRGGBB`.
    pub const fn from_rgb(v: u32) -> Self {
        Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
    }

    pub const fn to_argb(self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | self.b as u32
    }

    /// Windows `COLORREF` (`0x00BBGGRR`), alpha is dropped.
    pub const fn to_colorref(self) -> u32 {
        ((self.b as u32) << 16) | ((self.g as u32) << 8) | self.r as u32
    }

    pub const fn from_colorref(v: u32) -> Self {
        Self::new(v as u8, (v >> 8) as u8, (v >> 16) as u8, 255)
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Transparency in percent: 0 = opaque, 100 = fully transparent.
    pub fn transparency_percent(self) -> u8 {
        (100.0 - f32::from(self.a) / 255.0 * 100.0).round() as u8
    }

    /// Alpha for a transparency percentage (inverse of [`Rgba::transparency_percent`]).
    pub fn alpha_from_transparency(percent: u8) -> u8 {
        let p = f32::from(percent.min(100));
        ((100.0 - p) / 100.0 * 255.0).round() as u8
    }

    /// Parses `#RRGGBB`, `#AARRGGBB`, `0xRRGGBB`, `0xAARRGGBB` or a decimal `RRGGBB` number.
    ///
    /// Six hex digits are an opaque color, eight hex digits carry the alpha channel first.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let hex = s
            .strip_prefix('#')
            .or_else(|| s.strip_prefix("0x"))
            .or_else(|| s.strip_prefix("0X"));
        match hex {
            Some(h) => {
                let v = u32::from_str_radix(h, 16).ok()?;
                match h.len() {
                    6 => Some(Self::from_rgb(v)),
                    8 => Some(Self::from_argb(v)),
                    _ => None,
                }
            }
            None => s
                .parse::<u32>()
                .ok()
                .map(|v| Self::from_rgb(v & 0x00FF_FFFF)),
        }
    }
}

impl fmt::Display for Rgba {
    /// Formats as `#AARRGGBB`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:08X}", self.to_argb())
    }
}

impl Serialize for Rgba {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid color `{s}`")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_argb_and_rgb() {
        assert_eq!(Rgba::parse("0xFFFF0000"), Some(Rgba::RED));
        assert_eq!(Rgba::parse("0xFF0000"), Some(Rgba::RED));
        assert_eq!(
            Rgba::parse("#80112233"),
            Some(Rgba::new(0x11, 0x22, 0x33, 0x80))
        );
        assert_eq!(Rgba::parse("  #00FF00 "), Some(Rgba::new(0, 255, 0, 255)));
    }

    #[test]
    fn parses_decimal_as_rgb() {
        assert_eq!(Rgba::parse("16711680"), Some(Rgba::RED));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(Rgba::parse(""), None);
        assert_eq!(Rgba::parse("#12345"), None);
        assert_eq!(Rgba::parse("red"), None);
    }

    #[test]
    fn argb_round_trip() {
        let c = Rgba::new(1, 2, 3, 4);
        assert_eq!(Rgba::from_argb(c.to_argb()), c);
        assert_eq!(c.to_string(), "#04010203");
        assert_eq!(Rgba::parse(&c.to_string()), Some(c));
    }

    #[test]
    fn colorref_swaps_channels() {
        assert_eq!(Rgba::RED.to_colorref(), 0x0000_00FF);
        assert_eq!(Rgba::from_colorref(0x00FF_0000), Rgba::new(0, 0, 255, 255));
    }

    #[test]
    fn transparency_conversion() {
        assert_eq!(Rgba::RED.transparency_percent(), 0);
        assert_eq!(Rgba::RED.with_alpha(0).transparency_percent(), 100);
        assert_eq!(Rgba::alpha_from_transparency(0), 255);
        assert_eq!(Rgba::alpha_from_transparency(100), 0);
        assert_eq!(Rgba::alpha_from_transparency(50), 128);
    }
}
