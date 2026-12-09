//! The pixel buffer handed to the OCR engines.

/// A top-down, 32-bit BGRA bitmap. The alpha channel is ignored by every consumer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrImage {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

impl OcrImage {
    /// Returns `None` for empty images or a buffer that does not match the size.
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Option<OcrImage> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (width > 0 && height > 0 && bgra.len() == expected).then_some(OcrImage {
            width,
            height,
            bgra,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn bgra(&self) -> &[u8] {
        &self.bgra
    }

    pub fn into_bgra(self) -> Vec<u8> {
        self.bgra
    }

    /// Encodes the image as a 24-bit bottom-up BMP file, the format Tesseract reads from stdin.
    pub fn to_bmp24(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let stride = (w * 3).next_multiple_of(4);
        let pixel_bytes = stride * h;
        let mut out = Vec::with_capacity(54 + pixel_bytes);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&((54 + pixel_bytes) as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        let padding = stride - w * 3;
        for row in self.bgra.chunks_exact(w * 4).rev() {
            for px in row.chunks_exact(4) {
                out.extend_from_slice(&px[..3]);
            }
            out.extend(std::iter::repeat_n(0, padding));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_mismatching_buffers() {
        assert!(OcrImage::new(2, 2, vec![0; 15]).is_none());
        assert!(OcrImage::new(0, 2, vec![]).is_none());
        assert!(OcrImage::new(2, 2, vec![0; 16]).is_some());
    }

    #[test]
    fn bmp_is_bottom_up_bgr_with_padded_rows() {
        // 1x2 image: top pixel red, bottom pixel blue (BGRA order).
        let img = OcrImage::new(1, 2, vec![0, 0, 255, 0, 255, 0, 0, 0]).unwrap();
        let bmp = img.to_bmp24();
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(bmp.len(), 54 + 2 * 4);
        assert_eq!(
            u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize,
            bmp.len()
        );
        // The first stored row is the bottom one (blue), padded to four bytes.
        assert_eq!(&bmp[54..58], &[255, 0, 0, 0]);
        assert_eq!(&bmp[58..62], &[0, 0, 255, 0]);
    }
}
