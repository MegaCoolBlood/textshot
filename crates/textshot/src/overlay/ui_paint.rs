//! Drawing of the toolbar, the settings flyout and tooltips.

use anyhow::Result;
use textshot_core::annotation::Tool;
use textshot_core::color::Rgba;
use textshot_core::config::CaptureAction;
use textshot_core::geometry::RectI;
use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_METRICS,
};
use windows_numerics::Vector2;

use super::flyout::{Flyout, Slider};
use super::toolbar::{Button, Layout};
use crate::gfx::{color, Gfx};

const ACCENT: Rgba = Rgba::new(45, 125, 210, 255);
const ICON: Rgba = Rgba::new(232, 232, 232, 255);

/// What the toolbar shows.
pub struct ToolbarView<'a> {
    pub layout: &'a Layout,
    pub active: Tool,
    pub hover: Option<Button>,
    pub pen_color: Rgba,
    pub font_color: Rgba,
    pub can_undo: bool,
    pub can_redo: bool,
    pub flyout_open: bool,
}

pub struct FlyoutView<'a> {
    pub flyout: &'a Flyout,
    pub values: [(Slider, i32); 4],
}

pub struct Chrome {
    brush: ID2D1SolidColorBrush,
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn rect(r: RectI) -> D2D_RECT_F {
    crate::gfx::rect_i(r)
}

/// Draws on a 24 x 24 grid whose unit is `u` pixels, starting at (`x`, `y`).
struct Canvas<'a> {
    gfx: &'a Gfx,
    brush: &'a ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    u: f32,
    stroke: f32,
}

impl Canvas<'_> {
    fn pt(&self, x: f32, y: f32) -> Vector2 {
        v2(self.x + x * self.u, self.y + y * self.u)
    }

    fn rect(&self, l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x + l * self.u,
            top: self.y + t * self.u,
            right: self.x + r * self.u,
            bottom: self.y + b * self.u,
        }
    }

    fn line(&self, a: (f32, f32), b: (f32, f32)) {
        // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
        unsafe {
            self.gfx.dc.DrawLine(
                self.pt(a.0, a.1),
                self.pt(b.0, b.1),
                self.brush,
                self.stroke,
                &self.gfx.round_stroke,
            );
        }
    }

    fn frame(&self, l: f32, t: f32, r: f32, b: f32) {
        // SAFETY: as above.
        unsafe {
            self.gfx.dc.DrawRectangle(
                &self.rect(l, t, r, b),
                self.brush,
                self.stroke,
                &self.gfx.round_stroke,
            );
        }
    }

    fn fill_rect(&self, l: f32, t: f32, r: f32, b: f32) {
        // SAFETY: as above.
        unsafe {
            self.gfx
                .dc
                .FillRectangle(&self.rect(l, t, r, b), self.brush)
        };
    }

    fn circle(&self, cx: f32, cy: f32, r: f32, fill: bool) {
        let e = D2D1_ELLIPSE {
            point: self.pt(cx, cy),
            radiusX: r * self.u,
            radiusY: r * self.u,
        };
        // SAFETY: as above.
        unsafe {
            if fill {
                self.gfx.dc.FillEllipse(&e, self.brush);
            } else {
                self.gfx
                    .dc
                    .DrawEllipse(&e, self.brush, self.stroke, &self.gfx.round_stroke);
            }
        }
    }

    fn path(
        &self,
        points: &[(f32, f32)],
        closed: bool,
        fill: bool,
        curve: Option<[(f32, f32); 3]>,
    ) -> Result<()> {
        // SAFETY: building and drawing a geometry on the UI thread.
        unsafe {
            let geometry = self.gfx.d2d.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            let first = points.first().copied().unwrap_or((0.0, 0.0));
            sink.BeginFigure(self.pt(first.0, first.1), D2D1_FIGURE_BEGIN_FILLED);
            for p in points.iter().skip(1) {
                sink.AddLine(self.pt(p.0, p.1));
            }
            if let Some([c1, c2, end]) = curve {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: self.pt(c1.0, c1.1),
                    point2: self.pt(c2.0, c2.1),
                    point3: self.pt(end.0, end.1),
                });
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close()?;
            if fill {
                self.gfx.dc.FillGeometry(&geometry, self.brush, None);
            } else {
                self.gfx.dc.DrawGeometry(
                    &geometry,
                    self.brush,
                    self.stroke,
                    &self.gfx.round_stroke,
                );
            }
        }
        Ok(())
    }

    fn polyline(&self, points: &[(f32, f32)]) -> Result<()> {
        self.path(points, false, false, None)
    }

    fn polygon(&self, points: &[(f32, f32)], fill: bool) -> Result<()> {
        self.path(points, true, fill, None)
    }

    fn curve(
        &self,
        from: (f32, f32),
        c1: (f32, f32),
        c2: (f32, f32),
        to: (f32, f32),
    ) -> Result<()> {
        self.path(&[from], false, false, Some([c1, c2, to]))
    }
}

impl Chrome {
    pub fn new(gfx: &Gfx) -> Result<Chrome> {
        // SAFETY: plain resource creation on the UI thread.
        let brush = unsafe { gfx.dc.CreateSolidColorBrush(&color(Rgba::WHITE), None)? };
        Ok(Chrome { brush })
    }

    fn set(&self, c: Rgba) {
        // SAFETY: the brush belongs to the same device as everything drawn with it.
        unsafe { self.brush.SetColor(&color(c)) };
    }

    fn rounded(&self, gfx: &Gfx, r: RectI, radius: f32, fill: Rgba) {
        self.set(fill);
        // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
        unsafe {
            gfx.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(r),
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
            );
        }
    }

    fn outline(&self, gfx: &Gfx, r: RectI, radius: f32, c: Rgba) {
        self.set(c);
        let mut d = rect(r);
        d.left += 0.5;
        d.top += 0.5;
        d.right -= 0.5;
        d.bottom -= 0.5;
        // SAFETY: as above.
        unsafe {
            gfx.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: d,
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
                1.0,
                None::<&ID2D1StrokeStyle>,
            );
        }
    }

    fn layout(&self, gfx: &Gfx, text: &str, size: f32, bold: bool) -> Result<IDWriteTextLayout> {
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the layout owns its data.
        unsafe {
            let format = gfx.dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None,
                if bold {
                    DWRITE_FONT_WEIGHT_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            Ok(gfx
                .dwrite
                .CreateTextLayout(&units, &format, 10_000.0, 1_000.0)?)
        }
    }

    fn text_size(layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: `m` is a valid out parameter.
        unsafe { layout.GetMetrics(&mut m)? };
        Ok((m.width, m.height))
    }

    fn text(&self, gfx: &Gfx, layout: &IDWriteTextLayout, at: (f32, f32), c: Rgba) {
        self.set(c);
        // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
        unsafe {
            gfx.dc.DrawTextLayout(
                v2(at.0, at.1),
                layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    pub fn draw_toolbar(&self, gfx: &Gfx, v: &ToolbarView) -> Result<()> {
        let s = v.layout.scale;
        let bar = v.layout.rect;
        self.rounded(gfx, bar, 8.0 * s, Rgba::new(43, 43, 43, 242));
        self.outline(gfx, bar, 8.0 * s, Rgba::WHITE.with_alpha(45));
        for x in &v.layout.separators {
            self.set(Rgba::WHITE.with_alpha(45));
            // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
            unsafe {
                gfx.dc.FillRectangle(
                    &D2D_RECT_F {
                        left: *x as f32,
                        top: (bar.top as f32) + 8.0 * s,
                        right: *x as f32 + 1.0,
                        bottom: (bar.bottom as f32) - 8.0 * s,
                    },
                    &self.brush,
                );
            }
        }
        for (button, r) in &v.layout.buttons {
            let active = match button {
                Button::Tool(t) => *t == v.active,
                Button::Settings => v.flyout_open,
                _ => false,
            };
            let disabled = (*button == Button::Undo && !v.can_undo)
                || (*button == Button::Redo && !v.can_redo);
            let inset = r.inflate(-((1.0 * s).round() as i32));
            if active {
                self.rounded(gfx, inset, 6.0 * s, ACCENT);
            } else if v.hover == Some(*button) && !disabled {
                self.rounded(gfx, inset, 6.0 * s, Rgba::WHITE.with_alpha(32));
            }
            let fg = if disabled {
                ICON.with_alpha(80)
            } else if active {
                Rgba::WHITE
            } else {
                ICON
            };
            self.icon(gfx, *button, *r, s, v, fg)?;
        }
        Ok(())
    }

    fn icon(
        &self,
        gfx: &Gfx,
        button: Button,
        r: RectI,
        s: f32,
        v: &ToolbarView,
        fg: Rgba,
    ) -> Result<()> {
        let c = Canvas {
            gfx,
            brush: &self.brush,
            x: r.left as f32 + (r.width() as f32 - 24.0 * s) / 2.0,
            y: r.top as f32 + (r.height() as f32 - 24.0 * s) / 2.0,
            u: s,
            stroke: 1.7 * s,
        };
        self.set(fg);
        match button {
            Button::Tool(Tool::Select) => {
                c.polygon(
                    &[
                        (7.0, 4.0),
                        (7.0, 18.0),
                        (11.0, 14.5),
                        (14.0, 20.0),
                        (16.0, 19.0),
                        (13.0, 13.5),
                        (18.0, 13.0),
                    ],
                    false,
                )?;
            }
            Button::Tool(Tool::Rect) => c.frame(4.0, 6.0, 20.0, 18.0),
            Button::Tool(Tool::Block) => c.fill_rect(4.0, 6.0, 20.0, 18.0),
            Button::Tool(Tool::Blur) => {
                self.set(fg.with_alpha(fg.a / 2));
                c.circle(9.0, 10.0, 5.5, true);
                c.circle(15.0, 10.0, 5.5, true);
                c.circle(12.0, 15.5, 5.5, true);
            }
            Button::Tool(Tool::Pixelate) => {
                for row in 0..3 {
                    for col in 0..3 {
                        if (row + col) % 2 == 0 {
                            let (x, y) = (4.5 + col as f32 * 5.0, 4.5 + row as f32 * 5.0);
                            c.fill_rect(x, y, x + 5.0, y + 5.0);
                        } else {
                            self.set(fg.with_alpha(fg.a / 3));
                            let (x, y) = (4.5 + col as f32 * 5.0, 4.5 + row as f32 * 5.0);
                            c.fill_rect(x, y, x + 5.0, y + 5.0);
                            self.set(fg);
                        }
                    }
                }
            }
            Button::Tool(Tool::Line) => c.line((5.0, 19.0), (19.0, 5.0)),
            Button::Tool(Tool::Arrow) => {
                c.line((5.0, 19.0), (16.0, 8.0));
                c.polygon(&[(20.0, 4.0), (11.5, 6.5), (17.5, 12.5)], true)?;
            }
            Button::Tool(Tool::Free) => {
                c.curve((4.0, 17.0), (8.0, 4.0), (14.0, 20.0), (20.0, 7.0))?;
            }
            Button::Tool(Tool::Text) => {
                c.line((5.0, 6.0), (19.0, 6.0));
                c.line((12.0, 6.0), (12.0, 19.0));
            }
            Button::Color => {
                self.set(Rgba::WHITE.with_alpha(fg.a));
                c.circle(12.0, 12.0, 8.5, true);
                self.set(
                    v.pen_color
                        .with_alpha(255.min(u16::from(v.pen_color.a) + 40) as u8),
                );
                c.circle(12.0, 12.0, 7.0, true);
            }
            Button::Font => {
                let layout = self.layout(gfx, "A", 17.0 * s, true)?;
                let (w, h) = Self::text_size(&layout)?;
                let at = (
                    r.left as f32 + (r.width() as f32 - w) / 2.0,
                    r.top as f32 + (r.height() as f32 - h) / 2.0 - 2.0 * s,
                );
                self.text(gfx, &layout, at, fg);
                self.set(v.font_color.with_alpha(255));
                c.fill_rect(5.0, 19.0, 19.0, 22.0);
            }
            Button::Settings => {
                for (y, knob) in [(7.0, 8.0), (12.0, 16.0), (17.0, 10.0)] {
                    c.line((4.0, y), (20.0, y));
                    self.set(fg);
                    c.circle(knob, y, 2.6, true);
                }
            }
            Button::Undo | Button::Redo => {
                let mirror = |x: f32| if button == Button::Redo { 24.0 - x } else { x };
                c.curve(
                    (mirror(9.0), 8.0),
                    (mirror(17.0), 7.0),
                    (mirror(20.0), 13.0),
                    (mirror(18.0), 19.0),
                )?;
                c.polygon(
                    &[
                        (mirror(4.0), 8.0),
                        (mirror(10.0), 3.5),
                        (mirror(10.0), 12.5),
                    ],
                    true,
                )?;
            }
            Button::Action(a) => self.action_icon(&c, a, fg)?,
        }
        Ok(())
    }

    fn action_icon(&self, c: &Canvas, action: CaptureAction, fg: Rgba) -> Result<()> {
        match action {
            CaptureAction::ScreenshotToClipboard => {
                c.polyline(&[
                    (8.0, 8.0),
                    (8.0, 4.0),
                    (19.0, 4.0),
                    (19.0, 16.0),
                    (16.0, 16.0),
                ])?;
                c.frame(5.0, 8.0, 16.0, 20.0);
            }
            CaptureAction::SaveScreenshot => {
                c.frame(5.0, 4.0, 19.0, 20.0);
                c.frame(8.0, 4.0, 15.0, 9.0);
                c.frame(8.0, 14.0, 16.0, 20.0);
            }
            CaptureAction::OpenScreenshot => {
                c.polygon(
                    &[
                        (3.0, 6.0),
                        (10.0, 6.0),
                        (12.0, 9.0),
                        (21.0, 9.0),
                        (21.0, 19.0),
                        (3.0, 19.0),
                    ],
                    false,
                )?;
            }
            CaptureAction::TextToClipboard => {
                for (y, x2) in [(6.0, 20.0), (10.5, 20.0), (15.0, 20.0), (19.5, 13.0)] {
                    c.line((4.0, y), (x2, y));
                }
            }
            CaptureAction::TextWithOptions => {
                for (y, x2) in [(6.0, 20.0), (10.5, 20.0), (15.0, 11.0), (19.5, 11.0)] {
                    c.line((4.0, y), (x2, y));
                }
                c.circle(17.5, 17.5, 3.0, false);
                self.set(fg);
                c.circle(17.5, 17.5, 1.0, true);
            }
            CaptureAction::SearchText => {
                c.circle(10.0, 10.0, 6.0, false);
                c.line((14.5, 14.5), (20.0, 20.0));
                c.line((7.0, 8.5), (13.0, 8.5));
                c.line((7.0, 11.5), (11.0, 11.5));
            }
            CaptureAction::SearchImage => {
                for (corner, dx, dy) in [
                    ((4.0, 4.0), 1.0, 1.0),
                    ((20.0, 4.0), -1.0, 1.0),
                    ((4.0, 20.0), 1.0, -1.0),
                    ((20.0, 20.0), -1.0, -1.0),
                ] {
                    c.polyline(&[
                        (corner.0 + dx * 5.0, corner.1),
                        corner,
                        (corner.0, corner.1 + dy * 5.0),
                    ])?;
                }
                c.circle(12.0, 12.0, 3.2, false);
            }
            CaptureAction::Cancel => {
                c.line((6.0, 6.0), (18.0, 18.0));
                c.line((18.0, 6.0), (6.0, 18.0));
            }
            _ => {}
        }
        Ok(())
    }

    pub fn draw_flyout(&self, gfx: &Gfx, v: &FlyoutView) -> Result<()> {
        let f = v.flyout;
        let s = f.scale;
        self.rounded(gfx, f.rect, 8.0 * s, Rgba::new(43, 43, 43, 242));
        self.outline(gfx, f.rect, 8.0 * s, Rgba::WHITE.with_alpha(45));
        for row in &f.rows {
            let value = v
                .values
                .iter()
                .find(|(slider, _)| *slider == row.slider)
                .map_or(0, |(_, value)| *value);
            let label = self.layout(gfx, &row.slider.label(value), 12.5 * s, false)?;
            let (_, h) = Self::text_size(&label)?;
            self.text(
                gfx,
                &label,
                (
                    row.label.left as f32,
                    row.label.top as f32 + (row.label.height() as f32 - h) / 2.0,
                ),
                ICON,
            );
            let cy = row.track.top as f32 + row.track.height() as f32 / 2.0;
            let knob = f.knob_x(row.slider, value);
            let thickness = 4.0 * s;
            let bar = |left: f32, right: f32| D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left,
                    top: cy - thickness / 2.0,
                    right,
                    bottom: cy + thickness / 2.0,
                },
                radiusX: thickness / 2.0,
                radiusY: thickness / 2.0,
            };
            // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
            unsafe {
                self.set(Rgba::WHITE.with_alpha(60));
                gfx.dc.FillRoundedRectangle(
                    &bar(row.track.left as f32, row.track.right as f32),
                    &self.brush,
                );
                self.set(ACCENT);
                gfx.dc
                    .FillRoundedRectangle(&bar(row.track.left as f32, knob), &self.brush);
                self.set(Rgba::WHITE);
                gfx.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: v2(knob, cy),
                        radiusX: 8.0 * s,
                        radiusY: 8.0 * s,
                    },
                    &self.brush,
                );
            }
        }
        Ok(())
    }

    /// A tooltip for the button at `anchor`, below the `toolbar` or above it without room.
    pub fn draw_tooltip(
        &self,
        gfx: &Gfx,
        text: &str,
        anchor: RectI,
        toolbar: RectI,
        bounds: RectI,
        scale: f32,
    ) -> Result<()> {
        let layout = self.layout(gfx, text, 12.5 * scale, false)?;
        let (w, h) = Self::text_size(&layout)?;
        let pad = (6.0 * scale).round();
        let (bw, bh) = ((w + 2.0 * pad).ceil() as i32, (h + 2.0 * pad).ceil() as i32);
        let gap = (6.0 * scale).round() as i32;
        let below = toolbar.bottom + gap;
        let y = if below + bh <= bounds.bottom {
            below
        } else {
            toolbar.top - gap - bh
        };
        let x = (anchor.center().x - bw / 2)
            .min(bounds.right - bw)
            .max(bounds.left);
        let r = RectI::from_size(x, y, bw, bh);
        self.rounded(gfx, r, 4.0 * scale, Rgba::new(30, 30, 30, 245));
        self.outline(gfx, r, 4.0 * scale, Rgba::WHITE.with_alpha(45));
        self.text(
            gfx,
            &layout,
            (r.left as f32 + pad, r.top as f32 + pad),
            ICON,
        );
        Ok(())
    }
}
