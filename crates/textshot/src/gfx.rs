//! Direct3D 11, Direct2D 1.1 and DirectWrite: the GPU resources shared by all captures.

use std::cell::Cell;
use std::mem::ManuallyDrop;

use anyhow::{Context, Result};
use textshot_core::color::Rgba;
use textshot_core::geometry::{PointI, RectF, RectI};
use windows::core::{Interface, HRESULT};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_RECT_U, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, ID2D1StrokeStyle,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_LINE_JOIN_ROUND, D2D1_MAP_OPTIONS_READ, D2D1_STROKE_STYLE_PROPERTIES1,
    D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_ERROR_DEVICE_HUNG,
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_NONE,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use crate::image::Image;

/// A lost Direct2D target or its underlying Direct3D device, even through `anyhow` context.
pub fn graphics_loss(error: &anyhow::Error) -> Option<HRESULT> {
    let code = error.downcast_ref::<windows::core::Error>()?.code();
    match code {
        D2DERR_RECREATE_TARGET
        | DXGI_ERROR_DEVICE_REMOVED
        | DXGI_ERROR_DEVICE_RESET
        | DXGI_ERROR_DEVICE_HUNG => Some(code),
        _ => None,
    }
}

/// The frozen screen: a GPU bitmap whose top-left pixel lies at `origin` on the virtual screen.
#[derive(Clone)]
pub struct Frame {
    pub bitmap: ID2D1Bitmap1,
    pub origin: PointI,
}

impl Frame {
    pub fn size(&self) -> (u32, u32) {
        // SAFETY: querying the size of a live bitmap.
        let size = unsafe { self.bitmap.GetPixelSize() };
        (size.width, size.height)
    }
}

/// Devices shared across captures until released or lost.
pub struct Gfx {
    device: ID3D11Device,
    factory: IDXGIFactory2,
    pub d2d: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    /// Round caps and joins for lines, arrows and free-hand strokes.
    pub round_stroke: ID2D1StrokeStyle,
}

fn pixel_format() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_IGNORE,
    }
}

fn bitmap_properties(
    options: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS,
) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: pixel_format(),
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        colorContext: ManuallyDrop::new(None),
    }
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
        let mut device: Option<ID3D11Device> = None;
        // SAFETY: the out parameter points to a local that lives across the call.
        let create = |driver, device: &mut Option<ID3D11Device>| unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(device),
                None,
                None,
            )
        };
        if create(D3D_DRIVER_TYPE_HARDWARE, &mut device).is_err() {
            log::warn!("no hardware Direct3D device, falling back to WARP");
            create(D3D_DRIVER_TYPE_WARP, &mut device).context("cannot create a Direct3D device")?;
        }
        let device = device.context("Direct3D returned no device")?;

        // SAFETY: standard Direct2D/DirectWrite initialisation on the UI thread.
        unsafe {
            let dxgi_device: IDXGIDevice = device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d.CreateDevice(&dxgi_device)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round_stroke = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                },
                None,
            )?;
            Ok(Gfx {
                device,
                factory,
                d2d,
                dc,
                dwrite,
                round_stroke: round_stroke.into(),
            })
        }
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Wraps `texture` (created with the shader-resource bind flag) without copying it.
    pub fn bitmap_from_texture(&self, texture: &ID3D11Texture2D) -> Result<ID2D1Bitmap1> {
        // SAFETY: the texture belongs to the device behind `dc`.
        unsafe {
            let surface: IDXGISurface = texture.cast()?;
            Ok(self.dc.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&bitmap_properties(D2D1_BITMAP_OPTIONS_NONE)),
            )?)
        }
    }

    /// Uploads `image` (treated as opaque) to the GPU.
    pub fn bitmap_from_image(&self, image: &Image) -> Result<ID2D1Bitmap1> {
        // SAFETY: `image.bgra` holds `height` rows of `width * 4` bytes and outlives the call.
        unsafe {
            Ok(self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: image.width,
                    height: image.height,
                },
                Some(image.bgra.as_ptr().cast()),
                image.width * 4,
                &bitmap_properties(D2D1_BITMAP_OPTIONS_NONE),
            )?)
        }
    }

    /// An empty bitmap that can be drawn into and drawn from.
    pub fn target_bitmap(&self, width: u32, height: u32) -> Result<ID2D1Bitmap1> {
        // SAFETY: no source data is passed.
        unsafe {
            Ok(self.dc.CreateBitmap(
                D2D_SIZE_U { width, height },
                None,
                0,
                &bitmap_properties(D2D1_BITMAP_OPTIONS_TARGET),
            )?)
        }
    }

    /// Copies the pixels of `rect` from `source` back to the CPU.
    pub fn read_back(&self, source: &ID2D1Bitmap1, rect: RectI) -> Result<Image> {
        let (w, h) = (rect.width() as u32, rect.height() as u32);
        // SAFETY: the staging bitmap is mapped only between Map and Unmap and rows are copied
        // within the reported pitch.
        unsafe {
            let staging = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                None,
                0,
                &bitmap_properties(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            let src = D2D_RECT_U {
                left: rect.left as u32,
                top: rect.top as u32,
                right: rect.right as u32,
                bottom: rect.bottom as u32,
            };
            staging.CopyFromBitmap(None, source, Some(&src))?;
            let mapped = staging.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut bgra = vec![0u8; w as usize * h as usize * 4];
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts(
                    mapped.bits.add(y * mapped.pitch as usize),
                    w as usize * 4,
                );
                bgra[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(row);
            }
            staging.Unmap()?;
            Ok(Image::new(w, h, bgra))
        }
    }
}

/// The flip-model swap chain of the overlay window together with its Direct2D target.
pub struct Surface {
    swap_chain: IDXGISwapChain1,
    pub target: ID2D1Bitmap1,
    presented: Cell<bool>,
}

impl Surface {
    pub fn new(gfx: &Gfx, hwnd: HWND, width: u32, height: u32) -> Result<Surface> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        // SAFETY: `hwnd` is a live window and the descriptor is fully initialised.
        unsafe {
            let swap_chain = gfx
                .factory
                .CreateSwapChainForHwnd(&gfx.device, hwnd, &desc, None, None)
                .context("cannot create the swap chain")?;
            let target = Self::target_bitmap(gfx, &swap_chain)?;
            Ok(Surface {
                swap_chain,
                target,
                presented: Cell::new(false),
            })
        }
    }

    fn target_bitmap(gfx: &Gfx, swap_chain: &IDXGISwapChain1) -> Result<ID2D1Bitmap1> {
        // SAFETY: the swap chain was created on the device behind `gfx.dc`.
        unsafe {
            let surface: IDXGISurface = swap_chain.GetBuffer(0)?;
            Ok(gfx.dc.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&bitmap_properties(
                    D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                )),
            )?)
        }
    }

    /// Rebinds the back buffer without creating a second flip chain for the same window.
    pub fn recreate_target(&mut self, gfx: &Gfx) -> Result<()> {
        self.target = Self::target_bitmap(gfx, &self.swap_chain)?;
        Ok(())
    }

    /// The first frame is presented without waiting for the vertical blank: the window is not
    /// visible yet, so there is nothing to tear.
    pub fn present(&self) -> Result<()> {
        let interval = u32::from(self.presented.replace(true));
        // SAFETY: presenting a swap chain that belongs to a live window.
        unsafe { self.swap_chain.Present(interval, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }
}

pub fn color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: f32::from(c.a) / 255.0,
    }
}

pub fn rect_f(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

pub fn rect_i(r: RectI) -> D2D_RECT_F {
    rect_f(r.to_f())
}
