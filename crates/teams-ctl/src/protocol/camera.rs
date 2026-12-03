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

#[cfg(test)]
mod tests {
    use super::*;

    fn window(cpu: Vec<ThreadCpuRow>) -> CameraStats {
        CameraStats {
            window_ms: 10_000,
            age_ms: 2_500,
            frames: 300,
            dropped: 1,
            adapted: 99,
            stages: vec![StageRow {
                stage: "refine".to_owned(),
                count: 300,
                mean_us: 4_250,
                p95_us: 6_000,
                max_us: 9_000,
            }],
            cpu,
        }
    }

    #[test]
    fn a_window_with_cpu_rows_crosses_the_wire() -> Result<(), serde_json::Error> {
        let stats = window(vec![ThreadCpuRow {
            threads: "camera".to_owned(),
            percent: 74,
        }]);
        let json = serde_json::to_value(&stats)?;
        assert_eq!(json["stages"][0]["p95_us"], 6_000);
        assert_eq!(json["cpu"][0]["threads"], "camera");
        assert_eq!(serde_json::from_value::<CameraStats>(json)?, stats);
        Ok(())
    }

    #[test]
    fn a_window_without_cpu_rows_leaves_them_out() -> Result<(), serde_json::Error> {
        let stats = window(Vec::new());
        let line = serde_json::to_string(&stats)?;
        assert!(!line.contains("cpu"));
        assert_eq!(serde_json::from_str::<CameraStats>(&line)?, stats);
        Ok(())
    }
}
