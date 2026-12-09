//! Hotkey specification: parsing, formatting and legacy AutoIt syntax support.
//!
//! Text format: `Ctrl+Shift+PrintScreen`. The legacy AutoIt format (`^+{PRINTSCREEN}`, `{Esc}`, `^z`)
//! is accepted when reading old settings.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_SNAPSHOT: u16 = 0x2C;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;

/// Modifier key set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const CTRL: Modifiers = Modifiers(1);
    pub const ALT: Modifiers = Modifiers(2);
    pub const SHIFT: Modifiers = Modifiers(4);
    pub const WIN: Modifiers = Modifiers(8);

    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers(self.0 | other.0)
    }

    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn from_flags(ctrl: bool, alt: bool, shift: bool, win: bool) -> Modifiers {
        Modifiers(ctrl as u8 | (alt as u8) << 1 | (shift as u8) << 2 | (win as u8) << 3)
    }
}

/// A key (Windows virtual-key code) together with modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: Modifiers,
    pub vk: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid hotkey `{0}`")]
pub struct ParseHotkeyError(pub String);

/// Key names, the first entry per virtual key is the canonical (displayed) name.
const KEY_NAMES: &[(u16, &[&str])] = &[
    (VK_BACK, &["Backspace", "Back", "BS"]),
    (VK_TAB, &["Tab"]),
    (VK_RETURN, &["Enter", "Return"]),
    (0x13, &["Pause", "Break"]),
    (VK_ESCAPE, &["Esc", "Escape"]),
    (VK_SPACE, &["Space"]),
    (VK_PRIOR, &["PageUp", "PgUp", "Prior"]),
    (VK_NEXT, &["PageDown", "PgDn", "Next"]),
    (VK_END, &["End"]),
    (VK_HOME, &["Home"]),
    (VK_LEFT, &["Left"]),
    (VK_UP, &["Up"]),
    (VK_RIGHT, &["Right"]),
    (VK_DOWN, &["Down"]),
    (
        VK_SNAPSHOT,
        &["PrintScreen", "PrtSc", "PrtScn", "PrintScr", "Snapshot"],
    ),
    (VK_INSERT, &["Insert", "Ins"]),
    (VK_DELETE, &["Delete", "Del"]),
    (0x60, &["Numpad0"]),
    (0x61, &["Numpad1"]),
    (0x62, &["Numpad2"]),
    (0x63, &["Numpad3"]),
    (0x64, &["Numpad4"]),
    (0x65, &["Numpad5"]),
    (0x66, &["Numpad6"]),
    (0x67, &["Numpad7"]),
    (0x68, &["Numpad8"]),
    (0x69, &["Numpad9"]),
    (0x6A, &["NumpadMultiply", "NumpadMult"]),
    (0x6B, &["NumpadAdd"]),
    (0x6D, &["NumpadSubtract", "NumpadSub"]),
    (0x6E, &["NumpadDecimal", "NumpadDot"]),
    (0x6F, &["NumpadDivide", "NumpadDiv"]),
    (0x91, &["ScrollLock"]),
    (0xBA, &["Semicolon"]),
    (0xBB, &["Equals"]),
    (0xBC, &["Comma"]),
    (0xBD, &["Minus"]),
    (0xBE, &["Period"]),
    (0xBF, &["Slash"]),
    (0xC0, &["Backtick"]),
    (0xDB, &["LeftBracket"]),
    (0xDC, &["Backslash"]),
    (0xDD, &["RightBracket"]),
    (0xDE, &["Quote"]),
];

/// Display name of a virtual key, `None` when the key cannot be used for hotkeys.
pub fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(vk as u8).to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => KEY_NAMES
            .iter()
            .find(|(v, _)| *v == vk)
            .map(|(_, names)| names[0].to_string()),
    }
}

/// Parses a key name (case-insensitive) into a virtual key code.
pub fn key_from_name(name: &str) -> Option<u16> {
    let name = name.trim();
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let c = c.to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u16);
        }
    }
    if let Some(n) = name
        .strip_prefix(['F', 'f'])
        .and_then(|n| n.parse::<u16>().ok())
    {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    KEY_NAMES
        .iter()
        .find(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
        .map(|(vk, _)| *vk)
}

impl Hotkey {
    pub const fn new(mods: Modifiers, vk: u16) -> Self {
        Self { mods, vk }
    }

    pub const fn plain(vk: u16) -> Self {
        Self::new(Modifiers::NONE, vk)
    }

    pub const fn ctrl(vk: u16) -> Self {
        Self::new(Modifiers::CTRL, vk)
    }

    /// True when exactly this key and modifier combination is pressed.
    pub fn matches(&self, vk: u16, mods: Modifiers) -> bool {
        self.vk == vk && self.mods == mods
    }

    /// Packs the hotkey into one integer so it can travel in a window message.
    pub const fn pack(self) -> u32 {
        (self.mods.0 as u32) << 16 | self.vk as u32
    }

    pub const fn unpack(packed: u32) -> Hotkey {
        Hotkey {
            mods: Modifiers((packed >> 16) as u8 & 0x0F),
            vk: packed as u16,
        }
    }

    fn parse_modern(s: &str) -> Option<Hotkey> {
        let mut mods = Modifiers::NONE;
        let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
        let key = parts.pop()?;
        for part in parts {
            mods = mods.union(match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "strg" => Modifiers::CTRL,
                "alt" => Modifiers::ALT,
                "shift" => Modifiers::SHIFT,
                "win" | "windows" | "meta" => Modifiers::WIN,
                _ => return None,
            });
        }
        key_from_name(key).map(|vk| Hotkey { mods, vk })
    }

    /// Parses the AutoIt `HotKeySet` syntax: modifiers `^ ! + #` followed by `{NAME}` or one character.
    fn parse_legacy(s: &str) -> Option<Hotkey> {
        let mut mods = Modifiers::NONE;
        let mut rest = s.trim();
        while let Some(c) = rest.chars().next() {
            let m = match c {
                '^' => Modifiers::CTRL,
                '!' => Modifiers::ALT,
                '+' => Modifiers::SHIFT,
                '#' => Modifiers::WIN,
                _ => break,
            };
            mods = mods.union(m);
            rest = &rest[c.len_utf8()..];
        }
        let name = rest
            .strip_prefix('{')
            .and_then(|r| r.strip_suffix('}'))
            .unwrap_or(rest);
        key_from_name(name).map(|vk| Hotkey { mods, vk })
    }
}

impl FromStr for Hotkey {
    type Err = ParseHotkeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Hotkey::parse_modern(s)
            .or_else(|| Hotkey::parse_legacy(s))
            .ok_or_else(|| ParseHotkeyError(s.to_string()))
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.contains(Modifiers::CTRL) {
            f.write_str("Ctrl+")?;
        }
        if self.mods.contains(Modifiers::ALT) {
            f.write_str("Alt+")?;
        }
        if self.mods.contains(Modifiers::SHIFT) {
            f.write_str("Shift+")?;
        }
        if self.mods.contains(Modifiers::WIN) {
            f.write_str("Win+")?;
        }
        match key_name(self.vk) {
            Some(n) => f.write_str(&n),
            None => write!(f, "VK{:#04X}", self.vk),
        }
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hk(s: &str) -> Hotkey {
        s.parse().unwrap()
    }

    #[test]
    fn parses_modern_syntax() {
        assert_eq!(
            hk("Ctrl+Shift+PrintScreen"),
            Hotkey::new(Modifiers::CTRL.union(Modifiers::SHIFT), VK_SNAPSHOT)
        );
        assert_eq!(hk("esc"), Hotkey::plain(VK_ESCAPE));
        assert_eq!(hk("Ctrl+Z"), Hotkey::ctrl(0x5A));
        assert_eq!(hk("Alt+F4"), Hotkey::new(Modifiers::ALT, 0x73));
    }

    #[test]
    fn parses_legacy_autoit_syntax() {
        assert_eq!(
            hk("^!{PRINTSCREEN}"),
            Hotkey::new(Modifiers::CTRL.union(Modifiers::ALT), VK_SNAPSHOT)
        );
        assert_eq!(
            hk("+{PRINTSCREEN}"),
            Hotkey::new(Modifiers::SHIFT, VK_SNAPSHOT)
        );
        assert_eq!(hk("{Esc}"), Hotkey::plain(VK_ESCAPE));
        assert_eq!(hk("^z"), Hotkey::ctrl(0x5A));
        assert_eq!(hk("{UP}"), Hotkey::plain(VK_UP));
        assert_eq!(
            hk("^+{PRINTSCREEN}"),
            Hotkey::new(Modifiers::CTRL.union(Modifiers::SHIFT), VK_SNAPSHOT)
        );
        assert_eq!(hk("{Tab}"), Hotkey::plain(VK_TAB));
        assert_eq!(hk("{NumpadMult}"), Hotkey::plain(0x6A));
        assert_eq!(hk("+a"), Hotkey::new(Modifiers::SHIFT, 0x41));
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!("Ctrl+".parse::<Hotkey>().is_err());
        assert!("Hyper+X".parse::<Hotkey>().is_err());
        assert!("{Bogus}".parse::<Hotkey>().is_err());
        assert!("".parse::<Hotkey>().is_err());
    }

    #[test]
    fn display_is_canonical_and_round_trips() {
        for s in [
            "Ctrl+Alt+PrintScreen",
            "Esc",
            "Ctrl+X",
            "Shift+F12",
            "Up",
            "Ctrl+Alt+Shift+Win+Delete",
        ] {
            assert_eq!(hk(s).to_string(), s);
        }
        assert_eq!(hk("^!{PRINTSCREEN}").to_string(), "Ctrl+Alt+PrintScreen");
    }

    #[test]
    fn digits_and_function_keys() {
        assert_eq!(hk("Ctrl+5").vk, 0x35);
        assert_eq!(hk("F1").vk, 0x70);
        assert_eq!(hk("F24").vk, 0x87);
        assert_eq!(key_name(0x87).as_deref(), Some("F24"));
        assert!("F25".parse::<Hotkey>().is_err());
    }

    #[test]
    fn packing_round_trips() {
        for s in [
            "Ctrl+Alt+Shift+Win+F12",
            "PrintScreen",
            "Ctrl+Z",
            "Shift+Up",
        ] {
            let h = hk(s);
            assert_eq!(Hotkey::unpack(h.pack()), h);
        }
    }

    #[test]
    fn matching_requires_exact_modifiers() {
        let h = hk("Ctrl+S");
        assert!(h.matches(0x53, Modifiers::CTRL));
        assert!(!h.matches(0x53, Modifiers::CTRL.union(Modifiers::SHIFT)));
        assert!(!h.matches(0x53, Modifiers::NONE));
    }

    #[test]
    fn modifiers_from_flags() {
        let m = Modifiers::from_flags(true, false, true, false);
        assert!(m.contains(Modifiers::CTRL) && m.contains(Modifiers::SHIFT));
        assert!(!m.contains(Modifiers::ALT) && !m.is_empty());
    }
}
