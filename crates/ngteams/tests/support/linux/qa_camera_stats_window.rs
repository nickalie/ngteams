//! QA of task 1230 (round 1), in the UI sandbox: a person reads the timings of the camera loop with
//! `ngteamsctl camera-stats` before, in and after a call. The parent runs the mock chat service with its calling
//! service, its Trouter and its media (a loopback TURN server), and two UI sandboxes, each with its private PipeWire
//! and its pattern camera (raw frames, 15 fps: no MJPEG, so no `decode` stage). In each sandbox this test runs again
//! as lab account a's or b's app (`ngteams::app::launch` over an engine on the mock). a's app serves its control
//! socket and logs at `debug`; b's app logs at `info`. Each `camera-stats` is an `ngteamsctl` run in the parent
//! (`teams_ctl::cli::run` on a's socket), as a table and with `--json`. The user presses the call window's keys:
//! Ctrl+Shift+C (call), Ctrl+Shift+O (camera), Ctrl+Shift+H (Leave).
//!
//! - Before a call: no window, with a clear answer and exit 0. The settings' camera preview runs for more than a window
//!   and still gives no window.
//! - a calls b, b answers. With the camera off for more than a window: still no window.
//! - a turns its camera on, blur off: a window comes with `to_i420`, `self_view` and `send` only, about 15 frames each
//!   second, each stage's mean and p95 <= its max, the camera thread's CPU share, and no `dropped` frame (a
//!   frame that libwebrtc's source does not take counts as `adapted`).
//! - a's settings choose blur (through the settings model, as the video effects pane does): the next whole window also
//!   has `segment`, `model`, `refine` and `compose`, and the CPU share of the segmentation thread.
//! - b turns its camera on too: b's `info` log has no `camera timings over` line.
//! - a turns its camera off and hangs up: the newest window stays, its age grows, and no new window comes.
//! - a's `debug` log has one `camera timings over` line for each window while the camera was on.
//!
//! Each answer and both apps' logs go to `QA_CAMSTATS_EVIDENCE` if it is set. Screenshots go to
//! `target/ui-shots/qa1230-*.png`. Every name, id and text is made up.
//!
//! Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use clap::Parser as _;
use gpui::{App, AsyncApp, WindowingModes};
use ngteams::app::{self, Launch};
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::Value;
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_ctl::Env;
use teams_ctl::cli::{self, Cli};
use teams_ctl::protocol::CameraStats;
use teams_ctl::render::NO_CAMERA_STATS;
use teams_media::devices::Devices;
use teams_media::devices::pipewire::{PipeWireDevices, Reach};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::session::SessionConfig;
use teams_media::tone::Tone;
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, ECHO, LAB_A, LAB_B, LAB_C, TENANT};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::settings::{Settings, VideoEffect};
use teams_ui::sounds::SoundBoard;
use teams_ui::{Desktop, Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{VirtualInput, parse_key};
use ui_sandbox::pipewire::{PipeWireOptions, ScreenCast};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

#[path = "../window.rs"]
mod support;
use support::{Alias, display_name};

const CHILD_ENV: &str = "QA_CAMSTATS_CHILD";
const TRACE_FD_ENV: &str = "QA_CAMSTATS_TRACE_FD";
const ORIGIN_ENV: &str = "QA_CAMSTATS_ORIGIN";
const TROUTER_ENV: &str = "QA_CAMSTATS_TROUTER";
const RELAY_ENV: &str = "QA_CAMSTATS_RELAY";
const IC3_ENV: &str = "QA_CAMSTATS_IC3";
const SKYPE_ENV: &str = "QA_CAMSTATS_SKYPE";
const DIR_ENV: &str = "QA_CAMSTATS_DIR";
/// Where the answers, the screenshots and the apps' logs are copied, if set (the QA run's evidence).
const EVIDENCE_ENV: &str = "QA_CAMSTATS_EVIDENCE";
/// The file in the sandbox dir the parent writes to have the child quit.
const QUIT_TRIGGER: &str = "quit";
/// The file in the sandbox dir that turns the settings' camera preview `on` or `off`.
const PREVIEW_TRIGGER: &str = "preview";
/// The file in the sandbox dir that sets the video effect: `blur` or `none`.
const EFFECT_TRIGGER: &str = "effect";
/// The name of a's control socket in its dir.
const SOCKET: &str = "ctl.sock";
/// The camera loop's window (`teams_media::video::timings::PERIOD`).
const PERIOD: Duration = Duration::from_secs(10);
/// The pattern camera's rate.
const FPS: u64 = 15;
/// The debug log line of a window.
const TIMINGS_LINE: &str = "camera timings over";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_millis(900);
/// niri's layout: each window takes the whole screen, and no hot corner opens the overview under the pointer.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
const A_TONE: Tone = Tone {
    hz: 440.0,
    amplitude: 0.5,
};
const B_TONE: Tone = Tone {
    hz: 660.0,
    amplitude: 0.5,
};

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV).as_deref() {
        Ok("a") => child(Alias::A),
        Ok("b") => child(Alias::B),
        Ok(other) => Err(format!("unknown account {other}").into()),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_camera_stats_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

// --- the parent ---

fn sandbox_options(tone: Tone) -> SandboxOptions {
    SandboxOptions {
        niri_extra: NIRI_CONFIG,
        pipewire: Some(PipeWireOptions {
            tone,
            screen: ScreenCast::Niri,
            ..PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    }
}

fn parent() -> SandboxResult {
    let Some(a_box) = sandbox_or_skip("qa camera stats", &sandbox_options(A_TONE))? else {
        return Ok(());
    };
    let Some(b_box) = sandbox_or_skip("qa camera stats", &sandbox_options(B_TONE))? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let dir = tempfile::tempdir()?;
    let relay = mock.start_group_video(
        dir.path(),
        Tone {
            hz: 880.0,
            amplitude: 0.5,
        },
    )?;
    let lab = MockLab {
        origin: mock.origin(),
        trouter: trouter.origin().to_owned(),
        relay: relay.to_string(),
        dir: dir.path().to_owned(),
    };
    let mut a = AppUnderTest::start(&a_box, &lab, &mock, Alias::A)?;
    let mut b = AppUnderTest::start(&b_box, &lab, &mock, Alias::B)?;
    let outcome = User::new(&a_box, &b_box, lab.dir.join("a").join(SOCKET))
        .and_then(|mut user| stats_through_a_call(&mut user, &mut a, &mut b));
    keep_logs(&lab.dir);
    let outcome = outcome.map_err(|error| {
        format!(
            "{error}\n--- a: {}\n--- b: {}\n--- a's sandbox{}\n--- b's sandbox{}",
            a.running.fail(&"killed"),
            b.running.fail(&"killed"),
            a_box.logs(),
            b_box.logs()
        )
    });
    outcome?;
    a.quit(&a_box)?;
    b.quit(&b_box)?;
    drop(trouter);
    say("qa camera stats window: ok");
    Ok(())
}

/// The whole flow of the module docs, in order.
fn stats_through_a_call(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    user.no_window("before-call")?;
    preview_gives_no_window(user)?;
    call_up(user, a, b)?;
    thread::sleep(PERIOD + Duration::from_secs(2));
    user.no_window("in-call-camera-off")?;
    let camera_on = Instant::now();
    user.a_keys("ctrl+shift+o")?;
    a.in_call(&["connected", "camera-on"])?;
    b.presents_camera("a's camera on")?;
    let plain = user.window_after("blur-off", camera_on)?;
    plain_stages(&plain)?;
    user.shot_a("qa1230-camera-on-blur-off.png")?;
    let blurred_from = Instant::now();
    fs::write(user.a_box.path(EFFECT_TRIGGER), "blur")?;
    let b_camera_on = Instant::now();
    user.b_keys("ctrl+shift+o")?;
    b.in_call(&["connected", "camera-on"])?;
    let blurred = user.window_after("blur-on", blurred_from)?;
    blurred_stages(&blurred)?;
    user.shot_a("qa1230-camera-on-blur-on.png")?;
    wait_until(WAIT, || (b_camera_on.elapsed() > PERIOD * 2).then_some(()));
    let b_lines = b.timings_lines();
    say(&format!(
        "b's info log after {:.0} s of camera: {} timings lines",
        b_camera_on.elapsed().as_secs_f64(),
        b_lines.len()
    ));
    if !b_lines.is_empty() {
        return Err(format!("b's info log has timings lines: {b_lines:?}").into());
    }
    user.a_keys("ctrl+shift+o")?;
    a.in_call(&["connected", "camera-off"])?;
    let camera_time = camera_on.elapsed();
    let kept = user
        .stats("camera-off")?
        .ok_or("no window after the camera turned off")?;
    thread::sleep(PERIOD + Duration::from_secs(2));
    let later = user.stats("camera-off-later")?.ok_or("no window later")?;
    same_window_older(&kept, &later, "camera off")?;
    hang_up(&mut user.a_input, a)?;
    b.in_call(&["ended", "remote"])?;
    let after = user.stats("after-call")?.ok_or("no window after the call")?;
    same_window_older(&later, &after, "after the call")?;
    one_line_each_window(a, camera_time)
}

/// The settings' camera preview runs for more than a window, and `camera-stats` still has none.
fn preview_gives_no_window(user: &mut User<'_>) -> SandboxResult {
    fs::write(user.a_box.path(PREVIEW_TRIGGER), "on")?;
    user.a_said("preview-on")?;
    thread::sleep(PERIOD + Duration::from_secs(2));
    user.no_window("settings-preview")?;
    fs::write(user.a_box.path(PREVIEW_TRIGGER), "off")?;
    user.a_said("preview-off")?;
    let ran = fs::read_to_string(user.a_box.path("preview-off"))?;
    say(&format!("settings preview: {ran}"));
    if ran != "running before: Some(true)" {
        return Err(format!("the settings preview did not run the whole time: {ran}").into());
    }
    Ok(())
}

fn stage_names(stats: &CameraStats) -> Vec<&str> {
    stats.stages.iter().map(|stage| stage.stage.as_str()).collect()
}

fn cpu_names(stats: &CameraStats) -> Vec<&str> {
    stats.cpu.iter().map(|cpu| cpu.threads.as_str()).collect()
}

/// A window of the pattern camera with no effect: about [`FPS`] frames each second, the plain stages each frame, each
/// stage's times in order, and the camera thread's CPU.
fn plain_stages(stats: &CameraStats) -> SandboxResult {
    window_shape(stats, Rate::Camera)?;
    if stage_names(stats) != ["to_i420", "self_view", "send"] {
        return Err(format!("blur off: the stages are not to_i420, self_view, send: {stats:?}").into());
    }
    if !cpu_names(stats).contains(&"camera") {
        return Err(format!("blur off: no CPU share of the camera thread: {stats:?}").into());
    }
    // each pattern frame converts; a frame that libwebrtc's source does not take counts as adapted, not dropped
    if stats.dropped != 0 || stats.adapted >= stats.frames {
        return Err(format!("blur off: frames dropped, or none sent: {stats:?}").into());
    }
    Ok(())
}

/// A window with blur: the plain stages and the stages of the effect, and the segmentation thread's CPU.
fn blurred_stages(stats: &CameraStats) -> SandboxResult {
    window_shape(stats, Rate::Effect)?;
    if stage_names(stats) != ["to_i420", "segment", "model", "refine", "compose", "self_view", "send"] {
        return Err(format!("blur on: the stages are not the effect's: {stats:?}").into());
    }
    let cpu = cpu_names(stats);
    if !cpu.contains(&"camera") || !cpu.contains(&"segmentation") {
        return Err(format!("blur on: no CPU share of the camera or segmentation thread: {stats:?}").into());
    }
    Ok(())
}

/// How fast the camera loop can go in a window.
#[derive(Clone, Copy)]
enum Rate {
    /// At the camera's rate.
    Camera,
    /// As fast as the effect lets it: in a test build, the blur takes most of a second for each frame.
    Effect,
}

/// What each window holds: a window of [`PERIOD`] or a little more, frames near the camera's `rate`, each frame converted, shown and
/// sent, no stage of the decode, and mean <= max and p95 <= max in each stage.
fn window_shape(stats: &CameraStats, rate: Rate) -> SandboxResult {
    let period = u64::try_from(PERIOD.as_millis())?;
    // the window closes at the first frame after the period, which a slow blurred frame can delay by seconds
    if !(period..period + 5_000).contains(&stats.window_ms) {
        return Err(format!("the window is not {period} ms or a little more: {stats:?}").into());
    }
    let expected = FPS * stats.window_ms / 1_000;
    let fewest = match rate {
        Rate::Camera => expected / 3,
        Rate::Effect => 3,
    };
    if !(fewest..=expected + FPS).contains(&stats.frames) {
        return Err(format!("{} frames is far from {expected}: {stats:?}", stats.frames).into());
    }
    for stage in &stats.stages {
        // a few slow frames on a busy host can put the mean above the p95, so only the max bounds both
        if !(stage.mean_us <= stage.max_us && stage.p95_us <= stage.max_us && stage.max_us > 0) {
            return Err(format!("{}: not mean <= max and p95 <= max: {stage:?}", stage.stage).into());
        }
        let once_each_frame = ["to_i420", "self_view", "send", "segment", "refine", "compose"];
        if once_each_frame.contains(&stage.stage.as_str()) && stage.count.abs_diff(stats.frames) > 2 {
            return Err(format!("{}: {} runs for {} frames", stage.stage, stage.count, stats.frames).into());
        }
        if stage.stage == "model" && !(1..=stats.frames + 2).contains(&stage.count) {
            return Err(format!("model: {} runs for {} frames", stage.count, stats.frames).into());
        }
    }
    if stats.cpu.iter().any(|cpu| cpu.percent > 400) {
        return Err(format!("a CPU share is not plausible: {stats:?}").into());
    }
    Ok(())
}

/// `later` is the same window as `earlier`, read later: no new window came.
fn same_window_older(earlier: &CameraStats, later: &CameraStats, when: &str) -> SandboxResult {
    let same = (earlier.window_ms, earlier.frames, &earlier.stages) == (later.window_ms, later.frames, &later.stages);
    if !same || later.age_ms <= earlier.age_ms {
        return Err(format!("{when}: a new window came, or its age did not grow: {earlier:?} then {later:?}").into());
    }
    say(&format!(
        "{when}: the same window, {:.1} s then {:.1} s old",
        ms(earlier.age_ms),
        ms(later.age_ms)
    ));
    Ok(())
}

/// a's debug log has one timings line for each whole window of the `camera` time.
fn one_line_each_window(a: &AppUnderTest, camera: Duration) -> SandboxResult {
    let lines = a.timings_lines();
    let windows = camera.as_secs() / PERIOD.as_secs();
    say(&format!(
        "a's debug log: {} timings lines over {:.1} s of camera",
        lines.len(),
        camera.as_secs_f64()
    ));
    let found = u64::try_from(lines.len())?;
    if !(windows.saturating_sub(1)..=windows).contains(&found) {
        return Err(format!("{found} timings lines for {windows} windows: {lines:#?}").into());
    }
    if let Some(line) = lines.iter().find(|line| !line.contains("DEBUG")) {
        return Err(format!("a timings line not at debug: {line}").into());
    }
    Ok(())
}

#[expect(clippy::cast_precision_loss, reason = "a time far below 2^52 ms")]
fn ms(value: u64) -> f64 {
    value as f64 / 1_000.0
}

/// a calls b in their chat, b answers.
fn call_up(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    thread::sleep(Duration::from_secs(3));
    let seen = ringing_seen(user.b_box);
    a.trace.wait_for("call-button", "shown")?;
    user.a_keys("ctrl+shift+c")?;
    a.in_call(&["chat", "ringing"])?;
    let ringing = call_notification(user.b_box, seen)?;
    user.b_box.bus().invoke_action(ringing, "answer")?;
    b.in_call(&["incoming", "connected"])?;
    a.in_call(&["chat", "connected"])?;
    thread::sleep(SETTLE * 2);
    Ok(())
}

/// The user at the two sandboxes: a's and b's keyboards, and `ngteamsctl` on a's socket.
struct User<'a> {
    a_box: &'a Sandbox,
    b_box: &'a Sandbox,
    a_input: VirtualInput,
    b_input: VirtualInput,
    socket: PathBuf,
}

/// The window of a `camera-stats --json` line, if any.
fn json_stats(json: &str) -> SandboxResult<Option<CameraStats>> {
    let line: Value = serde_json::from_str(json.trim())?;
    let ok = &line["ok"];
    if ok["kind"] != "camera_stats" {
        return Err(format!("not a camera_stats answer: {json}").into());
    }
    Ok(match ok.get("stats") {
        None => None,
        Some(stats) => Some(serde_json::from_value(stats.clone())?),
    })
}

/// Whether the table tells `stats`: its frames, its dropped and adapted frames and a row for each stage, or no window.
fn table_tells(table: &str, stats: Option<&CameraStats>) -> bool {
    let Some(stats) = stats else {
        return table == NO_CAMERA_STATS;
    };
    let head = format!(
        "{} frames, {} dropped, {} adapted",
        stats.frames, stats.dropped, stats.adapted
    );
    let rows_told = stats.stages.iter().all(|stage| {
        table
            .lines()
            .any(|row| row.split_whitespace().next() == Some(stage.stage.as_str()))
    });
    table.contains(&head) && table.contains("STAGE") && rows_told
}

impl<'a> User<'a> {
    fn new(a_box: &'a Sandbox, b_box: &'a Sandbox, socket: PathBuf) -> SandboxResult<Self> {
        Ok(Self {
            a_box,
            b_box,
            a_input: a_box.input()?,
            b_input: b_box.input()?,
            socket,
        })
    }

    fn a_keys(&mut self, spec: &str) -> SandboxResult {
        key(&mut self.a_input, spec)
    }

    fn b_keys(&mut self, spec: &str) -> SandboxResult {
        key(&mut self.b_input, spec)
    }

    /// Waits for the mark `said` that a's app leaves in its sandbox dir.
    fn a_said(&self, said: &str) -> SandboxResult {
        let path = self.a_box.path(said);
        wait_until(WAIT, || path.exists().then_some(())).ok_or_else(|| format!("a's app did not say {said:?}"))?;
        Ok(())
    }

    /// One `ngteamsctl` run on a's socket, which must exit 0 at once: its stdout, kept as `<name>.txt` in the evidence.
    fn ngteamsctl(&self, args: &[&str], name: &str) -> SandboxResult<String> {
        let parsed = Cli::try_parse_from(std::iter::once("ngteamsctl").chain(args.iter().copied()))?;
        let env = Env {
            socket: Some(self.socket.clone().into_os_string()),
            ..Env::default()
        };
        let started = Instant::now();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = cli::run(&parsed, &env, &mut out, &mut err) as i32;
        let took = started.elapsed();
        let (out, err) = (String::from_utf8(out)?, String::from_utf8(err)?);
        keep_text(
            &format!("{name}.txt"),
            &format!(
                "$ ngteamsctl {}\nexit {code} after {took:?}\n{out}{err}",
                args.join(" ")
            ),
        );
        if took > Duration::from_secs(5) {
            return Err(format!("ngteamsctl {args:?} took {took:?}").into());
        }
        if code != 0 || !err.is_empty() {
            return Err(format!("ngteamsctl {args:?} exited {code}: {out}{err}").into());
        }
        Ok(out)
    }

    /// `camera-stats` as a table and as JSON; the window, if any. The table and the JSON must tell the same window;
    /// they are two asks, so a window that closes between them gets a new pair of asks.
    fn stats(&self, name: &str) -> SandboxResult<Option<CameraStats>> {
        let mut told = String::new();
        for _ in 0..3 {
            let table = self.ngteamsctl(&["camera-stats"], &format!("{name}-table"))?;
            let json = self.ngteamsctl(&["--json", "camera-stats"], &format!("{name}-json"))?;
            let stats = json_stats(&json)?;
            if table_tells(&table, stats.as_ref()) {
                say(&format!("{name}: {table}"));
                return Ok(stats);
            }
            told = format!("{stats:?}: {table}");
        }
        Err(format!("{name}: the table and the JSON do not tell the same window: {told}").into())
    }

    /// `camera-stats` tells no window yet.
    fn no_window(&self, name: &str) -> SandboxResult {
        if let Some(stats) = self.stats(name)? {
            return Err(format!("{name}: a window with no camera in a call: {stats:?}").into());
        }
        Ok(())
    }

    /// Waits for the first window that closed wholly after `from`.
    fn window_after(&self, name: &str, from: Instant) -> SandboxResult<CameraStats> {
        let deadline = Instant::now() + PERIOD * 4;
        loop {
            thread::sleep(Duration::from_secs(2));
            if let Some(stats) = self.stats(&format!("{name}-poll"))? {
                let ended = Instant::now().checked_sub(Duration::from_millis(stats.age_ms));
                let started = ended.and_then(|ended| ended.checked_sub(Duration::from_millis(stats.window_ms)));
                if started.is_some_and(|started| started >= from) {
                    return self
                        .stats(name)?
                        .ok_or_else(|| format!("{name}: the window went").into());
                }
            }
            if Instant::now() > deadline {
                return Err(format!("{name}: no whole window after the change").into());
            }
        }
    }

    fn shot_a(&self, name: &str) -> SandboxResult {
        keep_shot(self.a_box, name)
    }
}

/// Keeps `text` as `name` in the evidence dir, if it is set.
fn keep_text(name: &str, text: &str) {
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) {
        let _ = fs::create_dir_all(&evidence);
        let _ = fs::write(evidence.join(name), text);
    }
}

/// Screenshots the focused window of `sandbox` into `name` under `target/ui-shots/` (and the evidence dir).
fn keep_shot(sandbox: &Sandbox, name: &str) -> SandboxResult {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    thread::sleep(Duration::from_millis(500));
    let png = sandbox.screenshot(name, true)?;
    fs::copy(&png, dir.join(name))?;
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) {
        fs::create_dir_all(&evidence)?;
        fs::copy(&png, evidence.join(name))?;
    }
    Ok(())
}

/// Keeps b's app log (info: no payloads) and the timings lines of a's debug log in the evidence dir, if it is set.
fn keep_logs(dir: &Path) {
    let a = AppLog(dir.join(Alias::A.to_string()).join("log"));
    keep_text("a-debug-timings-lines.log", &a.timings_lines().join("\n"));
    keep_text(
        "b-info.log",
        &AppLog(dir.join(Alias::B.to_string()).join("log")).lines().join("\n"),
    );
}

fn key(input: &mut VirtualInput, spec: &str) -> SandboxResult {
    let (modifiers, code) = parse_key(spec, input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
    input.key_with(&modifiers, code)
}

fn hang_up(input: &mut VirtualInput, app: &mut AppUnderTest) -> SandboxResult {
    key(input, "ctrl+shift+h")?;
    app.in_call(&["ended", "hung-up"])?;
    thread::sleep(Duration::from_secs(1));
    Ok(())
}

/// The id of the notification of an incoming call on `sandbox`'s bus that wasn't there before (`seen` of them).
fn call_notification(sandbox: &Sandbox, seen: usize) -> SandboxResult<u32> {
    wait_until(WAIT, || {
        sandbox
            .bus()
            .notifications()
            .into_iter()
            .filter(|notification| notification.actions.iter().any(|action| action == "answer"))
            .nth(seen)
    })
    .map(|notification| notification.id)
    .ok_or_else(|| format!("no incoming call's notification: {:?}", sandbox.bus().notifications()).into())
}

/// How many notifications of an incoming call `sandbox`'s bus has had.
fn ringing_seen(sandbox: &Sandbox) -> usize {
    sandbox
        .bus()
        .notifications()
        .iter()
        .filter(|notification| notification.actions.iter().any(|action| action == "answer"))
        .count()
}

fn is_presented(line: &Value, tile: &str) -> bool {
    line["view"] == "video-tile" && line["change"] == "presented" && strings(line, "kinds") == [tile]
}

fn strings(line: &Value, key: &str) -> Vec<String> {
    line[key]
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Where the children reach the mock.
struct MockLab {
    origin: String,
    trouter: String,
    relay: String,
    dir: PathBuf,
}

/// The files of an app's log.
struct AppLog(PathBuf);

impl AppLog {
    /// Every line of the log so far, oldest file first.
    fn lines(&self) -> Vec<String> {
        let Ok(files) = fs::read_dir(&self.0) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = files.filter_map(Result::ok).map(|file| file.path()).collect();
        files.sort();
        files.reverse();
        files
            .iter()
            .filter_map(|file| fs::read_to_string(file).ok())
            .flat_map(|log| log.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect()
    }

    /// The lines of the camera loop's windows.
    fn timings_lines(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|line| line.contains(TIMINGS_LINE))
            .collect()
    }
}

/// A child app in its sandbox: its process, its trace, its log.
struct AppUnderTest {
    alias: Alias,
    running: Running,
    trace: TraceReader,
    log: AppLog,
}

impl AppUnderTest {
    fn start(sandbox: &Sandbox, lab: &MockLab, mock: &ChatServiceMock, alias: Alias) -> SandboxResult<Self> {
        let mri = mri_of(alias);
        let dir = lab.dir.join(alias.to_string());
        fs::create_dir_all(&dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = mock.token(mri).ok_or("the mock's token")?;
        let skype = mock.skypetoken(mri).ok_or("the mock's skypetoken")?;
        let account = alias.to_string();
        let own = dir.to_string_lossy().into_owned();
        let child = sandbox.spawn_with_fds(
            &std::env::current_exe()?,
            &[],
            &[
                (CHILD_ENV, account.as_str()),
                (TRACE_FD_ENV, &fd),
                (ORIGIN_ENV, &lab.origin),
                (TROUTER_ENV, &lab.trouter),
                (RELAY_ENV, &lab.relay),
                (IC3_ENV, &ic3),
                (SKYPE_ENV, &skype),
                (DIR_ENV, &own),
            ],
            &[writer.as_fd()],
        )?;
        drop(writer);
        let running = Running::new(child)?;
        let mut app = Self {
            alias,
            running,
            trace: TraceReader::start(reader),
            log: AppLog(dir.join("log")),
        };
        app.running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| app.running.fail(&format!("{alias}: no ready line: {error:?}")))?;
        app.trace.wait_for("status", "connected")?;
        app.trace.wait_for("calling", "registered")?;
        Ok(app)
    }

    /// Waits for an `in-call shown` line whose kinds hold every one of `kinds`.
    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult<Value> {
        let what = format!("{}: in-call shown {kinds:?}", self.alias);
        self.trace.next_where(&what, |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })
    }

    fn timings_lines(&self) -> Vec<String> {
        self.log.timings_lines()
    }

    /// The far end's window presents a's camera anew: a frame of it after now.
    fn presents_camera(&mut self, what: &str) -> SandboxResult {
        self.trace
            .next_where(&format!("{what}: a's camera presented"), |line| {
                is_presented(line, "remote")
            })?;
        Ok(())
    }

    /// Asks the app to quit and waits for it to exit cleanly.
    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        fs::write(sandbox.path(QUIT_TRIGGER), "")?;
        self.running
            .line_where(WAIT, |line| line == "quit")
            .map_err(|error| self.running.fail(&format!("{}: didn't quit: {error:?}", self.alias)))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        if !status.success() {
            return Err(format!("{}: exited {status}: {stderr}", self.alias).into());
        }
        Ok(())
    }
}

fn mri_of(alias: Alias) -> &'static str {
    match alias {
        Alias::A => LAB_A,
        Alias::B => LAB_B,
        Alias::C => LAB_C,
    }
}

/// The child's view trace, line by line as it comes.
struct TraceReader {
    lines: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl TraceReader {
    fn start(reader: io::PipeReader) -> Self {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or(Value::String(line));
                let _ = sender.send(value);
            }
        });
        Self {
            lines,
            seen: Vec::new(),
        }
    }

    fn catch_up(&mut self) -> &[Value] {
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line);
        }
        &self.seen
    }

    fn wait_for(&mut self, view: &str, change: &str) -> SandboxResult<Value> {
        if let Some(line) = self
            .catch_up()
            .iter()
            .find(|line| line["view"] == view && line["change"] == change)
        {
            return Ok(line.clone());
        }
        self.next_where(&format!("{view} {change}"), |line| {
            line["view"] == view && line["change"] == change
        })
    }

    fn next_where(&mut self, what: &str, found: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .map_err(|_| format!("no trace line {what}; seen {:?}", self.seen))?;
            let hit = found(&line);
            self.seen.push(line.clone());
            if hit {
                return Ok(line);
            }
        }
    }
}

// --- the children ---

/// One account's mock tokens: its `ic3` token and its skypetoken; they never run out in a test.
struct Tokens {
    ic3: String,
    skypetoken: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.ic3.clone())))
    }

    fn bearer_rejected(&self, _audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.ic3.clone())))
    }

    fn skypetoken(&self) -> impl Future<Output = Result<Option<Secret>, TokenError>> + Send {
        future::ready(Ok(Some(Secret::new(self.skypetoken.clone()))))
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(AccessToken {
            token: Secret::new(self.ic3.clone()),
            expires_at: SystemTime::now() + Duration::from_secs(7_200),
            scopes: Vec::new(),
        }))
    }

    fn ic3_after(&self, _old: &Secret) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        self.ic3()
    }

    fn renewals(&self) -> broadcast::Receiver<Renewal> {
        self.renewals.subscribe()
    }
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} isn't set"))?)
}

/// The account's engine on the mock, with its calls' media on `devices`, relayed through the mock TURN server.
fn engine(
    alias: Alias,
    devices: Arc<dyn Devices + Send + Sync>,
    feed: VideoFeed,
    dir: &Path,
) -> SandboxResult<EngineHandle> {
    let mri = mri_of(alias);
    let tokens = Arc::new(Tokens {
        ic3: env(IC3_ENV)?,
        skypetoken: env(SKYPE_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let tracker = Arc::new(teams_call::Tracker::new(Mri::new(mri)));
    let origin = env(ORIGIN_ENV)?;
    let trouter_origin = env(TROUTER_ENV)?;
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin);
    let transport = Arc::new(http()?);
    let options = Options {
        backoff_base: Duration::from_millis(50),
        backoff_cap: Duration::from_millis(200),
        backoff_jitter_percent: 0,
        ..Options::default()
    };
    let trouter = || -> SandboxResult<_> {
        Ok(
            Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &trouter_origin)?
                .with_options(options),
        )
    };
    let calling = trouter()?.for_calls(CallStack::new(Arc::clone(&tracker)));
    let name = display_name(&format!("bot-{alias}@lab.example.test")).to_owned();
    let identity = Identity {
        mri: Mri::new(mri),
        display_name: Some(name.clone()),
        endpoint_id: String::new(),
        language_id: Some("en-us".into()),
        tenant_id: TENANT.into(),
        client: web_client_info(),
        region: Some("amer".into()),
        partition: Some("amer01".into()),
    };
    let media = CallMedia {
        devices,
        video: Some(teams_core::account::call_video(Arc::new(feed))),
        relay: Relay::Fixed(vec![RelayServer::udp(env(RELAY_ENV)?.parse()?)]),
        session: SessionConfig {
            processing: ProcessingConfig::OFF,
            ..Default::default()
        },
    };
    let push = Push::new(trouter()?);
    let handle = engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(mri), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?;
    Ok(handle)
}

/// The app's log in `dir`: a's at `debug` (the timings lines), b's at `info`.
fn app_log(alias: Alias, dir: &Path) -> SandboxResult {
    teams_log::install(&teams_log::Config {
        dir: dir.join("log"),
        setting: if alias == Alias::A {
            teams_log::Level::Debug
        } else {
            teams_log::Level::Info
        },
        env: None,
        rotation: teams_log::file::Rotation::default(),
    })
    .map_err(|error| format!("the app's log: {error}"))?;
    Ok(())
}

/// The account's settings: a's with the chat with b open, no video effect.
fn settings(alias: Alias, dir: &Path) -> SandboxResult<SettingsFile> {
    let settings = SettingsFile::new(dir.join("settings.toml"));
    if alias == Alias::A {
        let opened = Settings {
            selected_chat: Some(AB_CHAT.to_owned()),
            video_effect: VideoEffect::None,
            ..Settings::default()
        };
        settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
    }
    Ok(settings)
}

fn child(alias: Alias) -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    app_log(alias, &dir)?;
    let pipewire = Arc::new(PipeWireDevices::connect(Reach::Sandbox)?);
    let devices: Arc<dyn Devices + Send + Sync> = pipewire.clone();
    let feed = VideoFeed::new();
    let engine = engine(alias, devices.clone(), feed.clone(), &dir)?;
    let first = support::started(alias, engine)?;
    let runner = support::runner(&dir)?;
    let settings = settings(alias, &dir)?;
    let ringer: Arc<dyn Ringer> = Arc::new(SoundBoard::new(devices));
    let ctl = (alias == Alias::A).then(|| dir.join(SOCKET));
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first: ngteams::accounts::Started {
                    calls: Some(PersonalCalls {
                        ringer: Some(ringer),
                        sounds: None,
                        echo: Mri::new(ECHO),
                        video: Some(feed),
                        camera: Some(pipewire.clone()),
                        devices: Some(pipewire),
                        noise: teams_media::processing::NoiseControl::default(),
                    }),
                    ..first
                },
                others: Vec::new(),
                trace: Arc::new(trace),
                ctl,
                settings: teams_ui::SettingsModel::load(settings),
                bus: teams_ui::bus::address_from_env(),
                sign_in_again: std::rc::Rc::new(|_| std::rc::Rc::new(|_| {})),
                runner,
                read_only: false,
            },
        );
        match launched {
            Ok(launched) => {
                quit_when_asked(cx);
                settings_when_asked(launched.desktop, cx);
                say("ready");
            }
            Err(failed) => {
                *failed_in_app.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed.error);
                app::quit_after(failed.stopped, cx);
            }
        }
    });
    if let Some(error) = failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(error.into());
    }
    say("quit");
    Ok(())
}

/// Each time the parent writes [`PREVIEW_TRIGGER`] or [`EFFECT_TRIGGER`] in the sandbox dir: the settings' camera
/// preview turns on or off as the Preview button turns it (and stays seen, as a shown picker keeps it), or the video effect changes through the settings model as
/// the video effects pane changes it. The app marks each done with a `said-…` file.
fn settings_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV).map(PathBuf::from) else {
        say("no sandbox dir");
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut preview = None;
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            // as the effects picker does each time it draws the preview
            if let Some(session) = &preview {
                teams_ui::effects::PreviewSession::seen(session);
            }
            if let Ok(asked) = fs::read_to_string(dir.join(PREVIEW_TRIGGER)) {
                let _ = fs::remove_file(dir.join(PREVIEW_TRIGGER));
                preview = cx.update(|cx| switch_preview(&desktop, &dir, preview.take(), &asked, cx));
            }
            if let Ok(asked) = fs::read_to_string(dir.join(EFFECT_TRIGGER)) {
                let _ = fs::remove_file(dir.join(EFFECT_TRIGGER));
                cx.update(|cx| choose_effect(&desktop, &asked, cx));
                let _ = fs::write(dir.join(format!("said-effect-{asked}")), "");
            }
        }
    })
    .detach();
}

/// The settings' camera preview on (`asked` is `on`) or off; marks it done with whether the one before still ran.
fn switch_preview(
    desktop: &gpui::Entity<Desktop>,
    dir: &Path,
    before: Option<teams_ui::effects::PreviewSession>,
    asked: &str,
    cx: &App,
) -> Option<teams_ui::effects::PreviewSession> {
    let still = before.map(|session| session.running());
    let preview = (asked == "on")
        .then(|| {
            let settings = desktop.read(cx).settings().clone();
            settings
                .read(cx)
                .camera_preview()
                .map(teams_ui::effects::CameraPreview::start)
        })
        .flatten();
    let said = if preview.is_some() { "preview-on" } else { "preview-off" };
    let _ = fs::write(dir.join(said), format!("running before: {still:?}"));
    preview
}

/// The video effect `asked` (`blur`, else none), through the settings model as the video effects pane chooses it.
fn choose_effect(desktop: &gpui::Entity<Desktop>, asked: &str, cx: &mut App) {
    let effect = if asked == "blur" {
        VideoEffect::Blur
    } else {
        VideoEffect::None
    };
    let settings = desktop.read(cx).settings().clone();
    settings.update(cx, |model, cx| {
        model.change(|settings| settings.video_effect = effect, cx);
    });
}

/// Once the parent writes [`QUIT_TRIGGER`] in the sandbox dir: the engine shut down, then the app quits.
fn quit_when_asked(cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let trigger = PathBuf::from(dir).join(QUIT_TRIGGER);
    cx.spawn(async move |cx: &mut AsyncApp| {
        while !trigger.exists() {
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        cx.update(|cx| {
            app::quit(cx);
        });
    })
    .detach();
}
