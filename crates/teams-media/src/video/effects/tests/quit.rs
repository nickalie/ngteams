//! QA of task 1330: a process that exits while the GPU's setup runs on its thread exits cleanly when it calls
//! `before_exit` first, as the app does: the setup stops at its next step, not at the end of the exit's grace. A stop
//! at once ends it without a GPU; later, a fast adapter can be ready first.

use std::process::Command;
use std::time::{Duration, Instant};

use super::super::gpu;

/// The exit delays after the setup starts: the crash came most at 50 to 200 ms, as the setup loads the drivers, and
/// 1000 ms falls in the first run.
const DELAYS_MS: [u64; 7] = [0, 20, 50, 100, 200, 400, 1000];

/// How long the child waits before it exits, in milliseconds.
const DELAY_VARIABLE: &str = "TEAMS_MEDIA_EXIT_DELAY_MS";

#[test]
fn an_exit_during_the_gpu_setup_does_not_crash() {
    let test_binary = std::env::current_exe().expect("the path of the test binary");
    for delay in DELAYS_MS {
        let started = Instant::now();
        let output = Command::new(&test_binary)
            .args(["--exact", "video::effects::tests::quit::exit_during_the_gpu_setup"])
            .args(["--ignored", "--quiet", "--test-threads=1"])
            .env(DELAY_VARIABLE, delay.to_string())
            .output()
            .expect("the child test starts");
        assert!(
            output.status.success(),
            "an exit {delay} ms after the setup started: {:?}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains(" 1 passed"), "the child test didn't run: {stdout}");
        assert!(
            started.elapsed() < gpu::EXIT_GRACE + Duration::from_secs(60),
            "an exit {delay} ms after the setup started took {:?}",
            started.elapsed()
        );
    }
}

/// The child of [`an_exit_during_the_gpu_setup_does_not_crash`]: starts the setup and exits after the delay.
#[test]
#[ignore = "the child of an_exit_during_the_gpu_setup_does_not_crash"]
fn exit_during_the_gpu_setup() {
    let delay = std::env::var(DELAY_VARIABLE)
        .ok()
        .and_then(|delay| delay.parse().ok())
        .unwrap_or(0);
    let _ = gpu::ready();
    std::thread::sleep(Duration::from_millis(delay));
    let exiting = Instant::now();
    super::super::before_exit();
    let waited = exiting.elapsed();
    assert!(!gpu::preparing(), "the setup didn't stop within the exit's grace");
    assert!(
        waited < gpu::EXIT_GRACE,
        "the exit waited the full grace ({waited:?}), not the setup's step"
    );
    if delay == 0 {
        assert!(gpu::off(), "a stop at once let the setup go on to its end");
    }
}
