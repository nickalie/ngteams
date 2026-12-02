//! Whether the edge may be refined less often than each frame: what the refine costs in a 720p blur, how often the
//! model gives a new mask, and how far an edge reused between frames lags a person who moves.

use std::time::{Duration, Instant};

use super::super::compose::Compositor;
use super::super::edge::EdgeRefiner;
use super::super::segment::MODEL_WIDTH;
use super::super::{Background, Effects, to_usize};
use super::refine::{noise_bytes, person_luma_at, person_mask_at};
use super::{median, ramp};
use crate::devices::VideoFrame;
use crate::test_signal::Noise;

/// A camera frame `width` by `height` with the synthetic person's middle at column `middle`, new grain each time.
fn moving_frame(noise: &mut Noise, (width, height): (u32, u32), middle: usize) -> VideoFrame {
    let (columns, rows) = (to_usize(width), to_usize(height));
    let mut frame = ramp(width, height);
    let (luma, chroma) = frame.data.split_at_mut(columns * rows);
    luma.copy_from_slice(&person_luma_at(noise, columns, rows, middle));
    chroma.copy_from_slice(&noise_bytes(noise, chroma.len()));
    frame
}

/// A count or a sum of bytes as a float, for a mean.
#[expect(
    clippy::cast_precision_loss,
    reason = "counts and sums of a frame's bytes, far below 2^52"
)]
fn to_f64(value: impl Into<u64>) -> f64 {
    value.into() as f64
}

/// A pixel count as a float.
fn pixels(value: usize) -> f64 {
    to_f64(u64::try_from(value).unwrap_or(u64::MAX))
}

/// The model column of frame column `middle` in a frame `width` wide.
fn model_column(middle: usize, width: usize) -> usize {
    middle * MODEL_WIDTH / width
}

/// What the edge refine costs in a 720p blur on the camera thread, and how often the model gives a new mask at 30
/// frames a second, in a release build (`cargo test --release -p teams-media reuse -- --ignored --nocapture`).
#[test]
#[ignore = "a timing: run in a release build"]
fn the_refine_share_of_a_720p_blur() {
    const SIZE: (u32, u32) = (1280, 720);
    let (width, height) = (to_usize(SIZE.0), to_usize(SIZE.1));
    let mut noise = Noise::new(5);
    let mut frame = moving_frame(&mut noise, SIZE, width / 2);
    let masks = [
        person_mask_at(&mut noise, model_column(width / 2, width)),
        person_mask_at(&mut noise, model_column(width / 2, width) + 1),
    ];
    let luma = frame.data[..width * height].to_vec();
    let mut refiner = EdgeRefiner::default();
    let refine = median(|| {
        refiner.refine(&masks[0], &luma, width, height);
    });
    let mut compositor = Compositor::default();
    let mut turn = 0;
    let blur_new = median(|| {
        turn += 1;
        compositor.blur(&mut frame, &masks[turn % 2]);
    });
    let blur_same = median(|| compositor.blur(&mut frame, &masks[0]));
    println!("refine at 720p: median {refine:?}");
    println!("Compositor::blur at 720p, a new mask each frame: median {blur_new:?}");
    println!("Compositor::blur at 720p, the same mask: median {blur_same:?}");

    let frames: Vec<VideoFrame> = (0..30)
        .map(|index| moving_frame(&mut noise, SIZE, width / 2 - 120 + 8 * index.min(30 - index)))
        .collect();
    let mut effects = Effects::new();
    effects.segmenter.settle(&frames[0], Duration::from_secs(10));
    let first = effects.segmenter.taken();
    let mut costs = Vec::new();
    let start = Instant::now();
    for (index, source) in frames.iter().cycle().take(150).enumerate() {
        let due = start + Duration::from_millis(100) * u32::try_from(index).unwrap_or(0) / 3;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let mut frame = source.clone();
        let begun = Instant::now();
        effects.apply(&mut frame, &Background::Blur);
        costs.push(begun.elapsed());
    }
    let seconds = start.elapsed().as_secs_f64();
    costs.sort();
    let masks = effects.segmenter.taken() - first;
    println!(
        "Effects::apply with blur at 30 fps: median {:?}, {masks} new masks in {seconds:.1} s ({:.1} a second)",
        costs[costs.len() / 2],
        to_f64(masks) / seconds
    );
    assert!(refine < blur_new, "the refine is a part of the blur");
}

/// Where the refined edge (`alpha`, `work` size, for a frame `width` wide) crosses half way on the right of the
/// body, frame px.
fn right_edge(alpha: &[u8], work: (usize, usize), width: usize) -> f64 {
    let row = &alpha[work.0 * work.1 * 3 / 4..][..work.0];
    let at = (1..work.0)
        .rev()
        .find(|&x| row[x - 1] >= 128 && row[x] < 128)
        .unwrap_or(0);
    let (inside, outside) = (f64::from(row[at - 1]), f64::from(row[at]));
    let x = pixels(at - 1) + (inside - 128.0) / (inside - outside);
    (x + 0.5) * pixels(width) / pixels(work.0) - 0.5
}

/// How far the edge is from the person's when it is refined only every Nth frame and reused between, on a person
/// who moves at a steady speed (the model's mask a frame late, as it is in the app); and the mean difference of the
/// edge from one refined each frame (`cargo test --release -p teams-media reuse -- --ignored --nocapture`).
#[test]
#[ignore = "a measure: run in a release build"]
fn an_edge_reused_between_frames_lags_a_moving_person() {
    let (width, height) = (1280, 720);
    for speed in [4, 8, 16] {
        let mut noise = Noise::new(9);
        let middles: Vec<usize> = (0..40).map(|frame| 200 + speed * frame).collect();
        let frames: Vec<(Vec<u8>, Vec<u8>)> = middles
            .iter()
            .enumerate()
            .map(|(frame, &middle)| {
                let luma = person_luma_at(&mut noise, width, height, middle);
                let late = middles[frame.saturating_sub(1)];
                (luma, person_mask_at(&mut noise, model_column(late, width)))
            })
            .collect();
        let mut every_frame: Vec<Vec<u8>> = Vec::new();
        for every in 1..=4 {
            let mut refiner = EdgeRefiner::default();
            let (mut kept, mut work) = (Vec::new(), (0, 0));
            let (mut errors, mut differences) = (Vec::new(), Vec::new());
            for (frame, (luma, mask)) in frames.iter().enumerate() {
                if frame % every == 0 {
                    let (alpha, size) = refiner.refine(mask, luma, width, height);
                    (kept, work) = (alpha.to_vec(), size);
                }
                let truth = pixels(middles[frame] + width / 5) - 0.5;
                errors.push((right_edge(&kept, work, width) - truth).abs());
                if every == 1 {
                    every_frame.push(kept.clone());
                } else {
                    let sum: u64 = kept
                        .iter()
                        .zip(&every_frame[frame])
                        .map(|(a, b)| u64::from(a.abs_diff(*b)))
                        .sum();
                    differences.push(to_f64(sum) / pixels(kept.len()));
                }
            }
            let mean = errors.iter().sum::<f64>() / pixels(errors.len());
            let worst = errors.iter().copied().fold(0.0, f64::max);
            let difference = differences.iter().fold(0.0, |sum, value| sum + value) / pixels(differences.len().max(1));
            println!(
                "{speed} px a frame, refined every {every}: edge off by {mean:.1} px (worst {worst:.1}), \
                 mean alpha difference {difference:.2} of 255"
            );
        }
    }
}
