//! The model input against its plain form, the smoothed 8-bit mask against its plain form, a forgotten segmenter, a
//! camera that changes its size, and a timer of the segment hand-off on the camera thread (`Segmenter::mask`) at 720p.

use std::time::{Duration, Instant};

use super::super::gpu;
use super::super::segment::{self, MODEL_HEIGHT, MODEL_PIXELS, MODEL_WIDTH, Segmenter, Smoothed};
use super::super::to_usize;
use super::blur::timed;
use super::ramp;
use super::refine::{noise_bytes, person_luma_at};
use crate::devices::VideoFrame;
use crate::test_signal::Noise;
use crate::video::convert::to_rgb;

/// Waits for the GPU's setup: the process must not exit while it runs on its own thread.
fn settle_gpu() {
    let _ = gpu::ready();
    while gpu::preparing() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A 720p frame with the synthetic person's middle at column `middle`.
fn frame_at(noise: &mut Noise, middle: usize) -> VideoFrame {
    sized_frame_at(noise, (1280, 720), middle)
}

/// A frame of `size` with the synthetic person's middle at column `middle`.
fn sized_frame_at(noise: &mut Noise, (width, height): (u32, u32), middle: usize) -> VideoFrame {
    let mut frame = ramp(width, height);
    let (width, height) = (to_usize(width), to_usize(height));
    let (luma, chroma) = frame.data.split_at_mut(width * height);
    luma.copy_from_slice(&person_luma_at(noise, width, height, middle));
    chroma.copy_from_slice(&noise_bytes(noise, chroma.len()));
    frame
}

/// What the segment hand-off costs the camera thread per 720p frame at 30 frames a second with the real model, what
/// the smoothed mask costs the model thread, and how many new masks the camera thread gets a second, in a release
/// build (`cargo test --release -p teams-media segment_hand_off -- --ignored --nocapture`).
#[test]
#[ignore = "a timing: run in a release build"]
fn the_segment_hand_off_of_a_720p_frame() {
    settle_gpu();
    let mut noise = Noise::new(7);
    let frames: Vec<VideoFrame> = (0..30).map(|index| frame_at(&mut noise, 520 + 8 * index)).collect();
    let mut turn = 0;
    let input = timed(|| {
        turn += 1;
        segment::model_input(&frames[turn % frames.len()]);
    });
    println!("model_input at 720p: fastest, median {input:?}");
    let mut noise = Noise::new(23);
    let confidence: Vec<f32> = (0..MODEL_PIXELS)
        .map(|_| f32::midpoint(noise.next_sample(), 1.0))
        .collect();
    let (mut smoothed, mut mask) = (Smoothed::default(), Vec::new());
    let smoothing = timed(|| smoothed.take(confidence.clone(), &mut mask));
    let copy = timed(|| drop(std::hint::black_box(confidence.clone())));
    println!("the smoothed 8-bit mask (model thread): fastest, median {smoothing:?}, of it the test's copy {copy:?}");
    let mut segmenter = Segmenter::default();
    segmenter.settle(&frames[0], Duration::from_secs(10));
    let first = segmenter.taken();
    let mut costs = Vec::new();
    let start = Instant::now();
    for (index, frame) in frames.iter().cycle().take(300).enumerate() {
        let due = start + Duration::from_millis(100) * u32::try_from(index).unwrap_or(0) / 3;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let begun = Instant::now();
        let _ = segmenter.mask(frame);
        costs.push(begun.elapsed());
    }
    let seconds = start.elapsed().as_secs_f64();
    costs.sort();
    let masks = f64::from(u32::try_from(segmenter.taken() - first).unwrap_or(0)) / seconds;
    let mean = costs.iter().sum::<Duration>() / u32::try_from(costs.len()).unwrap_or(1);
    println!(
        "Segmenter::mask at 720p, 30 fps: fastest {:?}, median {:?}, mean {mean:?}, {masks:.1} new masks a second",
        costs[0],
        costs[costs.len() / 2]
    );
    assert!(masks > 0.0, "no new masks");
}

/// The model's input as it was first made: each pixel's mean of the luma under it, one at a time.
fn plain_model_input(frame: &VideoFrame) -> Vec<f32> {
    let (width, height) = (to_usize(frame.width), to_usize(frame.height));
    let (luma, chroma) = frame.data.split_at(width * height);
    let (u_plane, v_plane) = chroma.split_at(width * height / 4);
    let span = |index: usize, count: usize, size: usize| {
        let start = index * size / count;
        let end = ((index + 1) * size / count).max(start + 1);
        (start, end.min(start + 4))
    };
    let mut input = vec![0.0_f32; 3 * MODEL_PIXELS];
    for y in 0..MODEL_HEIGHT {
        let rows = span(y, MODEL_HEIGHT, height);
        for x in 0..MODEL_WIDTH {
            let (left, right) = span(x, MODEL_WIDTH, width);
            let (mut sum, mut count) = (0_u32, 0_u32);
            for row in rows.0..rows.1 {
                for &value in &luma[row * width + left..row * width + right] {
                    sum += u32::from(value);
                    count += 1;
                }
            }
            let at = ((rows.0 + rows.1) / 4) * (width / 2) + (left + right) / 4;
            let (r, g, b) = to_rgb(u8::try_from(sum / count).unwrap_or(u8::MAX), u_plane[at], v_plane[at]);
            let index = y * MODEL_WIDTH + x;
            input[index] = f32::from(r) / 255.0;
            input[MODEL_PIXELS + index] = f32::from(g) / 255.0;
            input[2 * MODEL_PIXELS + index] = f32::from(b) / 255.0;
        }
    }
    input
}

#[test]
fn the_model_input_is_its_plain_form_at_each_size() {
    let mut noise = Noise::new(11);
    let mut input = vec![1.0; 7];
    for (width, height) in [
        (1280, 720),
        (1920, 1080),
        (640, 480),
        (320, 180),
        (256, 144),
        (200, 100),
        (64, 36),
    ] {
        let mut frame = ramp(width, height);
        let bytes = noise_bytes(&mut noise, frame.data.len());
        frame.data.copy_from_slice(&bytes);
        segment::model_input_into(&frame, &mut input);
        assert_eq!(input, plain_model_input(&frame), "{width}x{height}");
        assert_eq!(segment::model_input(&frame), input, "{width}x{height}");
    }
}

#[test]
fn a_forgotten_segmenter_hands_out_no_person_until_a_new_mask() {
    settle_gpu();
    let mut noise = Noise::new(13);
    let frame = frame_at(&mut noise, 640);
    let mut segmenter = Segmenter::default();
    assert!(segmenter.mask(&frame).iter().all(|&value| value == 0));
    segmenter.settle(&frame, Duration::from_secs(10));
    assert!(segmenter.taken() > 0, "no mask came");
    let first = segmenter.mask(&frame).to_vec();
    assert_eq!(first.len(), MODEL_PIXELS);
    assert!(
        first.iter().any(|&value| value > 0),
        "the new mask did not replace the kept one"
    );
    segmenter.forget();
    assert!(segmenter.mask(&frame).iter().all(|&value| value == 0));
    segmenter.settle(&frame, Duration::from_secs(10));
    assert!(segmenter.taken() > 0, "no mask came after the segmenter was forgotten");
    assert!(
        segmenter.mask(&frame).iter().any(|&value| value > 0),
        "the new mask did not replace the forgotten one"
    );
}

/// QA of task 1302: the camera changes its size (another camera, or another resolution) while the model runs. At each
/// size new masks keep coming, and the mask is the model's, at the model's size.
#[test]
fn a_camera_that_changes_its_size_keeps_the_masks_coming() {
    settle_gpu();
    let mut noise = Noise::new(17);
    let mut segmenter = Segmenter::default();
    for size in [(1280, 720), (640, 360), (1920, 1080), (320, 180), (1280, 720)] {
        let frame = sized_frame_at(&mut noise, size, to_usize(size.0) / 2);
        let before = segmenter.taken();
        segmenter.settle(&frame, Duration::from_secs(10));
        assert!(segmenter.taken() >= before + 3, "{size:?}: no new masks came");
        let mask = segmenter.mask(&frame);
        assert_eq!(mask.len(), MODEL_PIXELS, "{size:?}");
        assert!(mask.iter().any(|&value| value > 0), "{size:?}: the mask has no person");
    }
}

#[test]
fn the_mean_through_a_reciprocal_is_the_division_for_every_sum_and_count() {
    for count in 1..=16_u32 {
        for sum in 0..=255 * count {
            let plain = u8::try_from(sum / count).unwrap();
            assert_eq!(
                segment::mean_of(sum, usize::try_from(count).unwrap()),
                plain,
                "{sum} / {count}"
            );
        }
    }
    assert_eq!(segment::mean_of(100, 0), 0);
    assert_eq!(segment::reciprocals(), segment::RECIPROCALS);
}

/// The 8-bit value as the camera thread first made it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to [0, 255] first"
)]
fn plain_unit_to_u8(value: f32) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

#[test]
fn the_8_bit_value_is_its_plain_form() {
    let mut values: Vec<f32> = (0..=1.01_f32.to_bits()).step_by(97).map(f32::from_bits).collect();
    for step in 0..=255_u8 {
        let tie = (f32::from(step) + 0.5) / 255.0;
        values.extend([tie.next_down(), tie, tie.next_up()]);
    }
    values.extend([
        -1.0,
        -0.001,
        -0.0,
        1.001,
        2.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.5 / 255.0,
    ]);
    for value in values {
        assert_eq!(segment::unit_to_u8(value), plain_unit_to_u8(value), "{value:e}");
    }
}

/// The smoothed masks as the camera thread first made them from each confidence it took. The model thread now
/// smooths each confidence the model makes; this test gives each one to both forms, so it does not cover the threads.
#[derive(Default)]
struct PlainSmoothed {
    confidence: Vec<f32>,
}

impl PlainSmoothed {
    fn take(&mut self, confidence: Vec<f32>) -> Vec<u8> {
        if self.confidence.len() == MODEL_PIXELS {
            for (kept, &new) in self.confidence.iter_mut().zip(&confidence) {
                *kept = segment::follow(*kept, new);
            }
        } else {
            self.confidence = confidence;
        }
        if self.confidence.len() == MODEL_PIXELS {
            self.confidence.iter().map(|&value| plain_unit_to_u8(value)).collect()
        } else {
            vec![0; MODEL_PIXELS]
        }
    }
}

#[test]
fn the_smoothed_mask_is_its_plain_form() {
    let mut noise = Noise::new(19);
    let mut confidences = vec![vec![0.5; 7]];
    for still in [0.0, 0.0, 0.05, 0.05, 0.3, 1.0, 1.0] {
        let base: Vec<f32> = (0..MODEL_PIXELS)
            .map(|_| f32::midpoint(noise.next_sample(), 1.0))
            .collect();
        confidences.push(base.clone());
        confidences.push(
            base.iter()
                .map(|&value| (value + still * noise.next_sample()).clamp(0.0, 1.0))
                .collect(),
        );
    }
    let (mut smoothed, mut plain) = (Smoothed::default(), PlainSmoothed::default());
    let mut mask = vec![9; 3];
    for (index, confidence) in confidences.into_iter().enumerate() {
        smoothed.take(confidence.clone(), &mut mask);
        assert_eq!(mask, plain.take(confidence), "mask {index}");
    }
}
