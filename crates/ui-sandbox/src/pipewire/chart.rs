//! A still colour chart that the sandbox's camera can send as Motion JPEG, as a UVC camera sends its frames: four
//! columns and two rows of flat patches, saturated colours and two skin tones, so that a colour cast shows.

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

/// The patches in rows, left to right: red, green, blue, a light skin tone; yellow, magenta, cyan, a dark skin tone.
pub const PATCHES: [[[u8; 3]; 4]; 2] = [
    [[200, 50, 50], [50, 160, 70], [50, 70, 190], [230, 185, 150]],
    [[220, 200, 60], [180, 60, 170], [60, 170, 200], [140, 95, 65]],
];

/// How the chart's JPEG subsamples its chroma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// Half the columns, all rows: what most UVC cameras send.
    Half422,
    /// Half the columns and half the rows.
    Quarter420,
}

/// The chart, `width` by `height`, as RGB.
#[must_use]
pub fn rgb(width: u16, height: u16) -> Vec<u8> {
    let (columns, rows) = (usize::from(width), usize::from(height));
    let mut pixels = Vec::with_capacity(columns * rows * 3);
    for y in 0..rows {
        let row = &PATCHES[y * 2 / rows];
        for x in 0..columns {
            pixels.extend_from_slice(&row[x * 4 / columns]);
        }
    }
    pixels
}

/// The chart, `width` by `height`, as one Motion JPEG picture with `chroma`.
///
/// # Errors
/// The encoder refuses the size.
pub fn mjpeg(width: u16, height: u16, chroma: Chroma) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut encoder = Encoder::new(&mut data, 90);
    encoder.set_sampling_factor(match chroma {
        Chroma::Half422 => SamplingFactor::R_4_2_2,
        Chroma::Quarter420 => SamplingFactor::R_4_2_0,
    });
    encoder
        .encode(&rgb(width, height), width, height, ColorType::Rgb)
        .map_err(|error| error.to_string())?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_patch_of_the_chart_decodes_to_its_colour() {
        for chroma in [Chroma::Half422, Chroma::Quarter420] {
            for (width, height) in [(1280_u16, 720_u16), (481, 641)] {
                check_patches(width, height, chroma);
            }
        }
    }

    #[test]
    fn the_luma_sampling_of_the_chart_matches_its_chroma() {
        for (chroma, sampling) in [(Chroma::Half422, 0x21), (Chroma::Quarter420, 0x22)] {
            let jpeg = mjpeg(481, 641, chroma).unwrap();
            assert_eq!(luma_sampling(&jpeg), sampling, "{chroma:?}");
        }
    }

    /// The horizontal and vertical sampling factors of the first component in the baseline frame header (SOF0).
    fn luma_sampling(jpeg: &[u8]) -> u8 {
        let mut at = 2;
        loop {
            assert_eq!(jpeg[at], 0xFF, "a segment at {at}");
            let length = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
            if jpeg[at + 1] == 0xC0 {
                return jpeg[at + 11];
            }
            at += 2 + length;
        }
    }

    fn check_patches(width: u16, height: u16, chroma: Chroma) {
        let jpeg = mjpeg(width, height, chroma).unwrap();
        let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
            .unwrap()
            .into_rgb8();
        assert_eq!(decoded.dimensions(), (u32::from(width), u32::from(height)));
        for (row, colours) in (0_u32..).zip(&PATCHES) {
            for (column, colour) in (0_u32..).zip(colours) {
                let x = u32::from(width) * (2 * column + 1) / 8;
                let y = u32::from(height) * (2 * row + 1) / 4;
                let seen = decoded.get_pixel(x, y).0;
                let off = seen.iter().zip(colour).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(
                    off <= 4,
                    "{chroma:?} {width}x{height} patch {row},{column}: {seen:?} for {colour:?}"
                );
            }
        }
    }
}
