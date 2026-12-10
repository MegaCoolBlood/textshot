//! Turning mouse gestures into annotation shapes. Pure logic, no Win32.

use textshot_core::annotation::{axis_lock, FreehandBuilder, Shape, Tool};
use textshot_core::config::Pen;
use textshot_core::geometry::{PointF, PointI, RectF, RectI};

/// Free-hand points closer than this to the previous one are dropped.
const FREEHAND_MIN_DISTANCE: f32 = 1.5;

/// A drag with a drawing tool, from button press to release.
#[derive(Clone, Debug)]
pub struct Gesture {
    tool: Tool,
    start: PointI,
    current: PointI,
    shift: bool,
    pub square: bool,
    free: Option<FreehandBuilder>,
    /// The pointer may only move inside this rectangle.
    area: RectI,
}

/// The center of a pixel, where a one pixel wide line is crisp.
fn center(p: PointI) -> PointF {
    PointF::new(p.x as f32 + 0.5, p.y as f32 + 0.5)
}

impl Gesture {
    /// Starts a gesture at `p`, which is kept inside `area` (the selection).
    pub fn begin(tool: Tool, p: PointI, area: RectI) -> Gesture {
        let p = clamp(p, &area);
        Gesture {
            tool,
            start: p,
            current: p,
            shift: false,
            square: false,
            free: (tool == Tool::Free)
                .then(|| FreehandBuilder::new(center(p), FREEHAND_MIN_DISTANCE)),
            area,
        }
    }

    pub fn update(&mut self, p: PointI, shift: bool) {
        self.current = clamp(p, &self.area);
        self.shift = shift;
        if let Some(free) = &mut self.free {
            free.add(center(self.current));
        }
    }

    /// The shape drawn so far, `None` while it is empty (a click without movement).
    pub fn shape(&self, pen: &Pen) -> Option<Shape> {
        let a = self.start;
        let b = if self.square && self.tool.is_area() {
            self.area.square_end(a, self.current)
        } else {
            self.current
        };
        match self.tool {
            Tool::Select | Tool::Text => None,
            Tool::Free => self.free.as_ref().map(|f| Shape::Free(f.points().to_vec())),
            _ if a == b => None,
            Tool::Rect => Some(Shape::Rect(outline_rect(a, b))),
            Tool::Block => Some(Shape::Block(filled_rect(a, b))),
            Tool::Blur => Some(Shape::Blur {
                rect: filled_rect(a, b),
                radius: pen.blur_radius,
            }),
            Tool::Pixelate => Some(Shape::Pixelate {
                rect: filled_rect(a, b),
                block: pen.pixelate_block,
            }),
            Tool::Line | Tool::Arrow => {
                let from = center(a);
                let mut to = center(b);
                if self.shift {
                    to = axis_lock(from, to);
                }
                Some(if self.tool == Tool::Line {
                    Shape::Line { a: from, b: to }
                } else {
                    Shape::Arrow { a: from, b: to }
                })
            }
        }
    }
}

fn clamp(p: PointI, area: &RectI) -> PointI {
    PointI::new(
        p.x.clamp(area.left, (area.right - 1).max(area.left)),
        p.y.clamp(area.top, (area.bottom - 1).max(area.top)),
    )
}

/// The rectangle covering both pixels completely.
fn filled_rect(a: PointI, b: PointI) -> RectF {
    RectF::new(
        a.x.min(b.x) as f32,
        a.y.min(b.y) as f32,
        (a.x.max(b.x) + 1) as f32,
        (a.y.max(b.y) + 1) as f32,
    )
}

/// The path of a stroked rectangle: through the centers of the pixels at the corners, so that
/// a one pixel wide frame covers exactly the pixels between `a` and `b`.
fn outline_rect(a: PointI, b: PointI) -> RectF {
    RectF::new(
        a.x.min(b.x) as f32 + 0.5,
        a.y.min(b.y) as f32 + 0.5,
        a.x.max(b.x) as f32 + 0.5,
        a.y.max(b.y) as f32 + 0.5,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: RectI = RectI {
        left: 100,
        top: 100,
        right: 300,
        bottom: 200,
    };

    fn drag(tool: Tool, from: (i32, i32), to: (i32, i32), shift: bool) -> Option<Shape> {
        let mut g = Gesture::begin(tool, PointI::new(from.0, from.1), AREA);
        g.update(PointI::new(to.0, to.1), shift);
        g.shape(&Pen::default())
    }

    #[test]
    fn a_constrained_area_stays_square_in_every_direction_and_at_the_edge() {
        for tool in [Tool::Rect, Tool::Block, Tool::Blur, Tool::Pixelate] {
            let mut g = Gesture::begin(tool, PointI::new(150, 115), AREA);
            g.square = true;
            for (x, y, side) in [
                (190, 117, 40),
                (110, 110, 15),
                (190, 110, 15),
                (110, 117, 40),
            ] {
                g.update(PointI::new(x, y), false);
                let shape = g.shape(&Pen::default()).unwrap();
                let r = match shape {
                    Shape::Rect(r)
                    | Shape::Block(r)
                    | Shape::Blur { rect: r, .. }
                    | Shape::Pixelate { rect: r, .. } => r,
                    _ => panic!("expected area"),
                };
                assert_eq!(r.width(), r.height());
                assert_eq!(r.width(), (side + i32::from(tool != Tool::Rect)) as f32);
                assert!(r.top >= AREA.top as f32 && r.bottom <= AREA.bottom as f32);
            }
        }
    }

    #[test]
    fn rectangles_are_normalised_whatever_the_drag_direction() {
        let forward = drag(Tool::Block, (110, 120), (150, 160), false);
        let backward = drag(Tool::Block, (150, 160), (110, 120), false);
        assert_eq!(forward, backward);
        assert_eq!(
            forward,
            Some(Shape::Block(RectF::new(110.0, 120.0, 151.0, 161.0)))
        );
    }

    #[test]
    fn a_frame_runs_through_the_pixel_centers() {
        assert_eq!(
            drag(Tool::Rect, (110, 120), (150, 160), false),
            Some(Shape::Rect(RectF::new(110.5, 120.5, 150.5, 160.5)))
        );
    }

    #[test]
    fn a_click_without_movement_draws_nothing_except_a_free_dot() {
        for tool in [
            Tool::Rect,
            Tool::Block,
            Tool::Blur,
            Tool::Pixelate,
            Tool::Line,
            Tool::Arrow,
        ] {
            assert_eq!(drag(tool, (120, 120), (120, 120), false), None, "{tool:?}");
        }
        assert_eq!(
            drag(Tool::Free, (120, 120), (120, 120), false),
            Some(Shape::Free(vec![PointF::new(120.5, 120.5)]))
        );
    }

    #[test]
    fn the_pointer_stays_inside_the_area() {
        let shape = drag(Tool::Block, (150, 150), (900, 900), false);
        assert_eq!(
            shape,
            Some(Shape::Block(RectF::new(150.0, 150.0, 300.0, 200.0)))
        );
        let start_outside = drag(Tool::Block, (0, 0), (120, 120), false);
        assert_eq!(
            start_outside,
            Some(Shape::Block(RectF::new(100.0, 100.0, 121.0, 121.0)))
        );
    }

    #[test]
    fn shift_locks_lines_and_arrows_to_an_axis() {
        let Some(Shape::Line { a, b }) = drag(Tool::Line, (110, 110), (200, 120), true) else {
            panic!("no line");
        };
        assert_eq!(a.y, b.y);
        let Some(Shape::Arrow { a, b }) = drag(Tool::Arrow, (110, 110), (120, 190), true) else {
            panic!("no arrow");
        };
        assert_eq!(a.x, b.x);
        let Some(Shape::Line { a, b }) = drag(Tool::Line, (110, 110), (200, 120), false) else {
            panic!("no line");
        };
        assert_ne!(a.y, b.y);
    }

    #[test]
    fn effects_take_their_strength_from_the_pen() {
        let pen = Pen {
            blur_radius: 33.0,
            pixelate_block: 7.0,
            ..Pen::default()
        };
        let mut g = Gesture::begin(Tool::Blur, PointI::new(110, 110), AREA);
        g.update(PointI::new(150, 150), false);
        assert!(matches!(g.shape(&pen), Some(Shape::Blur { radius, .. }) if radius == 33.0));
        let mut g = Gesture::begin(Tool::Pixelate, PointI::new(110, 110), AREA);
        g.update(PointI::new(150, 150), false);
        assert!(matches!(g.shape(&pen), Some(Shape::Pixelate { block, .. }) if block == 7.0));
    }

    #[test]
    fn free_hand_collects_points_and_skips_tiny_steps() {
        let mut g = Gesture::begin(Tool::Free, PointI::new(110, 110), AREA);
        g.update(PointI::new(111, 110), false);
        g.update(PointI::new(120, 115), false);
        let Some(Shape::Free(points)) = g.shape(&Pen::default()) else {
            panic!("no stroke");
        };
        assert_eq!(points.len(), 2, "the one pixel step is dropped: {points:?}");
    }
}
