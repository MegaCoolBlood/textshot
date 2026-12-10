//! The list of drawings: names, row order, scrolling and the geometry of the panel.
//!
//! The panel lists the annotations like the layers panel of an image editor: the top row is the
//! frontmost drawing. Everything here is pure, so the layout can be tested and so tests can click
//! on exact positions.

use crate::annotation::{Annotation, AreaForm, Shape, Tool};
use crate::config::CaptureAction;
use crate::geometry::{PointI, RectI};

/// Characters of a text drawing shown in its row before it is cut off.
const TEXT_PREVIEW: usize = 24;

/// What a row of the list says about `a`: the kind of drawing and, for text, its beginning.
pub fn describe(a: &Annotation) -> String {
    let Shape::Text { text, .. } = &a.shape else {
        if a.form != AreaForm::Rectangle && a.shape.tool().is_area() {
            let kind = match a.shape.tool() {
                Tool::Rect => "Frame",
                Tool::Block => "Fill",
                other => kind_name(other),
            };
            return format!("{kind}: {}", a.form.name());
        }
        return kind_name(a.shape.tool()).to_string();
    };
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(TEXT_PREVIEW).collect();
    match (head.is_empty(), chars.next().is_some()) {
        (true, _) => "Text".to_string(),
        (false, false) => format!("Text: {head}"),
        (false, true) => format!("Text: {head}\u{2026}"),
    }
}

/// The name of the kind of drawing a tool creates.
pub fn kind_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "Selection",
        Tool::Rect => "Rectangle",
        Tool::Block => "Filled block",
        Tool::Blur => "Blur",
        Tool::Pixelate => "Pixelate",
        Tool::Line => "Line",
        Tool::Arrow => "Arrow",
        Tool::Free => "Freehand",
        Tool::Text => "Text",
    }
}

/// Whether the pen color shows in the drawing (blur and pixelate only distort the image).
pub fn uses_color(shape: &Shape) -> bool {
    !matches!(shape, Shape::Blur { .. } | Shape::Pixelate { .. })
}

/// The row of the list that shows the annotation at the z position `z` (row 0 is the front).
pub fn row_of_z(total: usize, z: usize) -> usize {
    total.saturating_sub(1).saturating_sub(z)
}

/// The z position of the annotation shown in `row`; the inverse of [`row_of_z`].
pub fn z_of_row(total: usize, row: usize) -> usize {
    total.saturating_sub(1).saturating_sub(row)
}

/// The z position a row ends up at when it is dropped into the `gap` between rows: gap `g` is the
/// line above row `g`, and `total` is the line below the last row.
pub fn drop_z(total: usize, from_row: usize, gap: usize) -> usize {
    let gap = gap.min(total);
    let to_row = if gap > from_row { gap - 1 } else { gap };
    z_of_row(total, to_row)
}

/// The first row to show so that no space is left empty below the last row.
pub fn clamp_first(first: usize, total: usize, slots: usize) -> usize {
    first.min(total.saturating_sub(slots))
}

/// Scrolls as little as needed to bring `row` into the `slots` visible rows.
pub fn scroll_to_show(first: usize, row: usize, total: usize, slots: usize) -> usize {
    let first = if row < first {
        row
    } else if row >= first + slots {
        row + 1 - slots.max(1)
    } else {
        first
    };
    clamp_first(first, total, slots)
}

/// The buttons below the list; they act on the selected drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayerButton {
    ToFront,
    Raise,
    Lower,
    ToBack,
    Duplicate,
    Delete,
}

impl LayerButton {
    pub const ALL: [LayerButton; 6] = [
        LayerButton::ToFront,
        LayerButton::Raise,
        LayerButton::Lower,
        LayerButton::ToBack,
        LayerButton::Duplicate,
        LayerButton::Delete,
    ];

    pub fn title(self) -> &'static str {
        match self {
            LayerButton::ToFront => "Bring to front",
            LayerButton::Raise => "Bring forward",
            LayerButton::Lower => "Send backward",
            LayerButton::ToBack => "Send to back",
            LayerButton::Duplicate => "Duplicate",
            LayerButton::Delete => "Delete",
        }
    }

    /// The capture action with the same effect; its hotkey is shown in the tooltip.
    pub fn action(self) -> CaptureAction {
        match self {
            LayerButton::ToFront => CaptureAction::BringToFront,
            LayerButton::Raise => CaptureAction::BringForward,
            LayerButton::Lower => CaptureAction::SendBackward,
            LayerButton::ToBack => CaptureAction::SendToBack,
            LayerButton::Duplicate => CaptureAction::DuplicateAnnotation,
            LayerButton::Delete => CaptureAction::DeleteAnnotation,
        }
    }

    /// The button that does what `action` says, if there is one.
    pub fn of(action: CaptureAction) -> Option<LayerButton> {
        LayerButton::ALL.into_iter().find(|b| b.action() == action)
    }

    /// Whether the button does anything for a drawing at the z position `z` of `total`.
    pub fn enabled(self, z: Option<usize>, total: usize) -> bool {
        let Some(z) = z else {
            return false;
        };
        match self {
            LayerButton::ToFront | LayerButton::Raise => z + 1 < total,
            LayerButton::Lower | LayerButton::ToBack => z > 0,
            LayerButton::Duplicate | LayerButton::Delete => true,
        }
    }
}

/// The part of the panel under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelHit {
    Close,
    /// A drawing; the number counts from the top of the list.
    Row(usize),
    Button(LayerButton),
    Scrollbar,
    /// Anywhere else on the panel; it takes the click so nothing below it reacts.
    Background,
}

const WIDTH: i32 = 248;
const HEADER: i32 = 32;
const ROW: i32 = 28;
const FOOTER: i32 = 44;
const PAD: i32 = 8;
const BUTTON: i32 = 32;
const BUTTON_GAP: i32 = 8;
const CLOSE: i32 = 24;
const SCROLLBAR: i32 = 8;
const ROW_INSET: i32 = 4;
const MIN_THUMB: i32 = 20;
const MARGIN: i32 = 8;
const MAX_ROWS: i32 = 10;
/// Rows of space for the "no drawings" text of an empty list.
const MIN_ROWS: i32 = 2;

/// Where everything in the panel is, in physical pixels.
#[derive(Clone, Debug)]
pub struct PanelLayout {
    pub rect: RectI,
    pub header: RectI,
    pub close: RectI,
    /// The rows including the scrollbar.
    pub list: RectI,
    pub buttons: [(LayerButton, RectI); 6],
    /// Present when there are more drawings than rows.
    pub track: Option<RectI>,
    pub thumb: Option<RectI>,
    pub total: usize,
    /// The row at the top of the visible part.
    pub first: usize,
    /// How many rows fit.
    pub slots: usize,
    pub row_height: i32,
    pub scale: f32,
}

impl PanelLayout {
    /// Places the panel next to the `selection`, out of the way of the `avoid` rectangle (the
    /// toolbar), and lays out `total` rows starting with row `first`.
    pub fn new(
        selection: &RectI,
        avoid: &RectI,
        bounds: &RectI,
        scale: f32,
        total: usize,
        first: usize,
    ) -> PanelLayout {
        let s = |v: i32| (v as f32 * scale).round() as i32;
        let (header, row_height, footer) = (s(HEADER), s(ROW), s(FOOTER));
        let room = (bounds.height() - 2 * s(MARGIN) - header - footer) / row_height.max(1);
        let slots = (total as i32)
            .clamp(MIN_ROWS, MAX_ROWS)
            .min(room.max(MIN_ROWS)) as usize;
        let width = s(WIDTH).min(bounds.width());
        let height = (header + slots as i32 * row_height + footer).min(bounds.height());
        let rect = place_panel(selection, avoid, (width, height), bounds, s(MARGIN));
        Self::build(rect, slots, scale, total, first)
    }

    /// Lays out a panel that already has its place; `rect` is the size `new` gave it. This is how
    /// a panel is rebuilt from the rectangle that was logged.
    pub fn at(rect: RectI, scale: f32, total: usize, first: usize) -> PanelLayout {
        let s = |v: i32| (v as f32 * scale).round() as i32;
        let rows = (rect.height() - s(HEADER) - s(FOOTER)) / (s(ROW)).max(1);
        Self::build(rect, rows.max(1) as usize, scale, total, first)
    }

    fn build(rect: RectI, slots: usize, scale: f32, total: usize, first: usize) -> PanelLayout {
        let s = |v: i32| (v as f32 * scale).round() as i32;
        let (header, row_height, footer) = (s(HEADER), s(ROW), s(FOOTER));
        let first = clamp_first(first, total, slots);

        let header_rect = RectI::new(rect.left, rect.top, rect.right, rect.top + header);
        let close_size = s(CLOSE);
        let close = RectI::from_size(
            rect.right - s(PAD) / 2 - close_size,
            rect.top + (header - close_size) / 2,
            close_size,
            close_size,
        );
        let list = RectI::new(
            rect.left,
            header_rect.bottom,
            rect.right,
            header_rect.bottom + slots as i32 * row_height,
        );
        let button_size = s(BUTTON);
        let button_top = list.bottom + (footer - button_size) / 2;
        let buttons = LayerButton::ALL.map(|b| {
            let n = LayerButton::ALL.iter().position(|x| *x == b).unwrap_or(0) as i32;
            let left = rect.left + s(PAD) + n * (button_size + s(BUTTON_GAP));
            (
                b,
                RectI::from_size(left, button_top, button_size, button_size),
            )
        });

        let scrolls = total > slots;
        let track = scrolls.then(|| {
            let right = list.right - s(ROW_INSET);
            RectI::new(right - s(SCROLLBAR), list.top, right, list.bottom)
        });
        let thumb = track.map(|t| {
            let height = (t.height() * slots as i32 / total as i32)
                .max(s(MIN_THUMB))
                .min(t.height());
            let travel = t.height() - height;
            let range = (total - slots).max(1) as i32;
            let top = t.top + travel * first as i32 / range;
            RectI::from_size(t.left, top, t.width(), height)
        });
        PanelLayout {
            rect,
            header: header_rect,
            close,
            list,
            buttons,
            track,
            thumb,
            total,
            first,
            slots,
            row_height,
            scale,
        }
    }

    /// The rows that are shown, counted from the top of the list.
    pub fn visible_rows(&self) -> std::ops::Range<usize> {
        self.first..(self.first + self.slots).min(self.total)
    }

    /// The rectangle of a row, or `None` while it is scrolled out of view.
    pub fn row_rect(&self, row: usize) -> Option<RectI> {
        if !self.visible_rows().contains(&row) {
            return None;
        }
        let s = |v: i32| (v as f32 * self.scale).round() as i32;
        let top = self.list.top + (row - self.first) as i32 * self.row_height;
        let right = match self.track {
            Some(t) => t.left - s(ROW_INSET),
            None => self.list.right - s(ROW_INSET),
        };
        Some(RectI::new(
            self.list.left + s(ROW_INSET),
            top,
            right,
            top + self.row_height,
        ))
    }

    /// The row under `p`.
    pub fn row_at(&self, p: PointI) -> Option<usize> {
        if !self.list.contains(p) {
            return None;
        }
        let row = self.first + ((p.y - self.list.top) / self.row_height.max(1)) as usize;
        let rect = self.row_rect(row)?;
        (p.x >= rect.left && p.x < rect.right).then_some(row)
    }

    /// What `p` is over, or `None` outside the panel.
    pub fn hit(&self, p: PointI) -> Option<PanelHit> {
        if !self.rect.contains(p) {
            return None;
        }
        if self.close.contains(p) {
            return Some(PanelHit::Close);
        }
        if let Some((button, _)) = self.buttons.iter().find(|(_, r)| r.contains(p)) {
            return Some(PanelHit::Button(*button));
        }
        if self.track.is_some_and(|t| t.inflate(2).contains(p)) {
            return Some(PanelHit::Scrollbar);
        }
        Some(self.row_at(p).map_or(PanelHit::Background, PanelHit::Row))
    }

    /// The gap between rows that a dragged row at height `y` would be dropped into: gap `g` is
    /// the line above row `g`. It stays within the visible rows.
    pub fn gap_at(&self, y: i32) -> usize {
        let half = self.row_height / 2;
        let step = (y - self.list.top + half).div_euclid(self.row_height.max(1));
        let first = self.first as i32;
        let last = (self.first + self.slots).min(self.total) as i32;
        (first + step).clamp(first, last) as usize
    }

    /// The height of the line that marks a gap.
    pub fn gap_y(&self, gap: usize) -> i32 {
        self.list.top + (gap.saturating_sub(self.first)) as i32 * self.row_height
    }

    /// The first row to show when the scrollbar thumb is dragged to height `y`.
    pub fn first_at(&self, y: i32) -> usize {
        let (Some(track), Some(thumb)) = (self.track, self.thumb) else {
            return 0;
        };
        let travel = (track.height() - thumb.height()).max(1);
        let t = ((y - track.top - thumb.height() / 2) as f32 / travel as f32).clamp(0.0, 1.0);
        let first = (t * (self.total - self.slots) as f32).round() as usize;
        clamp_first(first, self.total, self.slots)
    }
}

/// Puts a panel of `size` beside the selection: on the right, else on the left, else inside at
/// the right edge. Each place is tried level with the top of the selection, then above and below
/// the `avoid` rectangle, and the first one that does not cover it wins.
fn place_panel(
    selection: &RectI,
    avoid: &RectI,
    size: (i32, i32),
    bounds: &RectI,
    gap: i32,
) -> RectI {
    let (w, h) = size;
    let right_edge = selection.right + gap;
    let left_edge = selection.left - gap - w;
    let mut columns = Vec::with_capacity(3);
    if right_edge + w <= bounds.right {
        columns.push(right_edge);
    }
    if left_edge >= bounds.left {
        columns.push(left_edge);
    }
    columns.push((selection.right - gap - w).max(bounds.left));

    let fit = |top: i32| top.clamp(bounds.top, (bounds.bottom - h).max(bounds.top));
    let rows = [
        fit(selection.top),
        fit(avoid.top - gap - h),
        fit(avoid.bottom + gap),
    ];
    for left in &columns {
        for top in rows {
            let rect = RectI::from_size(*left, top, w, h);
            if rect.intersect(avoid).is_none() {
                return rect;
            }
        }
    }
    RectI::from_size(columns[0], rows[0], w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{FontSpec, Style};
    use crate::color::Rgba;
    use crate::geometry::{PointF, RectF};

    const MONITOR: RectI = RectI {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn annotation(shape: Shape) -> Annotation {
        Annotation {
            id: 1,
            form: AreaForm::Rectangle,
            rotation: 0,
            shape,
            style: Style {
                color: Rgba::RED,
                width: 2.0,
            },
        }
    }

    fn text(s: &str) -> Annotation {
        annotation(Shape::Text {
            pos: PointF::new(0.0, 0.0),
            text: s.to_string(),
            font: FontSpec::default(),
            size: (10.0, 10.0),
        })
    }

    fn panel(total: usize, first: usize) -> PanelLayout {
        let selection = RectI::new(300, 200, 900, 700);
        let toolbar = RectI::new(100, 706, 900, 756);
        PanelLayout::new(&selection, &toolbar, &MONITOR, 1.0, total, first)
    }

    #[test]
    fn describes_every_kind_of_drawing() {
        let r = RectF::new(0.0, 0.0, 5.0, 5.0);
        let p = PointF::new(1.0, 1.0);
        let named = |shape| describe(&annotation(shape));
        assert_eq!(named(Shape::Rect(r)), "Rectangle");
        assert_eq!(named(Shape::Block(r)), "Filled block");
        assert_eq!(
            named(Shape::Blur {
                rect: r,
                radius: 4.0
            }),
            "Blur"
        );
        assert_eq!(
            named(Shape::Pixelate {
                rect: r,
                block: 4.0
            }),
            "Pixelate"
        );
        assert_eq!(named(Shape::Line { a: p, b: p }), "Line");
        assert_eq!(named(Shape::Arrow { a: p, b: p }), "Arrow");
        assert_eq!(named(Shape::Free(vec![p])), "Freehand");
    }

    #[test]
    fn text_rows_show_the_beginning_on_one_line() {
        assert_eq!(describe(&text("Hello")), "Text: Hello");
        assert_eq!(
            describe(&text("two\n  lines\r\nhere")),
            "Text: two lines here"
        );
        assert_eq!(describe(&text("")), "Text");
        assert_eq!(describe(&text(" \n ")), "Text");
        let long = "x".repeat(TEXT_PREVIEW);
        assert_eq!(describe(&text(&long)), format!("Text: {long}"));
        assert_eq!(
            describe(&text(&format!("{long}y"))),
            format!("Text: {long}\u{2026}")
        );
        assert_eq!(describe(&text("ÄÖÜ ünï")), "Text: ÄÖÜ ünï");
    }

    #[test]
    fn only_drawings_with_a_pen_color_show_a_swatch() {
        let r = RectF::new(0.0, 0.0, 5.0, 5.0);
        assert!(uses_color(&Shape::Rect(r)));
        assert!(uses_color(&Shape::Block(r)));
        assert!(!uses_color(&Shape::Blur {
            rect: r,
            radius: 4.0
        }));
        assert!(!uses_color(&Shape::Pixelate {
            rect: r,
            block: 4.0
        }));
    }

    #[test]
    fn the_front_drawing_is_the_top_row() {
        assert_eq!(row_of_z(4, 3), 0);
        assert_eq!(row_of_z(4, 0), 3);
        for z in 0..4 {
            assert_eq!(z_of_row(4, row_of_z(4, z)), z);
        }
        assert_eq!((row_of_z(0, 0), z_of_row(0, 0)), (0, 0));
    }

    #[test]
    fn dropping_a_row_into_a_gap_gives_the_new_z_position() {
        // Rows from the top: 0 = z3, 1 = z2, 2 = z1, 3 = z0.
        assert_eq!(drop_z(4, 0, 4), 0, "below the last row: to the back");
        assert_eq!(drop_z(4, 3, 0), 3, "above the first row: to the front");
        assert_eq!(drop_z(4, 1, 1), 2, "dropped where it was");
        assert_eq!(drop_z(4, 1, 2), 2, "dropped just below where it was");
        assert_eq!(drop_z(4, 0, 2), 2, "one row down: between rows 1 and 2");
        assert_eq!(drop_z(4, 3, 1), 2);
        assert_eq!(drop_z(4, 2, 99), 0, "a gap past the end is the end");
    }

    #[test]
    fn scrolling_brings_a_row_into_view_with_the_least_movement() {
        assert_eq!(scroll_to_show(0, 3, 20, 10), 0);
        assert_eq!(scroll_to_show(0, 10, 20, 10), 1);
        assert_eq!(scroll_to_show(5, 2, 20, 10), 2);
        assert_eq!(scroll_to_show(5, 14, 20, 10), 5);
        assert_eq!(scroll_to_show(9, 19, 20, 10), 10);
        assert_eq!(clamp_first(50, 20, 10), 10);
        assert_eq!(clamp_first(3, 5, 10), 0);
    }

    #[test]
    fn the_buttons_follow_the_selection_and_its_place_in_the_stack() {
        use LayerButton::*;
        for b in LayerButton::ALL {
            assert!(!b.enabled(None, 3), "{b:?} without a selection");
        }
        for b in LayerButton::ALL {
            assert_eq!(
                b.enabled(Some(0), 1),
                matches!(b, Duplicate | Delete),
                "{b:?} for the only drawing"
            );
        }
        assert!(ToFront.enabled(Some(0), 3) && Raise.enabled(Some(1), 3));
        assert!(!ToFront.enabled(Some(2), 3) && !Raise.enabled(Some(2), 3));
        assert!(Lower.enabled(Some(2), 3) && ToBack.enabled(Some(1), 3));
        assert!(!Lower.enabled(Some(0), 3) && !ToBack.enabled(Some(0), 3));
        assert_eq!(Duplicate.action(), CaptureAction::DuplicateAnnotation);
        assert_eq!(Delete.action(), CaptureAction::DeleteAnnotation);
        assert_eq!(Raise.action(), CaptureAction::BringForward);
    }

    #[test]
    fn every_button_has_its_own_action_and_back() {
        for b in LayerButton::ALL {
            assert_eq!(LayerButton::of(b.action()), Some(b));
        }
        assert_eq!(LayerButton::of(CaptureAction::Undo), None);
        assert_eq!(
            LayerButton::of(CaptureAction::SendToBack),
            Some(LayerButton::ToBack)
        );
    }

    #[test]
    fn the_panel_sits_right_of_the_selection_and_grows_with_the_list() {
        let few = panel(3, 0);
        assert_eq!(few.rect.left, 908);
        assert_eq!(few.rect.top, 200);
        assert_eq!(few.slots, 3);
        assert_eq!(few.rect.height(), HEADER + 3 * ROW + FOOTER);
        assert!(few.track.is_none() && few.thumb.is_none());
        assert_eq!(panel(0, 0).slots, MIN_ROWS as usize);
        assert_eq!(panel(1, 0).slots, MIN_ROWS as usize);
        let many = panel(40, 0);
        assert_eq!(many.slots, MAX_ROWS as usize);
        assert!(many.track.is_some() && many.thumb.is_some());
    }

    #[test]
    fn every_part_is_inside_the_panel_and_nothing_overlaps() {
        for total in [0, 1, 5, 10, 11, 60] {
            let p = panel(total, 0);
            let mut parts = vec![p.close, p.list.intersect(&p.rect).unwrap_or(p.list)];
            parts.extend(p.buttons.iter().map(|(_, r)| *r));
            for part in &parts {
                assert_eq!(part.intersect(&p.rect), Some(*part), "{total}: {part:?}");
            }
            assert!(p.close.intersect(&p.list).is_none());
            for (i, (_, a)) in p.buttons.iter().enumerate() {
                assert!(a.intersect(&p.list).is_none(), "{total}: button {i}");
                for (_, b) in &p.buttons[i + 1..] {
                    assert!(a.intersect(b).is_none(), "{total}: buttons overlap");
                }
            }
            for row in p.visible_rows() {
                let r = p.row_rect(row).expect("visible");
                assert_eq!(r.intersect(&p.list), Some(r));
                if let Some(t) = p.track {
                    assert!(
                        r.intersect(&t).is_none(),
                        "{total}: row under the scrollbar"
                    );
                }
            }
        }
    }

    #[test]
    fn the_panel_does_not_cover_the_toolbar() {
        let selection = RectI::new(300, 200, 900, 700);
        for toolbar in [
            RectI::new(100, 706, 900, 756),
            RectI::new(500, 150, 1500, 196),
            RectI::new(880, 650, 1800, 700),
        ] {
            for total in [0, 4, 30] {
                let p = PanelLayout::new(&selection, &toolbar, &MONITOR, 1.0, total, 0);
                assert!(p.rect.intersect(&toolbar).is_none(), "{toolbar:?} {total}");
                assert_eq!(p.rect.intersect(&MONITOR), Some(p.rect));
            }
        }
    }

    #[test]
    fn the_panel_moves_to_the_left_or_inside_when_the_right_side_is_full() {
        let none = RectI::default();
        let near_edge = RectI::new(1400, 200, 1800, 600);
        let p = PanelLayout::new(&near_edge, &none, &MONITOR, 1.0, 3, 0);
        assert_eq!(p.rect.right, 1400 - 8);
        let whole = MONITOR;
        let p = PanelLayout::new(&whole, &none, &MONITOR, 1.0, 3, 0);
        assert_eq!(p.rect.right, 1920 - 8);
        assert_eq!(p.rect.intersect(&MONITOR), Some(p.rect));
    }

    #[test]
    fn a_small_monitor_limits_the_rows_and_keeps_the_panel_on_screen() {
        let small = RectI::new(-1280, 0, 0, 300);
        let selection = RectI::new(-1000, 50, -400, 250);
        let p = PanelLayout::new(&selection, &RectI::default(), &small, 1.0, 50, 0);
        assert!(p.slots < MAX_ROWS as usize && p.slots >= MIN_ROWS as usize);
        assert_eq!(p.rect.intersect(&small), Some(p.rect));
    }

    #[test]
    fn the_layout_scales_with_the_monitor() {
        let selection = RectI::new(300, 200, 900, 700);
        let one = PanelLayout::new(&selection, &RectI::default(), &MONITOR, 1.0, 3, 0);
        let two = PanelLayout::new(&selection, &RectI::default(), &MONITOR, 2.0, 3, 0);
        assert_eq!(two.row_height, 2 * one.row_height);
        assert_eq!(two.rect.width(), 2 * one.rect.width());
        assert_eq!(two.rect.height(), 2 * one.rect.height());
    }

    #[test]
    fn a_panel_is_rebuilt_from_its_rectangle() {
        for (total, first, scale) in [(0, 0, 1.0), (4, 0, 1.25), (25, 7, 1.5)] {
            let selection = RectI::new(300, 200, 900, 700);
            let placed =
                PanelLayout::new(&selection, &RectI::default(), &MONITOR, scale, total, first);
            let rebuilt = PanelLayout::at(placed.rect, scale, total, first);
            assert_eq!(rebuilt.slots, placed.slots, "{total} drawings at {scale}");
            assert_eq!(rebuilt.list, placed.list);
            assert_eq!(rebuilt.buttons, placed.buttons);
            assert_eq!(rebuilt.thumb, placed.thumb);
            assert_eq!(rebuilt.first, placed.first);
        }
    }

    #[test]
    fn the_pointer_finds_every_part() {
        let p = panel(5, 0);
        assert_eq!(p.hit(p.close.center()), Some(PanelHit::Close));
        for (button, rect) in p.buttons {
            assert_eq!(p.hit(rect.center()), Some(PanelHit::Button(button)));
        }
        for row in 0..5 {
            let rect = p.row_rect(row).expect("visible");
            assert_eq!(p.hit(rect.center()), Some(PanelHit::Row(row)));
            assert_eq!(p.row_at(rect.center()), Some(row));
        }
        assert_eq!(
            p.hit(PointI::new(p.rect.left + 2, p.header.top + 2)),
            Some(PanelHit::Background)
        );
        assert_eq!(p.hit(PointI::new(0, 0)), None);
        assert_eq!(p.hit(PointI::new(p.rect.right, p.rect.top)), None);
    }

    #[test]
    fn empty_space_in_the_list_is_background() {
        let p = panel(2, 0);
        let y = p.list.top + 2 * p.row_height - 1;
        assert!(p.row_at(PointI::new(p.list.left + 40, y)).is_some());
        let few = panel(0, 0);
        let spot = PointI::new(few.list.left + 40, few.list.top + 5);
        assert_eq!(few.hit(spot), Some(PanelHit::Background));
        assert_eq!(few.row_at(spot), None);
    }

    #[test]
    fn scrolled_rows_move_up_and_the_rows_out_of_view_have_no_rectangle() {
        let p = panel(25, 7);
        assert_eq!(p.first, 7);
        assert_eq!(p.visible_rows(), 7..17);
        assert!(p.row_rect(6).is_none() && p.row_rect(17).is_none());
        assert_eq!(p.row_rect(7).map(|r| r.top), Some(p.list.top));
        let r = p.row_rect(9).expect("visible");
        assert_eq!(p.hit(r.center()), Some(PanelHit::Row(9)));
        assert_eq!(panel(25, 99).first, 15, "never scrolls past the end");
        assert_eq!(panel(25, 15).visible_rows(), 15..25);
    }

    #[test]
    fn the_thumb_shows_where_the_visible_rows_are() {
        let top = panel(30, 0);
        let (track, thumb) = (top.track.expect("track"), top.thumb.expect("thumb"));
        assert_eq!(thumb.top, track.top);
        let bottom = panel(30, 20);
        let thumb = bottom.thumb.expect("thumb");
        assert_eq!(thumb.bottom, bottom.track.expect("track").bottom);
        let middle = panel(30, 10).thumb.expect("thumb");
        assert!(middle.top > track.top && middle.bottom < track.bottom);
        assert!(thumb.height() >= MIN_THUMB);
        assert!(panel(1000, 0).thumb.expect("thumb").height() >= MIN_THUMB);
    }

    #[test]
    fn dragging_the_thumb_scrolls_from_the_first_to_the_last_row() {
        let p = panel(30, 0);
        let track = p.track.expect("track");
        assert_eq!(p.first_at(track.top - 100), 0);
        assert_eq!(p.first_at(track.bottom + 100), 20);
        let mid = p.first_at(track.center().y);
        assert!((9..=11).contains(&mid), "{mid}");
        for first in 0..=20 {
            let q = panel(30, first);
            let thumb = q.thumb.expect("thumb");
            assert_eq!(q.first_at(thumb.center().y), first, "first {first}");
        }
        assert_eq!(panel(3, 0).first_at(100), 0);
    }

    #[test]
    fn the_scrollbar_is_hit_before_the_rows() {
        let p = panel(30, 0);
        let thumb = p.thumb.expect("thumb");
        assert_eq!(p.hit(thumb.center()), Some(PanelHit::Scrollbar));
        let track = p.track.expect("track");
        assert_eq!(
            p.hit(PointI::new(track.center().x, track.bottom - 1)),
            Some(PanelHit::Scrollbar)
        );
    }

    #[test]
    fn the_drop_gap_is_the_nearest_line_between_rows() {
        let p = panel(5, 0);
        let top = p.list.top;
        let h = p.row_height;
        assert_eq!(p.gap_at(top - 50), 0);
        assert_eq!(p.gap_at(top + h / 2 - 1), 0);
        assert_eq!(p.gap_at(top + h / 2), 1);
        assert_eq!(p.gap_at(top + h + h / 2 - 1), 1);
        assert_eq!(p.gap_at(top + 4 * h + h / 2), 5);
        assert_eq!(p.gap_at(top + 900), 5, "never beyond the last row");
        assert_eq!(p.gap_y(0), top);
        assert_eq!(p.gap_y(3), top + 3 * h);
        let scrolled = panel(25, 7);
        assert_eq!(scrolled.gap_at(scrolled.list.top - 10), 7);
        assert_eq!(scrolled.gap_at(scrolled.list.bottom + 10), 17);
        assert_eq!(scrolled.gap_y(7), scrolled.list.top);
        assert_eq!(
            scrolled.gap_y(9),
            scrolled.list.top + 2 * scrolled.row_height
        );
    }

    #[test]
    fn a_drag_over_the_list_reorders_like_the_gap_says() {
        let p = panel(4, 0);
        // Drag the top row (the front) to the bottom of the list.
        let gap = p.gap_at(p.list.top + 4 * p.row_height);
        assert_eq!(drop_z(4, 0, gap), 0);
        // Drag the bottom row to the top.
        let gap = p.gap_at(p.list.top);
        assert_eq!(drop_z(4, 3, gap), 3);
    }
}
