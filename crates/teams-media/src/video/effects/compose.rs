//! A frame put together from the person and a new background: the model's mask made into a soft edge that hugs the
//! person ([`super::edge`]), scaled up to the frame (bilinear), and each plane blended between the frame and the
//! background, which is either the frame itself blurred or a picture. The blur is made small (a cell per [`blur_factor`] pixels, the person left out of it
//! so they don't bleed into it as a halo), blurred there and scaled back up.

use std::ops::Range;
use std::path::Path;

use image::imageops::{self, FilterType};
use image::{ImageReader, RgbImage};

use crate::devices::{PixelFormat, VideoFrame};
use crate::video::convert::{MaxSize, to_i420};
use crate::video::timings::{self, Stage};

use super::edge::EdgeRefiner;
use super::segment::{MODEL_HEIGHT, MODEL_WIDTH};
use super::{Backdrop, to_usize};

/// The blur's radius in cells, and its passes (three box blurs: near a Gaussian).
const BLUR_RADIUS: usize = 2;
const BLUR_PASSES: usize = 3;
/// The largest picture file read, bytes.
const MAX_PICTURE_FILE: u64 = 64 * 1024 * 1024;
/// Bilinear scaling of one 8-bit plane from one size to another (pixel centres matched), in 8-bit fixed point.
pub(super) struct Resampler {
    from: (usize, usize),
    to: (usize, usize),
    /// The output columns in runs that share their two source columns: the source columns either side and the run's
    /// output columns.
    runs: Vec<(usize, usize, Range<usize>)>,
    /// Per output column: the right source column's weight (0..=256).
    across: Vec<u32>,
    /// Per output column: its two source columns and the right one's weight, for a scaling whose runs are short.
    columns: Vec<(usize, usize, u32)>,
    /// Whether the runs are long enough to blend a run at a time.
    long_runs: bool,
    /// Per output row: the source rows either side and the lower one's weight.
    rows: Vec<(usize, usize, u32)>,
    /// The two source rows blended, kept between frames.
    vertical: Vec<u16>,
    /// For a wider output: two source rows scaled across.
    across_rows: Vec<f32>,
}

/// The mean output run, columns, from which a run is blended at a time: a shorter run costs more to start than it
/// blends.
const LONG_RUN: usize = 8;

impl Resampler {
    fn new(from: (usize, usize), to: (usize, usize)) -> Self {
        let columns = taps(from.0, to.0);
        let mut runs: Vec<(usize, usize, Range<usize>)> = Vec::new();
        for (index, &(left, right, _)) in columns.iter().enumerate() {
            match runs.last_mut() {
                Some((run_left, run_right, outputs)) if (*run_left, *run_right) == (left, right) => {
                    outputs.end = index + 1;
                }
                _ => runs.push((left, right, index..index + 1)),
            }
        }
        Self {
            from,
            to,
            long_runs: runs.len() * LONG_RUN <= to.0,
            runs,
            across: columns.iter().map(|&(_, _, across)| across).collect(),
            columns,
            rows: taps(from.1, to.1),
            vertical: Vec::new(),
            across_rows: Vec::new(),
        }
    }

    /// The same scaling, made again only when the sizes changed.
    pub(super) fn kept(kept: Option<Self>, from: (usize, usize), to: (usize, usize)) -> Self {
        match kept {
            Some(resampler) if resampler.from == from && resampler.to == to => resampler,
            _ => Self::new(from, to),
        }
    }

    /// `plane` (the source size) scaled into `out` (made the output size).
    pub(super) fn scale(&mut self, plane: &[u8], out: &mut Vec<u8>) {
        let (width, height) = self.to;
        out.resize(width * height, 0);
        if self.to.0 > self.from.0 {
            self.scale_across_first(plane, out);
            return;
        }
        let mut vertical = std::mem::take(&mut self.vertical);
        for (row, line) in out.chunks_exact_mut(width).enumerate() {
            self.row(plane, row, line, &mut vertical);
        }
        self.vertical = vertical;
    }

    /// `plane` scaled into `out` (the output size) across first: each source row once into one of two kept rows (an
    /// output row shares its source rows with its neighbours), then each output row blended from two of them. The
    /// same values as [`Resampler::row`] (but a tie), with far fewer lookups for a wider output.
    fn scale_across_first(&mut self, plane: &[u8], out: &mut [u8]) {
        let width = self.to.0;
        let mut across_rows = std::mem::take(&mut self.across_rows);
        across_rows.resize(2 * width, 0.0);
        let mut held = [usize::MAX; 2];
        for (line, &(above, below, down)) in out.chunks_exact_mut(width).zip(&self.rows) {
            if !(self.hold(plane, above, &mut across_rows, &mut held)
                && self.hold(plane, below, &mut across_rows, &mut held))
            {
                continue;
            }
            let (top, bottom) = (above % 2 * width, below % 2 * width);
            let (top, bottom) = (&across_rows[top..top + width], &across_rows[bottom..bottom + width]);
            let (keep, take) = (weight(256 - down), weight(down));
            for ((out, &upper), &lower) in line.iter_mut().zip(top).zip(bottom) {
                *out = rounded_byte(upper * keep + lower * take);
            }
        }
        self.across_rows = across_rows;
    }

    /// Source row `source` of `plane` scaled across into its slot of `across_rows` (two output rows), unless `held`
    /// (the source row in each slot) says it is there already. Whether `plane` has that row.
    fn hold(&self, plane: &[u8], source: usize, across_rows: &mut [f32], held: &mut [usize; 2]) -> bool {
        let (width, slot) = (self.to.0, source % 2);
        if held[slot] == source {
            return true;
        }
        let has = self.across(plane, source, &mut across_rows[slot * width..(slot + 1) * width]);
        if has {
            held[slot] = source;
        }
        has
    }

    /// Source row `row` of `plane` scaled across into `out` (the output width), in 8-bit fixed point. The values are
    /// whole numbers below 2^16 and the blend's below 2^24, which `f32` holds exactly: the bytes of the integer
    /// blend (but a tie, rounded to even), and the blend vectorizes (SSE2 has no 32-bit integer multiply).
    /// Whether `plane` has that row.
    fn across(&self, plane: &[u8], row: usize, out: &mut [f32]) -> bool {
        let width = self.from.0;
        let (Some(line), Some(last)) = (plane.get(row * width..(row + 1) * width), width.checked_sub(1)) else {
            return false;
        };
        // the taps are in the row already: `min` only lets the compiler drop the checks
        for (out, &(left, right, across)) in out.iter_mut().zip(&self.columns) {
            let (left, right) = (line[left.min(last)], line[right.min(last)]);
            *out = weight(u32::from(left) * (256 - across) + u32::from(right) * across);
        }
        true
    }

    /// Output row `row` of `plane` (the source size) into `out` (the output width); `vertical` is scratch, kept by
    /// the caller between rows. The two source rows are blended first (a source row is short), then each output pixel
    /// takes its two columns of that.
    pub(super) fn row(&self, plane: &[u8], row: usize, out: &mut [u8], vertical: &mut Vec<u16>) {
        let Some(&(above, below, down)) = self.rows.get(row) else {
            return;
        };
        let width = self.from.0;
        let (Some(top), Some(bottom)) = (
            plane.get(above * width..(above + 1) * width),
            plane.get(below * width..(below + 1) * width),
        ) else {
            return;
        };
        // at most 255 · 256: 16 bits, so eight to a vector
        let down = u16::try_from(down).unwrap_or(256);
        vertical.clear();
        vertical.extend(
            top.iter()
                .zip(bottom)
                .map(|(&upper, &lower)| u16::from(upper) * (256 - down) + u16::from(lower) * down),
        );
        if !self.long_runs {
            let Some(last) = width.checked_sub(1) else {
                return;
            };
            for (out, &(left, right, across)) in out.iter_mut().zip(&self.columns) {
                let (left, right) = (
                    u32::from(vertical[left.min(last)]),
                    u32::from(vertical[right.min(last)]),
                );
                *out = narrow((left * (256 - across) + right * across + (1 << 15)) >> 16);
            }
            return;
        }
        for (left, right, outputs) in &self.runs {
            let (Some(&left), Some(&right), Some(out), Some(across)) = (
                vertical.get(*left),
                vertical.get(*right),
                out.get_mut(outputs.clone()),
                self.across.get(outputs.clone()),
            ) else {
                continue;
            };
            let (left, right) = (u32::from(left), u32::from(right));
            // the two source values are the run's own: a straight line between them, which vectorizes
            for (out, &across) in out.iter_mut().zip(across) {
                *out = narrow((left * (256 - across) + right * across + (1 << 15)) >> 16);
            }
        }
    }
}

/// A fixed-point weight or value, below 2^24, as the `f32` that holds it exactly.
#[expect(clippy::cast_precision_loss, reason = "below 2^24, which f32 holds exactly")]
fn weight(value: u32) -> f32 {
    value as f32
}

/// A blend of 16-bit fixed point (a whole number at most 255 · 2^16) as a byte, rounded to the nearest (a tie to the
/// even one). Added to 2^39, where an `f32`'s step is 2^16, the value is rounded in the addition and its byte is the
/// low byte of its bits: plain vector operations, where a cast to an integer goes a pixel at a time.
#[expect(clippy::cast_possible_truncation, reason = "the low byte is the value")]
fn rounded_byte(value: f32) -> u8 {
    (value + 549_755_813_888.0).to_bits() as u8
}

/// A value known to be at most 255 as a byte.
#[expect(clippy::cast_possible_truncation, reason = "the callers' values are at most 255")]
fn narrow(value: u32) -> u8 {
    value as u8
}

/// For each of `to` output positions, the two source positions of `from` either side of its centre and the second
/// one's weight out of 256.
pub(super) fn taps(from: usize, to: usize) -> Vec<(usize, usize, u32)> {
    let last = from.saturating_sub(1);
    (0..to)
        .map(|index| {
            // the output pixel's centre in source pixels, times 256, less half a pixel
            let centre = ((2 * index + 1) * from * 256 / (2 * to.max(1))).saturating_sub(128);
            let first = (centre >> 8).min(last);
            let weight = if first == last {
                0
            } else {
                u32::try_from(centre & 255).unwrap_or(0)
            };
            (first, (first + 1).min(last), weight)
        })
        .collect()
}

/// How many pixels a side of the blur's cell takes in a frame `width` wide: about 80 cells across, even (a chroma
/// cell is half as many).
pub(super) fn blur_factor(width: usize) -> usize {
    ((width / 80).max(2) + 1) & !1
}

/// How the compositor makes the mask's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Edges {
    /// Refined against the frame ([`super::edge`]).
    #[default]
    Smooth,
    /// The model's mask only scaled up to the frame: no refinement, less CPU.
    Scaled,
}

/// The compositor of one camera thread: its scalings and scratch planes, kept between frames of one size.
#[derive(Default)]
pub(super) struct Compositor {
    pub(super) edges: Edges,
    /// The mask to the frame's luma size, and to its chroma size.
    mask_luma: Option<Resampler>,
    mask_chroma: Option<Resampler>,
    /// The blur's cells to the frame's luma size, and to its chroma size.
    blur_luma: Option<Resampler>,
    blur_chroma: Option<Resampler>,
    /// The mask made a soft edge, at the working size ([`super::edge`]).
    edge: EdgeRefiner,
    /// The mask at the frame's luma size, and at its chroma size.
    alpha: Vec<u8>,
    alpha_chroma: Vec<u8>,
    /// The blur's grids and rows.
    cells: CellBlur,
}

/// One plane of a frame: its bytes, width and height.
struct Plane<'a> {
    data: &'a mut [u8],
    width: usize,
    height: usize,
}

impl Compositor {
    /// Blurs `frame`'s background, `mask` saying where the person is.
    pub(super) fn blur(&mut self, frame: &mut VideoFrame, mask: &[u8]) {
        let (width, height) = (to_usize(frame.width), to_usize(frame.height));
        self.scale_mask(mask, frame);
        let factor = blur_factor(width);
        let cells = (width.div_ceil(factor), height.div_ceil(factor));
        let chroma_cells = ((width / 2).div_ceil(factor / 2), (height / 2).div_ceil(factor / 2));
        let mut to_luma = Resampler::kept(self.blur_luma.take(), cells, (width, height));
        let mut to_chroma = Resampler::kept(self.blur_chroma.take(), chroma_cells, (width / 2, height / 2));
        let [luma, u_plane, v_plane] = planes(frame);
        self.cells.blur_plane(luma, &self.alpha, factor, &mut to_luma);
        for chroma in [u_plane, v_plane] {
            self.cells
                .blur_plane(chroma, &self.alpha_chroma, factor / 2, &mut to_chroma);
        }
        self.blur_luma = Some(to_luma);
        self.blur_chroma = Some(to_chroma);
    }

    /// Puts `picture` (I420 at `frame`'s size) behind the person in `frame`, `mask` saying where the person is.
    pub(super) fn replace(&mut self, frame: &mut VideoFrame, mask: &[u8], picture: &VideoFrame) {
        let (width, height) = (to_usize(frame.width), to_usize(frame.height));
        if picture.data.len() < frame.data.len() || (picture.width, picture.height) != (frame.width, frame.height) {
            return;
        }
        self.scale_mask(mask, frame);
        let luma_size = width * height;
        let chroma_size = luma_size / 4;
        let [luma, u_plane, v_plane] = planes(frame);
        for (plane, alpha, from) in [
            (luma, &self.alpha, 0),
            (u_plane, &self.alpha_chroma, luma_size),
            (v_plane, &self.alpha_chroma, luma_size + chroma_size),
        ] {
            blend_plane(plane, alpha, &picture.data[from..]);
        }
    }

    /// The mask made a soft edge against `frame`'s luma ([`super::edge`]) unless [`Edges::Scaled`], and scaled to its
    /// luma and chroma sizes, into [`Compositor::alpha`] and its chroma twin.
    pub(super) fn scale_mask(&mut self, mask: &[u8], frame: &VideoFrame) {
        let (width, height) = (to_usize(frame.width), to_usize(frame.height));
        let (edge, work) = timings::time(Stage::Refine, || match self.edges {
            Edges::Smooth => {
                let luma = frame.data.get(..width * height).unwrap_or_default();
                self.edge.refine(mask, luma, width, height)
            }
            Edges::Scaled => (mask, (MODEL_WIDTH, MODEL_HEIGHT)),
        });
        let mut to_luma = Resampler::kept(self.mask_luma.take(), work, (width, height));
        let mut to_chroma = Resampler::kept(self.mask_chroma.take(), work, (width / 2, height / 2));
        to_luma.scale(edge, &mut self.alpha);
        to_chroma.scale(edge, &mut self.alpha_chroma);
        self.mask_luma = Some(to_luma);
        self.mask_chroma = Some(to_chroma);
    }

    /// Whether the edge refiner ran on any frame yet.
    #[cfg(test)]
    pub(super) fn refined(&self) -> bool {
        self.edge.ran()
    }
}

/// The frame's three planes (I420, each plane's stride its width).
fn planes(frame: &mut VideoFrame) -> [Plane<'_>; 3] {
    let (width, height) = (to_usize(frame.width), to_usize(frame.height));
    let luma_size = width * height;
    let (luma, chroma) = frame.data.split_at_mut(luma_size);
    let (u_plane, rest) = chroma.split_at_mut(luma_size / 4);
    let v_plane = &mut rest[..luma_size / 4];
    let chroma = |data| Plane {
        data,
        width: width / 2,
        height: height / 2,
    };
    [
        Plane {
            data: luma,
            width,
            height,
        },
        chroma(u_plane),
        chroma(v_plane),
    ]
}

/// Blends `plane` toward `background` (a plane of its size), by `alpha` (255 keeps the frame).
fn blend_plane(Plane { data, width, height }: Plane<'_>, alpha: &[u8], background: &[u8]) {
    for ((front, &back), &weight) in data.iter_mut().zip(background).zip(alpha).take(width * height) {
        *front = blend(*front, back, weight);
    }
}

/// `front` blended toward `back` by `weight` (255 keeps `front`), rounded to the nearest. In 16 bits, eight to a
/// vector: the sum is at most 255 · 255 + 127, and `(x + 1 + (x >> 8)) >> 8` is `x / 255` below 2^16 - 1.
pub(super) fn blend(front: u8, back: u8, weight: u8) -> u8 {
    let weight = u16::from(weight);
    let sum = u16::from(front) * weight + u16::from(back) * (255 - weight) + 127;
    narrow_word((sum + 1 + (sum >> 8)) >> 8)
}

/// A 16-bit value known to be at most 255 as a byte.
#[expect(clippy::cast_possible_truncation, reason = "the callers' values are at most 255")]
fn narrow_word(value: u16) -> u8 {
    value as u8
}

/// The blur's cell grids and rows, kept between frames so that a frame allocates nothing.
#[derive(Default)]
struct CellBlur {
    /// Per cell: its pixels weighted by how much they are background, and those weights, box-summed.
    sums: Vec<u64>,
    weights: Vec<u64>,
    /// A copy of the grid (or of one line of it, its ends repeated) that a box sum reads.
    copy: Vec<u64>,
    /// One row of cells: the sums and weights of each column over the cell's rows.
    column_sums: Vec<u32>,
    column_weights: Vec<u32>,
    /// The blurred cells as bytes, and scaled up to the plane.
    small: Vec<u8>,
    background: Vec<u8>,
}

impl CellBlur {
    /// Blurs the background of `plane` in cells of `step` pixels. `resampler` scales the cells up to the plane.
    fn blur_plane(&mut self, plane: Plane<'_>, alpha: &[u8], step: usize, resampler: &mut Resampler) {
        self.blur_cells(&plane, alpha, step, resampler.from);
        resampler.scale(&self.small, &mut self.background);
        blend_plane(plane, alpha, &self.background);
    }

    /// `plane`'s background in cells of `step` pixels (`cells` across and down), blurred, into [`CellBlur::small`]:
    /// each cell the mean of its pixels weighted by how much they are background (the person counts next to nothing,
    /// so that the person does not spread into it), then box-blurred [`BLUR_PASSES`] times each way.
    fn blur_cells(&mut self, plane: &Plane<'_>, alpha: &[u8], step: usize, cells: (usize, usize)) {
        let (across, down) = cells;
        self.gather(plane, alpha, step, cells);
        for values in [&mut self.sums, &mut self.weights] {
            for _ in 0..BLUR_PASSES {
                for line in values.chunks_exact_mut(across) {
                    window_line(line, &mut self.copy);
                }
            }
            for _ in 0..BLUR_PASSES {
                window_columns(values, &mut self.copy, across, down);
            }
        }
        // the box sums are the means times this; a mean weight below 1 counts as 1, as it did in the means
        let scale = u64::try_from((2 * BLUR_RADIUS + 1).pow(2 * u32::try_from(BLUR_PASSES).unwrap_or(0))).unwrap_or(1);
        self.small.clear();
        self.small
            .extend(self.sums.iter().zip(&self.weights).map(|(&sum, &weight)| {
                let weight = weight.max(scale);
                u8::try_from((2 * sum + weight) / (2 * weight)).unwrap_or(u8::MAX)
            }));
    }

    /// The sums and weights of each cell of `plane`, from every other pixel each way when a cell is 4 pixels or more
    /// (plenty for a blur this wide). The rows of a cell are summed per column first, which vectorizes.
    fn gather(&mut self, plane: &Plane<'_>, alpha: &[u8], step: usize, (across, down): (usize, usize)) {
        for values in [&mut self.sums, &mut self.weights] {
            values.clear();
            values.resize(across * down, 0);
        }
        let (width, sample) = (plane.width, if step >= 4 { 2 } else { 1 });
        if width == 0 {
            return;
        }
        let size = width * plane.height;
        let rows = plane.data[..size]
            .chunks(step * width)
            .zip(alpha[..size].chunks(step * width));
        for (cell_row, (lines, line_alphas)) in rows.enumerate().take(down) {
            self.column_sums.clear();
            self.column_sums.resize(width, 0);
            self.column_weights.clear();
            self.column_weights.resize(width, 0);
            // the sampled rows are the even rows of the plane, also where a cell starts on an odd one
            let first = cell_row * step % sample;
            let sampled = lines.chunks_exact(width).zip(line_alphas.chunks_exact(width));
            for (line, line_alpha) in sampled.skip(first).step_by(sample) {
                add_columns(&mut self.column_sums, &mut self.column_weights, line, line_alpha);
            }
            let cells = self.sums[cell_row * across..(cell_row + 1) * across]
                .iter_mut()
                .zip(&mut self.weights[cell_row * across..(cell_row + 1) * across]);
            let columns = self.column_sums.chunks(step).zip(self.column_weights.chunks(step));
            for ((sum, weight), (sums, weights)) in cells.zip(columns) {
                *sum = sums.iter().step_by(sample).map(|&value| u64::from(value)).sum();
                *weight = weights.iter().step_by(sample).map(|&value| u64::from(value)).sum();
            }
        }
    }
}

/// Adds each pixel of `line` weighted by how much it is background (`line_alpha`) to its column's sum, and that
/// weight to its column's weight. All four the same length, so that the loop has no bounds checks and vectorizes.
fn add_columns(sums: &mut [u32], weights: &mut [u32], line: &[u8], line_alpha: &[u8]) {
    let width = sums.len().min(weights.len()).min(line.len()).min(line_alpha.len());
    let (sums, weights, line, line_alpha) = (
        &mut sums[..width],
        &mut weights[..width],
        &line[..width],
        &line_alpha[..width],
    );
    for x in 0..width {
        let background = 256 - u16::from(line_alpha[x]);
        sums[x] += u32::from(u16::from(line[x]) * background);
        weights[x] += u32::from(background);
    }
}

/// Each value of `line` made the sum of the window of [`BLUR_RADIUS`] around it, the ends repeated; `padded` is
/// scratch.
fn window_line(line: &mut [u64], padded: &mut Vec<u64>) {
    let (Some(&first), Some(&last)) = (line.first(), line.last()) else {
        return;
    };
    padded.clear();
    padded.extend(std::iter::repeat_n(first, BLUR_RADIUS));
    padded.extend_from_slice(line);
    padded.extend(std::iter::repeat_n(last, BLUR_RADIUS));
    line.fill(0);
    for offset in 0..=2 * BLUR_RADIUS {
        for (out, &value) in line.iter_mut().zip(&padded[offset..]) {
            *out += value;
        }
    }
}

/// Each value of a grid `across` by `down` made the sum of the window of [`BLUR_RADIUS`] around it in its column,
/// the ends repeated; `copy` is scratch. A row at a time, so that the sums go along the rows.
fn window_columns(values: &mut [u64], copy: &mut Vec<u64>, across: usize, down: usize) {
    let Some(last) = down.checked_sub(1) else {
        return;
    };
    copy.clear();
    copy.extend_from_slice(values);
    for (row, line) in values.chunks_exact_mut(across).enumerate() {
        line.fill(0);
        for offset in 0..=2 * BLUR_RADIUS {
            let source = (row + offset).saturating_sub(BLUR_RADIUS).min(last) * across;
            for (out, &value) in line.iter_mut().zip(&copy[source..source + across]) {
                *out += value;
            }
        }
    }
}

/// `backdrop` as I420 at `width` by `height`: scaled to cover the frame and cropped to it, centred.
pub(super) fn backdrop_frame(backdrop: &Backdrop, width: u32, height: u32) -> Result<VideoFrame, String> {
    let picture = match backdrop {
        Backdrop::Stock(stock) => image::load_from_memory(stock.jpeg).map_err(|error| error.to_string())?,
        Backdrop::File(path) => read_picture(path)?,
    };
    let rgb = cover(&picture.to_rgb8(), width, height);
    let frame = VideoFrame {
        width,
        height,
        format: PixelFormat::Rgb,
        stride: width * 3,
        data: rgb.into_raw(),
    };
    to_i420(&frame, MaxSize { width, height }).ok_or_else(|| "the picture can't be converted".to_owned())
}

/// The picture file at `path`, decoded (refused when it is larger than [`MAX_PICTURE_FILE`]).
pub(super) fn read_picture(path: &Path) -> Result<image::DynamicImage, String> {
    let size = std::fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > MAX_PICTURE_FILE {
        return Err(format!(
            "the picture is {size} bytes, more than the {MAX_PICTURE_FILE} read"
        ));
    }
    ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|error| error.to_string())?
        .decode()
        .map_err(|error| error.to_string())
}

/// `picture` scaled to cover `width` by `height` (its shape kept) and cropped to it, centred: cropped to the frame's
/// shape first, so a picture of an odd shape (1920 by 1, say) never scales up into a huge one before the crop.
#[must_use]
fn cover(picture: &RgbImage, width: u32, height: u32) -> RgbImage {
    let (from_width, from_height) = (u64::from(picture.width().max(1)), u64::from(picture.height().max(1)));
    let (to_width, to_height) = (u64::from(width.max(1)), u64::from(height.max(1)));
    // wider than the frame: its sides are cropped; else its top and bottom
    let (crop_width, crop_height) = if from_width * to_height > from_height * to_width {
        (
            (from_height * to_width).div_ceil(to_height).min(from_width),
            from_height,
        )
    } else {
        (from_width, (from_width * to_height).div_ceil(to_width).min(from_height))
    };
    let (crop_width, crop_height) = (
        u32::try_from(crop_width).unwrap_or(1).max(1),
        u32::try_from(crop_height).unwrap_or(1).max(1),
    );
    let left = (picture.width().saturating_sub(crop_width)) / 2;
    let top = (picture.height().saturating_sub(crop_height)) / 2;
    let cropped = imageops::crop_imm(picture, left, top, crop_width, crop_height).to_image();
    imageops::resize(&cropped, width, height, FilterType::Triangle)
}
