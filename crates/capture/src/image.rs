use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

use crate::{Error, Result};

/// One picture in normal memory, stored as red, green, blue bytes per pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Image {
    /// Builds an image from the layout the GPU gives us.
    ///
    /// Two things differ from what a PNG needs:
    /// * Each pixel is 4 bytes in blue, green, red, alpha order.
    /// * Each row may be followed by unused padding bytes. `row_pitch` is the
    ///   distance in bytes from the start of one row to the start of the next.
    ///
    /// Alpha is dropped, because a video frame has no transparency.
    pub fn from_bgra(width: u32, height: u32, row_pitch: usize, data: &[u8]) -> Result<Self> {
        let bad_layout = || Error::BadImageLayout {
            width,
            height,
            row_pitch,
            len: data.len(),
        };

        let row_bytes = width as usize * 4;
        // The last row is allowed to have no padding after it.
        let needed = (height as usize)
            .checked_sub(1)
            .and_then(|rows| rows.checked_mul(row_pitch))
            .and_then(|bytes| bytes.checked_add(row_bytes))
            .ok_or_else(bad_layout)?;
        if width == 0 || row_pitch < row_bytes || data.len() < needed {
            return Err(bad_layout());
        }

        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for row in data.chunks(row_pitch).take(height as usize) {
            for pixel in row[..row_bytes].as_chunks::<4>().0 {
                rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
            }
        }
        Ok(Self { width, height, rgb })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The `[red, green, blue]` value at a position, or `None` outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = (y as usize * self.width as usize + x as usize) * 3;
        Some([self.rgb[start], self.rgb[start + 1], self.rgb[start + 2]])
    }

    pub fn save_png(&self, path: &Path) -> Result<()> {
        self.write_png(BufWriter::new(File::create(path)?))
    }

    fn write_png(&self, out: impl Write) -> Result<()> {
        let mut encoder = png::Encoder::new(out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.rgb)?;
        writer.finish()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two rows of two pixels, with 4 padding bytes (99) after the first row.
    const PADDED: [u8; 20] = [
        1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, //
        7, 8, 9, 255, 10, 11, 12, 255,
    ];

    #[test]
    fn swaps_colours_and_skips_row_padding() {
        let image = Image::from_bgra(2, 2, 12, &PADDED).unwrap();
        assert_eq!(image.rgb, [3, 2, 1, 6, 5, 4, 9, 8, 7, 12, 11, 10]);
        assert_eq!(image.pixel(1, 1), Some([12, 11, 10]));
        assert_eq!(image.pixel(2, 0), None);
    }

    #[test]
    fn rejects_layouts_that_do_not_fit() {
        for (width, height, pitch, len) in [
            (2, 2, 12, 19), // one byte short
            (2, 2, 7, 20),  // rows would overlap
            (0, 2, 12, 20), // nothing to show
            (2, 0, 12, 20),
        ] {
            let result = Image::from_bgra(width, height, pitch, &PADDED[..len]);
            assert!(matches!(result, Err(Error::BadImageLayout { .. })));
        }
    }

    #[test]
    fn png_decodes_back_to_the_same_pixels() {
        let image = Image::from_bgra(2, 2, 12, &PADDED).unwrap();
        let mut file = Vec::new();
        image.write_png(&mut file).unwrap();

        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(decoded, image.rgb);
    }
}
