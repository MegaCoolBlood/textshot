//! Image preparation that makes recognition of typical screen content more reliable.
//!
//! Screen text is small and often light on dark. Engines work best on dark text on a light
//! background at a reasonable size, so crops are inverted, padded and enlarged when needed.

use crate::image::OcrImage;

/// Blank border added around the crop; engines lose glyphs that touch the image edge.
const PADDING: u32 = 12;
/// Crops with a shorter side than this are enlarged (at most `MAX_UPSCALE` times).
const MIN_SIDE: u32 = 96;
const MAX_UPSCALE: u32 = 4;
/// Histogram bins of the luminance used to find the dominant background.
const BINS: usize = 32;

/// What `prepare` may change.
#[derive(Clone, Copy, Debug)]
pub struct PrepareOptions {
    /// Invert light-on-dark images, pad and enlarge small crops.
    pub enhance: bool,
    /// Largest allowed side; bigger images are scaled down. 0 disables the limit.
    pub max_side: u32,
}

/// Returns the image the engine should see. The alpha channel of the result is always opaque.
pub fn prepare(image: &OcrImage, options: PrepareOptions) -> OcrImage {
    let mut width = image.width();
    let mut height = image.height();
    let mut pixels = image.bgra().to_vec();
    for px in pixels.chunks_exact_mut(4) {
        px[3] = 255;
    }

    if options.enhance {
        if has_dark_background(&pixels) {
            for px in pixels.chunks_exact_mut(4) {
                px[0] = 255 - px[0];
                px[1] = 255 - px[1];
                px[2] = 255 - px[2];
            }
        }
        let (w, h, padded) = pad(&pixels, width, height, PADDING);
        (width, height, pixels) = (w, h, padded);

        let shortest = width.min(height);
        if shortest < MIN_SIDE {
            let factor = MIN_SIDE.div_ceil(shortest).clamp(1, MAX_UPSCALE);
            if factor > 1 {
                let (w, h) = (width * factor, height * factor);
                pixels = resize_bilinear(&pixels, width, height, w, h);
                (width, height) = (w, h);
            }
        }
    }

    if options.max_side > 0 && width.max(height) > options.max_side {
        let ratio = f64::from(options.max_side) / f64::from(width.max(height));
        let w = ((f64::from(width) * ratio) as u32).max(1);
        let h = ((f64::from(height) * ratio) as u32).max(1);
        pixels = resize_bilinear(&pixels, width, height, w, h);
        (width, height) = (w, h);
    }

    OcrImage::new(width, height, pixels).unwrap_or_else(|| image.clone())
}

fn luminance(px: &[u8]) -> u32 {
    // Integer Rec. 601 weights (BGRA order), scaled by 256.
    (u32::from(px[0]) * 29 + u32::from(px[1]) * 150 + u32::from(px[2]) * 77) >> 8
}

/// True when the most common luminance of a sparse sample is dark.
fn has_dark_background(bgra: &[u8]) -> bool {
    let pixels = bgra.len() / 4;
    let step = (pixels / 65_536).max(1);
    let mut histogram = [0u32; BINS];
    for px in bgra.chunks_exact(4).step_by(step) {
        histogram[(luminance(px) as usize * BINS) / 256] += 1;
    }
    let dominant = histogram
        .iter()
        .enumerate()
        .max_by_key(|&(_, count)| *count)
        .map_or(BINS, |(bin, _)| bin);
    dominant < BINS / 2
}

/// Surrounds the image with `margin` pixels of its average border color.
fn pad(bgra: &[u8], width: u32, height: u32, margin: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    let mut add = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        for (c, s) in sum.iter_mut().enumerate() {
            *s += u64::from(bgra[i + c]);
        }
        count += 1;
    };
    for x in 0..w {
        add(x, 0);
        add(x, h - 1);
    }
    for y in 1..h.saturating_sub(1) {
        add(0, y);
        add(w - 1, y);
    }
    let fill = [
        (sum[0] / count) as u8,
        (sum[1] / count) as u8,
        (sum[2] / count) as u8,
        255,
    ];

    let m = margin as usize;
    let (nw, nh) = (w + 2 * m, h + 2 * m);
    let mut out = Vec::with_capacity(nw * nh * 4);
    for _ in 0..nw * nh {
        out.extend_from_slice(&fill);
    }
    for y in 0..h {
        let dst = ((y + m) * nw + m) * 4;
        out[dst..dst + w * 4].copy_from_slice(&bgra[y * w * 4..(y + 1) * w * 4]);
    }
    (nw as u32, nh as u32, out)
}

/// Bilinear resampling with pixel-center alignment. Fine for enlarging and moderate shrinking.
fn resize_bilinear(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    let x_scale = sw as f32 / dw as f32;
    let y_scale = sh as f32 / dh as f32;
    let mut out = vec![255u8; dw * dh * 4];
    for dy in 0..dh {
        let fy = ((dy as f32 + 0.5) * y_scale - 0.5).max(0.0);
        let y0 = (fy as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = fy - y0 as f32;
        for dx in 0..dw {
            let fx = ((dx as f32 + 0.5) * x_scale - 0.5).max(0.0);
            let x0 = (fx as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = fx - x0 as f32;
            let o = (dy * dw + dx) * 4;
            for c in 0..3 {
                let p = |x: usize, y: usize| f32::from(src[(y * sw + x) * 4 + c]);
                let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * wx;
                let bottom = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * wx;
                out[o + c] = (top + (bottom - top) * wy + 0.5) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, bgr: [u8; 3]) -> OcrImage {
        let mut data = Vec::new();
        for _ in 0..w * h {
            data.extend_from_slice(&[bgr[0], bgr[1], bgr[2], 0]);
        }
        OcrImage::new(w, h, data).unwrap()
    }

    const ENHANCE: PrepareOptions = PrepareOptions {
        enhance: true,
        max_side: 0,
    };
    const PLAIN: PrepareOptions = PrepareOptions {
        enhance: false,
        max_side: 0,
    };

    #[test]
    fn plain_keeps_pixels_but_makes_alpha_opaque() {
        let img = solid(3, 2, [10, 20, 30]);
        let out = prepare(&img, PLAIN);
        assert_eq!((out.width(), out.height()), (3, 2));
        assert_eq!(&out.bgra()[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn dark_images_are_inverted_and_light_images_are_not() {
        let dark = prepare(&solid(200, 200, [0, 0, 0]), ENHANCE);
        assert_eq!(&dark.bgra()[..3], &[255, 255, 255]);
        let light = prepare(&solid(200, 200, [250, 250, 250]), ENHANCE);
        assert_eq!(&light.bgra()[..3], &[250, 250, 250]);
    }

    #[test]
    fn padding_adds_a_border_and_small_crops_grow() {
        let out = prepare(&solid(100, 100, [255, 255, 255]), ENHANCE);
        assert_eq!((out.width(), out.height()), (124, 124));

        let small = prepare(&solid(100, 20, [255, 255, 255]), ENHANCE);
        // 124x44 grows by ceil(96 / 44) = 3.
        assert_eq!((small.width(), small.height()), (124 * 3, 44 * 3));
    }

    #[test]
    fn upscaling_is_capped() {
        let out = prepare(&solid(2, 2, [255, 255, 255]), ENHANCE);
        assert_eq!((out.width(), out.height()), (26 * 4, 26 * 4));
    }

    #[test]
    fn oversized_images_are_scaled_down() {
        let img = solid(400, 100, [255, 255, 255]);
        let out = prepare(
            &img,
            PrepareOptions {
                enhance: false,
                max_side: 200,
            },
        );
        assert_eq!((out.width(), out.height()), (200, 50));
    }

    #[test]
    fn resize_interpolates_between_pixels() {
        // Black left pixel, white right pixel, enlarged to four columns.
        let src = [0, 0, 0, 255, 255, 255, 255, 255];
        let out = resize_bilinear(&src, 2, 1, 4, 1);
        let values: Vec<u8> = out.chunks_exact(4).map(|p| p[0]).collect();
        assert_eq!(values.first(), Some(&0));
        assert_eq!(values.last(), Some(&255));
        assert!(values.windows(2).all(|w| w[0] <= w[1]));
    }
}
