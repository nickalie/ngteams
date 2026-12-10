//! The timings of the camera loop: how long each stage of a frame takes, and the CPU time of the camera thread and
//! of the model threads. The camera thread logs them at `debug` each [`PERIOD`] and keeps the newest window for
//! [`last`] (`ngteamsctl camera-stats`).
//!
//! - **Almost free when off**: [`time`] records only on a thread that a [`Meter`] turned on (a thread-local flag),
//!   so the same conversions and effects on other threads cost one flag read.
//! - **No lock and no allocation for each frame**: a stage keeps its count, sum, maximum and the first [`SAMPLES`]
//!   durations of the window in atomics, so the model thread writes beside the camera thread. The camera thread
//!   reads and resets them once each window. A model run that ends while the window closes can count in one
//!   window and add its duration to the next: a skew of at most one sample, accepted for a debug stat.
//! - **Exclusive times**: a stage timed inside another stage (the edge refine inside the compose) is not counted
//!   again in the outer stage.
//! - **CPU**: the per-thread run time from `/proc/self/task/*/schedstat` (Linux only), read once each window.

use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often the camera thread closes a window: logs it and keeps it for [`last`].
pub const PERIOD: Duration = Duration::from_secs(10);
/// The durations of one stage that one window keeps for its p95.
pub const SAMPLES: usize = 1024;

/// A stage of a camera frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The MJPEG decode.
    Decode,
    /// The conversion to I420 at the size sent ([`super::convert::to_i420`]), without the decode.
    Convert,
    /// The hand-off to the segmentation: the frame copied for the model and the newest mask taken (a buffer swap).
    Segment,
    /// On the model thread: the frame scaled for the model, one run of it and the smoothed 8-bit mask.
    Model,
    /// The edge refine of the mask.
    Refine,
    /// The blur or the picture put behind the person, without the edge refine.
    Compose,
    /// The frame shown in the self view.
    SelfView,
    /// The hand-off to libwebrtc.
    Send,
}

impl Stage {
    /// Each stage, in the order of a frame.
    pub const ALL: [Self; 8] = [
        Self::Decode,
        Self::Convert,
        Self::Segment,
        Self::Model,
        Self::Refine,
        Self::Compose,
        Self::SelfView,
        Self::Send,
    ];

    /// The name of the stage in the log line and in `ngteamsctl camera-stats`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Decode => "decode",
            Self::Convert => "to_i420",
            Self::Segment => "segment",
            Self::Model => "model",
            Self::Refine => "refine",
            Self::Compose => "compose",
            Self::SelfView => "self_view",
            Self::Send => "send",
        }
    }
}

/// The durations of one stage in the window now.
struct Clock {
    count: AtomicU64,
    sum_ns: AtomicU64,
    max_ns: AtomicU64,
    samples: [AtomicU32; SAMPLES],
}

impl Clock {
    const fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            sum_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            samples: [const { AtomicU32::new(0) }; SAMPLES],
        }
    }

    fn record(&self, ns: u64) {
        let index = self.count.fetch_add(1, Ordering::Relaxed);
        self.sum_ns.fetch_add(ns, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
        if let Some(slot) = usize::try_from(index).ok().and_then(|index| self.samples.get(index)) {
            slot.store(u32::try_from(ns).unwrap_or(u32::MAX), Ordering::Relaxed);
        }
    }

    /// The summary of the window, and a new window.
    fn take(&self, stage: Stage) -> Option<StageSummary> {
        let count = self.count.swap(0, Ordering::Relaxed);
        let sum = self.sum_ns.swap(0, Ordering::Relaxed);
        let max = self.max_ns.swap(0, Ordering::Relaxed);
        if count == 0 {
            return None;
        }
        let kept = usize::try_from(count).unwrap_or(SAMPLES).min(SAMPLES);
        let mut samples: Vec<u32> = self.samples[..kept]
            .iter()
            .map(|sample| sample.load(Ordering::Relaxed))
            .collect();
        samples.sort_unstable();
        let rank = (kept * 95).div_ceil(100).max(1) - 1;
        let p95 = samples.get(rank).copied().map_or(max, u64::from).min(max);
        Some(StageSummary {
            stage,
            count,
            mean: Duration::from_nanos(sum / count),
            p95: Duration::from_nanos(p95),
            max: Duration::from_nanos(max),
        })
    }
}

/// The clocks of all stages.
pub(crate) struct Clocks([Clock; Stage::ALL.len()]);

impl Clocks {
    #[expect(
        clippy::large_stack_arrays,
        reason = "made at compile time for a static, and in tests"
    )]
    pub(crate) const fn new() -> Self {
        Self([const { Clock::new() }; Stage::ALL.len()])
    }

    fn clock(&self, stage: Stage) -> &Clock {
        &self.0[stage as usize]
    }

    #[cfg(test)]
    fn record(&self, stage: Stage, took: Duration) {
        self.clock(stage).record(nanos(took));
    }

    /// The summary of each stage timed in the window, and a new window.
    pub(crate) fn take(&self) -> Vec<StageSummary> {
        Stage::ALL
            .iter()
            .filter_map(|&stage| self.clock(stage).take(stage))
            .collect()
    }
}

static CLOCKS: Clocks = Clocks::new();
static LAST: Mutex<Option<Report>> = Mutex::new(None);

// Not `const { .. }`: with the emulated TLS of Android, clippy does not see the `const` and denies the item.
thread_local! {
    static TIMED: Cell<bool> = Cell::default();
    /// The time of the stages timed inside the stage timed now, so that stage leaves them out.
    static INNER_NS: Cell<u64> = Cell::default();
}

/// Runs `run`, timed as `stage` when this thread is timed (see the module docs).
pub fn time<T>(stage: Stage, run: impl FnOnce() -> T) -> T {
    time_in(&CLOCKS, stage, run)
}

fn time_in<T>(clocks: &Clocks, stage: Stage, run: impl FnOnce() -> T) -> T {
    if !TIMED.get() {
        return run();
    }
    let outer = INNER_NS.replace(0);
    let started = Instant::now();
    let value = run();
    let took = nanos(started.elapsed());
    let inner = INNER_NS.replace(outer.saturating_add(took));
    clocks.clock(stage).record(took.saturating_sub(inner));
    value
}

/// Whether this thread is timed: a thread it starts for its frames (the model thread) is timed too.
#[must_use]
pub fn timed() -> bool {
    TIMED.get()
}

/// Times this thread until it is dropped.
pub struct Timed(());

impl Timed {
    #[must_use]
    pub fn start() -> Self {
        TIMED.set(true);
        Self(())
    }
}

impl Drop for Timed {
    fn drop(&mut self) {
        TIMED.set(false);
    }
}

/// One stage over one window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageSummary {
    pub stage: Stage,
    /// The frames (the model runs) it timed.
    pub count: u64,
    pub mean: Duration,
    /// The 95th percentile of the first [`SAMPLES`] of the window.
    pub p95: Duration,
    pub max: Duration,
}

/// The threads of which the CPU time is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threads {
    /// `teams-media-cam`.
    Camera,
    /// `teams-media-seg`.
    Segmentation,
    /// The GPU backend's `DSU-*` and `DSD-*` threads, together.
    Gpu,
}

impl Threads {
    const ALL: [Self; 3] = [Self::Camera, Self::Segmentation, Self::Gpu];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Segmentation => "segmentation",
            Self::Gpu => "gpu",
        }
    }

    #[cfg(target_os = "linux")]
    fn of(comm: &str) -> Option<Self> {
        match comm {
            "teams-media-cam" => Some(Self::Camera),
            "teams-media-seg" => Some(Self::Segmentation),
            _ if comm.starts_with("DSU-") || comm.starts_with("DSD-") => Some(Self::Gpu),
            _ => None,
        }
    }
}

/// The CPU time of some threads over one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadCpu {
    pub threads: Threads,
    /// The share of one core: 1.0 is one core all the window.
    pub cores: f64,
}

/// One window of the camera loop.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub window: Duration,
    /// The frames the camera gave.
    pub frames: u64,
    /// The frames that did not convert: a real loss.
    pub dropped: u64,
    /// The frames that libwebrtc's source did not take (see [`Fate::Adapted`]).
    pub adapted: u64,
    pub stages: Vec<StageSummary>,
    /// Empty where the CPU time cannot be read.
    pub cpu: Vec<ThreadCpu>,
    /// When the window closed.
    pub ended: Instant,
}

impl Report {
    /// The text of the `debug` log line.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = format!(
            "camera timings over {:.1} s: {} frames, {} dropped, {} adapted",
            self.window.as_secs_f64(),
            self.frames,
            self.dropped,
            self.adapted
        );
        for stage in &self.stages {
            let _ = write!(
                line,
                "; {} n={} mean {:.2} p95 {:.2} max {:.2} ms",
                stage.stage.name(),
                stage.count,
                millis(stage.mean),
                millis(stage.p95),
                millis(stage.max)
            );
        }
        for cpu in &self.cpu {
            let _ = write!(line, "; cpu {} {:.0}%", cpu.threads.name(), cpu.cores * 100.0);
        }
        line
    }
}

/// The newest window that a camera thread closed, if any.
#[must_use]
pub fn last() -> Option<Report> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Keeps `report` as the newest window, for a test of a reader of [`last`].
#[cfg(feature = "test-support")]
pub fn keep(report: Option<Report>) {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = report;
}

/// What became of a frame of the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// libwebrtc took it.
    Sent,
    /// It did not convert.
    Dropped,
    /// libwebrtc's source did not take it: its adapter held it back to keep the target frame rate, which falls when
    /// CPU or bandwidth is low, or no sink wanted it yet (before the answer gives the call a send stream).
    Adapted,
}

/// The timings of one camera thread: it times the thread while it lives, and closes a window each [`PERIOD`].
pub struct Meter {
    clocks: &'static Clocks,
    period: Duration,
    started: Instant,
    frames: u64,
    dropped: u64,
    adapted: u64,
    cpu: CpuClock,
    _timed: Timed,
}

impl Meter {
    /// Starts the timings of this thread at `now`, the window before thrown away.
    #[must_use]
    pub fn start(now: Instant) -> Self {
        Self::with(&CLOCKS, PERIOD, now)
    }

    pub(crate) fn with(clocks: &'static Clocks, period: Duration, now: Instant) -> Self {
        let _ = clocks.take();
        let mut cpu = CpuClock::default();
        let _ = cpu.read(now);
        Self {
            clocks,
            period,
            started: now,
            frames: 0,
            dropped: 0,
            adapted: 0,
            cpu,
            _timed: Timed::start(),
        }
    }

    /// Counts a frame of the camera and what became of it.
    pub fn frame(&mut self, fate: Fate) {
        self.frames += 1;
        match fate {
            Fate::Sent => {}
            Fate::Dropped => self.dropped += 1,
            Fate::Adapted => self.adapted += 1,
        }
    }

    /// At the end of a period, closes the window: logs it at `debug`, keeps it for [`last`] and gives it.
    pub fn tick(&mut self, now: Instant) -> Option<Report> {
        let window = now.saturating_duration_since(self.started);
        if window < self.period {
            return None;
        }
        let report = Report {
            window,
            frames: std::mem::take(&mut self.frames),
            dropped: std::mem::take(&mut self.dropped),
            adapted: std::mem::take(&mut self.adapted),
            stages: self.clocks.take(),
            cpu: self.cpu.read(now),
            ended: now,
        };
        self.started = now;
        log::debug!("{}", report.line());
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(report.clone());
        Some(report)
    }
}

/// A thread's id, its group and its run time in ns.
type RunTime = (u64, Threads, u64);

/// The run time of each thread at the last read, by thread id.
#[derive(Default)]
struct CpuClock {
    last: Option<(Instant, Vec<RunTime>)>,
}

impl CpuClock {
    /// The CPU time of each group of threads since the last read.
    fn read(&mut self, now: Instant) -> Vec<ThreadCpu> {
        let threads = run_times();
        let previous = self.last.replace((now, threads.clone()));
        let Some((before, previous)) = previous else {
            return Vec::new();
        };
        shares(&previous, &threads, now.saturating_duration_since(before))
    }
}

/// The share of a core of each group of threads, from run times at the start and the end of `window`.
fn shares(before: &[RunTime], after: &[RunTime], window: Duration) -> Vec<ThreadCpu> {
    let window = nanos(window);
    if window == 0 || after.is_empty() {
        return Vec::new();
    }
    let mut ran = [0_u64; Threads::ALL.len()];
    for &(tid, threads, ns) in after {
        let earlier = before.iter().find(|(id, _, _)| *id == tid).map_or(0, |&(_, _, ns)| ns);
        ran[threads as usize] += ns.saturating_sub(earlier);
    }
    Threads::ALL
        .iter()
        .filter(|&&threads| after.iter().any(|&(_, of, _)| of == threads))
        .map(|&threads| ThreadCpu {
            threads,
            cores: to_f64(ran[threads as usize]) / to_f64(window),
        })
        .collect()
}

/// Each thread of the process that [`Threads`] names.
#[cfg(target_os = "linux")]
fn run_times() -> Vec<RunTime> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    tasks
        .filter_map(Result::ok)
        .filter_map(|task| {
            let tid = task.file_name().to_str()?.parse().ok()?;
            let comm = std::fs::read_to_string(task.path().join("comm")).ok()?;
            let threads = Threads::of(comm.trim_end())?;
            let schedstat = std::fs::read_to_string(task.path().join("schedstat")).ok()?;
            let ns = schedstat.split_whitespace().next()?.parse().ok()?;
            Some((tid, threads, ns))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn run_times() -> Vec<RunTime> {
    Vec::new()
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[expect(clippy::cast_precision_loss, reason = "a run time in ns is far below 2^52")]
fn to_f64(value: u64) -> f64 {
    value as f64
}

#[cfg(test)]
#[path = "timings/tests.rs"]
mod tests;
