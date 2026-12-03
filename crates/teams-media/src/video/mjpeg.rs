//! Motion JPEG as a UVC camera sends it: one JPEG picture a frame, often without its Huffman tables (no `DHT`
//! segment), which then means the standard ones (ITU-T T.81, Annex K.3). A still-picture decoder doesn't assume them
//! (`zune-jpeg` does only for a frame marked `AVI1`, which many cameras leave out too), so [`decode`] puts them in
//! first, as the `GStreamer` and `FFmpeg` Motion JPEG decoders do.
//!
//! libyuv's `MJPGToI420` (in the libwebrtc we link, on Chromium's libjpeg-turbo) decodes a picture straight to its
//! YCbCr planes: a picture through `image`'s RGB and back to YUV took four to five times as long, a third of the camera
//! thread in a call. The `image` path stays for the forms libyuv refuses.

use std::borrow::Cow;
use std::ffi::c_int;

use crate::devices::{PixelFormat, VideoFrame};

/// A JPEG marker's second byte: start of scan, after which the tables must already have come.
const SOS: u8 = 0xda;
/// Define Huffman tables.
const DHT: u8 = 0xc4;
/// End of image: the last marker of a whole picture.
const EOI: [u8; 2] = [0xff, 0xd9];

/// One standard Huffman table: its class and id byte (`0x00` DC luma, `0x01` DC chroma, `0x10` AC luma, `0x11` AC
/// chroma), how many codes each length from 1 to 16 bits has, and the values in code order.
struct Table {
    class_and_id: u8,
    counts: [u8; 16],
    values: &'static [u8],
}

const DC_VALUES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Annex K.3's tables, in the order a `DHT` segment lists them.
const STANDARD_TABLES: [Table; 4] = [
    Table {
        class_and_id: 0x00,
        counts: [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
        values: &DC_VALUES,
    },
    Table {
        class_and_id: 0x01,
        counts: [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
        values: &DC_VALUES,
    },
    Table {
        class_and_id: 0x10,
        counts: [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d],
        values: &[
            0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71,
            0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72,
            0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
            0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59,
            0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83,
            0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3,
            0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
            0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
            0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    },
    Table {
        class_and_id: 0x11,
        counts: [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77],
        values: &[
            0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22,
            0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1,
            0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36,
            0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58,
            0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
            0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a,
            0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba,
            0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
            0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
        ],
    },
];

/// A Motion JPEG `frame` as I420 (limited range, each plane's stride its width), or as RGB for a form libyuv doesn't
/// decode; `None` for a picture that doesn't decode, or that was cut short (a camera's first one can be, or one whose
/// transfer broke off): the decoder would fill what is missing with grey rather than fail, so a picture without its end
/// marker is dropped before it is decoded. Nothing else in a picture's data can read as that marker (a 0xFF in the
/// coded data is followed by 0x00), so a camera's padding after it is fine.
pub(super) fn decode(frame: &VideoFrame) -> Option<VideoFrame> {
    if !frame.data.windows(2).rev().any(|pair| pair == EOI) {
        return None;
    }
    let jpeg = with_tables(&frame.data);
    by_libyuv(&jpeg).or_else(|| by_image(&jpeg))
}

unsafe extern "C" {
    /// libyuv's `MJPGSize`: a JPEG picture's width and height from its frame header; 0 on success.
    fn MJPGSize(sample: *const u8, sample_size: usize, width: *mut c_int, height: *mut c_int) -> c_int;
    /// libyuv's `MJPGToI420`: a JPEG picture of 4:2:0, 4:2:2, 4:4:4 or grey YCbCr into three planes, the source size
    /// as it is (no scaling); 0 on success.
    fn MJPGToI420(
        sample: *const u8,
        sample_size: usize,
        dst_y: *mut u8,
        dst_stride_y: c_int,
        dst_u: *mut u8,
        dst_stride_u: c_int,
        dst_v: *mut u8,
        dst_stride_v: c_int,
        src_width: c_int,
        src_height: c_int,
        dst_width: c_int,
        dst_height: c_int,
    ) -> c_int;
}

/// The most pixels a picture's header may claim before libyuv decodes it, far over any camera's: a broken header
/// otherwise makes the planes take gigabytes.
const MOST_PIXELS: usize = 8192 * 8192;

/// `jpeg` as I420 by libyuv, its full-range YCbCr mapped to limited range; `None` for odd sides, a size over
/// [`MOST_PIXELS`] or a form libyuv refuses (another subsampling, CMYK).
fn by_libyuv(jpeg: &[u8]) -> Option<VideoFrame> {
    let (mut width, mut height): (c_int, c_int) = (0, 0);
    // SAFETY: `jpeg` is a live slice of `jpeg.len()` bytes that libyuv only reads (its decoder stops at the end and
    // longjmps out of a broken picture); the two out pointers are to live locals
    let failed = unsafe { MJPGSize(jpeg.as_ptr(), jpeg.len(), &raw mut width, &raw mut height) };
    let (columns, rows) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let luma_size = columns.checked_mul(rows)?;
    if failed != 0 || luma_size == 0 || luma_size > MOST_PIXELS || !columns.is_multiple_of(2) || !rows.is_multiple_of(2)
    {
        return None;
    }
    let half = width / 2;
    let mut data = vec![0_u8; luma_size * 3 / 2];
    let (luma, chroma) = data.split_at_mut(luma_size);
    let (cb, cr) = chroma.split_at_mut(luma_size / 4);
    // SAFETY: the planes are `width` by `height` and two of `width / 2` by `height / 2` (both even) at those strides,
    // which libyuv writes in full and no further; the source is read only, as in `MJPGSize`
    let failed = unsafe {
        MJPGToI420(
            jpeg.as_ptr(),
            jpeg.len(),
            luma.as_mut_ptr(),
            width,
            cb.as_mut_ptr(),
            half,
            cr.as_mut_ptr(),
            half,
            width,
            height,
            width,
            height,
        )
    };
    if failed != 0 {
        return None;
    }
    for value in luma.iter_mut() {
        *value = LIMITED_LUMA[usize::from(*value)];
    }
    for value in chroma.iter_mut() {
        *value = LIMITED_CHROMA[usize::from(*value)];
    }
    Some(VideoFrame {
        width: width.unsigned_abs(),
        height: height.unsigned_abs(),
        format: PixelFormat::I420,
        stride: width.unsigned_abs(),
        data,
    })
}

/// Full-range luma (0 to 255, as JPEG writes it) to limited range (16 to 235), rounded.
const LIMITED_LUMA: [u8; 256] = limited(219, 16 * 255);
/// Full-range chroma (0 to 255 around 128) to limited range (16 to 240), rounded. The offset keeps 128 at 128.
const LIMITED_CHROMA: [u8; 256] = limited(224, 128 * (255 - 224));

/// `(offset + value * span) / 255`, rounded, for each byte `value`: `offset` is in 255ths of a level.
const fn limited(span: usize, offset: usize) -> [u8; 256] {
    let mut table = [0_u8; 256];
    let mut value = 0;
    while value < 256 {
        table[value] = ((offset + value * span + 127) / 255).to_le_bytes()[0];
        value += 1;
    }
    table
}

/// `jpeg` as RGB through `image`: JPEG's colours are full range, and the RGB is converted to limited range as any RGB
/// camera's is.
fn by_image(jpeg: &[u8]) -> Option<VideoFrame> {
    let picture = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgb8();
    let (width, height) = picture.dimensions();
    Some(VideoFrame {
        width,
        height,
        format: PixelFormat::Rgb,
        stride: width.checked_mul(3)?,
        data: picture.into_raw(),
    })
}

/// `jpeg` with the standard Huffman tables put in after its start marker when no `DHT` segment comes before its
/// scan; as it is otherwise, or when its segments can't be read (the decoder then says why).
fn with_tables(jpeg: &[u8]) -> Cow<'_, [u8]> {
    if has_tables(jpeg).unwrap_or(true) {
        return Cow::Borrowed(jpeg);
    }
    let tables = standard_tables_segment();
    let mut out = Vec::with_capacity(jpeg.len() + tables.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&tables);
    out.extend_from_slice(&jpeg[2..]);
    Cow::Owned(out)
}

/// Whether a `DHT` segment comes before `jpeg`'s scan; `None` for one whose segments can't be walked.
fn has_tables(jpeg: &[u8]) -> Option<bool> {
    if jpeg.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut at = 2;
    loop {
        let [0xff, marker, high, low] = *jpeg.get(at..at + 4)? else {
            return None;
        };
        match marker {
            DHT => return Some(true),
            SOS => return Some(false),
            _ => at += 2 + usize::from(u16::from_be_bytes([high, low])),
        }
    }
}

/// One `DHT` segment holding [`STANDARD_TABLES`].
fn standard_tables_segment() -> Vec<u8> {
    let body: Vec<u8> = STANDARD_TABLES
        .iter()
        .flat_map(|table| {
            std::iter::once(table.class_and_id)
                .chain(table.counts)
                .chain(table.values.iter().copied())
        })
        .collect();
    let length = u16::try_from(body.len() + 2).unwrap_or(u16::MAX);
    let mut segment = vec![0xff, DHT];
    segment.extend_from_slice(&length.to_be_bytes());
    segment.extend(body);
    segment
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

    use super::super::convert::{MaxSize, by_pixel, to_i420};
    use super::*;

    /// A camera-like test picture as RGB: smooth gradients over the whole range, a fine noise from a fixed seed, and
    /// with `with_bars`, saturated and grey bars over its top quarter.
    fn scene(width: u16, height: u16, with_bars: bool) -> Vec<u8> {
        let (columns, rows) = (usize::from(width), usize::from(height));
        let mut seed = 0x2545_f491_u32;
        let mut rgb = Vec::with_capacity(columns * rows * 3);
        for row in 0..rows {
            for column in 0..columns {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = i32::from(seed.to_le_bytes()[3] % 9) - 4;
                let bars = [
                    [255, 255, 255],
                    [0, 0, 0],
                    [255, 0, 0],
                    [0, 255, 0],
                    [0, 0, 255],
                    [128, 128, 128],
                ];
                let base = if with_bars && row < rows / 4 {
                    bars[column * bars.len() / columns]
                } else {
                    [column * 255 / columns, row * 255 / rows, 255 - column * 255 / columns]
                        .map(|v| i32::try_from(v).unwrap())
                };
                rgb.extend(base.map(|channel| u8::try_from((channel + noise).clamp(0, 255)).unwrap()));
            }
        }
        rgb
    }

    fn encode(
        pixels: &[u8],
        (width, height): (u16, u16),
        color: ColorType,
        sampling: SamplingFactor,
        progressive: bool,
    ) -> VideoFrame {
        let mut data = Vec::new();
        let mut encoder = Encoder::new(&mut data, 90);
        encoder.set_sampling_factor(sampling);
        encoder.set_progressive(progressive);
        encoder.encode(pixels, width, height, color).unwrap();
        VideoFrame {
            width: u32::from(width),
            height: u32::from(height),
            format: PixelFormat::Mjpeg,
            stride: 0,
            data,
        }
    }

    /// The I420 the picture made before libyuv decoded it: `image`'s RGB, converted per pixel, each output pixel read
    /// from every `factor`-th pixel.
    fn through_rgb_scaled(frame: &VideoFrame, factor: u32) -> VideoFrame {
        let rgb = by_image(&with_tables(&frame.data)).unwrap();
        by_pixel(&rgb, factor, (rgb.width / factor) & !1, (rgb.height / factor) & !1)
    }

    fn through_rgb(frame: &VideoFrame) -> VideoFrame {
        through_rgb_scaled(frame, 1)
    }

    #[derive(Debug)]
    struct Difference {
        mean: f64,
        /// The difference 99% of the samples stay within.
        most_samples: u8,
        largest: u8,
    }

    fn difference(new: &VideoFrame, old: &VideoFrame) -> [Difference; 2] {
        assert_eq!(
            (new.width, new.height, new.data.len()),
            (old.width, old.height, old.data.len())
        );
        let luma = usize::try_from(new.width * new.height).unwrap();
        let plane = |range: std::ops::Range<usize>| {
            let mut each: Vec<u8> = new.data[range.clone()]
                .iter()
                .zip(&old.data[range])
                .map(|(a, b)| a.abs_diff(*b))
                .collect();
            each.sort_unstable();
            let sum: u32 = each.iter().map(|value| u32::from(*value)).sum();
            Difference {
                mean: f64::from(sum) / f64::from(u32::try_from(each.len()).unwrap()),
                most_samples: each[each.len() * 99 / 100],
                largest: each.last().copied().unwrap_or(0),
            }
        };
        [plane(0..luma), plane(luma..new.data.len())]
    }

    fn forms(rgb: &[u8], size: (u16, u16)) -> [(&'static str, VideoFrame, bool); 6] {
        let grey: Vec<u8> = rgb.as_chunks::<3>().0.iter().map(|pixel| pixel[1]).collect();
        let colour = |sampling, progressive| encode(rgb, size, ColorType::Rgb, sampling, progressive);
        [
            ("4:2:2", colour(SamplingFactor::R_4_2_2, false), true),
            ("4:2:0", colour(SamplingFactor::R_4_2_0, false), true),
            ("4:4:4", colour(SamplingFactor::R_4_4_4, false), true),
            ("progressive 4:2:2", colour(SamplingFactor::R_4_2_2, true), true),
            (
                "grey",
                encode(&grey, size, ColorType::Luma, SamplingFactor::R_4_4_4, false),
                true,
            ),
            ("4:4:0", colour(SamplingFactor::R_4_4_0, false), false),
        ]
    }

    /// On smooth colours each sample stays within 4 levels of the old path's (3 measured on Linux), the mean within
    /// 0.75. With the bars, only the mean is held (within 1.1): at a hard colour edge the old path took a 2x2 block's
    /// chroma from the top-left pixel of `image`'s smoothed chroma, and libyuv keeps the picture's own samples.
    #[test]
    fn each_form_a_camera_sends_decodes_to_the_colours_the_rgb_path_gave() {
        let size = (320, 184);
        for bars in [false, true] {
            for (name, frame, by_libyuv_too) in forms(&scene(size.0, size.1, bars), size) {
                assert_eq!(by_libyuv(&frame.data).is_some(), by_libyuv_too, "{name}");
                let new = to_i420(&frame, MaxSize::HD).unwrap();
                let [luma, chroma] = difference(&new, &through_rgb(&frame));
                let within = if bars {
                    luma.mean <= 1.1 && chroma.mean <= 1.1
                } else {
                    luma.mean <= 0.75 && chroma.mean <= 0.75 && luma.largest <= 4 && chroma.largest <= 4
                };
                assert!(within, "{name}, bars {bars}: luma {luma:?}, chroma {chroma:?}");
            }
        }
    }

    #[test]
    fn the_full_range_of_a_jpeg_maps_to_limited_range_as_through_rgb() {
        for colour in [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [128, 128, 128],
        ] {
            let rgb: Vec<u8> = colour.iter().copied().cycle().take(16 * 16 * 3).collect();
            let frame = encode(&rgb, (16, 16), ColorType::Rgb, SamplingFactor::R_4_2_2, false);
            let [luma, chroma] = difference(&to_i420(&frame, MaxSize::HD).unwrap(), &through_rgb(&frame));
            assert!(
                luma.largest <= 2 && chroma.largest <= 2,
                "{colour:?}: luma {luma:?}, chroma {chroma:?}"
            );
        }
        assert_eq!(
            (limited(219, 16 * 255), limited(224, 128 * 31)),
            (LIMITED_LUMA, LIMITED_CHROMA)
        );
        assert_eq!((LIMITED_LUMA[0], LIMITED_LUMA[255]), (16, 235));
        assert_eq!(
            (
                LIMITED_CHROMA[0],
                LIMITED_CHROMA[127],
                LIMITED_CHROMA[128],
                LIMITED_CHROMA[255]
            ),
            (16, 127, 128, 240)
        );
        for value in 0..=255_u8 {
            let exact = [
                16.0 + f64::from(value) * 219.0 / 255.0,
                128.0 + (f64::from(value) - 128.0) * 224.0 / 255.0,
            ];
            let table = [LIMITED_LUMA, LIMITED_CHROMA].map(|table| f64::from(table[usize::from(value)]));
            for (exact, table) in exact.into_iter().zip(table) {
                assert!((exact - table).abs() <= 0.5, "{value}: {table} for {exact}");
            }
        }
    }

    #[test]
    fn a_picture_bigger_than_the_call_sends_is_scaled_down_after_libyuv() {
        let size = (64, 32);
        let frame = encode(
            &scene(size.0, size.1, false),
            size,
            ColorType::Rgb,
            SamplingFactor::R_4_2_2,
            false,
        );
        let half = MaxSize { width: 32, height: 16 };
        let scaled = to_i420(&frame, half).unwrap();
        assert_eq!(
            (scaled.width, scaled.height, scaled.data.len()),
            (32, 16, 32 * 16 * 3 / 2)
        );
        let old = through_rgb_scaled(&frame, 2);
        let [luma, chroma] = difference(&scaled, &old);
        assert!(
            luma.mean <= 2.0 && chroma.mean <= 2.0 && luma.largest <= 6 && chroma.largest <= 6,
            "luma {luma:?}, chroma {chroma:?}"
        );
    }

    #[test]
    fn a_picture_libyuv_refuses_is_decoded_through_rgb() {
        let (width, height) = (33, 17);
        let rgb = scene(width, height, true);
        let odd = encode(&rgb, (width, height), ColorType::Rgb, SamplingFactor::R_4_2_2, false);
        assert!(by_libyuv(&odd.data).is_none());
        let decoded = decode(&odd).unwrap();
        assert_eq!(
            (decoded.width, decoded.height, decoded.format),
            (33, 17, PixelFormat::Rgb)
        );
        let cmyk: Vec<u8> = rgb.as_chunks::<3>().0[..32 * 16]
            .iter()
            .flat_map(|[cyan, magenta, yellow]| [*cyan, *magenta, *yellow, 0])
            .collect();
        let cmyk = encode(&cmyk, (32, 16), ColorType::Cmyk, SamplingFactor::R_4_4_4, false);
        assert!(by_libyuv(&cmyk.data).is_none());
        assert_eq!(decode(&cmyk).map(|frame| frame.format), Some(PixelFormat::Rgb));
        assert!(by_libyuv(b"not a picture").is_none());
        let mut huge = encode(
            &scene(16, 16, false),
            (16, 16),
            ColorType::Rgb,
            SamplingFactor::R_4_2_2,
            false,
        );
        let header = huge.data.windows(2).position(|marker| marker == [0xff, 0xc0]).unwrap();
        huge.data[header + 5..header + 9].copy_from_slice(&[0x20, 0x00, 0x20, 0x02]);
        let (mut width, mut height): (c_int, c_int) = (0, 0);
        // SAFETY: as in `by_libyuv`
        let failed = unsafe { MJPGSize(huge.data.as_ptr(), huge.data.len(), &raw mut width, &raw mut height) };
        assert_eq!((failed, width, height), (0, 8194, 8192));
        assert!(
            by_libyuv(&huge.data).is_none(),
            "a header claiming 8194 by 8192 is refused before the planes are made"
        );
    }

    /// Times a 720p Motion JPEG picture's decode and `to_i420`, through RGB as before and through libyuv now. Run it
    /// in an optimized build: `cargo test --release -p teams-media --lib mjpeg::tests::timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timer, not a check: run it by hand on a quiet host"]
    fn timing_of_a_720p_picture_through_rgb_and_through_libyuv() {
        let size = (1280, 720);
        let rgb = scene(size.0, size.1, true);
        for (name, sampling) in [("4:2:2", SamplingFactor::R_4_2_2), ("4:2:0", SamplingFactor::R_4_2_0)] {
            let frame = encode(&rgb, size, ColorType::Rgb, sampling, false);
            let time = |convert: &dyn Fn() -> VideoFrame| {
                let start = Instant::now();
                for _ in 0..50 {
                    std::hint::black_box(convert());
                }
                start.elapsed() / 50
            };
            let old: Duration = time(&|| through_rgb(&frame));
            let new: Duration = time(&|| to_i420(&frame, MaxSize::HD).unwrap());
            let [luma, chroma] = difference(&to_i420(&frame, MaxSize::HD).unwrap(), &through_rgb(&frame));
            println!(
                "{name}: through RGB {old:?}, through libyuv {new:?} ({:.1}x); luma mean {:.2}, 99% within {}, \
                 largest {}; chroma mean {:.2}, 99% within {}, largest {}",
                old.as_secs_f64() / new.as_secs_f64(),
                luma.mean,
                luma.most_samples,
                luma.largest,
                chroma.mean,
                chroma.most_samples,
                chroma.largest,
            );
        }
    }

    #[test]
    fn each_standard_table_holds_as_many_values_as_its_counts_say() {
        for table in &STANDARD_TABLES {
            let codes: usize = table.counts.iter().map(|count| usize::from(*count)).sum();
            assert_eq!(codes, table.values.len(), "table {:#04x}", table.class_and_id);
        }
        assert_eq!(standard_tables_segment().len(), 2 + 2 + 4 * 17 + 12 + 12 + 162 + 162);
    }

    #[test]
    fn a_picture_whose_segments_can_t_be_walked_is_left_as_it_is() {
        for broken in [
            &b"not a picture"[..],
            &[0xff, 0xd8],
            &[0xff, 0xd8, 0x00, 0x00, 0x00, 0x00],
        ] {
            assert!(matches!(with_tables(broken), Cow::Borrowed(_)));
        }
    }
}
