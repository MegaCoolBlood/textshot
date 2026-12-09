//! Image encoding and decoding with the Windows Imaging Component.

use crate::image::Image;
use anyhow::{anyhow, bail, Context, Result};
use std::cell::OnceCell;
use std::path::Path;
use textshot_core::naming::ImageFormat;
use windows::core::{GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatGif,
    GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_ContainerFormatTiff,
    GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat8bppIndexed, IWICImagingFactory,
    WICBitmapDitherTypeErrorDiffusion, WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IStream, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    STATFLAG_NONAME, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_R4};

thread_local! {
    static FACTORY: OnceCell<IWICImagingFactory> = const { OnceCell::new() };
}

/// Initializes COM for the calling thread (single-threaded apartment).
pub fn init_com() {
    // SAFETY: may be called repeatedly; a failure (e.g. a different apartment mode) is harmless.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn factory() -> Result<IWICImagingFactory> {
    FACTORY.with(|cell| {
        if let Some(f) = cell.get() {
            return Ok(f.clone());
        }
        init_com();
        // SAFETY: standard in-proc COM activation.
        let f: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .context("cannot create the WIC factory")?;
        Ok(cell.get_or_init(|| f).clone())
    })
}

fn container(format: ImageFormat) -> GUID {
    match format {
        ImageFormat::Jpeg => GUID_ContainerFormatJpeg,
        ImageFormat::Bmp => GUID_ContainerFormatBmp,
        ImageFormat::Gif => GUID_ContainerFormatGif,
        ImageFormat::Png => GUID_ContainerFormatPng,
        ImageFormat::Tiff => GUID_ContainerFormatTiff,
    }
}

/// Encodes `image` (treated as opaque) into the file format `format`.
pub fn encode(image: &Image, format: ImageFormat, jpeg_quality: u8) -> Result<Vec<u8>> {
    let factory = factory()?;
    // SAFETY: the COM objects are used according to their documented call sequence and the
    // pixel buffer outlives every call that reads it.
    unsafe {
        let stream: IStream = CreateStreamOnHGlobal(Default::default(), true)?;
        let encoder = factory.CreateEncoder(&container(format), std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;

        let mut frame = None;
        let mut props: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut props)?;
        let frame = frame.ok_or_else(|| anyhow!("encoder returned no frame"))?;

        if format == ImageFormat::Jpeg {
            if let Some(props) = &props {
                let mut name = crate::win::util::wide("ImageQuality");
                let bag = PROPBAG2 {
                    pstrName: PWSTR(name.as_mut_ptr()),
                    vt: VT_R4,
                    ..Default::default()
                };
                let quality = f32::from(jpeg_quality.clamp(1, 100)) / 100.0;
                let mut value = VARIANT::default();
                value.Anonymous.Anonymous = std::mem::ManuallyDrop::new(VARIANT_0_0 {
                    vt: VT_R4,
                    Anonymous: VARIANT_0_0_0 { fltVal: quality },
                    ..Default::default()
                });
                // Not every JPEG encoder exposes the option; ignoring a failure keeps the default.
                let _ = props.Write(1, &bag, &value);
            }
        }
        frame.Initialize(props.as_ref())?;
        frame.SetSize(image.width, image.height)?;

        let bitmap = factory.CreateBitmapFromMemory(
            image.width,
            image.height,
            &GUID_WICPixelFormat32bppBGR,
            image.stride() as u32,
            &image.bgra,
        )?;

        if format == ImageFormat::Gif {
            let palette = factory.CreatePalette()?;
            palette.InitializeFromBitmap(&bitmap, 256, false)?;
            frame.SetPalette(&palette)?;
            let mut pf = GUID_WICPixelFormat8bppIndexed;
            frame.SetPixelFormat(&mut pf)?;
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &bitmap,
                &GUID_WICPixelFormat8bppIndexed,
                WICBitmapDitherTypeErrorDiffusion,
                &palette,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            frame.WriteSource(&converter, std::ptr::null())?;
        } else {
            let mut pf = GUID_WICPixelFormat32bppBGR;
            frame.SetPixelFormat(&mut pf)?;
            frame.WriteSource(&bitmap, std::ptr::null())?;
        }
        frame.Commit()?;
        encoder.Commit()?;

        let mut stat = Default::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        let len = stat.cbSize as usize;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; len];
        let mut read = 0u32;
        stream
            .Read(out.as_mut_ptr().cast(), len as u32, Some(&mut read))
            .ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

/// Loads an image file of any format WIC can decode.
pub fn decode_file(path: &Path) -> Result<Image> {
    let factory = factory()?;
    // SAFETY: see `encode`.
    unsafe {
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .with_context(|| format!("cannot open {}", path.display()))?;
        let frame = decoder.GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGR,
            Default::default(),
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut w, mut h) = (0u32, 0u32);
        converter.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            bail!("{} contains an empty image", path.display());
        }
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        converter.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Image::new(w, h, bgra))
    }
}
