//! Moving annotations after they were drawn: finding the one under the pointer and keeping it
//! inside the selection while it is dragged or nudged.

use crate::annotation::{arrow_geometry, Annotation, AreaForm, Shape};
use crate::geometry::{PointF, PointI, RectF};

/// The topmost annotation under `p`, if any.
///
/// `tolerance` is how many pixels beside a thin shape (a line, a frame, a pen stroke) still
/// grab it, so it can be hit without pixel-exact aiming.
pub fn pick(items: &[Annotation], p: PointF, tolerance: f32) -> Option<u64> {
    items
        .iter()
        .rev()
        .find(|a| hits(a, p, tolerance))
        .map(|a| a.id)
}

/// Whether `p` grabs `a`.
///
/// Strokes (frames, lines, arrows, free-hand) are grabbed along their path, not in the empty
/// space they enclose. Filled areas (blocks, blur, pixelation) and text are grabbed anywhere
/// inside their bounds.
pub fn hits(a: &Annotation, p: PointF, tolerance: f32) -> bool {
    let p = if a.rotation == 0 {
        p
    } else {
        p.rotated(a.local_bounds().center(), -a.rotation)
    };
    let reach = a.style.width / 2.0 + tolerance;
    match &a.shape {
        Shape::Rect(r)
        | Shape::Block(r)
        | Shape::Blur { rect: r, .. }
        | Shape::Pixelate { rect: r, .. } => {
            let frame = matches!(a.shape, Shape::Rect(_));
            match a.form {
                AreaForm::Oval => {
                    let center = r.center();
                    let inside = |pad: f32| {
                        let (rx, ry) = (r.width() / 2.0 + pad, r.height() / 2.0 + pad);
                        rx > 0.0
                            && ry > 0.0
                            && ((p.x - center.x) / rx).powi(2) + ((p.y - center.y) / ry).powi(2)
                                <= 1.0
                    };
                    if frame {
                        inside(reach) && !inside(-reach)
                    } else {
                        inside(0.0)
                    }
                }
                AreaForm::Triangle => {
                    let t = r.triangle();
                    if frame {
                        segment_distance(p, t[0], t[1])
                            .min(segment_distance(p, t[1], t[2]))
                            .min(segment_distance(p, t[2], t[0]))
                            <= reach
                    } else {
                        r.contains(p) && triangle_distance(p, t) == 0.0
                    }
                }
                AreaForm::Rectangle if frame => outline_distance(r, p) <= reach,
                AreaForm::Rectangle => at_least(*r, tolerance * 2.0).contains(p),
            }
        }
        Shape::Line { a, b } => segment_distance(p, *a, *b) <= reach,
        Shape::Arrow { a: tail, b: tip } => {
            segment_distance(p, *tail, *tip) <= reach
                || arrow_geometry(*tail, *tip, a.style.width)
                    .is_some_and(|g| triangle_distance(p, g.head) <= tolerance)
        }
        Shape::Free(points) => polyline_distance(points, p) <= reach,
        Shape::Text { .. } => at_least(a.local_bounds(), tolerance * 2.0).contains(p),
    }
}

/// `r`, widened or heightened around its center to at least `min` pixels.
fn at_least(r: RectF, min: f32) -> RectF {
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (hw, hh) = (r.width().max(min) / 2.0, r.height().max(min) / 2.0);
    RectF::new(cx - hw, cy - hh, cx + hw, cy + hh)
}

/// Distance from `p` to the border of `r`, inside or outside.
fn outline_distance(r: &RectF, p: PointF) -> f32 {
    let out_x = (r.left - p.x).max(p.x - r.right).max(0.0);
    let out_y = (r.top - p.y).max(p.y - r.bottom).max(0.0);
    if out_x > 0.0 || out_y > 0.0 {
        out_x.hypot(out_y)
    } else {
        (p.x - r.left)
            .min(r.right - p.x)
            .min(p.y - r.top)
            .min(r.bottom - p.y)
    }
}

/// Distance from `p` to the segment `a`-`b`.
fn segment_distance(p: PointF, a: PointF, b: PointF) -> f32 {
    let (vx, vy) = (b.x - a.x, b.y - a.y);
    let len2 = vx * vx + vy * vy;
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * vx + (p.y - a.y) * vy) / len2).clamp(0.0, 1.0);
    p.distance(PointF::new(a.x + t * vx, a.y + t * vy))
}

/// Distance from `p` to the path through `points`; infinite for an empty path.
fn polyline_distance(points: &[PointF], p: PointF) -> f32 {
    match points {
        [] => f32::INFINITY,
        [only] => p.distance(*only),
        _ => points
            .windows(2)
            .map(|w| segment_distance(p, w[0], w[1]))
            .fold(f32::INFINITY, f32::min),
    }
}

/// Distance from `p` to the filled triangle: zero inside.
fn triangle_distance(p: PointF, t: [PointF; 3]) -> f32 {
    let side = |a: PointF, b: PointF| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let (s0, s1, s2) = (side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0]));
    let inside = (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0);
    if inside {
        return 0.0;
    }
    segment_distance(p, t[0], t[1])
        .min(segment_distance(p, t[1], t[2]))
        .min(segment_distance(p, t[2], t[0]))
}

/// Limits a move of `bounds` by `(dx, dy)` so that the result stays inside `area`.
///
/// Each axis is handled on its own. An edge that is already outside `area` (the selection was
/// made smaller after drawing) is not pulled back, but it cannot move further out either.
pub fn clamp_translation(bounds: RectF, dx: f32, dy: f32, area: RectF) -> (f32, f32) {
    let axis = |lo: f32, hi: f32, area_lo: f32, area_hi: f32, d: f32| {
        let min = if lo >= area_lo { area_lo - lo } else { 0.0 };
        let max = if hi <= area_hi { area_hi - hi } else { 0.0 };
        d.clamp(min, max)
    };
    (
        axis(bounds.left, bounds.right, area.left, area.right, dx),
        axis(bounds.top, bounds.bottom, area.top, area.bottom, dy),
    )
}

/// Where a copy of an annotation with `bounds` goes: `offset` pixels right and down, or left
/// and up on an axis where that would not fit into `area`. The copy is clamped like a move, so
/// it only lies exactly on top of the original if there is no room at all.
pub fn duplicate_offset(bounds: RectF, offset: f32, area: RectF) -> (f32, f32) {
    let (dx, dy) = clamp_translation(bounds, offset, offset, area);
    let (ux, uy) = clamp_translation(bounds, -offset, -offset, area);
    (
        if dx > 0.0 { dx } else { ux },
        if dy > 0.0 { dy } else { uy },
    )
}

/// Dragging one annotation with the mouse, from the press to the release.
///
/// The pointer position decides the total offset from the press; [`MoveDrag::update`] returns
/// how far the annotation still has to move to reach it.
#[derive(Clone, Copy, Debug)]
pub struct MoveDrag {
    id: u64,
    /// The bounds of the annotation when it was grabbed.
    bounds: RectF,
    /// The annotation may not leave this rectangle.
    area: RectF,
    start: PointI,
    applied: (f32, f32),
}

impl MoveDrag {
    pub fn begin(id: u64, bounds: RectF, area: RectF, start: PointI) -> MoveDrag {
        MoveDrag {
            id,
            bounds,
            area,
            start,
            applied: (0.0, 0.0),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// The pointer is at `p`: returns the step that brings the annotation there, `(0, 0)` if it
    /// is already in place or cannot go further.
    pub fn update(&mut self, p: PointI) -> (f32, f32) {
        let wanted = clamp_translation(
            self.bounds,
            (p.x - self.start.x) as f32,
            (p.y - self.start.y) as f32,
            self.area,
        );
        let step = (wanted.0 - self.applied.0, wanted.1 - self.applied.1);
        self.applied = wanted;
        step
    }

    /// How far the annotation has been moved since the press.
    pub fn total(&self) -> (f32, f32) {
        self.applied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{FontSpec, Style};
    use crate::color::Rgba;

    fn annotation(id: u64, shape: Shape, width: f32) -> Annotation {
        Annotation {
            id,
            form: AreaForm::Rectangle,
            rotation: 0,
            shape,
            style: Style {
                color: Rgba::RED,
                width,
            },
        }
    }

    fn pt(x: f32, y: f32) -> PointF {
        PointF::new(x, y)
    }

    fn rect(l: f32, t: f32, r: f32, b: f32) -> RectF {
        RectF::new(l, t, r, b)
    }

    #[test]
    fn shaped_frames_and_fills_are_picked_on_the_rotated_contour() {
        let r = rect(10.0, 30.0, 90.0, 70.0);
        for form in [AreaForm::Oval, AreaForm::Triangle] {
            for frame in [true, false] {
                let mut a = annotation(
                    1,
                    if frame {
                        Shape::Rect(r)
                    } else {
                        Shape::Block(r)
                    },
                    2.0,
                );
                a.form = form;
                a.rotation = 90;
                assert_eq!(hits(&a, r.center(), 0.1), !frame);
                assert!(!hits(&a, pt(11.0, 31.0).rotated(r.center(), 90), 0.1));
                assert!(hits(&a, pt(50.0, 30.5).rotated(r.center(), 90), 0.1));
            }
        }
    }

    #[test]
    fn a_frame_is_grabbed_on_its_border_not_inside() {
        let a = annotation(1, Shape::Rect(rect(100.0, 100.0, 200.0, 160.0)), 2.0);
        assert!(hits(&a, pt(100.0, 130.0), 4.0), "on the left edge");
        assert!(
            hits(&a, pt(150.0, 163.0), 4.0),
            "just below the bottom edge"
        );
        assert!(hits(&a, pt(150.0, 103.0), 4.0), "just inside the top edge");
        assert!(!hits(&a, pt(150.0, 130.0), 4.0), "the middle is empty");
        assert!(!hits(&a, pt(150.0, 170.0), 4.0), "far outside");
    }

    #[test]
    fn filled_areas_are_grabbed_anywhere_inside() {
        for shape in [
            Shape::Block(rect(10.0, 10.0, 60.0, 40.0)),
            Shape::Blur {
                rect: rect(10.0, 10.0, 60.0, 40.0),
                radius: 8.0,
            },
            Shape::Pixelate {
                rect: rect(10.0, 10.0, 60.0, 40.0),
                block: 8.0,
            },
        ] {
            let a = annotation(1, shape, 2.0);
            assert!(hits(&a, pt(35.0, 25.0), 4.0));
            assert!(hits(&a, pt(10.5, 10.5), 4.0));
            assert!(hits(&a, pt(59.5, 39.5), 4.0));
            assert!(!hits(&a, pt(60.5, 25.0), 4.0));
            assert!(!hits(&a, pt(35.0, 5.0), 4.0));
        }
    }

    #[test]
    fn a_hairline_block_can_still_be_grabbed() {
        let a = annotation(1, Shape::Block(rect(10.0, 10.0, 11.0, 80.0)), 2.0);
        assert!(hits(&a, pt(13.0, 40.0), 4.0));
        assert!(!hits(&a, pt(30.0, 40.0), 4.0));
    }

    #[test]
    fn a_line_is_grabbed_along_its_length_with_tolerance() {
        let a = annotation(
            1,
            Shape::Line {
                a: pt(0.0, 0.0),
                b: pt(100.0, 0.0),
            },
            4.0,
        );
        assert!(hits(&a, pt(50.0, 5.0), 4.0), "within width/2 + tolerance");
        assert!(!hits(&a, pt(50.0, 7.0), 4.0));
        assert!(hits(&a, pt(103.0, 0.0), 4.0), "past the end cap");
        assert!(!hits(&a, pt(110.0, 0.0), 4.0));
    }

    #[test]
    fn an_arrow_is_grabbed_on_the_shaft_and_the_head() {
        let a = annotation(
            1,
            Shape::Arrow {
                a: pt(0.0, 0.0),
                b: pt(100.0, 0.0),
            },
            2.0,
        );
        assert!(hits(&a, pt(40.0, 2.0), 3.0), "shaft");
        // The head is wider than the shaft: 12 px long, 5.4 px to either side at the base.
        assert!(hits(&a, pt(90.0, 4.5), 1.0), "head");
        assert!(!hits(&a, pt(40.0, 10.0), 3.0), "beside the shaft");
        assert!(!hits(&a, pt(90.0, 12.0), 3.0), "beside the head");
    }

    #[test]
    fn a_zero_length_arrow_is_a_point() {
        let a = annotation(
            1,
            Shape::Arrow {
                a: pt(5.0, 5.0),
                b: pt(5.0, 5.0),
            },
            2.0,
        );
        assert!(hits(&a, pt(6.0, 5.0), 3.0));
        assert!(!hits(&a, pt(20.0, 5.0), 3.0));
    }

    #[test]
    fn free_hand_strokes_are_grabbed_along_the_path() {
        let a = annotation(
            1,
            Shape::Free(vec![pt(0.0, 0.0), pt(50.0, 0.0), pt(50.0, 50.0)]),
            3.0,
        );
        assert!(hits(&a, pt(25.0, 2.0), 3.0));
        assert!(hits(&a, pt(52.0, 30.0), 3.0));
        assert!(!hits(&a, pt(25.0, 25.0), 3.0), "inside the corner");
        let dot = annotation(2, Shape::Free(vec![pt(10.0, 10.0)]), 4.0);
        assert!(hits(&dot, pt(12.0, 10.0), 3.0));
        assert!(!hits(&dot, pt(30.0, 10.0), 3.0));
        let empty = annotation(3, Shape::Free(Vec::new()), 4.0);
        assert!(!hits(&empty, pt(0.0, 0.0), 3.0));
    }

    #[test]
    fn text_is_grabbed_anywhere_in_its_box() {
        let a = annotation(
            1,
            Shape::Text {
                pos: pt(100.0, 50.0),
                text: "hello".into(),
                font: FontSpec::default(),
                size: (60.0, 20.0),
            },
            1.0,
        );
        assert!(hits(&a, pt(101.0, 51.0), 4.0));
        assert!(hits(&a, pt(150.0, 69.0), 4.0));
        assert!(!hits(&a, pt(165.0, 60.0), 4.0));
        assert!(!hits(&a, pt(130.0, 80.0), 4.0));
    }

    #[test]
    fn the_topmost_annotation_wins() {
        let below = annotation(1, Shape::Block(rect(0.0, 0.0, 100.0, 100.0)), 2.0);
        let above = annotation(2, Shape::Block(rect(50.0, 50.0, 150.0, 150.0)), 2.0);
        let items = [below, above];
        assert_eq!(pick(&items, pt(70.0, 70.0), 4.0), Some(2));
        assert_eq!(pick(&items, pt(10.0, 10.0), 4.0), Some(1));
        assert_eq!(pick(&items, pt(300.0, 300.0), 4.0), None);
        assert_eq!(pick(&[], pt(0.0, 0.0), 4.0), None);
    }

    #[test]
    fn a_move_stays_inside_the_area() {
        let area = rect(100.0, 100.0, 300.0, 200.0);
        let bounds = rect(120.0, 120.0, 160.0, 140.0);
        assert_eq!(clamp_translation(bounds, 30.0, -5.0, area), (30.0, -5.0));
        assert_eq!(clamp_translation(bounds, 500.0, 500.0, area), (140.0, 60.0));
        assert_eq!(
            clamp_translation(bounds, -500.0, -500.0, area),
            (-20.0, -20.0)
        );
    }

    #[test]
    fn a_shape_that_sticks_out_is_not_pulled_back_but_may_move_inwards() {
        let area = rect(100.0, 100.0, 300.0, 200.0);
        // Sticks out on the left, fits on the right.
        let bounds = rect(80.0, 120.0, 160.0, 140.0);
        assert_eq!(clamp_translation(bounds, -10.0, 0.0, area), (0.0, 0.0));
        assert_eq!(clamp_translation(bounds, 30.0, 0.0, area), (30.0, 0.0));
        assert_eq!(clamp_translation(bounds, 500.0, 0.0, area), (140.0, 0.0));
        // Larger than the area: it can only move along the other axis.
        let wide = rect(50.0, 120.0, 400.0, 140.0);
        assert_eq!(clamp_translation(wide, 20.0, 10.0, area), (0.0, 10.0));
    }

    #[test]
    fn dragging_follows_the_pointer_in_steps() {
        let area = rect(0.0, 0.0, 200.0, 100.0);
        let mut drag = MoveDrag::begin(7, rect(10.0, 10.0, 30.0, 30.0), area, PointI::new(20, 20));
        assert_eq!(drag.id(), 7);
        assert_eq!(drag.update(PointI::new(20, 20)), (0.0, 0.0));
        assert_eq!(drag.update(PointI::new(25, 18)), (5.0, -2.0));
        assert_eq!(drag.update(PointI::new(30, 18)), (5.0, 0.0));
        assert_eq!(drag.total(), (10.0, -2.0));
        // Back to where it started.
        assert_eq!(drag.update(PointI::new(20, 20)), (-10.0, 2.0));
        assert_eq!(drag.total(), (0.0, 0.0));
    }

    #[test]
    fn dragging_stops_at_the_edge_of_the_area_and_comes_back_with_the_pointer() {
        let area = rect(0.0, 0.0, 200.0, 100.0);
        let mut drag = MoveDrag::begin(1, rect(10.0, 10.0, 30.0, 30.0), area, PointI::new(20, 20));
        assert_eq!(drag.update(PointI::new(1000, 20)), (170.0, 0.0));
        assert_eq!(drag.update(PointI::new(2000, 20)), (0.0, 0.0));
        // The pointer is at 150 now, which asks for an offset of 130: the annotation follows
        // again as soon as that is within its reach.
        assert_eq!(drag.update(PointI::new(150, 20)), (-40.0, 0.0));
        assert_eq!(drag.total(), (130.0, 0.0));
    }

    #[test]
    fn a_copy_goes_down_and_right_unless_that_leaves_the_area() {
        let area = rect(100.0, 100.0, 300.0, 200.0);
        let middle = rect(120.0, 120.0, 160.0, 140.0);
        assert_eq!(duplicate_offset(middle, 10.0, area), (10.0, 10.0));
        // Against the right edge it goes left, against the bottom edge up; each axis on its own.
        let right = rect(250.0, 120.0, 300.0, 140.0);
        assert_eq!(duplicate_offset(right, 10.0, area), (-10.0, 10.0));
        let corner = rect(250.0, 150.0, 300.0, 200.0);
        assert_eq!(duplicate_offset(corner, 10.0, area), (-10.0, -10.0));
        // Some room is used, even if it is less than the offset.
        let nearly = rect(250.0, 120.0, 296.0, 140.0);
        assert_eq!(duplicate_offset(nearly, 10.0, area), (4.0, 10.0));
        // Filling the area leaves no room anywhere: the copy lies on top of the original.
        assert_eq!(duplicate_offset(area, 10.0, area), (0.0, 0.0));
    }
}
