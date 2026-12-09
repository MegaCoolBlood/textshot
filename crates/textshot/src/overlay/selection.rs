//! The selection rectangle: creating, moving, resizing and nudging it. Pure logic, no Win32.

use textshot_core::geometry::{drag_rect, hit_test, CursorKind, Handle, PointI, RectI};

/// Width of the resize bands around the selection in pixels.
pub const GRIP: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    None,
    /// A new selection is being dragged out; it appears on the first movement.
    Create {
        anchor: PointI,
        moved: bool,
    },
    Adjust {
        handle: Handle,
        start: RectI,
        origin: PointI,
    },
}

#[derive(Clone, Debug)]
pub struct Selection {
    bounds: RectI,
    rect: Option<RectI>,
    drag: Drag,
}

impl Selection {
    pub fn new(bounds: RectI) -> Self {
        Self {
            bounds,
            rect: None,
            drag: Drag::None,
        }
    }

    pub fn rect(&self) -> Option<RectI> {
        self.rect
    }

    pub fn is_dragging(&self) -> bool {
        self.drag != Drag::None
    }

    /// Which part of the current selection `p` would grab.
    pub fn handle_at(&self, p: PointI) -> Option<Handle> {
        hit_test(&self.rect?, p, GRIP)
    }

    pub fn cursor(&self, p: PointI) -> CursorKind {
        match self.handle_at(p) {
            Some(h) => h.cursor(),
            None => CursorKind::Cross,
        }
    }

    /// Starts a drag: moves or resizes the selection if `p` hits it, otherwise begins a new one.
    pub fn press(&mut self, p: PointI) {
        let p = self.clamp_point(p);
        self.drag = match (self.rect, self.handle_at(p)) {
            (Some(start), Some(handle)) => Drag::Adjust {
                handle,
                start,
                origin: p,
            },
            _ => Drag::Create {
                anchor: p,
                moved: false,
            },
        };
    }

    /// Continues the drag; returns `true` when the selection changed.
    pub fn drag_to(&mut self, p: PointI) -> bool {
        let p = self.clamp_point(p);
        let before = self.rect;
        match &mut self.drag {
            Drag::None => {}
            Drag::Create { anchor, moved } => {
                if *moved || p != *anchor {
                    *moved = true;
                    self.rect = Some(RectI::from_points_inclusive(*anchor, p));
                }
            }
            Drag::Adjust {
                handle,
                start,
                origin,
            } => {
                self.rect = Some(drag_rect(
                    start,
                    *handle,
                    p.x - origin.x,
                    p.y - origin.y,
                    &self.bounds,
                ));
            }
        }
        self.rect != before
    }

    pub fn release(&mut self) {
        self.drag = Drag::None;
    }

    /// Moves the selection by `(dx, dy)` pixels; returns `true` when it moved.
    pub fn nudge(&mut self, dx: i32, dy: i32) -> bool {
        let Some(rect) = self.rect else {
            return false;
        };
        let moved = rect.translate(dx, dy).clamp_inside(&self.bounds);
        self.rect = Some(moved);
        moved != rect
    }

    /// Replaces the selection, e.g. with the bounds of a window.
    pub fn set(&mut self, rect: RectI) {
        self.rect = rect.intersect(&self.bounds);
    }

    fn clamp_point(&self, p: PointI) -> PointI {
        PointI::new(
            p.x.clamp(self.bounds.left, self.bounds.right - 1),
            p.y.clamp(self.bounds.top, self.bounds.bottom - 1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel() -> Selection {
        Selection::new(RectI::from_size(0, 0, 200, 100))
    }

    fn drag(s: &mut Selection, from: (i32, i32), to: (i32, i32)) {
        s.press(PointI::new(from.0, from.1));
        s.drag_to(PointI::new(to.0, to.1));
        s.release();
    }

    #[test]
    fn dragging_creates_an_inclusive_rectangle() {
        let mut s = sel();
        drag(&mut s, (10, 20), (50, 60));
        assert_eq!(s.rect(), Some(RectI::new(10, 20, 51, 61)));
    }

    #[test]
    fn a_click_without_movement_creates_nothing() {
        let mut s = sel();
        drag(&mut s, (10, 20), (10, 20));
        assert_eq!(s.rect(), None);
    }

    #[test]
    fn a_click_outside_keeps_the_old_selection() {
        let mut s = sel();
        drag(&mut s, (10, 10), (60, 60));
        let before = s.rect();
        drag(&mut s, (150, 80), (150, 80));
        assert_eq!(s.rect(), before);
    }

    #[test]
    fn dragging_outside_starts_a_new_selection() {
        let mut s = sel();
        drag(&mut s, (10, 10), (30, 30));
        drag(&mut s, (100, 50), (120, 70));
        assert_eq!(s.rect(), Some(RectI::new(100, 50, 121, 71)));
    }

    #[test]
    fn points_outside_the_screen_are_clamped() {
        let mut s = sel();
        drag(&mut s, (-50, -50), (500, 500));
        assert_eq!(s.rect(), Some(RectI::new(0, 0, 200, 100)));
    }

    #[test]
    fn the_inside_moves_and_stays_in_bounds() {
        let mut s = sel();
        drag(&mut s, (10, 10), (59, 59));
        drag(&mut s, (30, 30), (500, 500));
        let r = s.rect().unwrap();
        assert_eq!((r.width(), r.height()), (50, 50));
        assert_eq!((r.right, r.bottom), (200, 100));
    }

    #[test]
    fn grips_resize_the_matching_edge() {
        let mut s = sel();
        drag(&mut s, (50, 40), (99, 79));
        // The east band lies just outside the right edge.
        s.press(PointI::new(105, 60));
        s.drag_to(PointI::new(125, 60));
        s.release();
        assert_eq!(s.rect(), Some(RectI::new(50, 40, 120, 80)));
    }

    #[test]
    fn cursor_reflects_the_part_under_the_pointer() {
        let mut s = sel();
        assert_eq!(s.cursor(PointI::new(5, 5)), CursorKind::Cross);
        drag(&mut s, (50, 40), (99, 79));
        assert_eq!(s.cursor(PointI::new(60, 50)), CursorKind::SizeAll);
        assert_eq!(s.cursor(PointI::new(105, 60)), CursorKind::SizeWE);
        assert_eq!(s.cursor(PointI::new(102, 82)), CursorKind::SizeNWSE);
        assert_eq!(s.cursor(PointI::new(180, 5)), CursorKind::Cross);
    }

    #[test]
    fn nudging_stops_at_the_edges() {
        let mut s = sel();
        assert!(!s.nudge(1, 0));
        drag(&mut s, (0, 0), (19, 19));
        assert!(!s.nudge(-1, 0));
        assert!(s.nudge(5, 3));
        assert_eq!(s.rect(), Some(RectI::new(5, 3, 25, 23)));
    }
}
