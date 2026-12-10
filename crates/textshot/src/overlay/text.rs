//! Typing text onto the picture.

use textshot_core::annotation::{Annotation, FontSpec, Shape, Style, TextEditor};
use textshot_core::color::Rgba;
use textshot_core::geometry::{PointF, PointI};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::annot::{caret_position, text_layout, text_size};
use super::{key_down, Overlay, Step};
use crate::win::clipboard;

pub const CARET_TIMER: usize = 1;
const CARET_BLINK_MS: u32 = 530;
const VK_V: u16 = 0x56;

/// The text being typed.
pub struct Session {
    editor: TextEditor,
    /// Top-left corner of the text.
    pos: PointF,
    caret_on: bool,
    /// First half of a surrogate pair that arrived as its own `WM_CHAR`.
    high_surrogate: Option<u16>,
}

impl Overlay {
    pub(super) fn font_spec(&self) -> FontSpec {
        FontSpec {
            family: self.font.name.clone(),
            size: self.font.size,
            weight: self.font.weight,
            italic: self.font.italic,
            underline: self.font.underline,
            strikeout: self.font.strikeout,
        }
    }

    /// Starts typing at `p`, which becomes the middle of the first line.
    pub(super) fn start_text(&mut self, p: PointI) {
        self.commit_text();
        self.text = Some(Session {
            editor: TextEditor::new(),
            pos: PointF::new(p.x as f32, p.y as f32 - self.font.size / 2.0),
            caret_on: true,
            high_surrogate: None,
        });
        // SAFETY: a timer of our own window; replaced if it exists already.
        unsafe {
            SetTimer(Some(self.hwnd), CARET_TIMER, CARET_BLINK_MS, None);
        }
        self.invalidate();
    }

    /// Turns the typed text into an annotation (nothing if it is blank).
    pub(super) fn commit_text(&mut self) {
        let Some(session) = self.text.take() else {
            return;
        };
        // SAFETY: the timer belongs to our window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CARET_TIMER);
        }
        let text = session.editor.text();
        if !text.trim().is_empty() {
            let font = self.font_spec();
            let size = self.text_extent(text, &font);
            let shape = Shape::Text {
                pos: session.pos,
                text: text.to_string(),
                font,
                size,
            };
            let style = Style {
                color: self.font.color,
                width: 1.0,
            };
            self.doc.push(shape, style);
        }
        self.invalidate();
    }

    /// The size `text` takes in `font`, which is what the user has to aim at to move it.
    fn text_extent(&self, text: &str, font: &FontSpec) -> (f32, f32) {
        match text_layout(&self.gfx, text, font).and_then(|layout| text_size(&layout)) {
            Ok(size) => size,
            Err(e) => {
                log::warn!("cannot measure the text, estimating its size: {e:#}");
                let columns = text.lines().map(|l| l.chars().count()).max().unwrap_or(1);
                (
                    font.size * 0.6 * columns.max(1) as f32,
                    font.size * 1.2 * text.lines().count().max(1) as f32,
                )
            }
        }
    }

    fn typed(&mut self) {
        if let Some(t) = &mut self.text {
            t.caret_on = true;
        }
        self.invalidate();
    }

    pub(super) fn on_char(&mut self, unit: u16) -> Step {
        let Some(t) = &mut self.text else {
            return Step::UNHANDLED;
        };
        // Control characters arrive as characters too; the keys were handled on key down.
        if unit < 0x20 || unit == 0x7F {
            return Step::handled(0);
        }
        let c = match unit {
            0xD800..=0xDBFF => {
                t.high_surrogate = Some(unit);
                return Step::handled(0);
            }
            0xDC00..=0xDFFF => t
                .high_surrogate
                .take()
                .and_then(|high| char::decode_utf16([high, unit]).next()?.ok()),
            _ => char::from_u32(u32::from(unit)),
        };
        if let Some(c) = c {
            t.editor.insert_char(c);
            self.typed();
        }
        Step::handled(0)
    }

    /// Handles a key while typing; `None` lets the shortcut handling see the key.
    pub(super) fn on_text_key(&mut self, vk: u16) -> Option<Step> {
        let ctrl = key_down(VK_CONTROL.0);
        let alt = key_down(VK_MENU.0);
        self.text.as_ref()?;
        if vk == VK_ESCAPE.0 || (vk == VK_RETURN.0 && ctrl) {
            self.commit_text();
            return Some(Step::handled(0));
        }
        if vk == VK_V && ctrl && !alt {
            let pasted = clipboard::get_text(self.hwnd);
            if let (Some(text), Some(t)) = (pasted, &mut self.text) {
                t.editor.insert_str(&text);
            }
            self.typed();
            return Some(Step::handled(0));
        }
        let editor = &mut self.text.as_mut()?.editor;
        match vk {
            v if v == VK_RETURN.0 => editor.newline(),
            v if v == VK_BACK.0 => editor.backspace(),
            v if v == VK_DELETE.0 => editor.delete(),
            v if v == VK_LEFT.0 => editor.left(),
            v if v == VK_RIGHT.0 => editor.right(),
            v if v == VK_HOME.0 => editor.home(),
            v if v == VK_END.0 => editor.end(),
            v if v == VK_UP.0 || v == VK_DOWN.0 => {}
            v if v == VK_TAB.0 => return None,
            // Characters arrive as WM_CHAR; shortcuts with Ctrl or Alt keep working.
            _ if !ctrl && !alt => {}
            _ => return None,
        }
        self.typed();
        Some(Step::handled(0))
    }

    pub(super) fn on_caret_timer(&mut self) -> Step {
        if let Some(t) = &mut self.text {
            t.caret_on = !t.caret_on;
            self.invalidate();
        }
        Step::handled(0)
    }

    /// The text as an annotation, and the caret to draw after it.
    pub(super) fn text_preview(&self) -> Option<(Annotation, Option<(D2D_RECT_F, Rgba)>)> {
        let t = self.text.as_ref()?;
        let font = self.font_spec();
        let text = t.editor.text();
        let caret = t
            .caret_on
            .then(|| {
                let layout = text_layout(&self.gfx, text, &font).ok()?;
                let (x, y, h) = caret_position(&layout, text, t.editor.caret()).ok()?;
                let h = if h > 1.0 { h } else { font.size * 1.2 };
                let width = (font.size / 10.0).clamp(1.5, 4.0);
                Some((
                    D2D_RECT_F {
                        left: t.pos.x + x,
                        top: t.pos.y + y,
                        right: t.pos.x + x + width,
                        bottom: t.pos.y + y + h,
                    },
                    self.font.color.with_alpha(255),
                ))
            })
            .flatten();
        let annotation = Annotation {
            id: 0,
            shape: Shape::Text {
                pos: t.pos,
                text: text.to_string(),
                font,
                // A preview is never picked, so it needs no measured size.
                size: (0.0, 0.0),
            },
            style: Style {
                color: self.font.color,
                width: 1.0,
            },
        };
        Some((annotation, caret))
    }
}
