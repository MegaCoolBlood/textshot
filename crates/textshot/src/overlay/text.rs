//! Typing text onto the picture.

use textshot_core::annotation::{Annotation, FontSpec, Shape, Style, TextEditor, Tool};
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
    /// The annotation whose text is being changed. It stays hidden meanwhile and keeps its
    /// font and color; typing replaces its text when the session ends.
    editing: Option<Annotation>,
}

impl Overlay {
    pub(super) fn font_spec(&self) -> FontSpec {
        FontSpec::from(&self.font)
    }

    /// Font and color of the text being typed: those of the annotation being edited, or the
    /// ones chosen in the toolbar.
    fn text_look(&self, editing: Option<&Annotation>) -> (FontSpec, Rgba) {
        match editing {
            Some(Annotation {
                shape: Shape::Text { font, .. },
                style,
                ..
            }) => (font.clone(), style.color),
            _ => (self.font_spec(), self.font.color),
        }
    }

    /// The annotation whose text is being edited; the composite leaves it out.
    pub(super) fn editing_id(&self) -> Option<u64> {
        self.text.as_ref()?.editing.as_ref().map(|a| a.id)
    }

    fn open_session(&mut self, session: Session) {
        self.text = Some(session);
        // SAFETY: a timer of our own window; replaced if it exists already.
        unsafe {
            SetTimer(Some(self.hwnd), CARET_TIMER, CARET_BLINK_MS, None);
        }
        self.invalidate();
    }

    /// Starts typing at `p`, which becomes the middle of the first line.
    pub(super) fn start_text(&mut self, p: PointI) {
        self.commit_text();
        self.open_session(Session {
            editor: TextEditor::new(),
            pos: PointF::new(p.x as f32, p.y as f32 - self.font.size / 2.0),
            caret_on: true,
            high_surrogate: None,
            editing: None,
        });
    }

    /// Starts changing the text of the annotation `id` (nothing if it is not a text). The
    /// caret is at the end of the old text.
    pub(super) fn edit_text(&mut self, id: u64) {
        self.commit_text();
        let Some(original) = self.doc.get(id).cloned() else {
            return;
        };
        let Shape::Text { pos, text, .. } = &original.shape else {
            return;
        };
        let (pos, mut editor) = (*pos, TextEditor::new());
        editor.insert_str(text);
        self.selected = None;
        // The original is drawn by the preview from now on.
        self.stale = true;
        self.open_session(Session {
            editor,
            pos,
            caret_on: true,
            high_surrogate: None,
            editing: Some(original),
        });
    }

    /// Turns the typed text into an annotation (nothing if it is blank), or puts it into the
    /// annotation it was edited from. An edited text that was emptied is deleted.
    pub(super) fn commit_text(&mut self) {
        let Some(session) = self.text.take() else {
            return;
        };
        // SAFETY: the timer belongs to our window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CARET_TIMER);
        }
        let (font, color) = self.text_look(session.editing.as_ref());
        let text = session.editor.text();
        let style = Style { color, width: 1.0 };
        let shape = (!text.trim().is_empty()).then(|| Shape::Text {
            pos: session.pos,
            text: text.to_string(),
            size: self.text_extent(text, &font),
            font,
        });
        match (&session.editing, shape) {
            (None, Some(shape)) => {
                let id = self.doc.push(shape, style);
                self.log_text_bounds(id);
            }
            (None, None) => {}
            (Some(original), shape) => {
                // The original has to be drawn again, as it was or as it is now.
                self.stale = true;
                match shape {
                    Some(shape) => {
                        if self.doc.replace(original.id, shape, style) {
                            log::debug!("edited text of annotation {}", original.id);
                            self.log_text_bounds(original.id);
                        }
                        if self.effective_tool() == Tool::Select {
                            self.selected = Some(original.id);
                        }
                    }
                    None => {
                        if self.doc.remove(original.id) {
                            log::debug!(
                                "deleted annotation {} (its text was emptied)",
                                original.id
                            );
                        }
                    }
                }
            }
        }
        self.invalidate();
    }

    fn log_text_bounds(&self, id: u64) {
        let Some(annotation) = self.doc.get(id) else {
            return;
        };
        let bounds = annotation.bounds();
        log::debug!(
            "text annotation {id} bounds {},{},{},{}",
            bounds.left.floor() as i32,
            bounds.top.floor() as i32,
            bounds.right.ceil() as i32,
            bounds.bottom.ceil() as i32
        );
    }

    /// The size `text` takes in `font`, which is what the user has to aim at to move it.
    pub(super) fn text_extent(&self, text: &str, font: &FontSpec) -> (f32, f32) {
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
        let (font, color) = self.text_look(t.editing.as_ref());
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
                    color.with_alpha(255),
                ))
            })
            .flatten();
        let rotation = t.editing.as_ref().map_or(0, |a| a.rotation);
        let size = if rotation == 0 {
            (0.0, 0.0)
        } else {
            self.text_extent(text, &font)
        };
        let annotation = Annotation {
            id: 0,
            rotation,
            form: Default::default(),
            shape: Shape::Text {
                pos: t.pos,
                text: text.to_string(),
                font,
                size,
            },
            style: Style { color, width: 1.0 },
        };
        Some((annotation, caret))
    }
}
