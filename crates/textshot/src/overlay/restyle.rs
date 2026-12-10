//! Changing the color, width or font of a drawing that is already on the picture.
//!
//! The toolbar controls (color, font, transparency, pen size, blur and pixelate sliders) always
//! set the pen and the font for the next drawing. While a drawing is picked they change that
//! drawing as well, and show its values instead of the pen's.

use textshot_core::annotation::{Annotation, FontSpec, Restyle, Shape};
use textshot_core::color::Rgba;
use textshot_core::config::FontConfig;

use super::flyout::Slider;
use super::toolbar::{Button, Layout};
use super::Overlay;

impl Overlay {
    fn picked(&self) -> Option<&Annotation> {
        self.selected_annotation().and_then(|id| self.doc.get(id))
    }

    /// The color the toolbar shows: that of the picked drawing, or else the pen's.
    pub(super) fn shown_color(&self) -> Rgba {
        self.picked()
            .and_then(Annotation::color)
            .unwrap_or(self.pen.color)
    }

    /// The font the toolbar shows: that of the picked text, or else the chosen one.
    pub(super) fn shown_font(&self) -> FontConfig {
        match self.picked() {
            Some(Annotation {
                shape: Shape::Text { font, .. },
                style,
                ..
            }) => FontConfig::from_spec(font, style.color),
            _ => self.font.clone(),
        }
    }

    /// The color of [`Overlay::shown_font`], without building the font (the toolbar asks for
    /// it on every paint).
    pub(super) fn shown_font_color(&self) -> Rgba {
        match self.picked() {
            Some(a) if matches!(a.shape, Shape::Text { .. }) => a.style.color,
            _ => self.font.color,
        }
    }

    /// The value of `slider` for the picked drawing, if the slider means something for it.
    pub(super) fn picked_value(&self, slider: Slider) -> Option<i32> {
        let a = self.picked()?;
        match (slider, &a.shape) {
            (Slider::Rotation, _) => Some(a.rotation),
            (Slider::Transparency, _) => a.color().map(|c| i32::from(c.transparency_percent())),
            (Slider::PenSize, _) => a.stroke_width().map(|w| w.round() as i32),
            (Slider::Blur, Shape::Blur { radius, .. }) => Some(radius.round() as i32),
            (Slider::Pixelate, Shape::Pixelate { block, .. }) => Some(block.round() as i32),
            _ => None,
        }
    }

    /// The change a slider makes when it is moved to `value`.
    pub(super) fn slider_change(slider: Slider, value: i32) -> Restyle {
        match slider {
            Slider::Rotation => Restyle::Rotation(value),
            Slider::Transparency => {
                Restyle::Alpha(Rgba::alpha_from_transparency(value.clamp(0, 100) as u8))
            }
            Slider::Blur => Restyle::BlurRadius(value as f32),
            Slider::PenSize => Restyle::Width(value as f32),
            Slider::Pixelate => Restyle::PixelateBlock(value as f32),
        }
    }

    /// Applies `change` to the picked drawing without a history entry. The changes of a slider
    /// drag are one undo step, which [`Overlay::finish_restyle`] records.
    pub(super) fn restyle_picked(&mut self, change: &Restyle) {
        let Some(id) = self.selected_annotation() else {
            return;
        };
        if self
            .restyling
            .as_ref()
            .is_some_and(|started| started.id != id)
        {
            self.finish_restyle();
        }
        if self.restyling.is_none() {
            self.restyling = self.doc.get(id).cloned();
        }
        if self.doc.restyle_live(id, change) {
            self.stale = true;
            self.invalidate();
        }
    }

    /// Makes the changes since the last call one undo step.
    pub(super) fn finish_restyle(&mut self) {
        let Some(before) = self.restyling.take() else {
            return;
        };
        let id = before.id;
        if self.doc.record_edit(before) {
            log::debug!("restyled annotation {id}");
            self.invalidate();
        }
    }

    /// Logs where the settings button is, whenever it moves, so that the end-to-end tests can
    /// open the flyout with posted mouse messages.
    pub(super) fn log_settings_button(&mut self, layout: Option<&Layout>) {
        let button = layout.and_then(|l| l.button_rect(Button::Settings));
        if button.is_some() && button != self.settings_logged {
            self.settings_logged = button;
            if let Some(r) = button {
                log::debug!(
                    "settings button at {},{},{},{}",
                    r.left,
                    r.top,
                    r.right,
                    r.bottom
                );
                if let Some(f) = layout.and_then(|l| l.button_rect(Button::Form)) {
                    log::debug!(
                        "form button at {},{},{},{}",
                        f.left,
                        f.top,
                        f.right,
                        f.bottom
                    );
                }
            }
        }
    }

    /// Logs where the sliders of the flyout are (for the end-to-end tests).
    pub(super) fn log_flyout(&self) {
        let flyout = self.toolbar_layout().and_then(|l| self.flyout_layout(&l));
        for row in flyout.iter().flat_map(|f| &f.rows) {
            let t = row.track;
            log::debug!(
                "settings slider {:?} at {},{},{},{}",
                row.slider,
                t.left,
                t.top,
                t.right,
                t.bottom
            );
        }
    }

    /// The color dialog chose `color`.
    pub(super) fn apply_color(&mut self, color: Rgba) {
        self.pen.color = color;
        self.restyle_picked(&Restyle::Color(color));
        self.finish_restyle();
    }

    /// The font dialog chose `font`.
    pub(super) fn apply_font(&mut self, font: FontConfig) {
        let spec = FontSpec::from(&font);
        let measured = match self.picked() {
            Some(Annotation {
                shape: Shape::Text { text, .. },
                ..
            }) => Some(self.text_extent(text, &spec)),
            _ => None,
        };
        if let Some(size) = measured {
            let change = Restyle::Font {
                font: spec,
                color: font.color,
                size,
            };
            self.restyle_picked(&change);
            self.finish_restyle();
        }
        self.font = font;
    }
}
