//! Integer and float geometry used for the capture selection and annotations.
//!
//! All coordinates are physical pixels. Rectangles are half-open: `[left, right) x [top, bottom)`.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PointI {
    pub x: i32,
    pub y: i32,
}

impl PointI {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub fn to_f(self) -> PointF {
        PointF::new(self.x as f32, self.y as f32)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: PointF) -> f32 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }

    pub fn translate(self, dx: f32, dy: f32) -> PointF {
        PointF::new(self.x + dx, self.y + dy)
    }

    /// Clockwise rotation in screen coordinates.
    pub fn rotated(self, center: PointF, degrees: i32) -> PointF {
        if degrees == 0 {
            return self;
        }
        let (s, c) = (degrees as f32).to_radians().sin_cos();
        let (x, y) = (self.x - center.x, self.y - center.y);
        center.translate(c * x - s * y, s * x + c * y)
    }
}

/// Half-open integer rectangle, always normalized (`left <= right`, `top <= bottom`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    /// End pixel of a square drag. Both axes stop when either reaches the selection edge.
    pub fn square_end(self, start: PointI, pointer: PointI) -> PointI {
        let (dx, dy) = (pointer.x - start.x, pointer.y - start.y);
        let (sx, sy) = (if dx < 0 { -1 } else { 1 }, if dy < 0 { -1 } else { 1 });
        let room_x = if sx < 0 {
            start.x - self.left
        } else {
            self.right - 1 - start.x
        };
        let room_y = if sy < 0 {
            start.y - self.top
        } else {
            self.bottom - 1 - start.y
        };
        let side = dx.abs().max(dy.abs()).min(room_x).min(room_y);
        PointI::new(start.x + sx * side, start.y + sy * side)
    }

    /// Creates a rectangle; swapped edges are normalized.
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        }
    }

    pub fn from_size(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self::new(left, top, left + width, top + height)
    }

    /// Rectangle covering both pixels `a` and `b` (the end points are *inclusive*, like a drag).
    pub fn from_points_inclusive(a: PointI, b: PointI) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            a.x.max(b.x) + 1,
            a.y.max(b.y) + 1,
        )
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    pub fn contains(&self, p: PointI) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    pub fn translate(&self, dx: i32, dy: i32) -> Self {
        Self::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }

    pub fn inflate(&self, d: i32) -> Self {
        Self::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }

    pub fn center(&self) -> PointI {
        PointI::new((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    pub fn intersect(&self, other: &RectI) -> Option<RectI> {
        let r = RectI {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (!r.is_empty()).then_some(r)
    }

    pub fn union(&self, other: &RectI) -> RectI {
        RectI {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// Moves the rectangle (keeping its size) so that it lies inside `bounds`.
    /// A rectangle larger than `bounds` is shrunk to `bounds`.
    pub fn clamp_inside(&self, bounds: &RectI) -> RectI {
        let w = self.width().min(bounds.width());
        let h = self.height().min(bounds.height());
        let left = self.left.clamp(bounds.left, bounds.right - w);
        let top = self.top.clamp(bounds.top, bounds.bottom - h);
        RectI::from_size(left, top, w, h)
    }

    pub fn to_f(&self) -> RectF {
        RectF::new(
            self.left as f32,
            self.top as f32,
            self.right as f32,
            self.bottom as f32,
        )
    }
}

/// Normalized float rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    /// Axis-aligned extent after rotating about the center.
    pub fn rotated_bounds(self, degrees: i32) -> RectF {
        if degrees == 0 {
            return self;
        }
        let c = self.center();
        let (s, cos) = (degrees as f32).to_radians().sin_cos();
        let w = (cos.abs() * self.width() + s.abs() * self.height()) * 0.5;
        let h = (s.abs() * self.width() + cos.abs() * self.height()) * 0.5;
        RectF::new(c.x - w, c.y - h, c.x + w, c.y + h)
    }

    /// Center of the rectangle in physical pixels.
    pub fn center(self) -> PointF {
        PointF::new(
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }

    /// Top, bottom right and bottom left vertices of an inscribed isosceles triangle.
    pub fn triangle(self) -> [PointF; 3] {
        [
            PointF::new(self.center().x, self.top),
            PointF::new(self.right, self.bottom),
            PointF::new(self.left, self.bottom),
        ]
    }

    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        }
    }

    pub fn from_points(a: PointF, b: PointF) -> Self {
        Self::new(a.x, a.y, b.x, b.y)
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Self {
        Self::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }

    /// Whether `p` lies inside; like [`RectI::contains`] the right and bottom edges are outside.
    pub fn contains(&self, p: PointF) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }

    /// Grows the rectangle by `d` on every side (shrinks it for a negative `d`).
    pub fn inflate(&self, d: f32) -> Self {
        Self::new(self.left - d, self.top - d, self.right + d, self.bottom + d)
    }
}

/// The part of the selection a mouse press grabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Move,
    N,
    S,
    W,
    E,
    NW,
    NE,
    SW,
    SE,
}

/// Mouse cursor shapes the application needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Cross,
    SizeAll,
    SizeNS,
    SizeWE,
    SizeNWSE,
    SizeNESW,
    Text,
    /// Over something that can be picked up.
    Hand,
}

impl Handle {
    pub fn cursor(self) -> CursorKind {
        match self {
            Handle::Move => CursorKind::SizeAll,
            Handle::N | Handle::S => CursorKind::SizeNS,
            Handle::W | Handle::E => CursorKind::SizeWE,
            Handle::NW | Handle::SE => CursorKind::SizeNWSE,
            Handle::NE | Handle::SW => CursorKind::SizeNESW,
        }
    }
}

/// Finds which part of `rect` the point `p` grabs.
///
/// The eight resize zones are bands of `grip` pixels *outside* the rectangle (the border is drawn
/// there); the inside moves the whole selection. Returns `None` when `p` is further away.
pub fn hit_test(rect: &RectI, p: PointI, grip: i32) -> Option<Handle> {
    if rect.contains(p) {
        return Some(Handle::Move);
    }
    if !rect.inflate(grip).contains(p) {
        return None;
    }
    let west = p.x < rect.left;
    let east = p.x >= rect.right;
    let north = p.y < rect.top;
    let south = p.y >= rect.bottom;
    Some(match (west, east, north, south) {
        (true, _, true, _) => Handle::NW,
        (_, true, true, _) => Handle::NE,
        (true, _, _, true) => Handle::SW,
        (_, true, _, true) => Handle::SE,
        (true, ..) => Handle::W,
        (_, true, ..) => Handle::E,
        (_, _, true, _) => Handle::N,
        _ => Handle::S,
    })
}

/// Computes the selection after dragging `handle` by `(dx, dy)` from the `start` rectangle.
///
/// Dragging an edge over the opposite one flips the rectangle, the result is never smaller than
/// 1x1 and always stays inside `bounds`.
pub fn drag_rect(start: &RectI, handle: Handle, dx: i32, dy: i32, bounds: &RectI) -> RectI {
    if handle == Handle::Move {
        return start.translate(dx, dy).clamp_inside(bounds);
    }
    let (mut l, mut t, mut r, mut b) = (start.left, start.top, start.right, start.bottom);
    if matches!(handle, Handle::W | Handle::NW | Handle::SW) {
        l += dx;
    }
    if matches!(handle, Handle::E | Handle::NE | Handle::SE) {
        r += dx;
    }
    if matches!(handle, Handle::N | Handle::NW | Handle::NE) {
        t += dy;
    }
    if matches!(handle, Handle::S | Handle::SW | Handle::SE) {
        b += dy;
    }
    l = l.clamp(bounds.left, bounds.right);
    r = r.clamp(bounds.left, bounds.right);
    t = t.clamp(bounds.top, bounds.bottom);
    b = b.clamp(bounds.top, bounds.bottom);
    let mut out = RectI::new(l, t, r, b);
    if out.width() == 0 {
        out.right = (out.left + 1).min(bounds.right);
        out.left = out.right - 1;
    }
    if out.height() == 0 {
        out.bottom = (out.top + 1).min(bounds.bottom);
        out.top = out.bottom - 1;
    }
    out
}

/// Places a popup (the toolbar) right-aligned below `anchor`, falling back to above, then inside.
pub fn place_below_or_above(
    anchor: &RectI,
    size: (i32, i32),
    bounds: &RectI,
    gap: i32,
    align_right: bool,
) -> PointI {
    let (w, h) = size;
    let mut x = if align_right {
        anchor.right - w
    } else {
        anchor.left
    };
    x = x.min(bounds.right - w).max(bounds.left);
    let below = anchor.bottom + gap;
    let above = anchor.top - gap - h;
    let y = if below + h <= bounds.bottom {
        below
    } else if above >= bounds.top {
        above
    } else {
        (anchor.bottom - gap - h)
            .min(bounds.bottom - h)
            .max(bounds.top)
    };
    PointI::new(x, y)
}

/// Places a small label next to the cursor, flipping it when it would leave `bounds`.
pub fn place_label(cursor: PointI, size: (i32, i32), bounds: &RectI, offset: i32) -> PointI {
    let (w, h) = size;
    let mut x = cursor.x + offset;
    let mut y = cursor.y + offset;
    if x + w > bounds.right {
        x = cursor.x - offset - w;
    }
    if y + h > bounds.bottom {
        y = cursor.y - offset - h;
    }
    PointI::new(x.max(bounds.left), y.max(bounds.top))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: RectI = RectI {
        left: -1920,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn rect_normalizes_and_measures() {
        let r = RectI::new(10, 20, 4, 8);
        assert_eq!(
            r,
            RectI {
                left: 4,
                top: 8,
                right: 10,
                bottom: 20
            }
        );
        assert_eq!((r.width(), r.height()), (6, 12));
    }

    #[test]
    fn inclusive_points_cover_both_pixels() {
        let r = RectI::from_points_inclusive(PointI::new(5, 5), PointI::new(5, 5));
        assert_eq!((r.width(), r.height()), (1, 1));
        let r = RectI::from_points_inclusive(PointI::new(9, 2), PointI::new(3, 7));
        assert_eq!(
            r,
            RectI {
                left: 3,
                top: 2,
                right: 10,
                bottom: 8
            }
        );
    }

    #[test]
    fn contains_is_half_open() {
        let r = RectI::new(0, 0, 10, 10);
        assert!(r.contains(PointI::new(0, 0)));
        assert!(r.contains(PointI::new(9, 9)));
        assert!(!r.contains(PointI::new(10, 5)));
    }

    #[test]
    fn float_rect_contains_is_half_open_and_inflates() {
        let r = RectF::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.contains(PointF::new(0.0, 0.0)));
        assert!(r.contains(PointF::new(9.9, 9.9)));
        assert!(!r.contains(PointF::new(10.0, 5.0)));
        assert!(!r.contains(PointF::new(5.0, -0.1)));
        assert_eq!(r.inflate(2.0), RectF::new(-2.0, -2.0, 12.0, 12.0));
    }

    #[test]
    fn intersect_and_union() {
        let a = RectI::new(0, 0, 10, 10);
        let b = RectI::new(5, 5, 20, 20);
        assert_eq!(a.intersect(&b), Some(RectI::new(5, 5, 10, 10)));
        assert_eq!(a.intersect(&RectI::new(10, 0, 20, 10)), None);
        assert_eq!(a.union(&b), RectI::new(0, 0, 20, 20));
    }

    #[test]
    fn clamp_inside_keeps_size() {
        let r = RectI::from_size(1900, 1070, 100, 50);
        let c = r.clamp_inside(&DESKTOP);
        assert_eq!((c.width(), c.height()), (100, 50));
        assert_eq!((c.right, c.bottom), (1920, 1080));
        let big = RectI::new(-5000, -5000, 5000, 5000).clamp_inside(&DESKTOP);
        assert_eq!(big, DESKTOP);
    }

    #[test]
    fn hit_test_zones() {
        let r = RectI::new(100, 100, 200, 200);
        assert_eq!(hit_test(&r, PointI::new(150, 150), 10), Some(Handle::Move));
        assert_eq!(hit_test(&r, PointI::new(95, 150), 10), Some(Handle::W));
        assert_eq!(hit_test(&r, PointI::new(205, 150), 10), Some(Handle::E));
        assert_eq!(hit_test(&r, PointI::new(150, 95), 10), Some(Handle::N));
        assert_eq!(hit_test(&r, PointI::new(150, 205), 10), Some(Handle::S));
        assert_eq!(hit_test(&r, PointI::new(95, 95), 10), Some(Handle::NW));
        assert_eq!(hit_test(&r, PointI::new(205, 95), 10), Some(Handle::NE));
        assert_eq!(hit_test(&r, PointI::new(95, 205), 10), Some(Handle::SW));
        assert_eq!(hit_test(&r, PointI::new(205, 205), 10), Some(Handle::SE));
        assert_eq!(hit_test(&r, PointI::new(50, 50), 10), None);
    }

    #[test]
    fn handle_cursors_match_direction() {
        assert_eq!(Handle::N.cursor(), CursorKind::SizeNS);
        assert_eq!(Handle::E.cursor(), CursorKind::SizeWE);
        assert_eq!(Handle::NW.cursor(), CursorKind::SizeNWSE);
        assert_eq!(Handle::SW.cursor(), CursorKind::SizeNESW);
        assert_eq!(Handle::Move.cursor(), CursorKind::SizeAll);
    }

    #[test]
    fn drag_east_edge_grows_width() {
        let r = RectI::new(100, 100, 200, 200);
        let n = drag_rect(&r, Handle::E, 30, 99, &DESKTOP);
        assert_eq!(n, RectI::new(100, 100, 230, 200));
    }

    #[test]
    fn drag_corner_over_opposite_edge_flips() {
        let r = RectI::new(100, 100, 200, 200);
        let n = drag_rect(&r, Handle::NW, 150, 150, &DESKTOP);
        assert_eq!(n, RectI::new(200, 200, 250, 250));
    }

    #[test]
    fn drag_never_collapses_to_zero() {
        let r = RectI::new(100, 100, 200, 200);
        let n = drag_rect(&r, Handle::W, 100, 0, &DESKTOP);
        assert_eq!(n.width(), 1);
        assert_eq!(n.height(), 100);
    }

    #[test]
    fn drag_move_is_clamped_to_desktop() {
        let r = RectI::new(100, 100, 200, 200);
        let n = drag_rect(&r, Handle::Move, 10_000, -10_000, &DESKTOP);
        assert_eq!(n, RectI::new(1820, 0, 1920, 100));
    }

    #[test]
    fn drag_resize_is_clamped_to_desktop() {
        let r = RectI::new(100, 100, 200, 200);
        let n = drag_rect(&r, Handle::SE, 10_000, 10_000, &DESKTOP);
        assert_eq!(n, RectI::new(100, 100, 1920, 1080));
    }

    #[test]
    fn toolbar_prefers_below_right_aligned() {
        let sel = RectI::new(500, 300, 900, 600);
        let p = place_below_or_above(&sel, (400, 40), &DESKTOP, 6, true);
        assert_eq!(p, PointI::new(500, 606));
    }

    #[test]
    fn toolbar_moves_above_when_no_room_below() {
        let sel = RectI::new(500, 300, 900, 1070);
        let p = place_below_or_above(&sel, (400, 40), &DESKTOP, 6, true);
        assert_eq!(p, PointI::new(500, 254));
    }

    #[test]
    fn toolbar_goes_inside_when_selection_fills_the_screen() {
        let p = place_below_or_above(&DESKTOP, (400, 40), &DESKTOP, 6, true);
        assert_eq!(p, PointI::new(1520, 1034));
    }

    #[test]
    fn toolbar_stays_inside_horizontally() {
        let sel = RectI::new(-1900, 300, -1850, 400);
        let p = place_below_or_above(&sel, (400, 40), &DESKTOP, 6, true);
        assert_eq!(p.x, DESKTOP.left);
    }

    #[test]
    fn label_flips_at_screen_edges() {
        let p = place_label(PointI::new(1900, 1070), (80, 24), &DESKTOP, 16);
        assert_eq!(p, PointI::new(1804, 1030));
        let p = place_label(PointI::new(10, 10), (80, 24), &DESKTOP, 16);
        assert_eq!(p, PointI::new(26, 26));
    }
}
