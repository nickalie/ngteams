//! "Smoother edges" off: the compositor blends by the model's mask only scaled up to the frame, and never runs the
//! edge refiner.

use super::super::compose::{Compositor, Edges, Resampler};
use super::super::segment::{MODEL_HEIGHT, MODEL_WIDTH};
use super::super::{Background, BackgroundChoice, Effects, to_usize};
use super::{left_half_person, ramp};
use crate::devices::VideoFrame;

/// `mask` scaled bilinearly from the model's size to `size`.
pub(super) fn scaled(mask: &[u8], size: (usize, usize)) -> Vec<u8> {
    let mut out = Vec::new();
    Resampler::kept(None, (MODEL_WIDTH, MODEL_HEIGHT), size).scale(mask, &mut out);
    out
}

/// `frame` blended toward `picture` by the scaled mask, plane by plane (255 keeps the frame).
fn blended(frame: &VideoFrame, picture: &VideoFrame, mask: &[u8]) -> VideoFrame {
    let (width, height) = (to_usize(frame.width), to_usize(frame.height));
    let luma = width * height;
    let alpha = scaled(mask, (width, height));
    let alpha_chroma = scaled(mask, (width / 2, height / 2));
    let mut out = frame.clone();
    for (index, value) in out.data.iter_mut().enumerate().take(luma * 3 / 2) {
        let weight = if index < luma {
            alpha[index]
        } else {
            alpha_chroma[(index - luma) % (luma / 4)]
        };
        let weight = u32::from(weight);
        let mixed = (u32::from(*value) * weight + u32::from(picture.data[index]) * (255 - weight) + 127) / 255;
        *value = u8::try_from(mixed).unwrap_or(u8::MAX);
    }
    out
}

#[test]
fn edges_off_blend_by_the_scaled_mask_and_never_refine() {
    let frame = ramp(320, 180);
    let mut picture = frame.clone();
    for (index, value) in picture.data.iter_mut().enumerate() {
        *value = u8::try_from(index * 13 % 251).unwrap_or(0);
    }
    let mask = left_half_person();
    let mut compositor = Compositor::default();
    compositor.edges = Edges::Scaled;
    let mut effected = frame.clone();
    compositor.replace(&mut effected, &mask, &picture);
    assert_eq!(effected, blended(&frame, &picture, &mask));
    let mut blurred = frame.clone();
    compositor.blur(&mut blurred, &mask);
    assert_ne!(blurred, frame, "the background blurred");
    assert!(!compositor.refined(), "no refinement when off");

    compositor.edges = Edges::Smooth;
    let mut smooth = frame.clone();
    compositor.replace(&mut smooth, &mask, &picture);
    assert!(compositor.refined(), "on refines again, with no new compositor");
    assert_ne!(smooth, effected, "on and off differ at the edge");
}

#[test]
fn the_choice_carries_the_switch_to_the_camera_thread_at_its_next_frame() {
    // no effect chosen: the switch still reaches the compositor, and no segmenter starts
    let choice = BackgroundChoice::default();
    assert!(choice.smooth_edges(), "on by default");
    let mut effects = Effects::new();
    effects.apply_chosen(&mut ramp(64, 36), &choice);
    assert_eq!(effects.compositor.edges, Edges::Smooth);

    let shared = choice.clone();
    shared.set_smooth_edges(false);
    assert!(!choice.smooth_edges(), "one choice, shared by its clones");
    effects.apply_chosen(&mut ramp(64, 36), &choice);
    assert_eq!(
        effects.compositor.edges,
        Edges::Scaled,
        "a running camera follows at its next frame"
    );
    shared.set_smooth_edges(true);
    effects.apply_chosen(&mut ramp(64, 36), &choice);
    assert_eq!(effects.compositor.edges, Edges::Smooth);
    assert_eq!(choice.get(), Background::None);
}

/// What "Smoother edges" costs: `Effects::apply` with Blur on a 720p frame, on and off, in a release build
/// (`cargo test --release -p teams-media smoother_edges -- --ignored --nocapture`).
#[test]
#[ignore = "a timing: run in a release build"]
fn smoother_edges_off_saves_the_refinement() {
    let source = ramp(1280, 720);
    let mut effects = Effects::new();
    effects.apply(&mut source.clone(), &Background::Blur);
    effects.segmenter.settle(&source, std::time::Duration::from_secs(5));
    for on in [true, false] {
        effects.set_smooth_edges(on);
        let cost = super::median(|| {
            let mut frame = source.clone();
            effects.apply(&mut frame, &Background::Blur);
        });
        println!("Effects::apply at 720p, smoother edges {on}: median {cost:?}");
    }
}
