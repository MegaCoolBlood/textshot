//! The toolbar below the selection: its buttons, layout and hit testing. Pure logic, no Win32.

use textshot_core::annotation::Tool;
use textshot_core::config::CaptureAction;
use textshot_core::geometry::{place_below_or_above, PointI, RectI};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Tool(Tool),
    Form,
    Color,
    Font,
    Settings,
    /// Shows or hides the list of drawings.
    Layers,
    Undo,
    Redo,
    Action(CaptureAction),
}

impl Button {
    pub fn title(self) -> &'static str {
        match self {
            Button::Tool(Tool::Select) => "Select / move annotations",
            Button::Tool(Tool::Rect) => "Frame (Ctrl: square or circle)",
            Button::Tool(Tool::Block) => "Filled shape (Ctrl: square or circle)",
            Button::Form => "Shape for frame, fill, blur and pixelate",
            Button::Tool(Tool::Blur) => "Blur",
            Button::Tool(Tool::Pixelate) => "Pixelate",
            Button::Tool(Tool::Line) => "Line (Shift: straight)",
            Button::Tool(Tool::Arrow) => "Arrow (Shift: straight)",
            Button::Tool(Tool::Free) => "Free draw",
            Button::Tool(Tool::Text) => "Text",
            Button::Color => "Pen color (also changes the picked drawing)",
            Button::Font => "Font (also changes the picked text)",
            Button::Settings => "Transparency, blur, pen size and rotation of the picked drawing",
            Button::Layers => "List of drawings",
            Button::Undo => "Undo",
            Button::Redo => "Redo",
            Button::Action(CaptureAction::ScreenshotToClipboard) => "Copy screenshot",
            Button::Action(CaptureAction::SaveScreenshot) => "Save screenshot",
            Button::Action(CaptureAction::OpenScreenshot) => "Open screenshot",
            Button::Action(CaptureAction::TextToClipboard) => "Copy text (OCR)",
            Button::Action(CaptureAction::TextWithOptions) => "Copy text with options (OCR)",
            Button::Action(CaptureAction::SearchText) => "Search the text on the web",
            Button::Action(CaptureAction::SearchImage) => "Search the image (Google Lens)",
            Button::Action(CaptureAction::Cancel) => "Cancel",
            Button::Action(a) => a.label(),
        }
    }

    /// The keyboard shortcut that does the same, if the button has one.
    pub fn action(self) -> Option<CaptureAction> {
        match self {
            Button::Layers => Some(CaptureAction::ToggleLayers),
            Button::Undo => Some(CaptureAction::Undo),
            Button::Redo => Some(CaptureAction::Redo),
            Button::Action(a) => Some(a),
            _ => None,
        }
    }
}

/// The buttons from left to right; a gap separates the groups.
const GROUPS: [&[Button]; 3] = [
    &[
        Button::Tool(Tool::Rect),
        Button::Tool(Tool::Block),
        Button::Tool(Tool::Blur),
        Button::Tool(Tool::Pixelate),
        Button::Tool(Tool::Line),
        Button::Tool(Tool::Arrow),
        Button::Tool(Tool::Free),
        Button::Tool(Tool::Text),
        Button::Form,
    ],
    &[
        Button::Color,
        Button::Font,
        Button::Settings,
        Button::Layers,
        Button::Undo,
        Button::Redo,
    ],
    &[
        Button::Action(CaptureAction::ScreenshotToClipboard),
        Button::Action(CaptureAction::SaveScreenshot),
        Button::Action(CaptureAction::OpenScreenshot),
        Button::Action(CaptureAction::TextToClipboard),
        Button::Action(CaptureAction::TextWithOptions),
        Button::Action(CaptureAction::SearchText),
        Button::Action(CaptureAction::SearchImage),
        Button::Action(CaptureAction::Cancel),
    ],
];

/// Size of a button in pixels at a scale of 1.
const BUTTON: i32 = 36;
const GROUP_GAP: i32 = 10;
const PADDING: i32 = 4;
/// Distance between the selection and the toolbar.
const MARGIN: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Button(Button),
    /// The toolbar itself, between buttons.
    Background,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub rect: RectI,
    pub buttons: Vec<(Button, RectI)>,
    /// The x position of the gap before each group but the first.
    pub separators: Vec<i32>,
    pub scale: f32,
}

impl Layout {
    /// Places the toolbar right-aligned below `selection`, or above it when there is no room.
    pub fn new(selection: &RectI, bounds: &RectI, scale: f32) -> Layout {
        let s = |v: i32| (v as f32 * scale).round() as i32;
        let (button, gap, pad) = (s(BUTTON), s(GROUP_GAP), s(PADDING));
        let count: i32 = GROUPS.iter().map(|g| g.len() as i32).sum();
        let width = 2 * pad + count * button + (GROUPS.len() as i32 - 1) * gap;
        let height = 2 * pad + button;
        let at = place_below_or_above(selection, (width, height), bounds, s(MARGIN), true);
        let rect = RectI::from_size(at.x, at.y, width, height);

        let mut x = rect.left + pad;
        let mut buttons = Vec::with_capacity(count as usize);
        let mut separators = Vec::new();
        for (i, group) in GROUPS.iter().enumerate() {
            if i > 0 {
                separators.push(x + gap / 2);
                x += gap;
            }
            for b in *group {
                buttons.push((*b, RectI::from_size(x, rect.top + pad, button, button)));
                x += button;
            }
        }
        Layout {
            rect,
            buttons,
            separators,
            scale,
        }
    }

    pub fn hit(&self, p: PointI) -> Option<Hit> {
        if !self.rect.contains(p) {
            return None;
        }
        Some(
            self.buttons
                .iter()
                .find(|(_, r)| r.contains(p))
                .map_or(Hit::Background, |(b, _)| Hit::Button(*b)),
        )
    }

    pub fn button_rect(&self, button: Button) -> Option<RectI> {
        self.buttons
            .iter()
            .find(|(b, _)| *b == button)
            .map(|(_, r)| *r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: RectI = RectI {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn has_every_button_once() {
        let l = Layout::new(&RectI::new(100, 100, 400, 300), &MONITOR, 1.0);
        assert_eq!(l.buttons.len(), 23);
        for (i, (a, _)) in l.buttons.iter().enumerate() {
            assert!(
                l.buttons[i + 1..].iter().all(|(b, _)| b != a),
                "{a:?} twice"
            );
        }
        assert_eq!(l.separators.len(), 2);
    }

    #[test]
    fn sits_right_aligned_below_the_selection() {
        let sel = RectI::new(300, 100, 1500, 300);
        let l = Layout::new(&sel, &MONITOR, 1.0);
        assert_eq!(l.rect.right, sel.right);
        assert!(l.rect.top > sel.bottom);
    }

    #[test]
    fn moves_above_when_there_is_no_room_below() {
        let sel = RectI::new(300, 600, 1500, 1075);
        let l = Layout::new(&sel, &MONITOR, 1.0);
        assert!(l.rect.bottom <= sel.top);
    }

    #[test]
    fn stays_on_the_monitor_for_a_narrow_selection_at_the_left_edge() {
        let l = Layout::new(&RectI::new(0, 100, 50, 200), &MONITOR, 1.0);
        assert!(l.rect.left >= 0);
    }

    #[test]
    fn scales_with_the_dpi() {
        let a = Layout::new(&RectI::new(100, 100, 400, 300), &MONITOR, 1.0);
        let b = Layout::new(&RectI::new(100, 100, 400, 300), &MONITOR, 2.0);
        assert_eq!(b.rect.width(), a.rect.width() * 2);
        assert_eq!(b.rect.height(), a.rect.height() * 2);
    }

    #[test]
    fn hit_testing_finds_buttons_and_the_background() {
        let l = Layout::new(&RectI::new(100, 100, 1500, 300), &MONITOR, 1.0);
        let (first, r) = l.buttons[0];
        assert_eq!(l.hit(r.center()), Some(Hit::Button(first)));
        assert_eq!(
            l.hit(PointI::new(l.separators[0], r.center().y)),
            Some(Hit::Background)
        );
        assert_eq!(l.hit(PointI::new(0, 0)), None);
        assert_eq!(
            l.button_rect(Button::Action(CaptureAction::Cancel)),
            l.buttons.last().map(|(_, r)| *r)
        );
    }

    #[test]
    fn buttons_do_not_overlap_the_gaps() {
        let l = Layout::new(&RectI::new(100, 100, 1500, 300), &MONITOR, 1.0);
        for sep in &l.separators {
            assert!(l
                .buttons
                .iter()
                .all(|(_, r)| *sep < r.left || *sep >= r.right));
        }
    }
}
