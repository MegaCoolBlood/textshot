//! Drawing annotations with Direct2D and DirectWrite.
//!
//! Shapes are drawn straight into the current target. Blur and pixelate read the pixels below
//! them, which Direct2D cannot do while that bitmap is the target, so they are "baked" into a
//! scratch bitmap first (outside of a draw session) and drawn from there.

use std::cell::RefCell;

use anyhow::{Context, Result};
use textshot_core::annotation::{arrow_outline, Annotation, FontSpec, Shape};
use textshot_core::color::Rgba;
use textshot_core::geometry::{PointF, RectF, RectI};
use windows::core::{w, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COMPOSITE_MODE_SOURCE_COPY, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, ID2D1Bitmap1, ID2D1Effect, ID2D1Image, ID2D1PathGeometry,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE,
};
use windows_numerics::Vector2;

use crate::gfx::{color, rect_f, rect_i, Gfx};

/// `D2D1_BORDER_MODE_HARD`: the blur does not fade out at the edge of the screenshot.
const BORDER_MODE_HARD: u32 = 1;

/// Pre-rendered pixels of a blur or pixelate annotation.
pub struct Baked {
    bitmap: ID2D1Bitmap1,
    src: D2D_RECT_F,
    dest: D2D_RECT_F,
    clip: D2D_RECT_F,
}

struct Scratch {
    bitmap: ID2D1Bitmap1,
    size: (u32, u32),
}

pub struct Renderer {
    brush: ID2D1SolidColorBrush,
    blur: RefCell<Option<ID2D1Effect>>,
    scratch: RefCell<Option<Scratch>>,
}

fn v2(p: PointF) -> Vector2 {
    Vector2 { X: p.x, Y: p.y }
}

/// The rectangle of a blur/pixelate shape in whole pixels, inside the bitmap.
fn pixel_rect(rect: RectF, bounds: (u32, u32)) -> Option<RectI> {
    RectI::new(
        rect.left.round() as i32,
        rect.top.round() as i32,
        rect.right.round() as i32,
        rect.bottom.round() as i32,
    )
    .intersect(&RectI::new(0, 0, bounds.0 as i32, bounds.1 as i32))
    .filter(|r| !r.is_empty())
}

impl Renderer {
    pub fn new(gfx: &Gfx) -> Result<Renderer> {
        // SAFETY: plain resource creation on the UI thread.
        let brush = unsafe { gfx.dc.CreateSolidColorBrush(&color(Rgba::BLACK), None)? };
        Ok(Renderer {
            brush,
            blur: RefCell::new(None),
            scratch: RefCell::new(None),
        })
    }

    fn set_color(&self, c: Rgba) {
        // SAFETY: the brush belongs to the same device as everything drawn with it.
        unsafe { self.brush.SetColor(&color(c)) };
    }

    /// A bitmap of at least `w` x `h` pixels that can be rendered to.
    fn scratch(&self, gfx: &Gfx, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        let mut slot = self.scratch.borrow_mut();
        if let Some(s) = slot.as_ref().filter(|s| s.size.0 >= w && s.size.1 >= h) {
            return Ok(s.bitmap.clone());
        }
        let size = slot
            .as_ref()
            .map_or((w, h), |s| (s.size.0.max(w), s.size.1.max(h)));
        let bitmap = gfx.target_bitmap(size.0, size.1)?;
        *slot = Some(Scratch {
            bitmap: bitmap.clone(),
            size,
        });
        Ok(bitmap)
    }

    fn blur_effect(&self, gfx: &Gfx) -> Result<ID2D1Effect> {
        if let Some(e) = self.blur.borrow().as_ref() {
            return Ok(e.clone());
        }
        // SAFETY: creating an effect and setting its properties on the UI thread.
        let effect = unsafe {
            let effect = gfx.dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &BORDER_MODE_HARD.to_ne_bytes(),
            )?;
            effect
        };
        *self.blur.borrow_mut() = Some(effect.clone());
        Ok(effect)
    }

    /// Prepares `a` if it needs the pixels below it (blur, pixelate). Must be called while no
    /// draw session is active; `source` must not be the current target.
    pub fn bake(&self, gfx: &Gfx, source: &ID2D1Bitmap1, a: &Annotation) -> Result<Option<Baked>> {
        // SAFETY: querying the size of a live bitmap.
        let size = unsafe { source.GetPixelSize() };
        let bounds = (size.width, size.height);
        match &a.shape {
            Shape::Blur { rect, radius } => match pixel_rect(*rect, bounds) {
                Some(r) => self.bake_blur(gfx, source, r, *radius).map(Some),
                None => Ok(None),
            },
            Shape::Pixelate { rect, block } => match pixel_rect(*rect, bounds) {
                Some(r) => self.bake_pixelate(gfx, source, r, *block, bounds).map(Some),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn bake_blur(
        &self,
        gfx: &Gfx,
        source: &ID2D1Bitmap1,
        rect: RectI,
        radius: f32,
    ) -> Result<Baked> {
        let (w, h) = (rect.width() as u32, rect.height() as u32);
        let target = self.scratch(gfx, w, h)?;
        let effect = self.blur_effect(gfx)?;
        let sigma = (radius * 0.5).max(0.3);
        let dc = &gfx.dc;
        // SAFETY: a complete draw session on the scratch bitmap; `source` is not the target.
        unsafe {
            effect.SetInput(0, source, true);
            effect.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            )?;
            let output = effect.GetOutput()?;
            dc.SetTarget(&target);
            dc.BeginDraw();
            // The top-left corner of the image rectangle lands on the target origin.
            dc.DrawImage(
                &output,
                None,
                Some(&rect_i(rect)),
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                D2D1_COMPOSITE_MODE_SOURCE_COPY,
            );
            let ended = dc.EndDraw(None, None);
            dc.SetTarget(None::<&ID2D1Image>);
            // Do not keep the screenshot alive through the effect.
            effect.SetInput(0, None::<&ID2D1Image>, true);
            ended.context("cannot render the blur")?;
        }
        Ok(Baked {
            bitmap: target,
            src: D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w as f32,
                bottom: h as f32,
            },
            dest: rect_i(rect),
            clip: rect_i(rect),
        })
    }

    fn bake_pixelate(
        &self,
        gfx: &Gfx,
        source: &ID2D1Bitmap1,
        rect: RectI,
        block: f32,
        bounds: (u32, u32),
    ) -> Result<Baked> {
        let b = block.round().max(2.0) as i32;
        let (cols, rows) = ((rect.width() + b - 1) / b, (rect.height() + b - 1) / b);
        let target = self.scratch(gfx, cols as u32, rows as u32)?;
        // The last cell may reach past the screenshot; it then averages fewer pixels.
        let src = D2D_RECT_F {
            left: rect.left as f32,
            top: rect.top as f32,
            right: ((rect.left + cols * b) as f32).min(bounds.0 as f32),
            bottom: ((rect.top + rows * b) as f32).min(bounds.1 as f32),
        };
        let small = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: cols as f32,
            bottom: rows as f32,
        };
        let dc = &gfx.dc;
        // SAFETY: a complete draw session on the scratch bitmap; `source` is not the target.
        unsafe {
            dc.SetTarget(&target);
            dc.BeginDraw();
            dc.DrawBitmap(
                source,
                Some(&small),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                Some(&src),
                None,
            );
            let ended = dc.EndDraw(None, None);
            dc.SetTarget(None::<&ID2D1Image>);
            ended.context("cannot render the pixelation")?;
        }
        Ok(Baked {
            bitmap: target,
            src: small,
            dest: D2D_RECT_F {
                left: rect.left as f32,
                top: rect.top as f32,
                right: (rect.left + cols * b) as f32,
                bottom: (rect.top + rows * b) as f32,
            },
            clip: rect_i(rect),
        })
    }

    /// Draws `a` into the current target. `baked` comes from [`Renderer::bake`].
    pub fn draw(&self, gfx: &Gfx, a: &Annotation, baked: Option<&Baked>) -> Result<()> {
        let dc = &gfx.dc;
        let (c, width) = (a.style.color, a.style.width);
        self.set_color(c);
        // SAFETY: called between BeginDraw and EndDraw on the UI thread; all objects belong to
        // the same device.
        unsafe {
            match &a.shape {
                Shape::Rect(r) => {
                    dc.DrawRectangle(&rect_f(*r), &self.brush, width, None::<&ID2D1StrokeStyle>);
                }
                Shape::Block(r) => dc.FillRectangle(&rect_f(*r), &self.brush),
                Shape::Blur { .. } | Shape::Pixelate { .. } => {
                    if let Some(b) = baked {
                        dc.PushAxisAlignedClip(&b.clip, D2D1_ANTIALIAS_MODE_ALIASED);
                        dc.DrawBitmap(
                            &b.bitmap,
                            Some(&b.dest),
                            1.0,
                            D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                            Some(&b.src),
                            None,
                        );
                        dc.PopAxisAlignedClip();
                    }
                }
                Shape::Line { a, b } => {
                    dc.DrawLine(v2(*a), v2(*b), &self.brush, width, &gfx.round_stroke);
                }
                Shape::Arrow { a, b } => {
                    if let Some(outline) = arrow_outline(*a, *b, width) {
                        let geometry = polygon(gfx, &outline)?;
                        dc.FillGeometry(&geometry, &self.brush, None);
                    }
                }
                Shape::Free(points) => self.draw_free(gfx, points, width)?,
                Shape::Text {
                    pos, text, font, ..
                } => {
                    let layout = text_layout(gfx, text, font)?;
                    dc.DrawTextLayout(v2(*pos), &layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
        }
        Ok(())
    }

    /// A smooth stroke through `points` (Catmull-Rom converted to Bezier segments).
    ///
    /// # Safety
    /// Must be called between BeginDraw and EndDraw.
    unsafe fn draw_free(&self, gfx: &Gfx, points: &[PointF], width: f32) -> Result<()> {
        // SAFETY: forwarded to the caller.
        unsafe {
            match points {
                [] => {}
                [p] => gfx.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: v2(*p),
                        radiusX: width / 2.0,
                        radiusY: width / 2.0,
                    },
                    &self.brush,
                ),
                _ => {
                    let geometry = gfx.d2d.CreatePathGeometry()?;
                    let sink = geometry.Open()?;
                    sink.BeginFigure(v2(points[0]), D2D1_FIGURE_BEGIN_FILLED);
                    let at = |i: usize| points[i.min(points.len() - 1)];
                    for i in 0..points.len() - 1 {
                        let p0 = at(i.saturating_sub(1));
                        let (p1, p2, p3) = (at(i), at(i + 1), at(i + 2));
                        let segment = D2D1_BEZIER_SEGMENT {
                            point1: Vector2 {
                                X: p1.x + (p2.x - p0.x) / 6.0,
                                Y: p1.y + (p2.y - p0.y) / 6.0,
                            },
                            point2: Vector2 {
                                X: p2.x - (p3.x - p1.x) / 6.0,
                                Y: p2.y - (p3.y - p1.y) / 6.0,
                            },
                            point3: v2(p2),
                        };
                        sink.AddBezier(&segment);
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.Close()?;
                    gfx.dc
                        .DrawGeometry(&geometry, &self.brush, width, &gfx.round_stroke);
                }
            }
        }
        Ok(())
    }
}

/// A closed, filled polygon.
fn polygon(gfx: &Gfx, points: &[PointF]) -> Result<ID2D1PathGeometry> {
    // SAFETY: building a geometry on the UI thread.
    unsafe {
        let geometry = gfx.d2d.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(v2(points[0]), D2D1_FIGURE_BEGIN_FILLED);
        for p in &points[1..] {
            sink.AddLine(v2(*p));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geometry.into())
    }
}

/// A layout of `text` in `font` without wrapping.
pub fn text_layout(gfx: &Gfx, text: &str, font: &FontSpec) -> Result<IDWriteTextLayout> {
    let units: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the layout owns its data; the format is only used to create it.
    unsafe {
        let format = gfx.dwrite.CreateTextFormat(
            &HSTRING::from(font.family.as_str()),
            None,
            DWRITE_FONT_WEIGHT(i32::from(font.weight)),
            if font.italic {
                DWRITE_FONT_STYLE_ITALIC
            } else {
                DWRITE_FONT_STYLE_NORMAL
            },
            DWRITE_FONT_STRETCH_NORMAL,
            font.size,
            w!("en-us"),
        )?;
        let layout = gfx
            .dwrite
            .CreateTextLayout(&units, &format, 100_000.0, 100_000.0)?;
        let all = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: units.len() as u32,
        };
        if font.underline {
            layout.SetUnderline(true, all)?;
        }
        if font.strikeout {
            layout.SetStrikethrough(true, all)?;
        }
        Ok(layout)
    }
}

/// Width and height of a laid-out text.
pub fn text_size(layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: the out parameter is valid for the duration of the call.
    unsafe { layout.GetMetrics(&mut metrics)? };
    Ok((metrics.width.max(1.0), metrics.height.max(1.0)))
}

/// Where the caret at `caret` characters into `text` is: `(x, top, height)` relative to the
/// top-left corner of the layout.
pub fn caret_position(
    layout: &IDWriteTextLayout,
    text: &str,
    caret: usize,
) -> Result<(f32, f32, f32)> {
    let utf16: u32 = text.chars().take(caret).map(|c| c.len_utf16() as u32).sum();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut metrics = DWRITE_HIT_TEST_METRICS::default();
    // SAFETY: the out parameters are valid for the duration of the call.
    unsafe { layout.HitTestTextPosition(utf16, false, &mut x, &mut y, &mut metrics)? };
    Ok((x, y, metrics.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_rect_stays_inside_the_bitmap() {
        let r = pixel_rect(RectF::new(-5.0, 10.0, 50.0, 400.0), (100, 200));
        assert_eq!(r, Some(RectI::new(0, 10, 50, 200)));
        assert_eq!(
            pixel_rect(RectF::new(500.0, 10.0, 600.0, 20.0), (100, 200)),
            None
        );
        assert_eq!(
            pixel_rect(RectF::new(10.0, 10.0, 10.2, 20.0), (100, 200)),
            None
        );
    }
}
