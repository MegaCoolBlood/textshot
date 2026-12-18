//! Drawing of the overlay: the picture with its annotations, dimming, selection border, size
//! label, toolbar and tooltips.

use anyhow::Result;
use textshot_core::annotation::Annotation;
use textshot_core::color::Rgba;
use textshot_core::geometry::{place_label, PointF, PointI, RectF, RectI};
use textshot_core::reshape::RotationHandle;
use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS,
};
use windows_numerics::Vector2;

use super::annot::{Baked, Renderer};
use super::ui_paint::{Chrome, FlyoutView, LayersView, ToolbarView};
use crate::gfx::{color, rect_i, Gfx, Surface};

/// Where the size label is anchored.
#[derive(Clone, Copy, Debug)]
pub enum LabelAnchor {
    /// Next to the mouse pointer (while dragging).
    Cursor(PointI),
    /// Above the selection (otherwise).
    Selection,
}

/// The text of a tooltip and what it points at.
pub struct Tooltip {
    pub text: String,
    pub anchor: RectI,
    pub toolbar: RectI,
    pub scale: f32,
}

pub struct Scene<'a> {
    /// The screenshot with all committed annotations.
    pub base: &'a ID2D1Bitmap1,
    pub size: (i32, i32),
    pub selection: Option<RectI>,
    pub dim: Rgba,
    pub label: Option<(String, LabelAnchor)>,
    /// The annotation being drawn or typed.
    pub preview: Option<&'a Annotation>,
    /// The blinking text cursor: its rectangle and color.
    pub caret: Option<(D2D_RECT_F, Rgba)>,
    /// The annotation picked for moving: a frame is drawn around it.
    pub highlight: Option<&'a Annotation>,
    /// The drawing under the pointer in the list of drawings.
    pub hovered: Option<RectF>,
    /// The points of the picked annotation that can be dragged to change its shape.
    pub handles: &'a [PointF],
    pub rotation_handle: Option<RotationHandle>,
    pub toolbar: Option<ToolbarView<'a>>,
    pub layers: Option<LayersView<'a>>,
    pub flyout: Option<FlyoutView<'a>>,
    pub tooltip: Option<Tooltip>,
}

pub struct Painter {
    brush: ID2D1SolidColorBrush,
    label_format: IDWriteTextFormat,
    pub(super) scale: f32,
    pub annot: Renderer,
    chrome: Chrome,
}

const BORDER: i32 = 2;
/// Distance of the frame around a picked annotation from the annotation.
const HIGHLIGHT_GAP: i32 = 3;
const HIGHLIGHT_COLOR: Rgba = Rgba::new(0, 120, 215, 255);
/// Side length (at a UI scale of 1.0) of the squares marking the points that can be dragged.
const HANDLE_SIZE: f32 = 7.0;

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
                annot: Renderer::new(gfx)?,
                chrome: Chrome::new(gfx)?,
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
        // Blur and pixelate read the picture, which is only possible outside a draw session.
        let baked = match scene.preview {
            Some(a) => self.annot.bake(gfx, scene.base, a)?,
            None => None,
        };
        // SAFETY: all resources belong to the same device; the draw calls are bracketed by
        // BeginDraw/EndDraw, which also runs when drawing fails half way.
        let (drawn, ended) = unsafe {
            dc.SetTarget(&surface.target);
            dc.BeginDraw();
            let drawn = self.draw_scene(gfx, scene, baked.as_ref());
            let ended = dc.EndDraw(None, None);
            dc.SetTarget(None::<&windows::Win32::Graphics::Direct2D::ID2D1Image>);
            (drawn, ended)
        };
        drawn?;
        ended?;
        surface.present()
    }

    fn draw_scene(&self, gfx: &Gfx, scene: &Scene, baked: Option<&Baked>) -> Result<()> {
        let dc = &gfx.dc;
        let (w, h) = scene.size;
        // SAFETY: called between BeginDraw and EndDraw on the UI thread.
        unsafe {
            dc.DrawBitmap(
                scene.base,
                None,
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
                None,
            );
            if let Some(a) = scene.preview {
                self.annot.draw(gfx, a, baked)?;
                if let Some((r, c)) = &scene.caret {
                    super::annot::with_rotation(gfx, a, || self.fill(gfx, *r, *c));
                }
            }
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
            if let Some(a) = scene.highlight {
                super::annot::with_rotation(gfx, a, || self.draw_highlight(gfx, a.local_bounds()));
            }
            if let Some(bounds) = scene.hovered {
                self.draw_highlight(gfx, bounds);
            }
            if let Some(handle) = scene.rotation_handle {
                self.draw_rotation_handle(gfx, handle);
            }
            for p in scene.handles {
                self.draw_handle(gfx, *p);
            }
            if let Some((text, anchor)) = &scene.label {
                self.draw_label(gfx, text, *anchor, scene.selection, scene.size)?;
            }
        }
        if let Some(layers) = &scene.layers {
            self.chrome.draw_layers(gfx, layers)?;
        }
        if let Some(toolbar) = &scene.toolbar {
            self.chrome.draw_toolbar(gfx, toolbar)?;
        }
        if let Some(flyout) = &scene.flyout {
            self.chrome.draw_flyout(gfx, flyout)?;
        }
        if let Some(t) = &scene.tooltip {
            let bounds = RectI::new(0, 0, w, h);
            self.chrome
                .draw_tooltip(gfx, &t.text, t.anchor, t.toolbar, bounds, t.scale)?;
        }
        Ok(())
    }

    /// A white frame with a blue one inside, visible on any background, a few pixels outside of
    /// `bounds`.
    fn draw_highlight(&self, gfx: &Gfx, bounds: RectF) {
        let outer = RectI::new(
            bounds.left.floor() as i32,
            bounds.top.floor() as i32,
            bounds.right.ceil() as i32,
            bounds.bottom.ceil() as i32,
        )
        .inflate(HIGHLIGHT_GAP);
        self.frame(gfx, outer, Rgba::WHITE);
        self.frame(gfx, outer.inflate(-1), HIGHLIGHT_COLOR);
    }

    /// A small white square with a blue border around the point `p` of the picked annotation.
    fn draw_handle(&self, gfx: &Gfx, p: PointF) {
        // An odd size keeps the square centered on a pixel.
        let half = (HANDLE_SIZE * self.scale / 2.0).round() as i32;
        let (cx, cy) = (p.x.floor() as i32, p.y.floor() as i32);
        let r = RectI::new(cx - half, cy - half, cx + half + 1, cy + half + 1);
        self.fill(gfx, rect_i(r), Rgba::WHITE);
        self.frame(gfx, r, HIGHLIGHT_COLOR);
    }

    fn draw_rotation_handle(&self, gfx: &Gfx, handle: RotationHandle) {
        let point = |p: PointF| Vector2 { X: p.x, Y: p.y };
        let circle = D2D1_ELLIPSE {
            point: point(handle.grip),
            radiusX: handle.radius,
            radiusY: handle.radius,
        };
        // SAFETY: the painter owns the brush; all calls are inside the overlay draw session.
        unsafe {
            self.brush.SetColor(&color(HIGHLIGHT_COLOR));
            gfx.dc
                .DrawLine(point(handle.stem), circle.point, &self.brush, 1.5, None);
            self.brush.SetColor(&color(Rgba::WHITE));
            gfx.dc.FillEllipse(&circle, &self.brush);
            self.brush.SetColor(&color(HIGHLIGHT_COLOR));
            gfx.dc.DrawEllipse(&circle, &self.brush, 1.5, None);
        }
    }

    /// The one pixel wide border of `r`.
    fn frame(&self, gfx: &Gfx, r: RectI, c: Rgba) {
        for side in [
            RectI::new(r.left, r.top, r.right, r.top + 1),
            RectI::new(r.left, r.bottom - 1, r.right, r.bottom),
            RectI::new(r.left, r.top + 1, r.left + 1, r.bottom - 1),
            RectI::new(r.right - 1, r.top + 1, r.right, r.bottom - 1),
        ] {
            if !side.is_empty() {
                self.fill(gfx, rect_i(side), c);
            }
        }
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
