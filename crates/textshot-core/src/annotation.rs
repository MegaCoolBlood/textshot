//! Annotation model: shapes, styles, undo/redo and the geometry helpers used to draw them.

use crate::color::Rgba;
use crate::geometry::{PointF, RectF};

/// The tools shown in the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Move/resize the selection.
    Select,
    Rect,
    Block,
    Blur,
    Pixelate,
    Line,
    Arrow,
    Free,
    Text,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Select,
        Tool::Rect,
        Tool::Block,
        Tool::Blur,
        Tool::Pixelate,
        Tool::Line,
        Tool::Arrow,
        Tool::Free,
        Tool::Text,
    ];

    /// The tool selected by the "change tool" hotkey.
    pub fn next(self) -> Tool {
        let i = Tool::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Tool::ALL[(i + 1) % Tool::ALL.len()]
    }

    /// Whether the tool draws an annotation by dragging.
    pub fn is_drag_tool(self) -> bool {
        !matches!(self, Tool::Select | Tool::Text)
    }
}

/// Font settings of the text tool.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSpec {
    pub family: String,
    /// Em size in pixels.
    pub size: f32,
    /// CSS-style weight, 400 = regular, 700 = bold.
    pub weight: u16,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
}

impl Default for FontSpec {
    fn default() -> Self {
        Self {
            family: "Arial".into(),
            size: 18.0,
            weight: 400,
            italic: false,
            underline: false,
            strikeout: false,
        }
    }
}

/// Stroke/fill parameters captured when an annotation is created.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: Rgba,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rect(RectF),
    Block(RectF),
    /// Gaussian blur of the image below, `radius` in pixels (1..=100 in the UI).
    Blur {
        rect: RectF,
        radius: f32,
    },
    /// Mosaic of the image below with square cells of `block` pixels.
    Pixelate {
        rect: RectF,
        block: f32,
    },
    Line {
        a: PointF,
        b: PointF,
    },
    Arrow {
        a: PointF,
        b: PointF,
    },
    Free(Vec<PointF>),
    Text {
        pos: PointF,
        text: String,
        font: FontSpec,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// Unique, monotonically increasing; lets the renderer cache geometry.
    pub id: u64,
    pub shape: Shape,
    pub style: Style,
}

/// The list of committed annotations with undo and redo.
#[derive(Debug, Default)]
pub struct Document {
    items: Vec<Annotation>,
    redo: Vec<Annotation>,
    next_id: u64,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Appends an annotation and clears the redo stack. Returns the new id.
    pub fn push(&mut self, shape: Shape, style: Style) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(Annotation { id, shape, style });
        self.redo.clear();
        id
    }

    pub fn undo(&mut self) -> bool {
        match self.items.pop() {
            Some(a) => {
                self.redo.push(a);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(a) => {
                self.items.push(a);
                true
            }
            None => false,
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.redo.clear();
    }
}

/// With Shift held, a line or arrow snaps to the horizontal or vertical axis.
pub fn axis_lock(a: PointF, b: PointF) -> PointF {
    if (b.x - a.x).abs() > (b.y - a.y).abs() {
        PointF::new(b.x, a.y)
    } else {
        PointF::new(a.x, b.y)
    }
}

/// The head of an arrow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowGeometry {
    /// The filled triangle: tip, then the two base corners.
    pub head: [PointF; 3],
}

/// Computes the head of an arrow from `a` (tail) to `b` (tip); it scales with the pen `width`.
///
/// The head never gets longer than 60 % of the arrow so short arrows stay readable.
/// Returns `None` for a zero-length arrow.
pub fn arrow_geometry(a: PointF, b: PointF, width: f32) -> Option<ArrowGeometry> {
    let len = a.distance(b);
    if len < 1.0 {
        return None;
    }
    let dir = PointF::new((b.x - a.x) / len, (b.y - a.y) / len);
    let head_len = (width * 4.0).max(12.0).min(len * 0.6);
    let half_w = head_len * 0.45;
    let base = PointF::new(b.x - dir.x * head_len, b.y - dir.y * head_len);
    let normal = PointF::new(-dir.y, dir.x);
    Some(ArrowGeometry {
        head: [
            b,
            PointF::new(base.x + normal.x * half_w, base.y + normal.y * half_w),
            PointF::new(base.x - normal.x * half_w, base.y - normal.y * half_w),
        ],
    })
}

/// The whole arrow as one closed polygon: tail, shaft, head, shaft, tail.
///
/// Filling a single polygon blends a translucent pen once; drawing shaft and head separately
/// would blend their overlap twice. The tail is flat, the shaft never gets wider than the head.
pub fn arrow_outline(a: PointF, b: PointF, width: f32) -> Option<[PointF; 7]> {
    let g = arrow_geometry(a, b, width)?;
    let [tip, left, right] = g.head;
    let base = PointF::new((left.x + right.x) / 2.0, (left.y + right.y) / 2.0);
    let half_head = base.distance(left);
    let normal = PointF::new((left.x - base.x) / half_head, (left.y - base.y) / half_head);
    let half = (width / 2.0).min(half_head);
    let side = |p: PointF, sign: f32| {
        PointF::new(p.x + normal.x * half * sign, p.y + normal.y * half * sign)
    };
    Some([
        side(a, 1.0),
        side(base, 1.0),
        left,
        tip,
        right,
        side(base, -1.0),
        side(a, -1.0),
    ])
}

/// Collects free-hand points, dropping those closer than `min_distance` to the previous one.
#[derive(Debug, Clone)]
pub struct FreehandBuilder {
    points: Vec<PointF>,
    min_distance: f32,
}

impl FreehandBuilder {
    pub fn new(start: PointF, min_distance: f32) -> Self {
        Self {
            points: vec![start],
            min_distance,
        }
    }

    /// Adds a point. Returns whether it was kept.
    pub fn add(&mut self, p: PointF) -> bool {
        let keep = self
            .points
            .last()
            .is_none_or(|last| last.distance(p) >= self.min_distance);
        if keep {
            self.points.push(p);
        }
        keep
    }

    pub fn points(&self) -> &[PointF] {
        &self.points
    }

    pub fn into_points(self) -> Vec<PointF> {
        self.points
    }
}

/// Editing state of the text tool: the text and a caret measured in characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextEditor {
    text: String,
    caret: usize,
}

impl TextEditor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn byte_index(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn insert_char(&mut self, c: char) {
        let i = self.byte_index(self.caret);
        self.text.insert(i, c);
        self.caret += 1;
    }

    pub fn insert_str(&mut self, s: &str) {
        for c in s.chars() {
            // Normalize CRLF pastes to a single newline.
            if c != '\r' {
                self.insert_char(c);
            }
        }
    }

    pub fn newline(&mut self) {
        self.insert_char('\n');
    }

    pub fn backspace(&mut self) {
        if self.caret > 0 {
            let i = self.byte_index(self.caret - 1);
            self.text.remove(i);
            self.caret -= 1;
        }
    }

    pub fn delete(&mut self) {
        if self.caret < self.char_count() {
            let i = self.byte_index(self.caret);
            self.text.remove(i);
        }
    }

    pub fn left(&mut self) {
        self.caret = self.caret.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.caret = (self.caret + 1).min(self.char_count());
    }

    /// Moves to the start of the current line.
    pub fn home(&mut self) {
        let before: Vec<char> = self.text.chars().take(self.caret).collect();
        self.caret = before.iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
    }

    /// Moves to the end of the current line.
    pub fn end(&mut self) {
        let rest = self.text.chars().skip(self.caret);
        let advance = rest.take_while(|c| *c != '\n').count();
        self.caret += advance;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> Style {
        Style {
            color: Rgba::RED,
            width: 2.0,
        }
    }

    fn rect_shape() -> Shape {
        Shape::Rect(RectF::new(0.0, 0.0, 10.0, 10.0))
    }

    #[test]
    fn tool_cycle_visits_every_tool_and_wraps() {
        let mut t = Tool::Select;
        let mut seen = vec![t];
        for _ in 0..Tool::ALL.len() - 1 {
            t = t.next();
            seen.push(t);
        }
        assert_eq!(seen, Tool::ALL.to_vec());
        assert_eq!(t.next(), Tool::Select);
    }

    #[test]
    fn document_undo_redo() {
        let mut d = Document::new();
        assert!(!d.undo());
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        assert_ne!(a, b);
        assert!(d.undo());
        assert_eq!(d.items().len(), 1);
        assert!(d.can_redo());
        assert!(d.redo());
        assert_eq!(d.items().last().map(|x| x.id), Some(b));
        assert!(!d.redo());
    }

    #[test]
    fn pushing_clears_redo() {
        let mut d = Document::new();
        d.push(rect_shape(), style());
        d.undo();
        d.push(rect_shape(), style());
        assert!(!d.can_redo());
    }

    #[test]
    fn ids_are_not_reused_after_undo() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.undo();
        let b = d.push(rect_shape(), style());
        assert!(b > a);
    }

    #[test]
    fn axis_lock_snaps_to_dominant_axis() {
        let a = PointF::new(10.0, 10.0);
        assert_eq!(
            axis_lock(a, PointF::new(100.0, 20.0)),
            PointF::new(100.0, 10.0)
        );
        assert_eq!(
            axis_lock(a, PointF::new(20.0, 100.0)),
            PointF::new(10.0, 100.0)
        );
    }

    #[test]
    fn arrow_head_points_at_the_tip() {
        let g = arrow_geometry(PointF::new(0.0, 0.0), PointF::new(100.0, 0.0), 2.0).unwrap();
        assert_eq!(g.head[0], PointF::new(100.0, 0.0));
        assert!(g.head[1].x < 100.0 && g.head[2].x < 100.0);
        assert!(
            (g.head[1].y + g.head[2].y).abs() < 1e-4,
            "head is symmetric"
        );
    }

    #[test]
    fn arrow_outline_is_one_polygon_around_the_shaft() {
        let o = arrow_outline(PointF::new(0.0, 0.0), PointF::new(100.0, 0.0), 4.0).unwrap();
        let near = |p: PointF, x: f32, y: f32| (p.x - x).abs() < 1e-3 && (p.y - y).abs() < 1e-3;
        assert!(near(o[0], 0.0, 2.0) && near(o[6], 0.0, -2.0), "flat tail");
        assert!(
            near(o[1], 84.0, 2.0) && near(o[5], 84.0, -2.0),
            "shaft meets the head"
        );
        assert!(near(o[3], 100.0, 0.0), "tip");
        assert!(
            o[2].y > 2.0 && o[4].y < -2.0,
            "the head is wider than the shaft"
        );
    }

    #[test]
    fn arrow_outline_shaft_never_exceeds_the_head() {
        let o = arrow_outline(PointF::new(0.0, 0.0), PointF::new(10.0, 0.0), 40.0).unwrap();
        assert!(o[1].y.abs() <= o[2].y.abs() + 1e-4);
    }

    #[test]
    fn arrow_head_shrinks_for_short_arrows() {
        let g = arrow_geometry(PointF::new(0.0, 0.0), PointF::new(10.0, 0.0), 8.0).unwrap();
        assert!(g.head[1].x >= 10.0 - 10.0 * 0.6 - 1e-3);
    }

    #[test]
    fn zero_length_arrow_has_no_geometry() {
        assert!(arrow_geometry(PointF::new(5.0, 5.0), PointF::new(5.0, 5.0), 2.0).is_none());
    }

    #[test]
    fn freehand_drops_close_points() {
        let mut f = FreehandBuilder::new(PointF::new(0.0, 0.0), 2.0);
        assert!(!f.add(PointF::new(1.0, 0.0)));
        assert!(f.add(PointF::new(3.0, 0.0)));
        assert_eq!(f.points().len(), 2);
    }

    #[test]
    fn text_editor_inserts_and_deletes_at_caret() {
        let mut e = TextEditor::new();
        e.insert_str("héllo");
        assert_eq!(e.caret(), 5);
        e.left();
        e.left();
        e.insert_char('X');
        assert_eq!(e.text(), "hélXlo");
        e.backspace();
        e.delete();
        assert_eq!(e.text(), "hélo");
        e.home();
        e.delete();
        assert_eq!(e.text(), "élo");
    }

    #[test]
    fn text_editor_handles_lines_and_bounds() {
        let mut e = TextEditor::new();
        e.insert_str("ab\r\ncd");
        assert_eq!(e.text(), "ab\ncd");
        e.home();
        assert_eq!(e.caret(), 3);
        e.left();
        e.home();
        assert_eq!(e.caret(), 0);
        e.end();
        assert_eq!(e.caret(), 2);
        e.right();
        e.right();
        e.right();
        e.right();
        e.right();
        assert_eq!(e.caret(), 5);
        e.backspace();
        e.backspace();
        e.backspace();
        e.backspace();
        e.backspace();
        e.backspace();
        assert!(e.is_empty());
    }
}
