//! Annotation model: shapes, styles, undo/redo and the geometry helpers used to draw them.

use crate::color::Rgba;
use crate::geometry::{PointF, RectF};

/// The tools shown in the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Move/resize the selection and move annotations.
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
    /// Whether this tool draws a frame, fill or effect over a selectable area form.
    pub fn is_area(self) -> bool {
        matches!(self, Self::Rect | Self::Block | Self::Blur | Self::Pixelate)
    }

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

/// Contour used by frame, fill, blur and pixelate tools.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AreaForm {
    #[default]
    Rectangle,
    Oval,
    Triangle(Triangle),
}

impl AreaForm {
    /// Next contour offered by the shape selector.
    pub fn next(self) -> Self {
        match self {
            Self::Rectangle => Self::Oval,
            Self::Oval => Self::Triangle(Triangle::UPRIGHT),
            Self::Triangle(_) => Self::Rectangle,
        }
    }

    /// Name used by the toolbar and layer list.
    pub fn name(self) -> &'static str {
        match self {
            Self::Rectangle => "Rectangle",
            Self::Oval => "Oval",
            Self::Triangle(_) => "Triangle",
        }
    }
}

/// Vertices relative to the area's rectangle, so moving or copying the area moves all three.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle([PointF; 3]);

impl Triangle {
    /// The initial triangle, pointing up.
    pub const UPRIGHT: Self = Self([
        PointF::new(0.5, 0.0),
        PointF::new(1.0, 1.0),
        PointF::new(0.0, 1.0),
    ]);

    /// Local pixel coordinates before applying the annotation's rotation.
    pub fn vertices(self, rect: RectF) -> [PointF; 3] {
        self.0.map(|p| {
            PointF::new(
                rect.left + rect.width() * p.x,
                rect.top + rect.height() * p.y,
            )
        })
    }

    /// Refits the rectangle after editing a vertex. Collinear and coincident points stay editable.
    pub(crate) fn fit(points: [PointF; 3]) -> (Self, RectF) {
        let r = points_bounds(&points, 0.0);
        let unit = |offset, extent| if extent == 0.0 { 0.5 } else { offset / extent };
        (
            Self(points.map(|p| {
                PointF::new(unit(p.x - r.left, r.width()), unit(p.y - r.top, r.height()))
            })),
            r,
        )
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
        /// Top-left corner of the text.
        pos: PointF,
        text: String,
        font: FontSpec,
        /// Width and height of the laid-out text, measured by the renderer when the text was
        /// typed; it lets hit-testing and bounds work without a text engine.
        size: (f32, f32),
    },
}

impl Shape {
    /// The tool that draws this kind of shape.
    pub fn tool(&self) -> Tool {
        match self {
            Shape::Rect(_) => Tool::Rect,
            Shape::Block(_) => Tool::Block,
            Shape::Blur { .. } => Tool::Blur,
            Shape::Pixelate { .. } => Tool::Pixelate,
            Shape::Line { .. } => Tool::Line,
            Shape::Arrow { .. } => Tool::Arrow,
            Shape::Free(_) => Tool::Free,
            Shape::Text { .. } => Tool::Text,
        }
    }

    /// Moves the shape by `(dx, dy)` pixels.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Shape::Rect(r) | Shape::Block(r) => *r = r.translate(dx, dy),
            Shape::Blur { rect, .. } | Shape::Pixelate { rect, .. } => {
                *rect = rect.translate(dx, dy);
            }
            Shape::Line { a, b } | Shape::Arrow { a, b } => {
                *a = a.translate(dx, dy);
                *b = b.translate(dx, dy);
            }
            Shape::Free(points) => {
                for p in points {
                    *p = p.translate(dx, dy);
                }
            }
            Shape::Text { pos, .. } => *pos = pos.translate(dx, dy),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// Unique, monotonically increasing; lets the renderer cache geometry.
    pub id: u64,
    pub shape: Shape,
    pub style: Style,
    /// Local outline for area tools.
    pub form: AreaForm,
    /// Clockwise rotation in degrees about the center of the unrotated bounds.
    pub rotation: i32,
}

impl Annotation {
    /// Axis-aligned extent in screen coordinates, including the pen width.
    pub fn bounds(&self) -> RectF {
        self.local_bounds().rotated_bounds(self.rotation)
    }

    /// Extent before rotating, used for the rotation center and local-space editing.
    pub fn local_bounds(&self) -> RectF {
        self.shape.local_bounds(self.style)
    }
}

impl Shape {
    pub(crate) fn local_bounds(&self, style: Style) -> RectF {
        let pad = style.width / 2.0;
        match self {
            Shape::Rect(r) => RectF::new(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad),
            Shape::Block(r) => *r,
            Shape::Blur { rect, .. } | Shape::Pixelate { rect, .. } => *rect,
            Shape::Line { a, b } => points_bounds(&[*a, *b], pad),
            Shape::Arrow { a, b } => match arrow_outline(*a, *b, style.width) {
                Some(outline) => points_bounds(&outline, 0.0),
                None => points_bounds(&[*a, *b], pad),
            },
            Shape::Free(points) => points_bounds(points, pad),
            Shape::Text { pos, size, .. } => {
                RectF::new(pos.x, pos.y, pos.x + size.0, pos.y + size.1)
            }
        }
    }
}

/// One property of the pen or the font, applied to an annotation that was drawn earlier.
#[derive(Clone, Debug, PartialEq)]
pub enum Restyle {
    /// Absolute clockwise orientation.
    Rotation(i32),
    /// A new color, alpha included.
    Color(Rgba),
    /// A new alpha; the color keeps its red, green and blue.
    Alpha(u8),
    /// A new pen width.
    Width(f32),
    BlurRadius(f32),
    /// A new size of the cells of a pixelate.
    PixelateBlock(f32),
    /// A new font and text color; `size` is the size of the text laid out in that font, which
    /// only the renderer can measure.
    Font {
        font: FontSpec,
        color: Rgba,
        size: (f32, f32),
    },
}

impl Annotation {
    /// The color the annotation is drawn in; blur and pixelate have none.
    pub fn color(&self) -> Option<Rgba> {
        match self.shape {
            Shape::Blur { .. } | Shape::Pixelate { .. } => None,
            _ => Some(self.style.color),
        }
    }

    /// The pen width, for the shapes that are drawn with a pen.
    pub fn stroke_width(&self) -> Option<f32> {
        match self.shape {
            Shape::Rect(_) | Shape::Line { .. } | Shape::Arrow { .. } | Shape::Free(_) => {
                Some(self.style.width)
            }
            _ => None,
        }
    }

    /// The annotation with `change` applied, or `None` if the change means nothing for this
    /// kind of annotation (a pen width for a block, a font for a rectangle).
    pub fn restyled(&self, change: &Restyle) -> Option<Annotation> {
        let mut a = self.clone();
        a.apply_style(change).then_some(a)
    }

    fn apply_style(&mut self, change: &Restyle) -> bool {
        let colored = self.color().is_some();
        let stroked = self.stroke_width().is_some();
        match (change, &mut self.shape) {
            (Restyle::Rotation(degrees), _) => self.rotation = *degrees,
            (Restyle::Color(color), _) if colored => self.style.color = *color,
            (Restyle::Alpha(alpha), _) if colored => {
                self.style.color = self.style.color.with_alpha(*alpha);
            }
            (Restyle::Width(width), _) if stroked => {
                self.style.width = *width;
            }
            (Restyle::BlurRadius(r), Shape::Blur { radius, .. }) => *radius = *r,
            (Restyle::PixelateBlock(b), Shape::Pixelate { block, .. }) => *block = *b,
            (
                Restyle::Font { font, color, size },
                Shape::Text {
                    font: old_font,
                    size: old_size,
                    ..
                },
            ) => {
                *old_font = font.clone();
                *old_size = *size;
                self.style.color = *color;
            }
            _ => return false,
        }
        true
    }
}

/// The smallest rectangle around `points`, grown by `pad` on every side.
pub(crate) fn points_bounds(points: &[PointF], pad: f32) -> RectF {
    let first = points.first().copied().unwrap_or_default();
    let (mut l, mut t, mut r, mut b) = (first.x, first.y, first.x, first.y);
    for p in points {
        l = l.min(p.x);
        t = t.min(p.y);
        r = r.max(p.x);
        b = b.max(p.y);
    }
    RectF::new(l - pad, t - pad, r + pad, b + pad)
}

/// A move of one annotation, as it is remembered for undo and redo.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Move {
    id: u64,
    dx: f32,
    dy: f32,
    /// Made with the keyboard: further nudges of the same annotation join this step.
    nudge: bool,
}

/// One step of the history. Undo reverts it and moves it to the redo stack; redo applies it
/// again and moves it back.
#[derive(Debug)]
enum Change {
    /// The annotation was appended.
    Added(Annotation),
    /// The annotation was taken out of the list, where it had been at `index`.
    Removed {
        index: usize,
        annotation: Annotation,
    },
    Moved(Move),
    /// The annotation was replaced by another version of itself: other points, other text.
    Edited {
        before: Annotation,
        after: Annotation,
    },
    /// The annotation moved from the z position `from` to `to` (0 is the back).
    Reordered {
        id: u64,
        from: usize,
        to: usize,
    },
}

fn position(items: &[Annotation], id: u64) -> Option<usize> {
    items.iter().position(|a| a.id == id)
}

/// Takes the annotation with `id` out of its place and puts it at `to` (clamped to the list).
fn relocate(items: &mut Vec<Annotation>, id: u64, to: usize) {
    if let Some(from) = position(items, id) {
        let annotation = items.remove(from);
        items.insert(to.min(items.len()), annotation);
    }
}

/// Puts `version` in the place of the annotation with the same id.
fn replace_version(items: &mut [Annotation], version: &Annotation) {
    if let Some(slot) = items.iter_mut().find(|a| a.id == version.id) {
        *slot = version.clone();
    }
}

impl Change {
    fn revert(&mut self, items: &mut Vec<Annotation>) {
        match self {
            Change::Added(a) => {
                if let Some(i) = position(items, a.id) {
                    *a = items.remove(i);
                }
            }
            Change::Removed { index, annotation } => {
                items.insert((*index).min(items.len()), annotation.clone());
            }
            Change::Moved(m) => {
                shift(items, m.id, -m.dx, -m.dy);
            }
            Change::Edited { before, .. } => replace_version(items, before),
            Change::Reordered { id, from, .. } => relocate(items, *id, *from),
        }
    }

    fn apply(&mut self, items: &mut Vec<Annotation>) {
        match self {
            Change::Added(a) => items.push(a.clone()),
            Change::Removed { index, annotation } => {
                if let Some(i) = position(items, annotation.id) {
                    *index = i;
                    *annotation = items.remove(i);
                }
            }
            Change::Moved(m) => {
                shift(items, m.id, m.dx, m.dy);
            }
            Change::Edited { after, .. } => replace_version(items, after),
            Change::Reordered { id, to, .. } => relocate(items, *id, *to),
        }
    }
}

fn shift(items: &mut [Annotation], id: u64, dx: f32, dy: f32) -> bool {
    match items.iter_mut().find(|a| a.id == id) {
        Some(a) => {
            a.shape.translate(dx, dy);
            true
        }
        None => false,
    }
}

/// The list of committed annotations with undo and redo.
///
/// Every change is its own undo step: adding, duplicating, deleting, moving, reordering, and
/// editing the points or the text of an annotation. The list is also the z order: the first
/// annotation is at the back and the last one covers everything else. Annotations keep their
/// place when they are moved or edited, and a deleted one returns to its place on undo.
#[derive(Debug, Default)]
pub struct Document {
    items: Vec<Annotation>,
    undo: Vec<Change>,
    redo: Vec<Change>,
    next_id: u64,
}

impl Document {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[Annotation] {
        &self.items
    }

    /// The annotation with `id`, if it is part of the document.
    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.items.iter().find(|a| a.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Appends an annotation and clears the redo stack. Returns the new id.
    pub fn push(&mut self, shape: Shape, style: Style) -> u64 {
        self.push_with_form(shape, style, AreaForm::Rectangle)
    }

    /// Appends a drawing with its chosen area contour.
    pub fn push_with_form(&mut self, shape: Shape, style: Style, form: AreaForm) -> u64 {
        self.append(Annotation {
            id: 0,
            form: if shape.tool().is_area() {
                form
            } else {
                AreaForm::Rectangle
            },
            rotation: 0,
            shape,
            style,
        })
    }

    fn append(&mut self, mut annotation: Annotation) -> u64 {
        self.next_id += 1;
        annotation.id = self.next_id;
        self.items.push(annotation.clone());
        self.undo.push(Change::Added(annotation));
        self.redo.clear();
        self.next_id
    }

    /// Takes an annotation out of the document; undo puts it back where it was.
    pub fn remove(&mut self, id: u64) -> bool {
        let Some(index) = position(&self.items, id) else {
            return false;
        };
        let annotation = self.items.remove(index);
        self.undo.push(Change::Removed { index, annotation });
        self.redo.clear();
        true
    }

    /// Adds a copy of an annotation, moved by `(dx, dy)`, on top of everything. Returns the id
    /// of the copy.
    pub fn duplicate(&mut self, id: u64, dx: f32, dy: f32) -> Option<u64> {
        let mut copy = self.get(id)?.clone();
        copy.shape.translate(dx, dy);
        Some(self.append(copy))
    }

    /// Gives an annotation another shape and style as one undo step. Returns `false` if there
    /// is no such annotation or nothing changes.
    pub fn replace(&mut self, id: u64, shape: Shape, style: Style) -> bool {
        let Some(before) = self.get(id).cloned() else {
            return false;
        };
        if let Some(a) = self.items.iter_mut().find(|a| a.id == id) {
            a.shape = shape;
            a.style = style;
        }
        self.record_edit(before)
    }

    /// Changes the shape of an annotation without touching the history, for the feedback
    /// while its points are dragged. [`Document::record_edit`] makes the result one undo step.
    pub fn set_geometry_live(&mut self, id: u64, shape: Shape, form: AreaForm) -> bool {
        match self.items.iter_mut().find(|a| a.id == id) {
            Some(a) => {
                a.shape = shape;
                a.form = form;
                true
            }
            None => false,
        }
    }

    /// Remembers the difference between `before` and the annotation as it is now as one undo
    /// step. Returns `false` if nothing differs.
    pub fn record_edit(&mut self, before: Annotation) -> bool {
        let Some(after) = self.get(before.id).cloned() else {
            return false;
        };
        if after == before {
            return false;
        }
        self.undo.push(Change::Edited { before, after });
        self.redo.clear();
        true
    }

    /// Applies a style change without touching the history, for the feedback while a slider is
    /// dragged; [`Document::record_edit`] makes the result one undo step. Returns `false` if
    /// the change means nothing for that annotation.
    pub fn restyle_live(&mut self, id: u64, change: &Restyle) -> bool {
        let Some(slot) = self.items.iter_mut().find(|a| a.id == id) else {
            return false;
        };
        slot.apply_style(change)
    }

    /// Applies a style change as one undo step. Returns `false` if the change means nothing
    /// for that annotation or does not change it.
    pub fn restyle(&mut self, id: u64, change: &Restyle) -> bool {
        let Some(before) = self.get(id).cloned() else {
            return false;
        };
        self.restyle_live(id, change) && self.record_edit(before)
    }

    fn shift(&mut self, id: u64, dx: f32, dy: f32) -> bool {
        shift(&mut self.items, id, dx, dy)
    }

    /// The z position of an annotation: 0 is the back, `items().len() - 1` the front.
    pub fn z_index(&self, id: u64) -> Option<usize> {
        position(&self.items, id)
    }

    /// Moves an annotation to the z position `to` (clamped to the list) as one undo step.
    /// Returns `false` if there is no such annotation or it is there already.
    pub fn move_to(&mut self, id: u64, to: usize) -> bool {
        let Some(from) = position(&self.items, id) else {
            return false;
        };
        let to = to.min(self.items.len() - 1);
        if from == to {
            return false;
        }
        relocate(&mut self.items, id, to);
        self.undo.push(Change::Reordered { id, from, to });
        self.redo.clear();
        true
    }

    /// One step towards the front.
    pub fn raise(&mut self, id: u64) -> bool {
        match self.z_index(id) {
            Some(z) => self.move_to(id, z + 1),
            None => false,
        }
    }

    /// One step towards the back.
    pub fn lower(&mut self, id: u64) -> bool {
        match self.z_index(id) {
            Some(z) if z > 0 => self.move_to(id, z - 1),
            _ => false,
        }
    }

    /// Above everything else.
    pub fn to_front(&mut self, id: u64) -> bool {
        self.move_to(id, usize::MAX)
    }

    /// Below everything else.
    pub fn to_back(&mut self, id: u64) -> bool {
        self.move_to(id, 0)
    }

    /// Moves an annotation as one undo step. Returns `false` if nothing moved.
    pub fn translate(&mut self, id: u64, dx: f32, dy: f32) -> bool {
        if !self.translate_live(id, dx, dy) {
            return false;
        }
        self.record_translation(id, dx, dy);
        true
    }

    /// Moves an annotation by one keyboard nudge. Successive nudges of the same annotation
    /// are a single undo step, so holding an arrow key does not fill the history.
    pub fn nudge(&mut self, id: u64, dx: f32, dy: f32) -> bool {
        if !self.translate_live(id, dx, dy) {
            return false;
        }
        self.redo.clear();
        match self.undo.last_mut() {
            Some(Change::Moved(m)) if m.nudge && m.id == id => {
                m.dx += dx;
                m.dy += dy;
            }
            _ => self.undo.push(Change::Moved(Move {
                id,
                dx,
                dy,
                nudge: true,
            })),
        }
        true
    }

    /// Moves an annotation without touching the history, for the feedback while it is dragged.
    /// Once the drag is over, [`Document::record_translation`] makes the total one undo step.
    pub fn translate_live(&mut self, id: u64, dx: f32, dy: f32) -> bool {
        (dx != 0.0 || dy != 0.0) && self.shift(id, dx, dy)
    }

    /// Remembers that the annotation was moved by `(dx, dy)` in total (with
    /// [`Document::translate_live`]) as one undo step.
    pub fn record_translation(&mut self, id: u64, dx: f32, dy: f32) {
        if (dx != 0.0 || dy != 0.0) && self.get(id).is_some() {
            self.undo.push(Change::Moved(Move {
                id,
                dx,
                dy,
                nudge: false,
            }));
            self.redo.clear();
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut change) = self.undo.pop() else {
            return false;
        };
        change.revert(&mut self.items);
        self.redo.push(change);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut change) = self.redo.pop() else {
            return false;
        };
        change.apply(&mut self.items);
        self.undo.push(change);
        true
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.undo.clear();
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

    fn first_rect(d: &Document, id: u64) -> RectF {
        match d.get(id).map(|a| &a.shape) {
            Some(Shape::Rect(r)) => *r,
            other => panic!("no rectangle with id {id}: {other:?}"),
        }
    }

    #[test]
    fn every_shape_moves_with_translate() {
        let (dx, dy) = (5.0, -3.0);
        let p = |x: f32, y: f32| PointF::new(x, y);
        let mut shapes = vec![
            (rect_shape(), Shape::Rect(RectF::new(5.0, -3.0, 15.0, 7.0))),
            (
                Shape::Block(RectF::new(1.0, 1.0, 2.0, 2.0)),
                Shape::Block(RectF::new(6.0, -2.0, 7.0, -1.0)),
            ),
            (
                Shape::Blur {
                    rect: RectF::new(1.0, 1.0, 2.0, 2.0),
                    radius: 4.0,
                },
                Shape::Blur {
                    rect: RectF::new(6.0, -2.0, 7.0, -1.0),
                    radius: 4.0,
                },
            ),
            (
                Shape::Pixelate {
                    rect: RectF::new(1.0, 1.0, 2.0, 2.0),
                    block: 4.0,
                },
                Shape::Pixelate {
                    rect: RectF::new(6.0, -2.0, 7.0, -1.0),
                    block: 4.0,
                },
            ),
            (
                Shape::Line {
                    a: p(0.0, 0.0),
                    b: p(1.0, 1.0),
                },
                Shape::Line {
                    a: p(5.0, -3.0),
                    b: p(6.0, -2.0),
                },
            ),
            (
                Shape::Arrow {
                    a: p(0.0, 0.0),
                    b: p(1.0, 1.0),
                },
                Shape::Arrow {
                    a: p(5.0, -3.0),
                    b: p(6.0, -2.0),
                },
            ),
            (
                Shape::Free(vec![p(0.0, 0.0), p(2.0, 2.0)]),
                Shape::Free(vec![p(5.0, -3.0), p(7.0, -1.0)]),
            ),
            (
                Shape::Text {
                    pos: p(10.0, 10.0),
                    text: "hi".into(),
                    font: FontSpec::default(),
                    size: (20.0, 10.0),
                },
                Shape::Text {
                    pos: p(15.0, 7.0),
                    text: "hi".into(),
                    font: FontSpec::default(),
                    size: (20.0, 10.0),
                },
            ),
        ];
        for (shape, expected) in &mut shapes {
            shape.translate(dx, dy);
            assert_eq!(shape, expected);
        }
    }

    #[test]
    fn moving_is_an_undoable_step_and_keeps_the_order() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        assert!(d.translate(a, 7.0, 2.0));
        assert_eq!(first_rect(&d, a), RectF::new(7.0, 2.0, 17.0, 12.0));
        assert_eq!(first_rect(&d, b), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(
            d.items().iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![a, b]
        );

        assert!(d.undo());
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(d.items().len(), 2, "the move was undone, not the drawing");
        assert!(d.redo());
        assert_eq!(first_rect(&d, a), RectF::new(7.0, 2.0, 17.0, 12.0));
    }

    #[test]
    fn undoing_back_through_moves_and_drawings_restores_every_position() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.translate(a, 10.0, 0.0);
        let b = d.push(rect_shape(), style());
        d.translate(b, 0.0, 20.0);
        d.translate(a, 1.0, 1.0);

        assert!(d.undo() && d.undo());
        assert_eq!(first_rect(&d, b), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert!(d.undo(), "removes the second drawing");
        assert!(d.get(b).is_none());
        assert_eq!(first_rect(&d, a), RectF::new(10.0, 0.0, 20.0, 10.0));

        assert!(
            d.redo(),
            "brings the second drawing back where it was drawn"
        );
        assert_eq!(first_rect(&d, b), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert!(d.redo());
        assert_eq!(first_rect(&d, b), RectF::new(0.0, 20.0, 10.0, 30.0));
        assert!(d.redo());
        assert_eq!(first_rect(&d, a), RectF::new(11.0, 1.0, 21.0, 11.0));
        assert!(!d.redo());

        while d.undo() {}
        assert!(d.is_empty());
        assert!(!d.can_undo());
    }

    #[test]
    fn a_new_edit_clears_the_redo_steps_of_moves() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.translate(a, 4.0, 0.0);
        d.undo();
        assert!(d.can_redo());
        d.translate(a, 0.0, 4.0);
        assert!(!d.can_redo());
        d.undo();
        d.nudge(a, 1.0, 0.0);
        assert!(!d.can_redo());
    }

    #[test]
    fn moving_nothing_or_a_missing_annotation_changes_nothing() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.undo();
        d.redo();
        assert!(!d.translate(a, 0.0, 0.0));
        assert!(!d.translate(99, 1.0, 1.0));
        assert!(!d.nudge(99, 1.0, 1.0));
        d.record_translation(99, 1.0, 1.0);
        d.record_translation(a, 0.0, 0.0);
        assert!(d.undo(), "only the drawing is in the history");
        assert!(!d.can_undo());
    }

    #[test]
    fn successive_nudges_of_one_annotation_are_one_step() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        d.nudge(b, 1.0, 0.0);
        d.nudge(b, 1.0, 0.0);
        d.nudge(b, 0.0, 10.0);
        assert_eq!(first_rect(&d, b), RectF::new(2.0, 10.0, 12.0, 20.0));
        // Another annotation starts a new step, and so does a move with the mouse.
        d.nudge(a, 5.0, 0.0);
        d.translate(a, 0.0, 5.0);
        d.nudge(a, 1.0, 0.0);

        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(5.0, 5.0, 15.0, 15.0));
        d.undo();
        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        d.undo();
        assert_eq!(first_rect(&d, b), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert!(d.redo());
        assert_eq!(first_rect(&d, b), RectF::new(2.0, 10.0, 12.0, 20.0));
    }

    #[test]
    fn a_live_drag_is_recorded_as_one_step() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        assert!(d.translate_live(a, 3.0, 0.0));
        assert!(d.translate_live(a, 4.0, 1.0));
        assert!(!d.translate_live(a, 0.0, 0.0));
        d.record_translation(a, 7.0, 1.0);
        assert_eq!(first_rect(&d, a), RectF::new(7.0, 1.0, 17.0, 11.0));
        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert!(d.can_undo(), "the drawing itself is still there to undo");
    }

    fn ids(d: &Document) -> Vec<u64> {
        d.items().iter().map(|x| x.id).collect()
    }

    fn text_shape(text: &str) -> Shape {
        Shape::Text {
            pos: PointF::new(5.0, 5.0),
            text: text.into(),
            font: FontSpec::default(),
            size: (40.0, 20.0),
        }
    }

    #[test]
    fn a_removed_annotation_returns_to_its_place_on_undo() {
        let mut d = Document::new();
        let (a, b, c) = (
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
        );
        assert!(d.remove(b));
        assert_eq!(ids(&d), vec![a, c]);
        assert!(d.get(b).is_none());

        assert!(d.undo());
        assert_eq!(ids(&d), vec![a, b, c], "back between its neighbours");
        assert!(d.redo());
        assert_eq!(ids(&d), vec![a, c]);
        assert!(!d.remove(b), "it is gone already");
    }

    #[test]
    fn removing_keeps_the_moves_of_the_annotation_in_the_history() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.translate(a, 5.0, 0.0);
        d.remove(a);
        assert!(d.is_empty());
        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(5.0, 0.0, 15.0, 10.0));
        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        d.undo();
        assert!(d.is_empty());
        // Redo replays all three steps in order.
        assert!(d.redo() && d.redo());
        assert_eq!(first_rect(&d, a), RectF::new(5.0, 0.0, 15.0, 10.0));
        assert!(d.redo());
        assert!(d.is_empty());
        assert!(!d.redo());
    }

    #[test]
    fn removing_clears_the_redo_steps() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        d.undo();
        assert!(d.can_redo());
        d.remove(a);
        assert!(!d.can_redo());
        assert!(d.get(b).is_none());
    }

    #[test]
    fn a_duplicate_is_a_new_annotation_on_top_and_one_undo_step() {
        let mut d = Document::new();
        let a = d.push(
            rect_shape(),
            Style {
                color: Rgba::RED,
                width: 5.0,
            },
        );
        let b = d.push(rect_shape(), style());
        let copy = d.duplicate(a, 10.0, 12.0).expect("a exists");
        assert!(copy > b);
        assert_eq!(ids(&d), vec![a, b, copy]);
        assert_eq!(first_rect(&d, copy), RectF::new(10.0, 12.0, 20.0, 22.0));
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(d.get(copy).map(|x| x.style.width), Some(5.0));

        d.translate(copy, 1.0, 1.0);
        assert!(d.undo() && d.undo());
        assert_eq!(ids(&d), vec![a, b]);
        assert!(d.redo());
        assert_eq!(first_rect(&d, copy), RectF::new(10.0, 12.0, 20.0, 22.0));
        assert_eq!(d.duplicate(99, 1.0, 1.0), None);
    }

    #[test]
    fn a_duplicate_clears_the_redo_steps() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.translate(a, 1.0, 0.0);
        d.undo();
        d.duplicate(a, 5.0, 5.0);
        assert!(!d.can_redo());
    }

    #[test]
    fn replacing_is_one_undoable_step_that_keeps_the_place() {
        let mut d = Document::new();
        let a = d.push(text_shape("old"), style());
        let b = d.push(rect_shape(), style());
        let wider = Style {
            color: Rgba::RED,
            width: 9.0,
        };
        assert!(d.replace(a, text_shape("new text"), wider));
        assert_eq!(ids(&d), vec![a, b]);
        assert_eq!(d.get(a).map(|x| &x.shape), Some(&text_shape("new text")));
        assert_eq!(d.get(a).map(|x| x.style), Some(wider));

        assert!(d.undo());
        assert_eq!(d.get(a).map(|x| &x.shape), Some(&text_shape("old")));
        assert_eq!(d.get(a).map(|x| x.style), Some(style()));
        assert!(d.redo());
        assert_eq!(d.get(a).map(|x| &x.shape), Some(&text_shape("new text")));
    }

    #[test]
    fn replacing_with_the_same_or_for_a_missing_annotation_changes_nothing() {
        let mut d = Document::new();
        let a = d.push(text_shape("same"), style());
        assert!(!d.replace(a, text_shape("same"), style()));
        assert!(!d.replace(99, text_shape("x"), style()));
        assert!(d.undo(), "only the drawing is in the history");
        assert!(!d.can_undo());
    }

    #[test]
    fn a_live_reshape_is_recorded_as_one_step() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let before = d.get(a).cloned().expect("a exists");
        assert!(d.set_geometry_live(
            a,
            Shape::Rect(RectF::new(0.0, 0.0, 20.0, 10.0)),
            AreaForm::Rectangle
        ));
        assert!(d.set_geometry_live(
            a,
            Shape::Rect(RectF::new(0.0, 0.0, 30.0, 40.0)),
            AreaForm::Rectangle
        ));
        assert!(!d.set_geometry_live(99, rect_shape(), AreaForm::Rectangle));
        assert!(d.record_edit(before.clone()));
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 30.0, 40.0));

        d.undo();
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 10.0, 10.0));
        assert!(d.can_undo(), "the drawing itself is still there to undo");
        d.redo();
        assert_eq!(first_rect(&d, a), RectF::new(0.0, 0.0, 30.0, 40.0));

        // Dragging back to the start is not a change.
        d.set_geometry_live(a, rect_shape(), AreaForm::Rectangle);
        let unchanged = d.get(a).cloned().expect("a exists");
        assert!(!d.record_edit(unchanged));
        assert!(!d.record_edit(Annotation { id: 99, ..before }));
    }

    fn all_shapes() -> Vec<Shape> {
        let r = RectF::new(0.0, 0.0, 10.0, 10.0);
        let (a, b) = (PointF::new(0.0, 0.0), PointF::new(9.0, 4.0));
        vec![
            Shape::Rect(r),
            Shape::Block(r),
            Shape::Blur {
                rect: r,
                radius: 10.0,
            },
            Shape::Pixelate {
                rect: r,
                block: 10.0,
            },
            Shape::Line { a, b },
            Shape::Arrow { a, b },
            Shape::Free(vec![a, b]),
            text_shape("hi"),
        ]
    }

    #[test]
    fn duplicate_and_history_keep_the_contour_and_angle() {
        let mut d = Document::new();
        let id = d.push_with_form(
            Shape::Block(RectF::new(1.0, 2.0, 22.0, 14.0)),
            style(),
            AreaForm::Triangle(Triangle::UPRIGHT),
        );
        let before = d.get(id).unwrap().clone();
        let (triangle, rect) = Triangle::fit([
            PointF::new(-8.0, 7.0),
            PointF::new(22.0, 14.0),
            PointF::new(1.0, 14.0),
        ]);
        let edited = AreaForm::Triangle(triangle);
        assert!(d.set_geometry_live(id, Shape::Block(rect), edited));
        assert!(d.record_edit(before.clone()));
        assert!(d.restyle(id, &Restyle::Rotation(-37)));
        let copy = d.duplicate(id, 4.0, 5.0).unwrap();
        let copied = d.get(copy).unwrap().clone();
        assert_eq!((copied.form, copied.rotation), (edited, -37));
        assert!(d.undo() && d.undo());
        assert_eq!(d.get(id).unwrap().rotation, 0);
        assert!(d.undo());
        assert_eq!(d.get(id), Some(&before));
        assert!(d.redo() && d.redo() && d.redo());
        assert_eq!(d.get(copy), Some(&copied));
    }

    #[test]
    fn a_change_applies_only_to_the_shapes_it_means_something_for() {
        let green = Rgba::new(0, 255, 0, 255);
        let applies = |change: &Restyle| -> Vec<Tool> {
            all_shapes()
                .into_iter()
                .map(|shape| Annotation {
                    form: AreaForm::Rectangle,
                    rotation: 0,
                    id: 1,
                    shape,
                    style: style(),
                })
                .filter(|a| a.restyled(change).is_some())
                .map(|a| a.shape.tool())
                .collect()
        };
        let no_blur_or_pixelate = vec![
            Tool::Rect,
            Tool::Block,
            Tool::Line,
            Tool::Arrow,
            Tool::Free,
            Tool::Text,
        ];
        assert_eq!(applies(&Restyle::Color(green)), no_blur_or_pixelate);
        assert_eq!(applies(&Restyle::Alpha(10)), no_blur_or_pixelate);
        assert_eq!(
            applies(&Restyle::Width(7.0)),
            vec![Tool::Rect, Tool::Line, Tool::Arrow, Tool::Free]
        );
        assert_eq!(applies(&Restyle::BlurRadius(3.0)), vec![Tool::Blur]);
        assert_eq!(applies(&Restyle::PixelateBlock(3.0)), vec![Tool::Pixelate]);
        let font = Restyle::Font {
            font: FontSpec::default(),
            color: green,
            size: (1.0, 1.0),
        };
        assert_eq!(applies(&font), vec![Tool::Text]);
    }

    #[test]
    fn restyling_changes_the_look_and_nothing_else() {
        let a = Annotation {
            id: 4,
            form: AreaForm::Rectangle,
            rotation: 0,
            shape: Shape::Line {
                a: PointF::new(1.0, 2.0),
                b: PointF::new(30.0, 40.0),
            },
            style: Style {
                color: Rgba::new(10, 20, 30, 255),
                width: 2.0,
            },
        };
        let wider = a
            .restyled(&Restyle::Width(9.0))
            .expect("a line has a width");
        assert_eq!((wider.id, &wider.shape), (4, &a.shape));
        assert_eq!(wider.style.width, 9.0);
        assert_eq!(wider.style.color, a.style.color);

        let faint = a.restyled(&Restyle::Alpha(64)).expect("a line has a color");
        assert_eq!(faint.style.color, Rgba::new(10, 20, 30, 64));
        assert_eq!(faint.style.width, 2.0);

        let green = Rgba::new(0, 255, 0, 128);
        let recolored = a
            .restyled(&Restyle::Color(green))
            .expect("a line has a color");
        assert_eq!(recolored.style.color, green);
    }

    #[test]
    fn a_font_change_replaces_font_color_and_measured_size_but_keeps_text_and_place() {
        let a = Annotation {
            id: 1,
            form: AreaForm::Rectangle,
            rotation: 0,
            shape: text_shape("keep me"),
            style: style(),
        };
        let font = FontSpec {
            family: "Consolas".into(),
            size: 30.0,
            weight: 700,
            italic: true,
            ..FontSpec::default()
        };
        let color = Rgba::new(1, 2, 3, 200);
        let b = a
            .restyled(&Restyle::Font {
                font: font.clone(),
                color,
                size: (123.0, 45.0),
            })
            .expect("a text has a font");
        let Shape::Text {
            pos,
            text,
            font: new_font,
            size,
        } = &b.shape
        else {
            panic!("still a text");
        };
        assert_eq!(
            (*pos, text.as_str(), new_font, *size),
            (PointF::new(5.0, 5.0), "keep me", &font, (123.0, 45.0))
        );
        assert_eq!(b.style.color, color);
        assert_eq!(b.bounds(), RectF::new(5.0, 5.0, 128.0, 50.0));
    }

    #[test]
    fn a_restyle_is_one_undoable_step_and_a_no_op_leaves_no_step() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let green = Rgba::new(0, 255, 0, 255);

        assert!(d.restyle(a, &Restyle::Color(green)));
        assert_eq!(d.get(a).map(|x| x.style.color), Some(green));
        assert!(!d.restyle(a, &Restyle::Color(green)), "same color");
        assert!(!d.restyle(a, &Restyle::BlurRadius(5.0)), "not a blur");
        assert!(!d.restyle(99, &Restyle::Width(5.0)), "no such annotation");

        assert!(d.undo());
        assert_eq!(d.get(a).map(|x| x.style.color), Some(Rgba::RED));
        assert!(d.redo());
        assert_eq!(d.get(a).map(|x| x.style.color), Some(green));
        assert!(d.undo() && d.undo(), "the restyle and the drawing");
        assert!(!d.can_undo());
    }

    #[test]
    fn a_live_restyle_is_recorded_as_one_step_and_keeps_the_stacking_order() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        let before = d.get(a).cloned().expect("a exists");
        for width in [3.0, 5.0, 8.0] {
            assert!(d.restyle_live(a, &Restyle::Width(width)));
        }
        assert!(!d.restyle_live(a, &Restyle::BlurRadius(1.0)));
        assert!(d.record_edit(before));
        assert_eq!(ids(&d), vec![a, b]);
        assert_eq!(d.get(a).map(|x| x.style.width), Some(8.0));

        d.undo();
        assert_eq!(d.get(a).map(|x| x.style.width), Some(2.0));
        d.redo();
        assert_eq!(d.get(a).map(|x| x.style.width), Some(8.0));
    }

    #[test]
    fn deleting_duplicating_and_editing_undo_in_reverse_order() {
        let mut d = Document::new();
        let a = d.push(text_shape("hi"), style());
        let b = d.push(rect_shape(), style());
        d.replace(a, text_shape("hello"), style());
        let copy = d.duplicate(a, 3.0, 3.0).expect("a exists");
        d.remove(b);
        d.translate(copy, 1.0, 0.0);
        let after = ids(&d);
        assert_eq!(after, vec![a, copy]);

        for _ in 0..4 {
            assert!(d.undo());
        }
        assert_eq!(ids(&d), vec![a, b]);
        assert_eq!(d.get(a).map(|x| &x.shape), Some(&text_shape("hi")));
        while d.undo() {}
        assert!(d.is_empty());
        while d.redo() {}
        assert_eq!(ids(&d), after);
        assert_eq!(d.get(a).map(|x| &x.shape), Some(&text_shape("hello")));
        assert_eq!(
            d.get(copy).map(|x| x.bounds().left),
            Some(d.get(a).map(|x| x.bounds().left).unwrap_or(0.0) + 4.0)
        );
    }

    #[test]
    fn raising_and_lowering_move_one_place_and_stop_at_the_ends() {
        let mut d = Document::new();
        let (a, b, c) = (
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
        );
        assert!(d.raise(a));
        assert_eq!(ids(&d), vec![b, a, c]);
        assert!(d.raise(a));
        assert_eq!(ids(&d), vec![b, c, a]);
        assert!(!d.raise(a), "already in front");
        assert!(d.lower(a));
        assert_eq!(ids(&d), vec![b, a, c]);
        assert!(d.lower(a));
        assert!(!d.lower(a), "already at the back");
        assert_eq!(ids(&d), vec![a, b, c]);
        assert!(!d.raise(99) && !d.lower(99) && !d.to_front(99) && !d.to_back(99));
    }

    #[test]
    fn front_and_back_jump_over_everything_in_one_step() {
        let mut d = Document::new();
        let (a, b, c) = (
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
            d.push(rect_shape(), style()),
        );
        assert!(d.to_front(a));
        assert_eq!(ids(&d), vec![b, c, a]);
        assert!(d.to_back(c));
        assert_eq!(ids(&d), vec![c, b, a]);
        assert!(!d.to_back(c) && !d.to_front(a));
        assert_eq!(d.z_index(c), Some(0));
        assert_eq!(d.z_index(a), Some(2));
        assert_eq!(d.z_index(99), None);
        assert!(d.undo());
        assert_eq!(ids(&d), vec![b, c, a]);
        assert!(d.undo());
        assert_eq!(ids(&d), vec![a, b, c]);
    }

    #[test]
    fn move_to_clamps_and_ignores_a_move_to_the_same_place() {
        let mut d = Document::new();
        let (a, b) = (d.push(rect_shape(), style()), d.push(rect_shape(), style()));
        assert!(!d.move_to(a, 0));
        assert!(d.move_to(a, 50));
        assert_eq!(ids(&d), vec![b, a]);
        assert!(!d.move_to(7, 0));
        assert!(!Document::new().move_to(1, 0));
    }

    #[test]
    fn reordering_is_undone_and_redone_between_other_changes() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        let b = d.push(rect_shape(), style());
        let c = d.push(rect_shape(), style());
        d.to_front(a);
        d.remove(b);
        d.translate(c, 5.0, 0.0);
        d.lower(a);
        let after = ids(&d);
        assert_eq!(after, vec![a, c]);

        for _ in 0..4 {
            assert!(d.undo());
        }
        assert_eq!(ids(&d), vec![a, b, c]);
        while d.undo() {}
        assert!(d.is_empty());
        while d.redo() {}
        assert_eq!(ids(&d), after);
        assert_eq!(first_rect(&d, c).left, 5.0);
    }

    #[test]
    fn a_new_reorder_clears_the_redo_stack_and_a_noop_keeps_it() {
        let mut d = Document::new();
        let a = d.push(rect_shape(), style());
        d.push(rect_shape(), style());
        d.undo();
        assert!(d.can_redo());
        assert!(!d.raise(a), "nothing to raise");
        assert!(d.can_redo());
        d.push(rect_shape(), style());
        assert!(d.to_back(d.items()[1].id));
        assert!(!d.can_redo());
    }

    #[test]
    fn bounds_include_the_pen_width() {
        let a = |shape, width| Annotation {
            form: AreaForm::Rectangle,
            rotation: 0,
            id: 1,
            shape,
            style: Style {
                color: Rgba::RED,
                width,
            },
        };
        let p = |x: f32, y: f32| PointF::new(x, y);
        assert_eq!(
            a(rect_shape(), 4.0).bounds(),
            RectF::new(-2.0, -2.0, 12.0, 12.0)
        );
        assert_eq!(
            a(Shape::Block(RectF::new(1.0, 2.0, 3.0, 4.0)), 4.0).bounds(),
            RectF::new(1.0, 2.0, 3.0, 4.0)
        );
        assert_eq!(
            a(
                Shape::Line {
                    a: p(10.0, 20.0),
                    b: p(0.0, 30.0)
                },
                2.0
            )
            .bounds(),
            RectF::new(-1.0, 19.0, 11.0, 31.0)
        );
        assert_eq!(
            a(Shape::Free(vec![p(5.0, 5.0), p(1.0, 9.0)]), 2.0).bounds(),
            RectF::new(0.0, 4.0, 6.0, 10.0)
        );
        assert_eq!(
            a(
                Shape::Text {
                    pos: p(10.0, 10.0),
                    text: "x".into(),
                    font: FontSpec::default(),
                    size: (30.0, 12.0),
                },
                1.0
            )
            .bounds(),
            RectF::new(10.0, 10.0, 40.0, 22.0)
        );
        let arrow = a(
            Shape::Arrow {
                a: p(0.0, 0.0),
                b: p(100.0, 0.0),
            },
            2.0,
        )
        .bounds();
        assert_eq!((arrow.left, arrow.right), (0.0, 100.0));
        assert!(
            arrow.top < -4.0 && arrow.bottom > 4.0,
            "the head is wider than the pen"
        );
        let dot = a(
            Shape::Arrow {
                a: p(3.0, 3.0),
                b: p(3.0, 3.0),
            },
            2.0,
        )
        .bounds();
        assert_eq!(dot, RectF::new(2.0, 2.0, 4.0, 4.0));
        assert_eq!(
            a(Shape::Free(Vec::new()), 2.0).bounds(),
            RectF::new(-1.0, -1.0, 1.0, 1.0)
        );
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
