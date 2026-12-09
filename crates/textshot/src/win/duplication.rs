//! Screen capture through DXGI desktop duplication: the frame is copied on the GPU and never
//! visits system memory.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use textshot_core::geometry::RectI;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};

/// A monitor that shows its first picture later than this is not worth waiting for: the caller
/// falls back to GDI. A new duplication delivers a picture with the next screen refresh.
const PICTURE_DEADLINE: Duration = Duration::from_millis(60);

/// How long one poll of a monitor may block.
const POLL_MS: u32 = 2;

/// Copies the monitors of the adapter behind `device` into a new texture covering `screen`.
/// Fails (so that the caller can fall back to GDI) when the picture would be incomplete or wrong:
/// monitors on another adapter, rotated monitors, a protected desktop, no hardware device, ...
pub fn capture(device: &ID3D11Device, screen: RectI) -> Result<ID3D11Texture2D> {
    // SAFETY: plain COM calls; every out parameter points to a local that outlives the call.
    unsafe {
        let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
        let mut outputs = Vec::new();
        let mut index = 0;
        while let Ok(output) = adapter.EnumOutputs(index) {
            index += 1;
            let desc = output.GetDesc()?;
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY {
                bail!("a monitor is rotated");
            }
            let r = desc.DesktopCoordinates;
            outputs.push((
                output.cast::<IDXGIOutput1>()?,
                RectI::new(r.left, r.top, r.right, r.bottom),
            ));
        }
        let monitors = GetSystemMetrics(SM_CMONITORS);
        if outputs.len() as i32 != monitors {
            bail!(
                "{} of {monitors} monitors belong to the graphics adapter",
                outputs.len()
            );
        }

        let mut texture = None;
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: screen.width() as u32,
                    Height: screen.height() as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .context("cannot create the screen texture")?;
        let texture = texture.context("Direct3D returned no texture")?;
        let context = device.GetImmediateContext()?;

        let duplications = outputs
            .iter()
            .map(|(output, _)| output.DuplicateOutput(device))
            .collect::<windows::core::Result<Vec<_>>>()
            .context("cannot duplicate the monitors")?;

        // All monitors are polled in turn so that their waits overlap.
        let deadline = Instant::now() + PICTURE_DEADLINE;
        let mut pending: Vec<usize> = (0..outputs.len()).collect();
        while !pending.is_empty() {
            if Instant::now() >= deadline {
                bail!("{} monitors showed no picture in time", pending.len());
            }
            let mut waiting = Vec::new();
            for i in pending {
                let (_, rect) = &outputs[i];
                if !copy_frame(&duplications[i], &context, &texture, *rect, screen)? {
                    waiting.push(i);
                }
            }
            pending = waiting;
        }
        Ok(texture)
    }
}

/// Copies the current picture of one monitor into `texture` at its place on the virtual screen.
/// Returns `false` if the monitor has no picture yet.
///
/// # Safety
/// `context` must belong to the device that created `texture` and `duplication`.
unsafe fn copy_frame(
    duplication: &IDXGIOutputDuplication,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    rect: RectI,
    screen: RectI,
) -> Result<bool> {
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    // SAFETY: the out parameters point to locals; the frame is released below.
    let acquired = unsafe { duplication.AcquireNextFrame(POLL_MS, &mut info, &mut resource) };
    match acquired {
        Ok(()) => {}
        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
        Err(e) => return Err(e).context("no picture from the monitor"),
    }
    // The first update of a new duplication may only describe the mouse pointer.
    let copied = if info.AccumulatedFrames == 0 {
        Ok(false)
    } else {
        copy_texture(context, texture, resource, rect, screen).map(|()| true)
    };
    // SAFETY: releasing the frame acquired above, also after a failed copy.
    unsafe {
        let _ = duplication.ReleaseFrame();
    }
    copied
}

fn copy_texture(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    resource: Option<IDXGIResource>,
    rect: RectI,
    screen: RectI,
) -> Result<()> {
    let frame: ID3D11Texture2D = resource.context("no picture from the monitor")?.cast()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc` is a valid out parameter; the copy stays inside both textures because the
    // size was checked and `rect` lies within `screen`.
    unsafe {
        frame.GetDesc(&mut desc);
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || desc.Width != rect.width() as u32
            || desc.Height != rect.height() as u32
        {
            bail!(
                "unexpected monitor picture {}x{} ({:?})",
                desc.Width,
                desc.Height,
                desc.Format
            );
        }
        context.CopySubresourceRegion(
            texture,
            0,
            (rect.left - screen.left) as u32,
            (rect.top - screen.top) as u32,
            0,
            &frame,
            0,
            None,
        );
    }
    Ok(())
}
