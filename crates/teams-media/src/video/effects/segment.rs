//! Where the person is in a frame: `MediaPipe`'s selfie segmenter (landscape), its confidence smoothed over frames
//! ([`follow`]), as an 8-bit mask at the model's size (255 surely the person, 0 surely the background; the compositor
//! makes its edge soft against the frame, [`super::edge`]).
//!
//! The model runs on a thread of its own (`teams-media-seg`), so the camera's thread never waits for it: each frame
//! hands it a copy of the frame (the newest one replaces one it hasn't started), and takes the newest mask it made.
//! The model's thread scales only the frame it takes to the model's size, and smooths each new mask into the 8-bit
//! mask, so a frame costs the camera's thread only its copy and a swap of buffers. The mask so trails the picture by about one run of the model, which the smoothing hides.
//! Until the first mask comes (the model loading, a fraction of a second) the whole picture is the background, never
//! the camera's picture as it is.
//!
//! **Where it runs**: on the GPU once one is ready ([`super::gpu`]: Burn on wgpu), on the CPU until then and wherever
//! there is none (tract, here). Both run the same model, so a switch between them doesn't show.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
#[cfg(test)]
use std::time::{Duration, Instant};

use tract_onnx::prelude::{
    DatumExt as _, Framework as _, InferenceModelExt as _, IntoRunnable as _, Tensor, TractResult, TypedRunnableModel,
    tvec,
};

use crate::devices::VideoFrame;
use crate::video::convert::to_rgb;
use crate::video::timings::{self, Stage};

/// The model's input width, px.
pub const MODEL_WIDTH: usize = 256;
/// The model's input height, px.
pub const MODEL_HEIGHT: usize = 144;
/// The pixels of the model's input and of its mask.
pub(super) const MODEL_PIXELS: usize = MODEL_WIDTH * MODEL_HEIGHT;

/// The model, converted to ONNX (`tools/selfie-segmenter/convert.py`).
const MODEL: &[u8] = include_bytes!("../../../assets/segmentation/selfie_segmenter_landscape.onnx");

/// How much of a new mask is its own where it barely changed (the rest is the masks before it: the edge's flicker
/// from one run to the next smoothed away), and the change from which it is all its own (the person moved: the mask
/// follows at once rather than trailing them).
const STEADY_WEIGHT: f32 = 0.35;
const MOVED: (f32, f32) = (0.1, 0.5);

/// A pixel's confidence kept so far moved toward a new mask's `new`: a little where they agree (flicker), all the
/// way where they differ a lot (motion).
pub(super) fn follow(kept: f32, new: f32) -> f32 {
    let weight = STEADY_WEIGHT + (1.0 - STEADY_WEIGHT) * super::edge::smoothstep(MOVED.0, MOVED.1, (new - kept).abs());
    kept + (new - kept) * weight
}

pub(super) type Plan = Arc<TypedRunnableModel>;

/// The model, loaded once per process ([`plan`]).
static PLAN: OnceLock<Result<Plan, String>> = OnceLock::new();

/// The model ready to run, loaded the first time it is asked for.
pub(super) fn plan() -> Result<Plan, String> {
    PLAN.get_or_init(|| load().map_err(|error| format!("{error:#}")))
        .clone()
}

fn load() -> TractResult<Plan> {
    let fact = f32::fact([1, 3, MODEL_HEIGHT, MODEL_WIDTH]);
    tract_onnx::onnx()
        .model_for_read(&mut &MODEL[..])?
        .with_input_fact(0, fact.into())?
        .into_optimized()?
        .into_runnable()
}

/// A runtime of the model.
pub(super) trait Segment {
    /// Runs the model on `input` ([`model_input_into`]): the person's confidence per pixel of the model's size.
    fn segment(&self, input: &[f32]) -> Result<Vec<f32>, String>;
}

impl Segment for Plan {
    fn segment(&self, input: &[f32]) -> Result<Vec<f32>, String> {
        let input = Tensor::from_shape(&[1, 3, MODEL_HEIGHT, MODEL_WIDTH], input).map_err(|error| error.to_string())?;
        let outputs = self.run(tvec!(input.into())).map_err(|error| format!("{error:#}"))?;
        let output = outputs.first().ok_or("the model gave no output")?;
        let view = output.to_plain_array_view::<f32>().map_err(|error| error.to_string())?;
        if view.len() != MODEL_PIXELS {
            return Err(format!("the model gave {} values", view.len()));
        }
        Ok(view.iter().copied().collect())
    }
}

/// A runtime of the model another thread may hold.
pub(super) type Shared = Arc<dyn Segment + Send + Sync>;

/// One run of the model on `input`: on `gpu` while there is one, else on `cpu`. A GPU that fails is let go (`gpu`
/// becomes `None`) and the CPU runs instead; the GPU's error comes back beside the confidence, for the caller to turn
/// it off with.
pub(super) fn run_once(
    gpu: &mut Option<Shared>,
    cpu: &Result<Plan, String>,
    input: &[f32],
) -> (Result<Vec<f32>, String>, Option<String>) {
    let mut failed = None;
    if let Some(on_gpu) = gpu.as_ref() {
        match on_gpu.segment(input) {
            Ok(confidence) => return (Ok(confidence), None),
            Err(error) => {
                failed = Some(error);
                *gpu = None;
            }
        }
    }
    let confidence = cpu.as_ref().map_err(Clone::clone).and_then(|plan| plan.segment(input));
    (confidence, failed)
}

/// What the camera's thread and the model's share.
#[derive(Default)]
struct Exchange {
    state: Mutex<ExchangeState>,
    /// Wakes the model's thread: an input came, or it is to stop.
    wake: Condvar,
}

#[derive(Default)]
struct ExchangeState {
    /// The newest frame the model hasn't taken yet.
    frame: Option<VideoFrame>,
    /// A frame the model is done with, for the camera's thread to copy the next frame into.
    spare: Option<VideoFrame>,
    /// The newest mask and its count (from 1).
    output: Option<(u64, Vec<u8>)>,
    /// A mask the camera's thread is done with, for the model's thread to write the next mask into.
    spare_mask: Option<Vec<u8>>,
    stop: bool,
}

impl Exchange {
    fn lock(&self) -> MutexGuard<'_, ExchangeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The model's thread.
struct Worker {
    exchange: Arc<Exchange>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    fn start() -> Result<Self, String> {
        let exchange = Arc::new(Exchange::default());
        let shared = Arc::clone(&exchange);
        let timed = timings::timed();
        let handle = thread::Builder::new()
            .name("teams-media-seg".into())
            .spawn(move || {
                let _timed = timed.then(timings::Timed::start);
                segment_loop(&shared);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            exchange,
            handle: Some(handle),
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.exchange.lock().stop = true;
        self.exchange.wake.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// The newest frame, waited for; `None` once the model's thread is to stop.
fn next_frame(exchange: &Exchange) -> Option<VideoFrame> {
    let mut state = exchange.lock();
    loop {
        if state.stop {
            return None;
        }
        if let Some(frame) = state.frame.take() {
            return Some(frame);
        }
        state = exchange.wake.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The model's thread: runs the model on each newest frame until told to stop, on the GPU once it is ready, else on
/// the CPU. A model that can't load or run gives masks of no person (said once).
fn segment_loop(exchange: &Exchange) {
    let plan = plan();
    let mut gpu: Option<Shared> = None;
    let mut count = 0_u64;
    let mut said = false;
    let mut input = Vec::new();
    let mut smoothed = Smoothed::default();
    while let Some(frame) = next_frame(exchange) {
        if gpu.is_none() {
            gpu = super::gpu::ready().map(|ready| ready as Shared);
        }
        let (mask, gpu_failed) = timings::time(Stage::Model, || {
            model_input_into(&frame, &mut input);
            exchange.lock().spare = Some(frame);
            let (confidence, gpu_failed) = run_once(&mut gpu, &plan, &input);
            let mut mask = exchange.lock().spare_mask.take().unwrap_or_default();
            smoothed.take(confidence_or_background(confidence, &mut said), &mut mask);
            (mask, gpu_failed)
        });
        if let Some(error) = gpu_failed {
            super::gpu::disable(&error);
        }
        count += 1;
        let mut state = exchange.lock();
        if let Some((_, untaken)) = state.output.replace((count, mask)) {
            state.spare_mask = Some(untaken);
        }
    }
}

/// The model's `confidence`, or no person where it failed (said once, with `said`).
fn confidence_or_background(confidence: Result<Vec<f32>, String>, said: &mut bool) -> Vec<f32> {
    confidence.unwrap_or_else(|error| {
        if !*said {
            log::warn!("the person segmentation can't run, the whole picture is the background: {error}");
            *said = true;
        }
        vec![0.0; MODEL_PIXELS]
    })
}

/// The masks so far, smoothed over frames ([`follow`]), on the model's thread.
#[derive(Default)]
pub(super) struct Smoothed {
    /// Empty before the first mask.
    confidence: Vec<f32>,
}

impl Smoothed {
    /// Takes a new mask's confidence into the ones so far, and writes them into `mask` as 0..=255: all background
    /// for a confidence that is not model-sized.
    pub(super) fn take(&mut self, confidence: Vec<f32>, mask: &mut Vec<u8>) {
        if self.confidence.len() == MODEL_PIXELS {
            for (kept, &new) in self.confidence.iter_mut().zip(&confidence) {
                *kept = follow(*kept, new);
            }
        } else {
            self.confidence = confidence;
        }
        mask.clear();
        if self.confidence.len() == MODEL_PIXELS {
            mask.extend(self.confidence.iter().map(|&value| unit_to_u8(value)));
        } else {
            mask.resize(MODEL_PIXELS, 0);
        }
    }
}

/// The segmenter of one camera thread: the model's thread (started on the first frame), and the newest mask taken.
#[derive(Default)]
pub(super) struct Segmenter {
    worker: Option<Worker>,
    /// The count of the newest mask taken.
    taken: u64,
    /// The mask handed out last.
    mask: Vec<u8>,
    /// A frame to copy the next frame into, for the model.
    spare: Option<VideoFrame>,
}

impl Segmenter {
    /// Forgets the masks so far and stops the model's thread (the effects were turned off).
    pub(super) fn forget(&mut self) {
        self.worker = None;
        self.mask.clear();
        self.taken = 0;
    }

    /// The mask for `frame` (I420), [`MODEL_WIDTH`] by [`MODEL_HEIGHT`]: 255 where the person is, as the newest mask
    /// the model made says; all background until it made one. `frame` goes to the model for the masks to come.
    pub(super) fn mask(&mut self, frame: &VideoFrame) -> &[u8] {
        if self.worker.is_none() {
            match Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => log::warn!("the person segmentation can't start: {error}"),
            }
        }
        if let Some(worker) = &self.worker {
            let mut copy = self.spare.take().unwrap_or_else(|| VideoFrame {
                data: Vec::new(),
                ..*frame
            });
            copy_frame(frame, &mut copy);
            let mut state = worker.exchange.lock();
            self.spare = state.frame.replace(copy).or_else(|| state.spare.take());
            if let Some((count, mask)) = state.output.take() {
                self.taken = count;
                state.spare_mask = Some(std::mem::replace(&mut self.mask, mask));
            }
            drop(state);
            worker.exchange.wake.notify_one();
        }
        if self.mask.len() != MODEL_PIXELS {
            self.mask.clear();
            self.mask.resize(MODEL_PIXELS, 0);
        }
        &self.mask
    }

    /// The count of the newest mask taken.
    #[cfg(test)]
    pub(super) fn taken(&self) -> u64 {
        self.taken
    }

    /// Whether the mask comes from the model, not the all-background fill before its first mask.
    #[cfg(test)]
    pub(super) fn holds_a_model_mask(&self) -> bool {
        self.taken > 0
    }

    /// Waits up to `timeout` for the model to have made a mask of `frame` (a test's frame, the same each time).
    #[cfg(test)]
    pub(super) fn settle(&mut self, frame: &VideoFrame, timeout: Duration) {
        let until = Instant::now() + timeout;
        let start = self.taken();
        while Instant::now() < until && self.taken() < start + 3 {
            let _ = self.mask(frame);
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// `frame` copied into `copy`, keeping `copy`'s buffer.
fn copy_frame(frame: &VideoFrame, copy: &mut VideoFrame) {
    copy.width = frame.width;
    copy.height = frame.height;
    copy.format = frame.format;
    copy.stride = frame.stride;
    copy.data.clear();
    copy.data.extend_from_slice(&frame.data);
}

/// [`model_input_into`] into a new buffer.
#[cfg(test)]
pub(super) fn model_input(frame: &VideoFrame) -> Vec<f32> {
    let mut input = Vec::new();
    model_input_into(frame, &mut input);
    input
}

/// `frame` (I420) scaled to the model's size as planar RGB in `[0, 1]` into `input`, keeping its buffer: each input
/// pixel the mean of the luma under it (up to 4 by 4 samples) with the chroma at its centre.
pub(super) fn model_input_into(frame: &VideoFrame, input: &mut Vec<f32>) {
    let (width, height) = (to_usize(frame.width), to_usize(frame.height));
    let (luma, chroma) = frame.data.split_at(width * height);
    let (u_plane, v_plane) = chroma.split_at(width * height / 4);
    let unit: [f32; 256] = std::array::from_fn(|value| f32::from(u8::try_from(value).unwrap_or(u8::MAX)) / 255.0);
    let columns: [(usize, usize); MODEL_WIDTH] = std::array::from_fn(|x| span(x, MODEL_WIDTH, width));
    let mut means = LumaMeans::new(width);
    input.clear();
    input.resize(3 * MODEL_PIXELS, 0.0);
    let (red, rest) = input.split_at_mut(MODEL_PIXELS);
    let (green, blue) = rest.split_at_mut(MODEL_PIXELS);
    let rows = red
        .as_chunks_mut::<MODEL_WIDTH>()
        .0
        .iter_mut()
        .zip(green.as_chunks_mut::<MODEL_WIDTH>().0.iter_mut())
        .zip(blue.as_chunks_mut::<MODEL_WIDTH>().0.iter_mut());
    for (y, ((red, green), blue)) in rows.enumerate() {
        let lines = span(y, MODEL_HEIGHT, height);
        let luma_means = means.row(luma, lines, &columns);
        let chroma_row = ((lines.0 + lines.1) / 4) * (width / 2);
        let pixels = red.iter_mut().zip(green.iter_mut()).zip(blue.iter_mut());
        for (((red, green), blue), (&luma_mean, &(left, right))) in pixels.zip(luma_means.iter().zip(&columns)) {
            let at = chroma_row + (left + right) / 4;
            let cb = u_plane.get(at).copied().unwrap_or(128);
            let cr = v_plane.get(at).copied().unwrap_or(128);
            let (r, g, b) = to_rgb(luma_mean, cb, cr);
            (*red, *green, *blue) = (unit[usize::from(r)], unit[usize::from(g)], unit[usize::from(b)]);
        }
    }
}

/// The most luma samples under one model pixel: 4 rows of 4.
const MOST_SAMPLES: usize = 16;

/// `2^24 / count + 1` for each count of samples: a mean of up to 16 bytes is its sum times this, shifted down 24 bits,
/// much faster than a division. It is exact because the error of the product stays below 1/4096 of one step.
pub(super) const RECIPROCALS: [u64; MOST_SAMPLES + 1] = reciprocals();

pub(super) const fn reciprocals() -> [u64; MOST_SAMPLES + 1] {
    let mut table = [0; MOST_SAMPLES + 1];
    let mut count = 1;
    while count <= MOST_SAMPLES {
        table[count] = (1 << 24) / (count as u64) + 1;
        count += 1;
    }
    table
}

/// `sum` divided by `count` (1 to [`MOST_SAMPLES`], `sum` at most 255 for each), through [`RECIPROCALS`]; 0 for no
/// samples.
pub(super) fn mean_of(sum: u32, count: usize) -> u8 {
    let reciprocal = RECIPROCALS.get(count).copied().unwrap_or(0);
    u8::try_from((u64::from(sum) * reciprocal) >> 24).unwrap_or(u8::MAX)
}

/// The luma means of one row of model pixels, with the sums it keeps between rows.
struct LumaMeans {
    width: usize,
    /// The sum of the rows' luma in each column.
    columns: Vec<u16>,
    /// The sums of `columns` before each column, and of all of them last.
    before: Vec<u32>,
    means: [u8; MODEL_WIDTH],
}

impl LumaMeans {
    fn new(width: usize) -> Self {
        Self {
            width,
            columns: vec![0; width],
            before: vec![0; width + 1],
            means: [0; MODEL_WIDTH],
        }
    }

    /// The mean of `plane`'s values in `rows` under each of `spans`.
    fn row(&mut self, plane: &[u8], rows: (usize, usize), spans: &[(usize, usize)]) -> &[u8; MODEL_WIDTH] {
        let width = self.width;
        self.columns.fill(0);
        let mut count = 0;
        for line in (rows.0..rows.1).filter_map(|row| plane.get(row * width..(row + 1) * width)) {
            count += 1;
            for (sum, &value) in self.columns.iter_mut().zip(line) {
                *sum += u16::from(value);
            }
        }
        let mut running = 0;
        for (before, &sum) in self.before.iter_mut().skip(1).zip(&self.columns) {
            running += u32::from(sum);
            *before = running;
        }
        for (mean, &(left, right)) in self.means.iter_mut().zip(spans) {
            let at = |column: usize| self.before.get(column).copied().unwrap_or(0);
            *mean = mean_of(at(right) - at(left), count * (right - left));
        }
        &self.means
    }
}

/// The source pixels `[start, end)` model pixel `index` of `count` covers in a side of `size` pixels, sampled at most
/// 4 wide.
fn span(index: usize, count: usize, size: usize) -> (usize, usize) {
    let start = index * size / count;
    let end = ((index + 1) * size / count).max(start + 1);
    (start, end.min(start + 4))
}

/// A value in `[0, 1]` as 0..=255, rounded half away from zero; NaN is 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to [0, 255] first"
)]
pub(super) fn unit_to_u8(value: f32) -> u8 {
    let scaled = (value * 255.0).clamp(0.0, 255.0);
    let whole = scaled as u8;
    // Not `round()`: without SSE4.1 it is a call per value. The fraction is exact, so the result is the same.
    whole + u8::from(scaled - f32::from(whole) >= 0.5)
}

fn to_usize(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}
