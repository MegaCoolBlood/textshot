//! The settings flyout with the pen sliders. Pure logic, no Win32.

use textshot_core::geometry::{place_below_or_above, PointI, RectI};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slider {
    /// Pen transparency in percent (0 = opaque).
    Transparency,
    /// Blur radius in pixels.
    Blur,
    PenSize,
    /// Cell size of the pixelate tool in pixels.
    Pixelate,
    Rotation,
}

impl Slider {
    pub const ALL: [Slider; 5] = [
        Slider::Transparency,
        Slider::Blur,
        Slider::PenSize,
        Slider::Pixelate,
        Slider::Rotation,
    ];

    pub fn range(self) -> (i32, i32) {
        match self {
            Slider::Transparency => (0, 100),
            Slider::Blur | Slider::PenSize => (1, 100),
            Slider::Pixelate => (2, 100),
            Slider::Rotation => (-180, 180),
        }
    }

    /// The text above the slider for its current `value`.
    pub fn label(self, value: i32) -> String {
        match self {
            Slider::Transparency => format!("Transparency: {value}%"),
            Slider::Blur => format!("Blur value: {value}/100"),
            Slider::PenSize => format!("Pen size: {value}/100"),
            Slider::Pixelate => format!("Pixelate block: {value}/100"),
            Slider::Rotation => format!("Rotation: {value}\u{b0}"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub slider: Slider,
    pub label: RectI,
    pub track: RectI,
}

#[derive(Clone, Debug)]
pub struct Flyout {
    pub rect: RectI,
    pub rows: Vec<Row>,
    pub scale: f32,
}

const WIDTH: i32 = 260;
const PADDING: i32 = 12;
const LABEL: i32 = 20;
const TRACK: i32 = 26;
const ROW_GAP: i32 = 6;
const MARGIN: i32 = 4;

impl Flyout {
    /// Places the flyout below (or above) the toolbar, centered under the settings `button`.
    pub fn new(
        toolbar: &RectI,
        button: &RectI,
        bounds: &RectI,
        scale: f32,
        picked: bool,
    ) -> Flyout {
        let s = |v: i32| (v as f32 * scale).round() as i32;
        let (pad, label, track, gap) = (s(PADDING), s(LABEL), s(TRACK), s(ROW_GAP));
        let sliders = Slider::ALL
            .into_iter()
            .filter(|s| picked || *s != Slider::Rotation);
        let rows = sliders.clone().count() as i32;
        let width = s(WIDTH);
        let height = 2 * pad + rows * (label + track) + (rows - 1) * gap;
        let at = place_below_or_above(toolbar, (width, height), bounds, s(MARGIN), false);
        let x = (button.center().x - width / 2)
            .min(bounds.right - width)
            .max(bounds.left);
        let rect = RectI::from_size(x, at.y, width, height);
        let mut y = rect.top + pad;
        let rows = sliders
            .map(|slider| {
                let row = Row {
                    slider,
                    label: RectI::from_size(rect.left + pad, y, width - 2 * pad, label),
                    track: RectI::from_size(rect.left + pad, y + label, width - 2 * pad, track),
                };
                y += label + track + gap;
                row
            })
            .collect();
        Flyout { rect, rows, scale }
    }

    /// The slider whose label or track contains `p`.
    pub fn slider_at(&self, p: PointI) -> Option<Slider> {
        self.rows
            .iter()
            .find(|r| r.label.union(&r.track).contains(p))
            .map(|r| r.slider)
    }

    fn row(&self, slider: Slider) -> Option<&Row> {
        self.rows.iter().find(|r| r.slider == slider)
    }

    /// The value a pointer at horizontal position `x` selects on `slider`.
    pub fn value_at(&self, slider: Slider, x: i32) -> i32 {
        let (min, max) = slider.range();
        let Some(row) = self.row(slider) else {
            return min;
        };
        let t = (x - row.track.left) as f32 / (row.track.width() - 1).max(1) as f32;
        min + (t.clamp(0.0, 1.0) * (max - min) as f32).round() as i32
    }

    /// The horizontal position of the knob for `value`.
    pub fn knob_x(&self, slider: Slider, value: i32) -> f32 {
        let (min, max) = slider.range();
        let Some(row) = self.row(slider) else {
            return 0.0;
        };
        let t = (value - min) as f32 / (max - min) as f32;
        row.track.left as f32 + t.clamp(0.0, 1.0) * (row.track.width() - 1).max(1) as f32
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

    fn flyout() -> Flyout {
        let toolbar = RectI::new(600, 400, 1400, 450);
        Flyout::new(
            &toolbar,
            &RectI::new(800, 404, 836, 440),
            &MONITOR,
            1.0,
            true,
        )
    }

    #[test]
    fn opens_below_the_toolbar_and_inside_the_monitor() {
        let f = flyout();
        assert!(f.rect.top >= 450);
        assert!(f.rect.left >= 0 && f.rect.right <= 1920);
        assert_eq!(f.rows.len(), 5);
    }

    #[test]
    fn opens_above_the_toolbar_at_the_bottom_of_the_screen() {
        let toolbar = RectI::new(600, 1020, 1400, 1070);
        let f = Flyout::new(
            &toolbar,
            &RectI::new(800, 1024, 836, 1060),
            &MONITOR,
            1.0,
            false,
        );
        assert!(f.rect.bottom <= toolbar.top);
        assert!(f.row(Slider::Rotation).is_none());
    }

    #[test]
    fn pointer_positions_map_to_the_slider_range() {
        let f = flyout();
        let track = f.rows[1].track;
        assert_eq!(f.value_at(Slider::Blur, track.left - 50), 1);
        assert_eq!(f.value_at(Slider::Blur, track.right + 50), 100);
        let mid = f.value_at(Slider::Blur, track.center().x);
        assert!((49..=52).contains(&mid), "{mid}");
        assert_eq!(f.value_at(Slider::Transparency, track.left - 1), 0);
    }

    #[test]
    fn knob_and_value_round_trip() {
        let f = flyout();
        for slider in Slider::ALL {
            let (min, max) = slider.range();
            for v in [min, (min + max) / 2, max] {
                let x = f.knob_x(slider, v).round() as i32;
                let tolerance = i32::from(slider == Slider::Rotation);
                assert!(
                    (f.value_at(slider, x) - v).abs() <= tolerance,
                    "{slider:?} {v}"
                );
            }
        }
    }

    #[test]
    fn finds_the_slider_under_the_pointer() {
        let f = flyout();
        for row in &f.rows {
            assert_eq!(f.slider_at(row.track.center()), Some(row.slider));
            assert_eq!(f.slider_at(row.label.center()), Some(row.slider));
        }
        assert_eq!(f.slider_at(PointI::new(0, 0)), None);
    }
}
