//! The timings of the camera loop on the wire (`camera-stats`): the newest window of 10 s that the camera thread
//! closed in a call. Each stage gives its count, mean, p95 and maximum. The CPU time of the camera thread and of the
//! model threads is the share of one core, where the app can read it (Linux).

use serde::{Deserialize, Serialize};

/// The newest window of the camera loop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraStats {
    /// How long the window was, in ms.
    pub window_ms: u64,
    /// How long ago the window closed, in ms.
    pub age_ms: u64,
    /// The frames that the camera gave in the window.
    pub frames: u64,
    /// The frames that did not convert: a real loss.
    pub dropped: u64,
    /// The frames that libwebrtc's source did not take: its adapter held them back to keep the target frame rate
    /// (which falls when CPU or bandwidth is low), or no sink wanted them yet.
    pub adapted: u64,
    /// The stages timed in the window, in the order of a frame.
    pub stages: Vec<StageRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cpu: Vec<ThreadCpuRow>,
}

/// One stage of a camera frame over the window, in µs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRow {
    /// `decode`, `to_i420`, `segment`, `model` (on the model thread), `refine`, `compose`, `self_view` or `send`.
    pub stage: String,
    pub count: u64,
    pub mean_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
}

/// The CPU time of some threads over the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCpuRow {
    /// `camera`, `segmentation` or `gpu` (the GPU backend's `DSU-*` and `DSD-*` threads).
    pub threads: String,
    /// The share of one core, in percent.
    pub percent: u32,
}
