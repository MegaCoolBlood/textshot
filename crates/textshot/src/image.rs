//! In-memory raster image used for screenshots.

use textshot_core::geometry::RectI;

/// A top-down, tightly packed 32-bit BGRA image. The alpha channel is undefined for screen
/// captures (GDI leaves it at zero), so consumers must treat the image as opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Self {
        debug_assert_eq!(bgra.len(), width as usize * height as usize * 4);
        Self {
            width,
            height,
            bgra,
        }
    }

    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }

    /// Copies the pixels inside `rect` (clamped to the image) into a new image.
    pub fn crop(&self, rect: &RectI) -> Option<Image> {
        let bounds = RectI::from_size(0, 0, self.width as i32, self.height as i32);
        let r = rect.intersect(&bounds)?;
        let (w, h) = (r.width() as usize, r.height() as usize);
        let mut out = Vec::with_capacity(w * h * 4);
        for y in r.top..r.bottom {
            let start = y as usize * self.stride() + r.left as usize * 4;
            out.extend_from_slice(&self.bgra[start..start + w * 4]);
        }
        Some(Image::new(w as u32, h as u32, out))
    }

    /// A `BITMAPINFOHEADER` followed by bottom-up 24-bit rows, the layout of `CF_DIB`.
    ///
    /// 24 bit is used because many applications misread the undefined alpha of 32-bit DIBs.
    pub fn to_dib24(&self) -> Vec<u8> {
        let (w, h) = (self.width as usize, self.height as usize);
        let row = (w * 3).div_ceil(4) * 4;
        let mut out = vec![0u8; 40 + row * h];
        out[0..4].copy_from_slice(&40u32.to_le_bytes());
        out[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        out[8..12].copy_from_slice(&(h as i32).to_le_bytes());
        out[12..14].copy_from_slice(&1u16.to_le_bytes());
        out[14..16].copy_from_slice(&24u16.to_le_bytes());
        out[20..24].copy_from_slice(&((row * h) as u32).to_le_bytes());
        for y in 0..h {
            let src = &self.bgra[y * self.stride()..(y + 1) * self.stride()];
            let dst_start = 40 + (h - 1 - y) * row;
            for (x, px) in src.chunks_exact(4).enumerate() {
                out[dst_start + x * 3..dst_start + x * 3 + 3].copy_from_slice(&px[..3]);
            }
        }
        out
    }

    /// Builds an image from a `CF_DIB` block (24 or 32 bit, uncompressed). Returns `None` for
    /// unsupported layouts.
    pub fn from_dib(dib: &[u8]) -> Option<Image> {
        let u32_at = |o: usize| {
            dib.get(o..o + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        let header = u32_at(0)? as usize;
        if header < 40 {
            return None;
        }
        let width = u32_at(4)? as i32;
        let height = u32_at(8)? as i32;
        let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
        let compression = u32_at(16)?;
        let colors_used = u32_at(32)? as usize;
        // BI_BITFIELDS (3) adds three masks after a 40-byte header.
        let masks = if compression == 3 && header == 40 {
            12
        } else {
            0
        };
        if width <= 0 || height == 0 || !matches!(compression, 0 | 3) || !matches!(bits, 24 | 32) {
            return None;
        }
        let pixel_start = header + masks + colors_used * 4;
        let (w, h) = (width as usize, height.unsigned_abs() as usize);
        let bytes_pp = bits as usize / 8;
        let row = (w * bits as usize).div_ceil(32) * 4;
        let data = dib.get(pixel_start..pixel_start.checked_add(row * h)?)?;
        let bottom_up = height > 0;
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            let src_y = if bottom_up { h - 1 - y } else { y };
            let src = &data[src_y * row..src_y * row + w * bytes_pp];
            let dst = &mut out[y * w * 4..(y + 1) * w * 4];
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(bytes_pp)) {
                d[..3].copy_from_slice(&s[..3]);
                d[3] = 255;
            }
        }
        Some(Image::new(w as u32, h as u32, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Image {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[x as u8, y as u8, (x + y) as u8, 0]);
            }
        }
        Image::new(w, h, v)
    }

    #[test]
    fn crop_copies_the_requested_pixels() {
        let img = gradient(5, 4);
        let c = img.crop(&RectI::from_size(1, 2, 3, 2)).unwrap();
        assert_eq!((c.width, c.height), (3, 2));
        assert_eq!(&c.bgra[0..4], &[1, 2, 3, 0]);
        assert_eq!(&c.bgra[c.stride()..c.stride() + 4], &[1, 3, 4, 0]);
    }

    #[test]
    fn crop_is_clamped_and_rejects_outside() {
        let img = gradient(5, 4);
        assert_eq!(img.crop(&RectI::from_size(3, 3, 10, 10)).unwrap().width, 2);
        assert!(img.crop(&RectI::from_size(9, 9, 2, 2)).is_none());
    }

    #[test]
    fn dib24_is_bottom_up_and_padded() {
        let img = gradient(3, 2);
        let dib = img.to_dib24();
        let row = 12; // 9 bytes padded to 12
        assert_eq!(dib.len(), 40 + row * 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        // The last source row (y = 1) comes first.
        assert_eq!(&dib[40..43], &[0, 1, 1]);
        assert_eq!(&dib[40 + row..40 + row + 3], &[0, 0, 0]);
    }

    #[test]
    fn dib_round_trip() {
        let img = gradient(7, 5);
        let back = Image::from_dib(&img.to_dib24()).unwrap();
        assert_eq!((back.width, back.height), (7, 5));
        for (a, b) in img.bgra.chunks_exact(4).zip(back.bgra.chunks_exact(4)) {
            assert_eq!(&a[..3], &b[..3]);
            assert_eq!(b[3], 255);
        }
    }

    #[test]
    fn dib_rejects_garbage() {
        assert!(Image::from_dib(&[0; 10]).is_none());
        let mut dib = gradient(2, 2).to_dib24();
        dib.truncate(50);
        assert!(Image::from_dib(&dib).is_none());
    }
}
