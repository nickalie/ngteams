//! `camera-stats`: the newest window of the camera loop's timings, as the camera thread kept it
//! (`teams_media::video::timings`). It needs no account: one camera runs at a time across the accounts.

use std::time::{Duration, Instant};

use teams_ctl::protocol::{CameraStats, Response, StageRow, ThreadCpuRow};
use teams_media::video::timings::{self, Report};

/// The answer to `camera-stats` now.
#[must_use]
pub fn answer() -> Response {
    Response::CameraStats {
        stats: timings::last().map(|report| stats(&report, Instant::now())),
    }
}

/// `report` on the wire, read at `now`.
#[must_use]
pub fn stats(report: &Report, now: Instant) -> CameraStats {
    CameraStats {
        window_ms: millis(report.window),
        age_ms: millis(now.saturating_duration_since(report.ended)),
        frames: report.frames,
        dropped: report.dropped,
        adapted: report.adapted,
        stages: report
            .stages
            .iter()
            .map(|stage| StageRow {
                stage: stage.stage.name().to_owned(),
                count: stage.count,
                mean_us: micros(stage.mean),
                p95_us: micros(stage.p95),
                max_us: micros(stage.max),
            })
            .collect(),
        cpu: report
            .cpu
            .iter()
            .map(|cpu| ThreadCpuRow {
                threads: cpu.threads.name().to_owned(),
                percent: percent(cpu.cores),
            })
            .collect(),
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=100 000 percent first"
)]
fn percent(cores: f64) -> u32 {
    (cores * 100.0).round().clamp(0.0, 100_000.0) as u32
}
