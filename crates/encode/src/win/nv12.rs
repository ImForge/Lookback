/// Where a picture sits inside a video frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

/// A picture with 4 bytes per pixel, in blue, green, red, unused order.
pub struct Bgra<'a> {
    pub data: &'a [u8],
    /// Bytes from the start of one row to the start of the next.
    pub row_pitch: usize,
    pub width: usize,
    pub height: usize,
}

/// Converts and scales a picture on the processor, for PCs where the graphics
/// card cannot do it.
///
/// `out` must hold `width * height * 3 / 2` bytes: brightness for every pixel,
/// then a blue and a red colour value for each block of 2x2 pixels. Whatever
/// lies outside `area` becomes black. Scaling picks the nearest pixel, which
/// is rough but quick.
pub fn from_bgra(picture: &Bgra, area: Area, width: usize, out: &mut [u8]) {
    let (brightness, colour) = out.split_at_mut(out.len() / 3 * 2);
    brightness.fill(16);
    colour.fill(128);

    // Which source column to read for each column of the area.
    let columns: Vec<usize> = (0..area.width)
        .map(|x| x * picture.width / area.width * 4)
        .collect();

    for y in 0..area.height {
        let source = &picture.data[y * picture.height / area.height * picture.row_pitch..];
        let out_y = area.top + y;
        let row = &mut brightness[out_y * width + area.left..][..area.width];
        for (out, &x) in row.iter_mut().zip(&columns) {
            let [b, g, r] = [source[x], source[x + 1], source[x + 2]].map(i32::from);
            // The BT.709 formula, in 1/256 steps to avoid slow fractions.
            *out = (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)) as u8;
        }

        // One colour value per block, from the block's top left pixel.
        if out_y.is_multiple_of(2) {
            let row = &mut colour[out_y / 2 * width + area.left..];
            for (out, &x) in row
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(columns.iter().step_by(2))
            {
                let [b, g, r] = [source[x], source[x + 1], source[x + 2]].map(i32::from);
                *out = [
                    (128 + ((-26 * r - 86 * g + 112 * b + 128) >> 8)) as u8,
                    (128 + ((112 * r - 102 * g - 10 * b + 128) >> 8)) as u8,
                ];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_scales_and_leaves_black_bars() {
        // Two pixels, white and red, with 4 bytes of row padding.
        let picture = Bgra {
            data: &[255, 255, 255, 0, 0, 0, 255, 0, 9, 9, 9, 9],
            row_pitch: 12,
            width: 2,
            height: 1,
        };
        let area = Area {
            left: 0,
            top: 2,
            width: 4,
            height: 2,
        };
        let mut out = [0; 4 * 6 * 3 / 2];
        from_bgra(&picture, area, 4, &mut out);

        let (brightness, colour) = out.split_at(24);
        assert_eq!(brightness[..8], [16; 8], "bar above");
        assert_eq!(brightness[8..16], [235, 235, 63, 63, 235, 235, 63, 63]);
        assert_eq!(brightness[16..], [16; 8], "bar below");
        assert_eq!(colour[..4], [128; 4]);
        assert_eq!(colour[4..8], [128, 128, 102, 240]);
        assert_eq!(colour[8..], [128; 4]);
    }
}
