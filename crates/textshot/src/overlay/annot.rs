//! Drawing annotations with Direct2D and DirectWrite.
//!
//! Shapes are drawn straight into the current target. Blur and pixelate read the pixels below
//! them, which Direct2D cannot do while that bitmap is the target, so they are "baked" into a
//! scratch bitmap first (outside of a draw session) and drawn from there.

use std::cell::RefCell;

use anyhow::{Context, Result};
use textshot_core::annotation::{arrow_outline, Annotation, AreaForm, FontSpec, Shape};
use textshot_core::color::Rgba;
use textshot_core::geometry::{PointF, RectF, RectI};
use windows::core::{w, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COMPOSITE_MODE_SOURCE_COPY, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, ID2D1Bitmap1, ID2D1Effect, ID2D1Geometry, ID2D1Image,
    ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE,
};
use windows_numerics::{Matrix3x2, Vector2};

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
        let region = || {
            let r = a.bounds();
            if a.rotation == 0 && a.form == AreaForm::Rectangle {
                return pixel_rect(r, bounds);
            }
            // Cover partially touched edge pixels of rotated masks.
            pixel_rect(
                RectF::new(
                    r.left.floor(),
                    r.top.floor(),
                    r.right.ceil(),
                    r.bottom.ceil(),
                ),
                bounds,
            )
        };
        match &a.shape {
            Shape::Blur { radius, .. } => match region() {
                Some(r) => self.bake_blur(gfx, source, r, *radius).map(Some),
                None => Ok(None),
            },
            Shape::Pixelate { block, .. } => match region() {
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
        if let Shape::Blur { rect, .. } | Shape::Pixelate { rect, .. } = a.shape {
            if let Some(b) = baked {
                self.draw_effect(gfx, a, rect, b)?;
            }
            return Ok(());
        }
        with_rotation(gfx, a, || self.draw_local(gfx, a))
    }

    fn draw_effect(&self, gfx: &Gfx, a: &Annotation, rect: RectF, b: &Baked) -> Result<()> {
        let dc = &gfx.dc;
        // SAFETY: all resources belong to this draw session. The bitmap brush maps scratch
        // texels back to their original screen coordinates; only the mask is rotated.
        unsafe {
            if a.rotation == 0 && a.form == AreaForm::Rectangle {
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
            } else {
                let mask = area_geometry(gfx, a.form, rect)?;
                let mask = if a.rotation != 0 {
                    gfx.d2d
                        .CreateTransformedGeometry(&mask, &rotation_matrix(a))?
                        .into()
                } else {
                    mask
                };
                let brush = dc.CreateBitmapBrush(&b.bitmap, None, None)?;
                brush.SetInterpolationMode1(D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
                brush.SetTransform(
                    &(Matrix3x2::scale(
                        (b.dest.right - b.dest.left) / b.src.right,
                        (b.dest.bottom - b.dest.top) / b.src.bottom,
                    ) * Matrix3x2::translation(b.dest.left, b.dest.top)),
                );
                dc.FillGeometry(&mask, &brush, None);
            }
        }
        Ok(())
    }

    fn draw_local(&self, gfx: &Gfx, a: &Annotation) -> Result<()> {
        let dc = &gfx.dc;
        let (c, width) = (a.style.color, a.style.width);
        self.set_color(c);
        // SAFETY: called between BeginDraw and EndDraw on the UI thread; all objects belong to
        // the same device.
        unsafe {
            match &a.shape {
                Shape::Rect(r) | Shape::Block(r) if a.form != AreaForm::Rectangle => {
                    let geometry = area_geometry(gfx, a.form, *r)?;
                    if matches!(a.shape, Shape::Rect(_)) {
                        dc.DrawGeometry(&geometry, &self.brush, width, Some(&gfx.round_stroke));
                    } else {
                        dc.FillGeometry(&geometry, &self.brush, None);
                    }
                }
                Shape::Rect(r) => {
                    dc.DrawRectangle(&rect_f(*r), &self.brush, width, None::<&ID2D1StrokeStyle>);
                }
                Shape::Block(r) => dc.FillRectangle(&rect_f(*r), &self.brush),
                Shape::Blur { .. } | Shape::Pixelate { .. } => {
                    unreachable!("effects are baked in screen space")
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

fn rotation_matrix(a: &Annotation) -> Matrix3x2 {
    Matrix3x2::rotation_around(a.rotation as f32, v2(a.local_bounds().center()))
}

/// Applies the annotation transform only during `draw`, including on a failed draw.
pub(super) fn with_rotation<T>(gfx: &Gfx, a: &Annotation, draw: impl FnOnce() -> T) -> T {
    if a.rotation == 0 {
        return draw();
    }
    // SAFETY: save and restore the transform of our live UI-thread device context.
    unsafe {
        let mut saved = Matrix3x2::identity();
        gfx.dc.GetTransform(&mut saved);
        gfx.dc.SetTransform(&(rotation_matrix(a) * saved));
        let result = draw();
        gfx.dc.SetTransform(&saved);
        result
    }
}

fn area_geometry(gfx: &Gfx, form: AreaForm, rect: RectF) -> Result<ID2D1Geometry> {
    // SAFETY: the geometry is created by the factory that owns the render target.
    unsafe {
        Ok(match form {
            AreaForm::Rectangle => gfx.d2d.CreateRectangleGeometry(&rect_f(rect))?.into(),
            AreaForm::Oval => gfx
                .d2d
                .CreateEllipseGeometry(&D2D1_ELLIPSE {
                    point: v2(rect.center()),
                    radiusX: rect.width() * 0.5,
                    radiusY: rect.height() * 0.5,
                })?
                .into(),
            AreaForm::Triangle(triangle) => polygon(gfx, &triangle.vertices(rect))?.into(),
        })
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
    use crate::image::Image;
    use textshot_core::annotation::{Style, Triangle};
    use textshot_core::geometry::PointI;
    use textshot_core::reshape::ReshapeDrag;

    fn composite(gfx: &Gfx, renderer: &Renderer, source: &Image, a: &Annotation) -> Result<Image> {
        let input = gfx.bitmap_from_image(source)?;
        let target = gfx.target_bitmap(source.width, source.height)?;
        let baked = renderer.bake(gfx, &input, a)?;
        // SAFETY: this test owns both bitmaps and draws only to the copy.
        unsafe {
            target.CopyFromBitmap(None, &input, None)?;
            gfx.dc.SetTarget(&target);
            gfx.dc.BeginDraw();
            let result = renderer.draw(gfx, a, baked.as_ref());
            let ended = gfx.dc.EndDraw(None, None);
            gfx.dc.SetTarget(None::<&ID2D1Image>);
            result?;
            ended?;
        }
        gfx.read_back(
            &target,
            RectI::from_size(0, 0, source.width as i32, source.height as i32),
        )
    }

    #[test]
    fn edited_triangle_frames_fills_and_effects_use_the_same_partly_offscreen_contour() -> Result<()>
    {
        let gfx = Gfx::new()?;
        let renderer = Renderer::new(&gfx)?;
        let image = Image::new(
            128,
            128,
            (0..128 * 128)
                .flat_map(|i| {
                    let blue = if (i % 128 + i / 128) % 2 == 0 { 0 } else { 255 };
                    [blue, 0, 0, 255]
                })
                .collect(),
        );
        let rect = RectF::new(32.0, 36.0, 96.0, 86.0);
        for shape in [
            Shape::Block(rect),
            Shape::Rect(rect),
            Shape::Blur { rect, radius: 8.0 },
            Shape::Pixelate { rect, block: 8.0 },
        ] {
            let frame = matches!(shape, Shape::Rect(_));
            let mut a = Annotation {
                id: 1,
                shape,
                rotation: 0,
                form: AreaForm::Triangle(Triangle::UPRIGHT),
                style: Style {
                    color: Rgba::RED,
                    width: 3.0,
                },
            };
            let drag = ReshapeDrag::begin(
                a.clone(),
                0,
                RectF::new(0.0, 0.0, 128.0, 128.0),
                PointI::new(64, 36),
            )
            .unwrap();
            (a.shape, a.form) = drag.geometry_at(PointI::new(-20, 24), false);
            let drawn = composite(&gfx, &renderer, &image, &a)?;
            let changed = |x: usize, y: usize| {
                let i = (128 * y + x) * 4;
                drawn.bgra[i].abs_diff(image.bgra[i]) > 25 || drawn.bgra[i + 2] > 25
            };
            assert!(changed(12, 41), "new slanted edge: {a:?}");
            assert_eq!(changed(3, 45), !frame, "new interior: {a:?}");
            assert!(!changed(64, 39), "old tip: {a:?}");
        }
        Ok(())
    }

    #[test]
    fn rotated_effects_sample_the_screen_only_inside_the_contour() -> Result<()> {
        let gfx = Gfx::new()?;
        let renderer = Renderer::new(&gfx)?;
        let source = Image::new(
            128,
            128,
            (0..128 * 128)
                .flat_map(|i| {
                    let (x, y) = (i % 128, i / 128);
                    [
                        if (x + y) % 2 == 0 { 0 } else { 255 },
                        0,
                        (2 * x) as u8,
                        255,
                    ]
                })
                .collect(),
        );
        let rect = RectF::new(24.0, 44.0, 104.0, 84.0);
        for form in [
            AreaForm::Rectangle,
            AreaForm::Oval,
            AreaForm::Triangle(Triangle::UPRIGHT),
        ] {
            for shape in [
                Shape::Blur { rect, radius: 8.0 },
                Shape::Pixelate { rect, block: 8.0 },
            ] {
                let a = Annotation {
                    id: 1,
                    shape,
                    rotation: 90,
                    form,
                    style: Style {
                        color: Rgba::RED,
                        width: 2.0,
                    },
                };
                let image = composite(&gfx, &renderer, &source, &a)?;
                let pixel = |x: usize, y: usize| (y * 128 + x) * 4;
                let inside = pixel(51, 39); // Inside the rotated shape, outside the original box.
                assert!(
                    image.bgra[inside].abs_diff(source.bgra[inside]) > 25,
                    "{a:?}"
                );
                assert!(
                    image.bgra[inside + 2].abs_diff(source.bgra[inside + 2]) < 12,
                    "sampled at the wrong screen coordinate: {a:?}"
                );
                let mut outside = vec![pixel(33, 65)];
                if form != AreaForm::Rectangle {
                    outside.push(pixel(82, 27));
                }
                for i in outside {
                    assert_eq!(&image.bgra[i..i + 3], &source.bgra[i..i + 3], "{a:?}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn rotating_text_renders_vertical_glyphs_instead_of_just_rotating_its_bounds() -> Result<()> {
        let gfx = Gfx::new()?;
        let renderer = Renderer::new(&gfx)?;
        let image = Image::new(128, 128, vec![0; 128 * 128 * 4]);
        let font = FontSpec::default();
        let text = "TESTING";
        let size = text_size(&text_layout(&gfx, text, &font)?)?;
        let mut a = Annotation {
            id: 1,
            shape: Shape::Text {
                pos: PointF::new(32.0, 50.0),
                text: text.into(),
                font,
                size,
            },
            rotation: 0,
            form: AreaForm::Rectangle,
            style: Style {
                color: Rgba::RED,
                width: 1.0,
            },
        };
        for angle in [0, 90] {
            a.rotation = angle;
            let drawn = composite(&gfx, &renderer, &image, &a)?;
            let (mut l, mut r, mut t, mut b) = (128, 0, 128, 0);
            for (i, _) in drawn
                .bgra
                .chunks_exact(4)
                .enumerate()
                .filter(|(_, p)| p[2] > 100)
            {
                let (x, y) = (i % 128, i / 128);
                l = l.min(x);
                r = r.max(x);
                t = t.min(y);
                b = b.max(y);
            }
            assert!(r > l && b > t);
            if angle == 0 {
                assert!(r - l > 2 * (b - t));
            } else {
                assert!(b - t > 2 * (r - l));
            }
        }
        Ok(())
    }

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
