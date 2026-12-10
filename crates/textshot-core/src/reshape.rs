//! Editing the points of an annotation after it was drawn: which points can be dragged and what
//! the shape looks like while one of them is.

use crate::annotation::{axis_lock, points_bounds, Annotation, AreaForm, Shape, Triangle};
use crate::geometry::{CursorKind, Handle, PointF, PointI, RectF};

/// A side of a rectangle has to be at least this long (in pixels) to get a handle in the middle
/// of it, so the handles of a small shape do not cover all of it.
const SIDE_HANDLE_MIN: f32 = 28.0;

/// The eight handles of a rectangle, in the order of their [`Anchor::index`]: corners first, so
/// that they win where handles overlap.
const RECT_HANDLES: [Handle; 8] = [
    Handle::NW,
    Handle::NE,
    Handle::SE,
    Handle::SW,
    Handle::N,
    Handle::E,
    Handle::S,
    Handle::W,
];

/// A point of an annotation the user can drag to change its shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// Identifies the point within its annotation; pass it to [`ReshapeDrag::begin`].
    pub index: usize,
    pub pos: PointF,
    /// The mouse cursor to show over it.
    pub cursor: CursorKind,
}

/// Stem and round grip in screen coordinates. Both painting and hit testing use this layout.
#[derive(Clone, Copy, Debug)]
pub struct RotationHandle {
    pub stem: PointF,
    pub grip: PointF,
    pub radius: f32,
}

impl RotationHandle {
    /// Places the grip above the local top edge; it turns with the drawing.
    pub fn new(a: &Annotation, scale: f32) -> Self {
        let r = a.local_bounds();
        let pivot = r.center();
        let top = PointF::new(pivot.x, r.top);
        Self {
            stem: top.rotated(pivot, a.rotation),
            grip: top.translate(0.0, -24.0 * scale).rotated(pivot, a.rotation),
            radius: 5.0 * scale,
        }
    }

    /// Allows a small margin around the visible grip.
    pub fn hits(self, p: PointF) -> bool {
        self.grip.distance(p) <= self.radius * 1.4
    }
}

/// Rotating a picked drawing about its original center without snapping to the initial click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotationDrag {
    pivot: PointF,
    initial: i32,
    start_direction: f32,
}

impl RotationDrag {
    /// Begins at the actual press position, not necessarily the exact center of the grip.
    pub fn begin(a: &Annotation, press: PointF) -> Self {
        let pivot = a.local_bounds().center();
        Self {
            pivot,
            initial: a.rotation,
            start_direction: (press.y - pivot.y).atan2(press.x - pivot.x),
        }
    }

    /// Absolute clockwise angle in slider degrees. At the pivot there is no direction.
    pub fn angle_at(self, p: PointF) -> Option<i32> {
        let (x, y) = (p.x - self.pivot.x, p.y - self.pivot.y);
        if x == 0.0 && y == 0.0 {
            return None;
        }
        let delta = (y.atan2(x) - self.start_direction).to_degrees().round() as i32;
        if delta.rem_euclid(360) == 0 {
            return Some(self.initial);
        }
        Some((self.initial + delta + 180).rem_euclid(360) - 180)
    }
}

/// The points that can be dragged: both ends of a line or an arrow, the corners and sides of a
/// rectangular or oval area (the three actual vertices for a triangle), the eight around a free-hand stroke (which
/// scales it), and four corners around text (which scale its font).
pub fn anchors(a: &Annotation) -> Vec<Anchor> {
    let mut anchors = match &a.shape {
        Shape::Line { a, b } | Shape::Arrow { a, b } => [*a, *b]
            .into_iter()
            .enumerate()
            .map(|(index, pos)| Anchor {
                index,
                pos,
                // Not SizeAll (moves the selection) nor Hand (moves the whole drawing).
                cursor: CursorKind::Cross,
            })
            .collect(),
        Shape::Rect(r)
        | Shape::Block(r)
        | Shape::Blur { rect: r, .. }
        | Shape::Pixelate { rect: r, .. } => match a.form {
            AreaForm::Triangle(t) => t
                .vertices(*r)
                .into_iter()
                .enumerate()
                .map(|(index, pos)| Anchor {
                    index,
                    pos,
                    cursor: CursorKind::Cross,
                })
                .collect(),
            _ => rect_anchors(*r),
        },
        Shape::Free(points) if !points.is_empty() => rect_anchors(points_bounds(points, 0.0)),
        Shape::Text { pos, size, .. } => {
            corner_anchors(RectF::new(pos.x, pos.y, pos.x + size.0, pos.y + size.1))
        }
        Shape::Free(_) => Vec::new(),
    };
    if a.rotation != 0 {
        let c = a.local_bounds().center();
        for anchor in &mut anchors {
            anchor.pos = anchor.pos.rotated(c, a.rotation);
            anchor.cursor = rotated_cursor(anchor.cursor, a.rotation);
        }
    }
    anchors
}

fn rotated_cursor(cursor: CursorKind, degrees: i32) -> CursorKind {
    use CursorKind::{SizeNESW, SizeNS, SizeNWSE, SizeWE};
    let axes = [SizeWE, SizeNWSE, SizeNS, SizeNESW];
    match axes.iter().position(|&axis| axis == cursor) {
        Some(i) => axes[(i + ((degrees.rem_euclid(180) + 22) / 45) as usize) % 4],
        None => cursor,
    }
}

fn corner_anchors(r: RectF) -> Vec<Anchor> {
    RECT_HANDLES[..4]
        .iter()
        .enumerate()
        .map(|(index, handle)| {
            let (x, y) = match handle {
                Handle::NW => (r.left, r.top),
                Handle::NE => (r.right, r.top),
                Handle::SE => (r.right, r.bottom),
                Handle::SW => (r.left, r.bottom),
                Handle::N | Handle::E | Handle::S | Handle::W | Handle::Move => unreachable!(),
            };
            Anchor {
                index,
                pos: PointF::new(x, y),
                cursor: handle.cursor(),
            }
        })
        .collect()
}

fn rect_anchors(r: RectF) -> Vec<Anchor> {
    let (wide, tall) = (r.width() >= SIDE_HANDLE_MIN, r.height() >= SIDE_HANDLE_MIN);
    let (mx, my) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    RECT_HANDLES
        .iter()
        .enumerate()
        .filter_map(|(index, handle)| {
            let (x, y, shown) = match handle {
                Handle::NW => (r.left, r.top, true),
                Handle::NE => (r.right, r.top, true),
                Handle::SE => (r.right, r.bottom, true),
                Handle::SW => (r.left, r.bottom, true),
                Handle::N => (mx, r.top, wide),
                Handle::S => (mx, r.bottom, wide),
                Handle::E => (r.right, my, tall),
                Handle::W | Handle::Move => (r.left, my, tall),
            };
            shown.then(|| Anchor {
                index,
                pos: PointF::new(x, y),
                cursor: handle.cursor(),
            })
        })
        .collect()
}

/// The anchor of `a` nearest to `p`, if one is within `reach` pixels.
pub fn anchor_at(a: &Annotation, p: PointF, reach: f32) -> Option<Anchor> {
    anchors(a)
        .into_iter()
        .filter(|anchor| anchor.pos.distance(p) <= reach)
        .min_by(|x, y| x.pos.distance(p).total_cmp(&y.pos.distance(p)))
}

/// Dragging one anchor with the mouse, from the press to the release.
///
/// Every shape is derived from the annotation as it was when the press happened, so dragging
/// back to the start restores it exactly, and a rectangle dragged over its opposite side flips
/// instead of collapsing.
#[derive(Clone, Debug)]
pub struct ReshapeDrag {
    original: Annotation,
    index: usize,
    /// Where the anchor was when it was grabbed.
    anchor: PointF,
    cursor: CursorKind,
    /// The anchor may not leave this rectangle.
    area: RectF,
    start: PointI,
}

impl ReshapeDrag {
    /// Starts dragging the anchor `index` of `original`, grabbed at `start`. `None` if the
    /// annotation has no such anchor.
    pub fn begin(
        original: Annotation,
        index: usize,
        area: RectF,
        start: PointI,
    ) -> Option<ReshapeDrag> {
        let grabbed = anchors(&original)
            .into_iter()
            .find(|anchor| anchor.index == index)?;
        Some(ReshapeDrag {
            original,
            index,
            anchor: grabbed.pos,
            cursor: grabbed.cursor,
            area,
            start,
        })
    }

    pub fn id(&self) -> u64 {
        self.original.id
    }

    /// The mouse cursor that belongs to the anchor being dragged.
    pub fn cursor(&self) -> CursorKind {
        self.cursor
    }

    /// The annotation as it was before the drag.
    pub fn original(&self) -> &Annotation {
        &self.original
    }

    /// The shape and contour with the anchor where the pointer is at `p`. Moving a triangle
    /// vertex leaves its two siblings fixed in screen space, even if its pivot changes.
    pub fn geometry_at(&self, p: PointI, shift: bool) -> (Shape, AreaForm) {
        let a = &self.original;
        if let AreaForm::Triangle(t) = a.form {
            let mut shape = a.shape.clone();
            if p == self.start {
                return (shape, a.form);
            }
            if let Shape::Rect(r)
            | Shape::Block(r)
            | Shape::Blur { rect: r, .. }
            | Shape::Pixelate { rect: r, .. } = &mut shape
            {
                let old_center = r.center();
                let delta = PointF::new((p.x - self.start.x) as f32, (p.y - self.start.y) as f32)
                    .rotated(PointF::default(), -a.rotation);
                let mut vertices = t.vertices(*r);
                vertices[self.index] = vertices[self.index].translate(delta.x, delta.y);
                let (t, bounds) = Triangle::fit(vertices);
                let center = bounds.center();
                let world = center.rotated(old_center, a.rotation);
                *r = bounds.translate(world.x - center.x, world.y - center.y);
                return (shape, AreaForm::Triangle(t));
            }
        }
        (self.shape_at(p, shift), a.form)
    }

    /// The shape with the anchor where the pointer is at `p`. With `shift`, a line or arrow
    /// end snaps to the horizontal or vertical axis through the other end.
    fn shape_at(&self, p: PointI, shift: bool) -> Shape {
        let dx = limit(
            p.x - self.start.x,
            self.anchor.x,
            self.area.left,
            self.area.right,
        );
        let dy = limit(
            p.y - self.start.y,
            self.anchor.y,
            self.area.top,
            self.area.bottom,
        );
        if self.original.rotation == 0 || (dx == 0.0 && dy == 0.0) {
            return dragged(&self.original.shape, self.index, (dx, dy), shift, self.area);
        }
        let angle = self.original.rotation;
        let delta = PointF::new(dx, dy).rotated(PointF::default(), -angle);
        let old_center = self.original.local_bounds().center();
        let old_bounds = self.original.bounds();
        // Reshape in local space, then keep the unmoved points fixed in screen space even
        // though resizing changes the center about which the renderer rotates.
        let candidate = |fraction: f32| {
            let mut shape = dragged(
                &self.original.shape,
                self.index,
                (delta.x * fraction, delta.y * fraction),
                shift,
                RectF::new(-f32::MAX, -f32::MAX, f32::MAX, f32::MAX),
            );
            let local = shape.local_bounds(self.original.style);
            let c = local.center();
            let world = c.rotated(old_center, angle);
            shape.translate(world.x - c.x, world.y - c.y);
            let bounds = local
                .rotated_bounds(angle)
                .translate(world.x - c.x, world.y - c.y);
            let fits = bounds.left >= self.area.left.min(old_bounds.left) - 0.001
                && bounds.top >= self.area.top.min(old_bounds.top) - 0.001
                && bounds.right <= self.area.right.max(old_bounds.right) + 0.001
                && bounds.bottom <= self.area.bottom.max(old_bounds.bottom) + 0.001;
            (shape, fits)
        };
        let (shape, fits) = candidate(1.0);
        if fits {
            return shape;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..12 {
            let mid = (lo + hi) / 2.0;
            if candidate(mid).1 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        candidate(lo).0
    }
}

/// Limits the whole-pixel move `d` of a coordinate at `pos` to `lo..=hi`. A coordinate that is
/// already outside (the selection was made smaller after drawing) can only move in.
fn limit(d: i32, pos: f32, lo: f32, hi: f32) -> f32 {
    let min = if pos >= lo { (lo - pos).ceil() } else { 0.0 };
    let max = if pos <= hi { (hi - pos).floor() } else { 0.0 };
    (d as f32).clamp(min, max)
}

fn dragged(shape: &Shape, index: usize, (dx, dy): (f32, f32), shift: bool, area: RectF) -> Shape {
    if dx == 0.0 && dy == 0.0 {
        return shape.clone();
    }
    match shape {
        Shape::Line { a, b } => {
            let (a, b) = move_end(*a, *b, index, (dx, dy), shift);
            Shape::Line { a, b }
        }
        Shape::Arrow { a, b } => {
            let (a, b) = move_end(*a, *b, index, (dx, dy), shift);
            Shape::Arrow { a, b }
        }
        Shape::Rect(r) => Shape::Rect(resized(*r, index, dx, dy)),
        Shape::Block(r) => Shape::Block(resized(*r, index, dx, dy)),
        Shape::Blur { rect, radius } => Shape::Blur {
            rect: resized(*rect, index, dx, dy),
            radius: *radius,
        },
        Shape::Pixelate { rect, block } => Shape::Pixelate {
            rect: resized(*rect, index, dx, dy),
            block: *block,
        },
        Shape::Free(points) => {
            let old = points_bounds(points, 0.0);
            let new = resized(old, index, dx, dy);
            Shape::Free(points.iter().map(|p| scaled(*p, old, new)).collect())
        }
        Shape::Text { .. } => resize_text(shape, index, (dx, dy), area),
    }
}

fn resize_text(shape: &Shape, index: usize, (dx, dy): (f32, f32), area: RectF) -> Shape {
    let Shape::Text {
        pos,
        text,
        font,
        size,
    } = shape
    else {
        return shape.clone();
    };
    let (pos, size) = (*pos, *size);
    let bounds = RectF::new(pos.x, pos.y, pos.x + size.0, pos.y + size.1);
    let (moving, fixed) = match index {
        0 => (
            PointF::new(bounds.left, bounds.top),
            PointF::new(bounds.right, bounds.bottom),
        ),
        1 => (
            PointF::new(bounds.right, bounds.top),
            PointF::new(bounds.left, bounds.bottom),
        ),
        2 => (
            PointF::new(bounds.right, bounds.bottom),
            PointF::new(bounds.left, bounds.top),
        ),
        3 => (
            PointF::new(bounds.left, bounds.bottom),
            PointF::new(bounds.right, bounds.top),
        ),
        _ => {
            return shape.clone();
        }
    };
    if size.0 <= 0.0 || size.1 <= 0.0 || font.size <= 0.0 {
        return shape.clone();
    }

    let original_diagonal = moving.distance(fixed);
    if original_diagonal == 0.0 {
        return shape.clone();
    }
    let moved = moving.translate(dx, dy);
    let requested = moved.distance(fixed) / original_diagonal;
    let available_x = if moving.x < fixed.x {
        fixed.x - area.left
    } else {
        area.right - fixed.x
    };
    let available_y = if moving.y < fixed.y {
        fixed.y - area.top
    } else {
        area.bottom - fixed.y
    };
    let max_scale = (available_x / size.0).min(available_y / size.1);
    if !max_scale.is_finite() || max_scale <= 0.0 {
        return shape.clone();
    }
    let min_scale = (1.0 / font.size).min(max_scale);
    let scale = requested.clamp(min_scale, max_scale);
    let new_pos = PointF::new(
        fixed.x + (pos.x - fixed.x) * scale,
        fixed.y + (pos.y - fixed.y) * scale,
    );
    let mut new_font = font.clone();
    new_font.size *= scale;
    Shape::Text {
        pos: new_pos,
        text: text.to_string(),
        font: new_font,
        size: (size.0 * scale, size.1 * scale),
    }
}

/// Moves the end `index` (0 is `a`, 1 is `b`) of a line by `(dx, dy)`.
fn move_end(
    a: PointF,
    b: PointF,
    index: usize,
    (dx, dy): (f32, f32),
    shift: bool,
) -> (PointF, PointF) {
    let (moved, fixed) = if index == 0 { (a, b) } else { (b, a) };
    let mut moved = moved.translate(dx, dy);
    if shift {
        moved = axis_lock(fixed, moved);
    }
    if index == 0 {
        (moved, fixed)
    } else {
        (fixed, moved)
    }
}

/// `r` with the sides of the handle `index` moved by `(dx, dy)`. The result is at least one
/// pixel wide and high wherever a side was moved.
fn resized(r: RectF, index: usize, dx: f32, dy: f32) -> RectF {
    let (west, east, north, south) = match RECT_HANDLES.get(index) {
        Some(Handle::NW) => (true, false, true, false),
        Some(Handle::NE) => (false, true, true, false),
        Some(Handle::SE) => (false, true, false, true),
        Some(Handle::SW) => (true, false, false, true),
        Some(Handle::N) => (false, false, true, false),
        Some(Handle::E) => (false, true, false, false),
        Some(Handle::S) => (false, false, false, true),
        Some(Handle::W) => (true, false, false, false),
        Some(Handle::Move) | None => (false, false, false, false),
    };
    let side = |lo: f32, hi: f32, moves_lo: bool, moves_hi: bool, d: f32| {
        let lo = if moves_lo { lo + d } else { lo };
        let hi = if moves_hi { hi + d } else { hi };
        let (lo, hi) = (lo.min(hi), lo.max(hi));
        if (moves_lo || moves_hi) && hi - lo < 1.0 {
            (lo, lo + 1.0)
        } else {
            (lo, hi)
        }
    };
    let (left, right) = side(r.left, r.right, west, east, dx);
    let (top, bottom) = side(r.top, r.bottom, north, south, dy);
    RectF::new(left, top, right, bottom)
}

/// Where `p` goes when the rectangle `old` is stretched to `new`.
fn scaled(p: PointF, old: RectF, new: RectF) -> PointF {
    let map = |v: f32, old_lo: f32, old_hi: f32, new_lo: f32, new_hi: f32| {
        if old_hi > old_lo {
            new_lo + (v - old_lo) * (new_hi - new_lo) / (old_hi - old_lo)
        } else {
            new_lo
        }
    };
    PointF::new(
        map(p.x, old.left, old.right, new.left, new.right),
        map(p.y, old.top, old.bottom, new.top, new.bottom),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{FontSpec, Style};
    use crate::color::Rgba;

    fn annotation(shape: Shape) -> Annotation {
        Annotation {
            id: 7,
            form: Default::default(),
            rotation: 0,
            shape,
            style: Style {
                color: Rgba::RED,
                width: 2.0,
            },
        }
    }

    fn pt(x: f32, y: f32) -> PointF {
        PointF::new(x, y)
    }

    fn area() -> RectF {
        RectF::new(0.0, 0.0, 400.0, 300.0)
    }

    fn drag(a: &Annotation, index: usize, from: (i32, i32), to: (i32, i32)) -> Shape {
        ReshapeDrag::begin(a.clone(), index, area(), PointI::new(from.0, from.1))
            .expect("the anchor exists")
            .shape_at(PointI::new(to.0, to.1), false)
    }

    #[test]
    fn rotating_from_an_offset_press_continues_the_existing_angle_across_the_seam() {
        let mut a = annotation(Shape::Block(RectF::new(0.0, 0.0, 80.0, 20.0)));
        a.rotation = 150;
        let pivot = a.local_bounds().center();
        let h = RotationHandle::new(&a, 1.5);
        assert!((h.grip.distance(h.stem) - 36.0).abs() < 0.001);
        let press = h.grip.translate(2.0, -3.0);
        assert!(h.hits(press));
        assert!(!h.hits(h.stem));
        let drag = RotationDrag::begin(&a, press);
        assert_eq!(drag.angle_at(press), Some(150));
        assert_eq!(drag.angle_at(press.rotated(pivot, 75)), Some(-135));
        assert_eq!(drag.angle_at(press.rotated(pivot, -60)), Some(90));
        assert_eq!(drag.angle_at(pivot), None);
    }

    #[test]
    fn every_rotated_triangle_vertex_moves_independently_and_keeps_its_identity() {
        let mut a = annotation(Shape::Blur {
            rect: RectF::new(30.0, 40.0, 100.0, 80.0),
            radius: 5.0,
        });
        a.form = AreaForm::Triangle(Triangle::UPRIGHT);
        a.rotation = -38;
        for i in 0..3 {
            let before = anchors(&a);
            assert_eq!(before.len(), 3);
            let p = before[i].pos;
            let start = PointI::new(p.x.round() as i32, p.y.round() as i32);
            let drag = ReshapeDrag::begin(a.clone(), i, area(), start).unwrap();
            let end = PointI::new(start.x - 127, start.y + 51);
            (a.shape, a.form) = drag.geometry_at(end, false);
            for (j, h) in anchors(&a).iter().enumerate() {
                let expected = if j == i {
                    p.translate(-127.0, 51.0)
                } else {
                    before[j].pos
                };
                assert!(
                    h.pos.distance(expected) < 0.001,
                    "vertex {j} after dragging {i}"
                );
            }
            assert_eq!(
                drag.geometry_at(start, false),
                (drag.original().shape.clone(), drag.original().form)
            );
        }
    }

    #[test]
    fn reshaping_a_rotated_block_keeps_the_opposite_world_corner_fixed() {
        let mut a = annotation(Shape::Block(RectF::new(100.0, 120.0, 180.0, 160.0)));
        a.rotation = 90;
        let handles = anchors(&a);
        let from = handles[2].pos;
        a.shape = drag(
            &a,
            2,
            (from.x as i32, from.y as i32),
            (from.x as i32 - 10, from.y as i32 + 20),
        );
        let new = anchors(&a);
        assert!(new[0].pos.distance(handles[0].pos) < 0.001);
        assert!(new[2].pos.distance(from.translate(-10.0, 20.0)) < 0.001);
    }

    #[test]
    fn a_line_or_arrow_has_an_anchor_at_each_end() {
        for shape in [
            Shape::Line {
                a: pt(10.5, 20.5),
                b: pt(90.5, 60.5),
            },
            Shape::Arrow {
                a: pt(10.5, 20.5),
                b: pt(90.5, 60.5),
            },
        ] {
            let found: Vec<_> = anchors(&annotation(shape)).iter().map(|a| a.pos).collect();
            assert_eq!(found, vec![pt(10.5, 20.5), pt(90.5, 60.5)]);
        }
    }

    #[test]
    fn a_line_end_has_its_own_cursor_unlike_moving_the_selection_or_a_drawing() {
        let line = annotation(Shape::Line {
            a: pt(10.5, 20.5),
            b: pt(90.5, 60.5),
        });
        for anchor in anchors(&line) {
            assert_eq!(anchor.cursor, CursorKind::Cross);
            assert_ne!(
                anchor.cursor,
                Handle::Move.cursor(),
                "the selection's cursor"
            );
            assert_ne!(
                anchor.cursor,
                CursorKind::Hand,
                "the cursor of a whole drawing"
            );
        }
        let grabbed = ReshapeDrag::begin(line, 1, area(), PointI::new(90, 60)).unwrap();
        assert_eq!(grabbed.cursor(), CursorKind::Cross);
    }

    #[test]
    fn a_large_rectangle_has_corner_and_side_handles_a_small_one_only_corners() {
        let large = annotation(Shape::Block(RectF::new(10.0, 10.0, 110.0, 70.0)));
        assert_eq!(anchors(&large).len(), 8);
        let small = annotation(Shape::Block(RectF::new(10.0, 10.0, 30.0, 25.0)));
        assert_eq!(anchors(&small).len(), 4);
        let wide = annotation(Shape::Block(RectF::new(10.0, 10.0, 110.0, 25.0)));
        let indices: Vec<_> = anchors(&wide).iter().map(|a| a.index).collect();
        assert_eq!(indices, vec![0, 1, 2, 3, 4, 6], "N and S only");
    }

    #[test]
    fn every_resizable_shape_has_anchors_and_text_has_corner_anchors() {
        let r = RectF::new(0.0, 0.0, 50.0, 50.0);
        for shape in [
            Shape::Rect(r),
            Shape::Block(r),
            Shape::Blur {
                rect: r,
                radius: 5.0,
            },
            Shape::Pixelate {
                rect: r,
                block: 5.0,
            },
            Shape::Free(vec![pt(0.5, 0.5), pt(40.5, 30.5)]),
        ] {
            assert!(!anchors(&annotation(shape.clone())).is_empty(), "{shape:?}");
        }
        let text = Shape::Text {
            pos: pt(0.0, 0.0),
            text: "x".into(),
            font: FontSpec::default(),
            size: (10.0, 10.0),
        };
        let text = annotation(text);
        assert_eq!(
            anchors(&text).iter().map(|a| a.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert!(anchors(&annotation(Shape::Free(Vec::new()))).is_empty());
    }

    #[test]
    fn dragging_a_text_corner_scales_its_font_and_keeps_the_opposite_corner_fixed() {
        let original = annotation(Shape::Text {
            pos: pt(100.0, 100.0),
            text: "Resize".into(),
            font: FontSpec {
                size: 20.0,
                ..FontSpec::default()
            },
            size: (100.0, 30.0),
        });
        let resized = drag(&original, 2, (200, 130), (300, 230));
        let Shape::Text {
            pos, font, size, ..
        } = resized
        else {
            panic!("text remains text");
        };
        let scale = (200.0_f32.hypot(130.0)) / (100.0_f32.hypot(30.0));
        assert!((font.size - 20.0 * scale).abs() < 0.001);
        assert!((size.0 - 100.0 * scale).abs() < 0.001);
        assert!((size.1 - 30.0 * scale).abs() < 0.001);
        assert_eq!(pos, pt(100.0, 100.0));
    }

    #[test]
    fn text_resizing_stays_inside_the_selection() {
        let original = annotation(Shape::Text {
            pos: pt(10.0, 10.0),
            text: "Resize".into(),
            font: FontSpec {
                size: 10.0,
                ..FontSpec::default()
            },
            size: (20.0, 10.0),
        });
        let selection = RectF::new(0.0, 0.0, 100.0, 35.0);
        let resized = ReshapeDrag::begin(original, 2, selection, PointI::new(30, 20))
            .unwrap()
            .shape_at(PointI::new(90, 35), false);
        let Shape::Text { pos, size, .. } = resized else {
            panic!("text remains text");
        };
        assert!(pos.x + size.0 <= selection.right);
        assert!(pos.y + size.1 <= selection.bottom);
    }

    #[test]
    fn the_nearest_anchor_within_reach_is_found() {
        let a = annotation(Shape::Line {
            a: pt(10.5, 10.5),
            b: pt(100.5, 10.5),
        });
        assert_eq!(anchor_at(&a, pt(13.0, 12.0), 6.0).map(|h| h.index), Some(0));
        assert_eq!(anchor_at(&a, pt(98.0, 9.0), 6.0).map(|h| h.index), Some(1));
        assert_eq!(anchor_at(&a, pt(50.0, 10.5), 6.0), None);
    }

    #[test]
    fn corners_win_over_sides_where_they_overlap() {
        // 28 px wide: the N handle is 14 px from both top corners.
        let a = annotation(Shape::Block(RectF::new(0.0, 0.0, 28.0, 100.0)));
        assert_eq!(anchor_at(&a, pt(4.0, 0.0), 8.0).map(|h| h.index), Some(0));
        assert_eq!(anchor_at(&a, pt(14.0, 1.0), 8.0).map(|h| h.index), Some(4));
    }

    #[test]
    fn dragging_one_end_of_an_arrow_leaves_the_other_where_it_is() {
        let a = annotation(Shape::Arrow {
            a: pt(100.5, 100.5),
            b: pt(200.5, 150.5),
        });
        assert_eq!(
            drag(&a, 1, (200, 150), (230, 120)),
            Shape::Arrow {
                a: pt(100.5, 100.5),
                b: pt(230.5, 120.5),
            }
        );
        assert_eq!(
            drag(&a, 0, (100, 100), (90, 110)),
            Shape::Arrow {
                a: pt(90.5, 110.5),
                b: pt(200.5, 150.5),
            }
        );
    }

    #[test]
    fn shift_locks_a_dragged_end_to_an_axis() {
        let a = annotation(Shape::Line {
            a: pt(100.5, 100.5),
            b: pt(200.5, 150.5),
        });
        let d = ReshapeDrag::begin(a, 1, area(), PointI::new(200, 150)).unwrap();
        assert_eq!(
            d.shape_at(PointI::new(260, 160), true),
            Shape::Line {
                a: pt(100.5, 100.5),
                b: pt(260.5, 100.5),
            }
        );
        assert_eq!(
            d.shape_at(PointI::new(210, 220), true),
            Shape::Line {
                a: pt(100.5, 100.5),
                b: pt(100.5, 220.5),
            }
        );
    }

    #[test]
    fn dragging_back_to_the_start_restores_the_shape() {
        let a = annotation(Shape::Line {
            a: pt(100.5, 100.5),
            b: pt(200.5, 150.5),
        });
        let d = ReshapeDrag::begin(a.clone(), 1, area(), PointI::new(200, 150)).unwrap();
        assert_ne!(d.shape_at(PointI::new(250, 150), false), a.shape);
        assert_eq!(d.shape_at(PointI::new(200, 150), false), a.shape);
    }

    #[test]
    fn a_corner_moves_two_sides_and_a_side_moves_one() {
        let a = annotation(Shape::Block(RectF::new(100.0, 100.0, 200.0, 160.0)));
        // Index 2 is the bottom right corner, index 4 the top side.
        assert_eq!(
            drag(&a, 2, (200, 160), (230, 190)),
            Shape::Block(RectF::new(100.0, 100.0, 230.0, 190.0))
        );
        assert_eq!(
            drag(&a, 4, (150, 100), (170, 90)),
            Shape::Block(RectF::new(100.0, 90.0, 200.0, 160.0))
        );
    }

    #[test]
    fn blur_and_pixelate_keep_their_strength_when_resized() {
        let r = RectF::new(100.0, 100.0, 200.0, 160.0);
        let blur = annotation(Shape::Blur {
            rect: r,
            radius: 12.0,
        });
        assert_eq!(
            drag(&blur, 2, (200, 160), (210, 170)),
            Shape::Blur {
                rect: RectF::new(100.0, 100.0, 210.0, 170.0),
                radius: 12.0,
            }
        );
        let pixelate = annotation(Shape::Pixelate {
            rect: r,
            block: 9.0,
        });
        assert_eq!(
            drag(&pixelate, 0, (100, 100), (90, 95)),
            Shape::Pixelate {
                rect: RectF::new(90.0, 95.0, 200.0, 160.0),
                block: 9.0,
            }
        );
    }

    #[test]
    fn dragging_a_side_over_the_opposite_one_flips_the_rectangle() {
        let a = annotation(Shape::Block(RectF::new(100.0, 100.0, 200.0, 160.0)));
        assert_eq!(
            drag(&a, 5, (200, 130), (60, 130)),
            Shape::Block(RectF::new(60.0, 100.0, 100.0, 160.0))
        );
    }

    #[test]
    fn a_rectangle_never_gets_thinner_than_one_pixel() {
        let a = annotation(Shape::Block(RectF::new(100.0, 100.0, 200.0, 160.0)));
        assert_eq!(
            drag(&a, 5, (200, 130), (100, 130)),
            Shape::Block(RectF::new(100.0, 100.0, 101.0, 160.0))
        );
    }

    #[test]
    fn the_anchor_cannot_leave_the_area() {
        let a = annotation(Shape::Block(RectF::new(100.0, 100.0, 200.0, 160.0)));
        assert_eq!(
            drag(&a, 2, (200, 160), (999, 999)),
            Shape::Block(RectF::new(100.0, 100.0, 400.0, 300.0))
        );
        assert_eq!(
            drag(&a, 0, (100, 100), (-50, -50)),
            Shape::Block(RectF::new(0.0, 0.0, 200.0, 160.0))
        );
        // The center of the last pixel is as far as the end of a line goes.
        let line = annotation(Shape::Line {
            a: pt(10.5, 10.5),
            b: pt(20.5, 20.5),
        });
        assert_eq!(
            drag(&line, 1, (20, 20), (999, -999)),
            Shape::Line {
                a: pt(10.5, 10.5),
                b: pt(399.5, 0.5),
            }
        );
    }

    #[test]
    fn an_anchor_outside_the_area_can_still_move_in_but_not_further_out() {
        let a = annotation(Shape::Block(RectF::new(350.0, 100.0, 450.0, 160.0)));
        assert_eq!(
            drag(&a, 2, (450, 160), (480, 170)),
            Shape::Block(RectF::new(350.0, 100.0, 450.0, 170.0)),
            "x cannot grow, y can"
        );
        assert_eq!(
            drag(&a, 2, (450, 160), (420, 160)),
            Shape::Block(RectF::new(350.0, 100.0, 420.0, 160.0))
        );
    }

    #[test]
    fn a_free_hand_stroke_is_scaled_with_its_bounding_box() {
        let a = annotation(Shape::Free(vec![
            pt(100.5, 100.5),
            pt(150.5, 140.5),
            pt(200.5, 100.5),
        ]));
        // Stretching the right side by 100 px doubles the width.
        assert_eq!(
            drag(&a, 5, (200, 120), (300, 120)),
            Shape::Free(vec![pt(100.5, 100.5), pt(200.5, 140.5), pt(300.5, 100.5)])
        );
        // Dragging the bottom right corner scales both axes.
        assert_eq!(
            drag(&a, 2, (200, 140), (300, 180)),
            Shape::Free(vec![pt(100.5, 100.5), pt(200.5, 180.5), pt(300.5, 100.5)])
        );
    }

    #[test]
    fn a_straight_free_hand_stroke_survives_scaling_across_its_flat_side() {
        let a = annotation(Shape::Free(vec![pt(100.5, 100.5), pt(200.5, 100.5)]));
        assert_eq!(
            drag(&a, 6, (150, 100), (150, 130)),
            Shape::Free(vec![pt(100.5, 100.5), pt(200.5, 100.5)])
        );
    }

    #[test]
    fn text_does_not_change_for_an_invalid_corner() {
        let text = Shape::Text {
            pos: pt(10.0, 10.0),
            text: "x".into(),
            font: FontSpec::default(),
            size: (10.0, 10.0),
        };
        assert_eq!(dragged(&text, 4, (5.0, 5.0), false, area()), text);
        assert!(ReshapeDrag::begin(annotation(text), 4, area(), PointI::new(0, 0)).is_none());
    }

    #[test]
    fn an_unknown_anchor_cannot_be_dragged() {
        let a = annotation(Shape::Line {
            a: pt(1.5, 1.5),
            b: pt(9.5, 9.5),
        });
        assert!(ReshapeDrag::begin(a, 2, area(), PointI::new(0, 0)).is_none());
    }
}
