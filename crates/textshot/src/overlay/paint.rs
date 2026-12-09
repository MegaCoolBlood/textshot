//! Drawing of the overlay: frozen screenshot, dimming, selection border and size label.

use anyhow::Result;
use textshot_core::color::Rgba;
use textshot_core::geometry::{place_label, PointI, RectI};
use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS,
};
use windows_numerics::Vector2;

use crate::gfx::{color, rect_i, Gfx, Surface};

/// Where the size label is anchored.
#[derive(Clone, Copy, Debug)]
pub enum LabelAnchor {
    /// Next to the mouse pointer (while dragging).
    Cursor(PointI),
    /// Above the selection (otherwise).
    Selection,
}

pub struct Scene<'a> {
    pub shot: &'a ID2D1Bitmap1,
    pub size: (i32, i32),
    pub selection: Option<RectI>,
    pub dim: Rgba,
    pub label: Option<(String, LabelAnchor)>,
}

pub struct Painter {
    brush: ID2D1SolidColorBrush,
    label_format: IDWriteTextFormat,
    scale: f32,
}

const BORDER: i32 = 2;

impl Painter {
    pub fn new(gfx: &Gfx, scale: f32) -> Result<Painter> {
        // SAFETY: plain resource creation on the UI thread.
        unsafe {
            let brush = gfx.dc.CreateSolidColorBrush(&color(Rgba::BLACK), None)?;
            let label_format = gfx.dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                13.0 * scale,
                w!("en-us"),
            )?;
            Ok(Painter {
                brush,
                label_format,
                scale,
            })
        }
    }

    fn fill(&self, gfx: &Gfx, rect: D2D_RECT_F, c: Rgba) {
        // SAFETY: drawing between BeginDraw and EndDraw on the UI thread.
        unsafe {
            self.brush.SetColor(&color(c));
            gfx.dc.FillRectangle(&rect, &self.brush);
        }
    }

    /// Draws one frame into the swap chain and presents it.
    pub fn render(&self, gfx: &Gfx, surface: &Surface, scene: &Scene) -> Result<()> {
        let dc = &gfx.dc;
        let (w, h) = scene.size;
        // SAFETY: all resources belong to the same device; the draw calls are bracketed by
        // BeginDraw/EndDraw.
        unsafe {
            dc.SetTarget(&surface.target);
            dc.BeginDraw();
            dc.DrawBitmap(
                scene.shot,
                None,
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );
            match scene.selection {
                None => self.fill(gfx, rect_i(RectI::new(0, 0, w, h)), scene.dim),
                Some(s) => {
                    for r in [
                        RectI::new(0, 0, w, s.top),
                        RectI::new(0, s.bottom, w, h),
                        RectI::new(0, s.top, s.left, s.bottom),
                        RectI::new(s.right, s.top, w, s.bottom),
                    ] {
                        if !r.is_empty() {
                            self.fill(gfx, rect_i(r), scene.dim);
                        }
                    }
                    let outer = s.inflate(BORDER);
                    for r in [
                        RectI::new(outer.left, outer.top, outer.right, s.top),
                        RectI::new(outer.left, s.bottom, outer.right, outer.bottom),
                        RectI::new(outer.left, s.top, s.left, s.bottom),
                        RectI::new(s.right, s.top, outer.right, s.bottom),
                    ] {
                        self.fill(gfx, rect_i(r), Rgba::RED);
                    }
                }
            }
            if let Some((text, anchor)) = &scene.label {
                self.draw_label(gfx, text, *anchor, scene.selection, scene.size)?;
            }
            dc.EndDraw(None, None)?;
            dc.SetTarget(None::<&windows::Win32::Graphics::Direct2D::ID2D1Image>);
        }
        surface.present()
    }

    fn draw_label(
        &self,
        gfx: &Gfx,
        text: &str,
        anchor: LabelAnchor,
        selection: Option<RectI>,
        size: (i32, i32),
    ) -> Result<()> {
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the layout is only used within this call.
        unsafe {
            let layout = gfx
                .dwrite
                .CreateTextLayout(&units, &self.label_format, 400.0, 100.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let pad = (6.0 * self.scale).round();
            let (bw, bh) = (
                (m.width + 2.0 * pad).ceil() as i32,
                (m.height + 2.0 * pad).ceil() as i32,
            );
            let bounds = RectI::new(0, 0, size.0, size.1);
            let at = match (anchor, selection) {
                (LabelAnchor::Cursor(p), _) => place_label(p, (bw, bh), &bounds, 18),
                (LabelAnchor::Selection, Some(s)) => {
                    let gap = (BORDER as f32 * self.scale) as i32 + 4;
                    let above = s.top - gap - bh;
                    let y = if above >= 0 { above } else { s.top + gap };
                    PointI::new(s.left.min(bounds.right - bw).max(0), y)
                }
                (LabelAnchor::Selection, None) => return Ok(()),
            };
            let rect = D2D_RECT_F {
                left: at.x as f32,
                top: at.y as f32,
                right: (at.x + bw) as f32,
                bottom: (at.y + bh) as f32,
            };
            let radius = 4.0 * self.scale;
            self.brush.SetColor(&color(Rgba::BLACK.with_alpha(210)));
            gfx.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
            );
            self.brush.SetColor(&color(Rgba::WHITE));
            gfx.dc.DrawTextLayout(
                Vector2 {
                    X: rect.left + pad,
                    Y: rect.top + pad,
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }
}
