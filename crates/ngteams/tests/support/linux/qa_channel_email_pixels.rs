//! What the channel email QA reads in screenshots, as a user's eye does: the address box's brand line under it, the
//! lines of text under the box, the filled brand button, and red problem text. A 1–2 px line or a focus ring is never
//! taken for a button: a button must be a filled box.

use image::RgbImage;

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// How far a pixel must be from the dialog's background to be ink (the sum over the channels).
const INK: u32 = 150;
/// The least blank rows between two lines of text.
const LINE_GAP: u32 = 4;

/// A box on the screen (inclusive edges) and how many of its pixels are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blob {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub pixels: u32,
}

impl Blob {
    pub fn centre(self) -> (u32, u32) {
        (u32::midpoint(self.x0, self.x1), u32::midpoint(self.y0, self.y1))
    }

    pub fn width(self) -> u32 {
        self.x1 - self.x0 + 1
    }

    pub fn height(self) -> u32 {
        self.y1 - self.y0 + 1
    }
}

/// `"rrggbb"` as a colour.
pub fn rgb_of(hex: &str) -> Option<Rgb> {
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some([r, g, b])
}

fn distance(a: Rgb, b: Rgb) -> u32 {
    a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).sum()
}

fn at(image: &RgbImage, x: u32, y: u32) -> Rgb {
    image.get_pixel_checked(x, y).map_or([0, 0, 0], |pixel| pixel.0)
}

/// Every connected region of colour `colour` (within 40), with at least 20 pixels.
fn blobs(image: &RgbImage, colour: Rgb) -> Vec<Blob> {
    let (width, height) = image.dimensions();
    let mut seen = vec![false; (width * height) as usize];
    let mut found = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) as usize;
            if seen[index] || distance(at(image, x, y), colour) > 40 {
                continue;
            }
            let blob = fill(image, colour, (x, y), &mut seen);
            if blob.pixels >= 20 {
                found.push(blob);
            }
        }
    }
    found
}

fn fill(image: &RgbImage, colour: Rgb, start: (u32, u32), seen: &mut [bool]) -> Blob {
    let width = image.width();
    let mut blob = Blob {
        x0: start.0,
        y0: start.1,
        x1: start.0,
        y1: start.1,
        pixels: 0,
    };
    let mut stack = vec![start];
    seen[(start.1 * width + start.0) as usize] = true;
    while let Some((x, y)) = stack.pop() {
        blob.pixels += 1;
        blob.x0 = blob.x0.min(x);
        blob.y0 = blob.y0.min(y);
        blob.x1 = blob.x1.max(x);
        blob.y1 = blob.y1.max(y);
        let next = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
        for (nx, ny) in next {
            let Some(pixel) = image.get_pixel_checked(nx, ny) else {
                continue;
            };
            let index = (ny * width + nx) as usize;
            if !seen[index] && distance(pixel.0, colour) <= 40 {
                seen[index] = true;
                stack.push((nx, ny));
            }
        }
    }
    blob
}

/// The brand line under the address box: a brand run at least 300 px wide and at most 3 px high.
pub fn underline(image: &RgbImage, brand: Rgb) -> Option<Blob> {
    blobs(image, brand)
        .into_iter()
        .find(|blob| blob.width() >= 300 && blob.height() <= 3)
}

/// The selected address: a box of the theme's selection colour at least 120 px wide and one or two rows (14–64 px)
/// high, over the line `under`, with text in the theme's text colour on it.
pub fn selection(image: &RgbImage, (fill, text): (Rgb, Rgb), under: Blob) -> Option<Blob> {
    blobs(image, fill).into_iter().find(|blob| {
        blob.width() >= 120
            && (14..=64).contains(&blob.height())
            && blob.y1 < under.y0
            && under.y0 - blob.y1 <= 16
            && inked(image, *blob, text) >= 40
    })
}

/// How many pixels in `blob` are within 60 of `colour`.
fn inked(image: &RgbImage, blob: Blob, colour: Rgb) -> usize {
    (blob.y0..=blob.y1)
        .flat_map(|y| (blob.x0..=blob.x1).map(move |x| (x, y)))
        .filter(|&(x, y)| distance(at(image, x, y), colour) <= 60)
        .count()
}

/// The filled brand button lowest on the screen: 36–160 px wide, 22–44 px high, filled to 60 %.
pub fn primary(image: &RgbImage, brand: Rgb) -> Option<Blob> {
    blobs(image, brand)
        .into_iter()
        .filter(|blob| {
            (36..=160).contains(&blob.width())
                && (22..=44).contains(&blob.height())
                && u64::from(blob.pixels) * 10 >= u64::from(blob.width() * blob.height()) * 6
        })
        .max_by_key(|blob| (blob.y0, blob.x0))
}

/// The lines of text in the columns `x0..=x1`, rows `top..bottom`: each line's ink box.
pub fn lines(image: &RgbImage, (x0, x1): (u32, u32), (top, bottom): (u32, u32)) -> Vec<Blob> {
    let background = at(image, x0 + 2, top);
    let ink_at = |x: u32, y: u32| distance(at(image, x, y), background) > INK;
    let mut found: Vec<Blob> = Vec::new();
    let mut current: Option<Blob> = None;
    let mut blank = 0;
    for y in top..bottom {
        let inked: Vec<u32> = (x0..=x1).filter(|&x| ink_at(x, y)).collect();
        if let (Some(&first), Some(&last)) = (inked.first(), inked.last()) {
            blank = 0;
            let pixels = u32::try_from(inked.len()).unwrap_or(u32::MAX);
            current = Some(current.map_or(
                Blob {
                    x0: first,
                    y0: y,
                    x1: last,
                    y1: y,
                    pixels,
                },
                |line| Blob {
                    x0: line.x0.min(first),
                    y0: line.y0,
                    x1: line.x1.max(last),
                    y1: y,
                    pixels: line.pixels + pixels,
                },
            ));
        } else {
            blank += 1;
            if blank >= LINE_GAP
                && let Some(line) = current.take()
            {
                found.push(line);
            }
        }
    }
    found.extend(current);
    found
        .into_iter()
        .filter(|line| line.height() >= 3 && line.pixels >= 6)
        .collect()
}

/// How many red pixels (the problem text's hue, antialiased too) the box holds.
pub fn reddish(image: &RgbImage, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> u32 {
    let mut n = 0;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let [r, g, b] = at(image, x, y);
            if r >= 150 && u16::from(r) >= u16::from(g) + 90 && u16::from(r) >= u16::from(b) + 70 {
                n += 1;
            }
        }
    }
    n
}
