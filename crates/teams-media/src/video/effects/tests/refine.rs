//! The edge refiner and the bilinear scaling against plain forms of the same sums (each window summed as it is, each
//! pixel from its four taps), which are the look they must keep, a compositor kept across a size change, and a timer
//! of the refiner and the compositor's mask on a 720p frame.

use std::time::Duration;

use super::super::compose::{self, Compositor, Resampler};
use super::super::edge::{
    self, EdgeRefiner, FEATHER_PASSES, FEATHER_RADIUS, GUIDE_EPSILON, GUIDE_RADIUS, SETTLE, work_size,
};
use super::super::segment::{MODEL_HEIGHT, MODEL_WIDTH};
use super::super::{Backdrop, STOCK, to_usize};
use super::{median, ramp};
use crate::devices::VideoFrame;
use crate::test_signal::Noise;

/// `edge::box_mean` in its plain form: the window mean per pixel, the edges clipped.
fn plain_box_mean(plane: &mut [f32], size: (usize, usize), radius: usize) {
    let (width, height) = size;
    if width == 0 || height == 0 || plane.len() < width * height {
        return;
    }
    let plane = &mut plane[..width * height];
    for row in plane.chunks_exact_mut(width) {
        let source = row.to_vec();
        for (index, value) in row.iter_mut().enumerate() {
            let window = &source[index.saturating_sub(radius)..(index + radius + 1).min(width)];
            *value = window.iter().sum::<f32>() / count(window.len());
        }
    }
    let source = plane.to_vec();
    for row in 0..height {
        let rows = row.saturating_sub(radius)..(row + radius + 1).min(height);
        for column in 0..width {
            let sum: f32 = rows.clone().map(|at| source[at * width + column]).sum();
            plane[row * width + column] = sum / count(rows.len());
        }
    }
}

#[expect(clippy::cast_precision_loss, reason = "a window size")]
fn count(value: usize) -> f32 {
    value as f32
}

/// `EdgeRefiner::refine` in its old plain form: on `plain_box_mean`, the scalings rounded half up and the output
/// rounded half away from zero.
fn plain_refine(mask: &[u8], luma: &[u8], width: usize, height: usize) -> Vec<u8> {
    let work = work_size(width, height);
    let bytes = |plane: Vec<(u8, bool)>| -> Vec<u8> { plane.into_iter().map(|(byte, _)| byte).collect() };
    let small_mask = bytes(plain_scale(mask, (MODEL_WIDTH, MODEL_HEIGHT), work));
    let small_luma = bytes(plain_scale(luma, (width, height), work));
    let unit = |values: &[u8]| -> Vec<f32> { values.iter().map(|&value| f32::from(value) / 255.0).collect() };
    let guide = unit(&small_luma);
    let mut mask = unit(&small_mask);
    let mut guide_mask: Vec<f32> = guide.iter().zip(&mask).map(|(i, p)| i * p).collect();
    let mut guide_squared: Vec<f32> = guide.iter().map(|i| i * i).collect();
    let mut guide_mean = guide.clone();
    for plane in [&mut guide_mean, &mut mask, &mut guide_mask, &mut guide_squared] {
        plain_box_mean(plane, work, GUIDE_RADIUS);
    }
    for (((a, b), &mean_i), &mean_ii) in guide_mask
        .iter_mut()
        .zip(mask.iter_mut())
        .zip(&guide_mean)
        .zip(&guide_squared)
    {
        let variance = (mean_ii - mean_i * mean_i).max(0.0);
        let slope = (*a - mean_i * *b) / (variance + GUIDE_EPSILON);
        *a = slope;
        *b -= slope * mean_i;
    }
    plain_box_mean(&mut guide_mask, work, GUIDE_RADIUS);
    plain_box_mean(&mut mask, work, GUIDE_RADIUS);
    for ((out, &a), &i) in mask.iter_mut().zip(&guide_mask).zip(&guide) {
        *out = edge::smoothstep(SETTLE.0, SETTLE.1, (a * i + *out).clamp(0.0, 1.0));
    }
    for _ in 0..FEATHER_PASSES {
        plain_box_mean(&mut mask, work, FEATHER_RADIUS);
    }
    mask.iter().map(|&value| old_unit_to_u8(value)).collect()
}

/// A value in `[0, 1]` as 0..=255, rounded half away from zero (the refiner's old rounding).
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to [0, 255] first"
)]
fn old_unit_to_u8(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Bytes of noise, 0..=255.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "noise in [0, 255]"
)]
pub(super) fn noise_bytes(noise: &mut Noise, count: usize) -> Vec<u8> {
    (0..count)
        .map(|_| ((noise.next_sample() + 1.0) * 127.5) as u8)
        .collect()
}

/// A frame's luma with a person's shape (bright, a round head on a body) on a textured room, grain on both.
fn person_luma(noise: &mut Noise, width: usize, height: usize) -> Vec<u8> {
    person_luma_at(noise, width, height, width / 2)
}

/// [`person_luma`] with the person's middle at column `middle`.
pub(super) fn person_luma_at(noise: &mut Noise, width: usize, height: usize, middle: usize) -> Vec<u8> {
    let grain = noise_bytes(noise, width * height);
    (0..width * height)
        .map(|index| {
            let (x, y) = (index % width, index / width);
            let (dx, dy) = (x.abs_diff(middle), y.abs_diff(height / 3));
            let head = dx * dx + dy * dy < (height / 6) * (height / 6);
            let body = y > height / 2 && dx < width / 5;
            let base = if head || body {
                170
            } else {
                40 + (x / 9 + y / 13) % 3 * 30
            };
            u8::try_from(base + usize::from(grain[index]) / 8).unwrap_or(255)
        })
        .collect()
}

/// A model's mask, its person a little off the frame's and stepped (the model's coarse pixels), with some unsure
/// values.
fn person_mask(noise: &mut Noise) -> Vec<u8> {
    person_mask_at(noise, MODEL_WIDTH / 2 + 3)
}

/// [`person_mask`] with the person's middle at model column `middle`.
pub(super) fn person_mask_at(noise: &mut Noise, middle: usize) -> Vec<u8> {
    let unsure = noise_bytes(noise, MODEL_WIDTH * MODEL_HEIGHT);
    (0..MODEL_WIDTH * MODEL_HEIGHT)
        .map(|index| {
            let (x, y) = (index % MODEL_WIDTH, index / MODEL_WIDTH);
            let (dx, dy) = (x.abs_diff(middle), y.abs_diff(MODEL_HEIGHT / 3));
            let head = dx * dx + dy * dy < (MODEL_HEIGHT / 6) * (MODEL_HEIGHT / 6);
            let body = y > MODEL_HEIGHT / 2 + 2 && dx < MODEL_WIDTH / 5;
            match (head || body, unsure[index] > 230) {
                (true, false) => 255,
                (false, false) => 0,
                (_, true) => unsure[index] / 2,
            }
        })
        .collect()
}

#[test]
fn the_window_mean_matches_its_plain_form_at_every_shape() {
    let mut noise = Noise::new(7);
    let mut scratch = Vec::new();
    for (width, height) in [(1, 1), (2, 3), (5, 9), (9, 5), (10, 10), (17, 4), (64, 36), (513, 31)] {
        for radius in [0, 1, 2, 4, 7, 12] {
            let plane: Vec<f32> = (0..width * height).map(|_| noise.next_sample()).collect();
            let (mut fast, mut plain) = (plane.clone(), plane);
            edge::box_mean(&mut fast, (width, height), radius, &mut scratch);
            plain_box_mean(&mut plain, (width, height), radius);
            let worst = fast.iter().zip(&plain).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-5, "{width}x{height} radius {radius}: off by {worst}");
        }
    }
}

#[test]
fn the_refined_edge_matches_its_plain_form_on_synthetic_frames() {
    let mut noise = Noise::new(11);
    let mut refiner = EdgeRefiner::default();
    for (width, height) in [(1280, 720), (640, 480), (320, 180), (360, 640), (64, 36)] {
        let luma = person_luma(&mut noise, width, height);
        let mask = person_mask(&mut noise);
        let (fast, _) = refiner.refine(&mask, &luma, width, height);
        let plain = plain_refine(&mask, &luma, width, height);
        assert_eq!(fast.len(), plain.len());
        let worst = fast.iter().zip(&plain).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 1, "{width}x{height}: off by {worst} of 255");
        let edge = plain.iter().filter(|&&value| value > 0 && value < 255).count();
        assert!(
            edge > plain.len() / 50,
            "{width}x{height}: an edge to compare ({edge} pixels)"
        );
    }
}

/// `plane` (`from`) scaled to `to` in its plain form: each output pixel from its four taps, in integers, rounded half
/// up; and per pixel whether it was a tie (half way between two bytes).
fn plain_scale(plane: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<(u8, bool)> {
    let (columns, rows) = (compose::taps(from.0, to.0), compose::taps(from.1, to.1));
    let at = |x: usize, y: usize| u32::from(plane[y * from.0 + x]);
    let mut out = Vec::new();
    for &(above, below, down) in &rows {
        for &(left, right, across) in &columns {
            let top = at(left, above) * (256 - across) + at(right, above) * across;
            let bottom = at(left, below) * (256 - across) + at(right, below) * across;
            let blend = top * (256 - down) + bottom * down;
            out.push((
                u8::try_from((blend + (1 << 15)) >> 16).unwrap_or(u8::MAX),
                blend % (1 << 16) == 1 << 15,
            ));
        }
    }
    out
}

#[test]
fn the_scaling_matches_its_plain_form_up_and_down() {
    let mut noise = Noise::new(5);
    let shapes = [
        ((512, 288), (1280, 720)),
        ((512, 288), (640, 360)),
        ((256, 144), (512, 288)),
        ((1280, 720), (512, 288)),
        ((80, 45), (1280, 720)),
        ((7, 3), (5, 9)),
        ((1, 1), (4, 2)),
    ];
    for (from, to) in shapes {
        let plane = noise_bytes(&mut noise, from.0 * from.1);
        let mut out = Vec::new();
        let mut resampler = Resampler::kept(None, from, to);
        resampler.scale(&plane, &mut out);
        let plain = plain_scale(&plane, from, to);
        assert_eq!(out.len(), plain.len());
        // a row at a time (the blur's way): the integer blend, exactly
        let (mut line, mut vertical) = (vec![0; to.0], Vec::new());
        for (row, plain) in plain.chunks_exact(to.0).enumerate() {
            resampler.row(&plane, row, &mut line, &mut vertical);
            assert!(
                line.iter().zip(plain).all(|(&fast, &(plain, _))| fast == plain),
                "{from:?} to {to:?}"
            );
        }
        let mut ties = 0;
        for (&fast, &(plain, tie)) in out.iter().zip(&plain) {
            // a wider output rounds a tie to the even byte, not up; all else is the integer blend's byte
            let tie_down = tie && to.0 > from.0 && plain % 2 == 1;
            ties += usize::from(tie_down);
            assert_eq!(fast, if tie_down { plain - 1 } else { plain }, "{from:?} to {to:?}");
        }
        assert!(ties * 10 < out.len(), "{from:?} to {to:?}: {ties} ties down");
    }
    // a plane shorter than its size, or of no width, leaves the rows it lacks as they were
    let mut out = Vec::new();
    Resampler::kept(None, (4, 4), (8, 8)).scale(&[9; 8], &mut out);
    assert_eq!((out.len(), out[0], out[63]), (64, 9, 0));
    let mut empty = Resampler::kept(None, (0, 2), (4, 2));
    empty.scale(&[], &mut out);
    assert_eq!(out.len(), 8);
    let mut line = [7; 4];
    empty.row(&[], 0, &mut line, &mut Vec::new());
    assert_eq!(line, [7; 4]);
}

/// A camera frame `width` by `height` with the synthetic person in its luma and grain in its chroma.
pub(super) fn person_frame(noise: &mut Noise, width: u32, height: u32) -> VideoFrame {
    let (columns, rows) = (to_usize(width), to_usize(height));
    let mut frame = ramp(width, height);
    let (luma, chroma) = frame.data.split_at_mut(columns * rows);
    luma.copy_from_slice(&person_luma(noise, columns, rows));
    chroma.copy_from_slice(&noise_bytes(noise, chroma.len()));
    frame
}

/// The blur of `frame` by the first compositor and its picture by the second, as a camera runs only one effect;
/// `None` if the picture is not there.
fn composited(effects: &mut [Compositor; 2], frame: &VideoFrame, mask: &[u8]) -> Option<[VideoFrame; 2]> {
    let [blurring, replacing] = effects;
    let (mut blurred, mut replaced) = (frame.clone(), frame.clone());
    blurring.blur(&mut blurred, mask);
    let picture = compose::backdrop_frame(&Backdrop::Stock(&STOCK[0]), frame.width, frame.height).ok()?;
    replacing.replace(&mut replaced, mask, &picture);
    Some([blurred, replaced])
}

#[test]
fn a_camera_that_changes_its_size_mid_blur_gets_the_edge_of_its_new_size() {
    let mut noise = Noise::new(11);
    let mask = person_mask(&mut noise);
    let mut kept = <[Compositor; 2]>::default();
    for (width, height) in [
        (1280, 720),
        (640, 360),
        (360, 640),
        (1280, 720),
        (320, 180),
        (1280, 720),
    ] {
        let frame = person_frame(&mut noise, width, height);
        let first = composited(&mut kept, &frame, &mask);
        assert!(first.is_some(), "{width}x{height}: the picture");
        // a still camera: the next frame comes out the same, with no flicker
        assert_eq!(composited(&mut kept, &frame, &mask), first, "{width}x{height} again");
        // no mask, scaling or buffer of the size before is left
        assert_eq!(
            composited(&mut Default::default(), &frame, &mask),
            first,
            "{width}x{height} after a change"
        );
    }
}

/// What the edge costs on a 720p frame, in a release build (`cargo test --release -p teams-media refine --
/// --ignored --nocapture`): the refiner alone, and the compositor's mask (the refiner and the scaling to the frame).
#[test]
#[ignore = "a timing: run in a release build"]
fn the_edge_of_a_720p_frame_costs_little() {
    let (width, height) = (1280, 720);
    let mut noise = Noise::new(3);
    let luma = person_luma(&mut noise, width, height);
    let mask = person_mask(&mut noise);
    let mut refiner = EdgeRefiner::default();
    let refine = median(|| {
        refiner.refine(&mask, &luma, width, height);
    });
    println!("refine at 720p: median {refine:?}");
    let mut frame = ramp(1280, 720);
    frame.data[..width * height].copy_from_slice(&luma);
    let mut compositor = Compositor::default();
    let scale_mask = median(|| compositor.scale_mask(&mask, &frame));
    println!("Compositor::scale_mask at 720p: median {scale_mask:?}");
    assert!(refine < Duration::from_millis(33), "refine takes {refine:?}");
}
