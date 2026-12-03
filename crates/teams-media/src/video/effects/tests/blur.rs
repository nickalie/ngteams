//! The blurred background against its plain form (the cell sums and the box blurs in `f64`, as the blur was first
//! made), which is the look it must keep, and a timer of the compose stage on a 720p frame.

use std::time::{Duration, Instant};

use super::super::compose::{self, Compositor, Edges, Resampler};
use super::super::edge::EdgeRefiner;
use super::super::segment::{MODEL_HEIGHT, MODEL_WIDTH};
use super::super::{Background, Effects, to_usize};
use super::refine::{noise_bytes, person_luma_at, person_mask_at};
use super::{left_half_person, ramp};
use crate::devices::VideoFrame;
use crate::test_signal::Noise;

/// The plain blur's radius in cells and its passes.
const RADIUS: usize = 2;
const PASSES: usize = 3;

/// `mask` scaled bilinearly from the model's size to `size`.
fn scaled(mask: &[u8], size: (usize, usize)) -> Vec<u8> {
    let mut out = Vec::new();
    Resampler::kept(None, (MODEL_WIDTH, MODEL_HEIGHT), size).scale(mask, &mut out);
    out
}

/// The background of `plane` (`width` by `height`) in cells of `step` pixels, each weighted by how much its pixels
/// are background, box-blurred in `f64`.
fn plain_cells(plane: &[u8], width: usize, alpha: &[u8], step: usize, cells: (usize, usize)) -> Vec<u8> {
    let (across, down) = cells;
    let mut sums = vec![0.0_f64; across * down];
    let mut weights = vec![0.0_f64; across * down];
    let sample = if step >= 4 { 2 } else { 1 };
    for (index, (&value, &person)) in plane.iter().zip(alpha).enumerate() {
        let (x, y) = (index % width, index / width);
        if !y.is_multiple_of(sample) || !(x % step).is_multiple_of(sample) {
            continue;
        }
        let at = (y / step).min(down - 1) * across + (x / step).min(across - 1);
        let background = 256.0 - f64::from(person);
        sums[at] += f64::from(value) * background;
        weights[at] += background;
    }
    for _ in 0..PASSES {
        for values in [&mut sums, &mut weights] {
            plain_box(values, across, down);
        }
    }
    sums.iter()
        .zip(&weights)
        .map(|(&sum, &weight)| byte(sum / weight.max(1.0)))
        .collect()
}

/// A value in `[0, 255]` as a byte, rounded.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to [0, 255] first"
)]
fn byte(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// One box blur of `RADIUS` along the rows, then the columns, of a grid `across` by `down`, each window summed as it
/// is; the edges repeat.
fn plain_box(values: &mut [f64], across: usize, down: usize) {
    let window = f64::from(u32::try_from(2 * RADIUS + 1).unwrap_or(1));
    let mean = |at: &dyn Fn(usize) -> f64, index: usize, count: usize| {
        (0..=2 * RADIUS)
            .map(|offset| at((index + offset).saturating_sub(RADIUS).min(count - 1)))
            .sum::<f64>()
            / window
    };
    let rows = values.to_vec();
    for (index, value) in values.iter_mut().enumerate() {
        let (x, y) = (index % across, index / across);
        *value = mean(&|column| rows[y * across + column], x, across);
    }
    let columns = values.to_vec();
    for (index, value) in values.iter_mut().enumerate() {
        let (x, y) = (index % across, index / across);
        *value = mean(&|row| columns[row * across + x], y, down);
    }
}

/// `frame` blurred in the plain form behind the person of `mask` (the model's mask only scaled to the frame).
fn plain_blur(frame: &VideoFrame, mask: &[u8]) -> VideoFrame {
    let (width, height) = (to_usize(frame.width), to_usize(frame.height));
    let factor = compose::blur_factor(width);
    let luma = width * height;
    let mut out = frame.clone();
    let planes = [
        (0, (width, height), factor),
        (luma, (width / 2, height / 2), factor / 2),
        (luma + luma / 4, (width / 2, height / 2), factor / 2),
    ];
    for (start, size, step) in planes {
        let alpha = scaled(mask, size);
        let plane = &frame.data[start..start + size.0 * size.1];
        let cells = (size.0.div_ceil(step), size.1.div_ceil(step));
        let small = plain_cells(plane, size.0, &alpha, step, cells);
        let resampler = Resampler::kept(None, cells, size);
        let (mut behind, mut vertical) = (vec![0; size.0], Vec::new());
        for (row, line) in out.data[start..start + size.0 * size.1]
            .chunks_exact_mut(size.0)
            .enumerate()
        {
            resampler.row(&small, row, &mut behind, &mut vertical);
            for ((front, &back), &weight) in line.iter_mut().zip(&behind).zip(&alpha[row * size.0..]) {
                let weight = u32::from(weight);
                let mixed = (u32::from(*front) * weight + u32::from(back) * (255 - weight) + 127) / 255;
                *front = u8::try_from(mixed).unwrap_or(u8::MAX);
            }
        }
    }
    out
}

/// The fastest and the median of 300 runs of `run`, after 10 to warm up: the fastest says the most on a busy host.
fn timed(mut run: impl FnMut()) -> (Duration, Duration) {
    for _ in 0..10 {
        run();
    }
    let mut costs: Vec<Duration> = (0..300)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed()
        })
        .collect();
    costs.sort();
    (costs[0], costs[150])
}

/// A camera frame `width` by `height`: the synthetic person in its luma, grain in its chroma.
fn person_frame(noise: &mut Noise, (width, height): (u32, u32)) -> VideoFrame {
    let (columns, rows) = (to_usize(width), to_usize(height));
    let mut frame = ramp(width, height);
    let (luma, chroma) = frame.data.split_at_mut(columns * rows);
    luma.copy_from_slice(&person_luma_at(noise, columns, rows, columns / 2));
    chroma.copy_from_slice(&noise_bytes(noise, chroma.len()));
    frame
}

#[test]
fn the_blend_is_the_division_by_255_for_every_byte_and_weight() {
    for weight in 0..=255_u8 {
        for front in 0..=255_u8 {
            for back in 0..=255_u8 {
                let (w, f, b) = (u32::from(weight), u32::from(front), u32::from(back));
                let plain = (f * w + b * (255 - w) + 127) / 255;
                assert_eq!(
                    u32::from(compose::blend(front, back, weight)),
                    plain,
                    "{front} {back} {weight}"
                );
            }
        }
    }
}

#[test]
fn the_blur_matches_its_plain_form() {
    let mut noise = Noise::new(13);
    let mut compositor = Compositor::default();
    compositor.edges = Edges::Scaled;
    let sizes = [
        (1280, 720),
        (640, 480),
        (320, 180),
        (360, 640),
        (64, 36),
        (1920, 1080),
        (162, 90),
    ];
    for size in sizes {
        let frame = person_frame(&mut noise, size);
        for mask in [
            person_mask_at(&mut noise, MODEL_WIDTH / 2),
            left_half_person(),
            vec![0; MODEL_WIDTH * MODEL_HEIGHT],
        ] {
            let mut fast = frame.clone();
            compositor.blur(&mut fast, &mask);
            let plain = plain_blur(&frame, &mask);
            let total: u64 = fast
                .data
                .iter()
                .zip(&plain.data)
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            let worst = fast.data.iter().zip(&plain.data).map(|(a, b)| a.abs_diff(*b)).max();
            let count = u64::try_from(fast.data.len()).unwrap_or(u64::MAX);
            assert!(total <= count, "{size:?}: off by {total} over {count} bytes");
            assert!(worst <= Some(2), "{size:?}: off by {worst:?} at worst");
        }
    }
}

/// What the compose stage costs on a 720p frame with a new mask each frame, in a release build (`cargo test
/// --release -p teams-media compose_stage -- --ignored --nocapture`): the compositor's blur with "Smoother edges" off
/// and on, the refine alone (the blur with the edges on less the refine is the compose stage), and the whole effect.
#[test]
#[ignore = "a timing: run in a release build"]
fn the_compose_stage_of_a_720p_blur() {
    const SIZE: (u32, u32) = (1280, 720);
    let (width, height) = (to_usize(SIZE.0), to_usize(SIZE.1));
    let mut noise = Noise::new(5);
    let source = person_frame(&mut noise, SIZE);
    let middle = MODEL_WIDTH / 2;
    let masks = [
        person_mask_at(&mut noise, middle),
        person_mask_at(&mut noise, middle + 1),
    ];
    let luma = source.data[..width * height].to_vec();
    let mut refiner = EdgeRefiner::default();
    let mut turn = 0;
    let refine = timed(|| {
        turn += 1;
        refiner.refine(&masks[turn % 2], &luma, width, height);
    });
    println!("refine at 720p: fastest, median {refine:?}");
    for edges in [Edges::Scaled, Edges::Smooth] {
        let mut compositor = Compositor::default();
        compositor.edges = edges;
        let blur = timed(|| {
            turn += 1;
            let mut frame = source.clone();
            compositor.blur(&mut frame, &masks[turn % 2]);
        });
        println!("Compositor::blur at 720p, edges {edges:?}: fastest, median {blur:?}");
        let mut effects = Effects::new();
        effects.compositor.edges = edges;
        effects.segmenter.settle(&source, Duration::from_secs(10));
        let apply = timed(|| {
            let mut frame = source.clone();
            effects.apply(&mut frame, &Background::Blur);
        });
        println!("Effects::apply with blur at 720p, edges {edges:?}: fastest, median {apply:?}");
    }
}
