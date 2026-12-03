//! QA of task 1264 (round 1), in the UI sandbox on the mock: the GPU model of the background blur over calls of some
//! minutes. cubecl's channel threads (`DSU-*`, `DSD-*`) and their clients park in place of a spin, so a lost wake-up
//! would freeze the blur or stall the app. The parent runs the mock chat service with its calling service, its Trouter
//! and its media, and one UI sandbox with its private PipeWire and its test pattern camera. In the sandbox this test
//! runs again as lab account a's app (`ngteams::app::launch` over an engine on the mock), with Blur chosen in its
//! settings and its control socket on. Each `camera-stats` is an `ngteamsctl --json camera-stats` run in the parent
//! (`teams_ctl::cli::run` on a's socket). The user presses the call window's keys: Ctrl+Shift+O (camera), Ctrl+Shift+H
//! (Leave).
//!
//! - a places the test call from the settings' Calls page and turns its camera on with blur: the app has GPU threads.
//!   With no GPU it fails, unless `QA_MODEL_RUN_SKIP_GPU=1` (CI has no GPU): then it leaves the call, says so and
//!   passes.
//! - For `QA_MODEL_RUN_MINUTES` (3 if not set): each camera window has model runs, a busy `gpu` CPU row, no dropped
//!   frame, and the self view continues.
//! - Blur turns off and on 20 times quickly, Smoother edges off and on 10 times quickly, then each stays: after each,
//!   a whole window with model runs (the `refine` stage does work only with Smoother edges on) and the self view
//!   continues.
//! - The camera turns off and on 3 times quickly, then off for 5 s (the GPU threads use almost no CPU) and on: a whole
//!   window with model runs.
//! - a leaves the call with blur on: the GPU threads use almost no CPU, and the app answers. A second test call
//!   connects, its camera on with blur: a whole window with model runs. a leaves it, and quits cleanly.
//!
//! With `QA_MODEL_RUN_EVIDENCE` set, the parent copies the screenshots, each `camera-stats` answer and its notes to
//! that directory. Every name, id and text is made up.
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
#[path = "../window.rs"]
mod support;
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::Value;
use support::Alias;
use support::display_name;
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_ctl::Env;
use teams_ctl::cli::{self, Cli};
use teams_ctl::protocol::CameraStats;
use teams_media::devices::Devices;
use teams_media::devices::pipewire::{PipeWireDevices, Reach};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::session::SessionConfig;
use teams_media::tone::Tone;
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, ECHO, LAB_A, TENANT};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::Desktop;
use teams_ui::settings::{Settings, VideoEffect};
use teams_ui::settings_view::{Page, SettingsView};
use teams_ui::sounds::SoundBoard;
use teams_ui::view::Root;
use teams_ui::{Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{Modifier, VirtualInput};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

const CHILD_ENV: &str = "QA_MODEL_RUN_CHILD";
const TRACE_FD_ENV: &str = "QA_MODEL_RUN_TRACE_FD";
const ORIGIN_ENV: &str = "QA_MODEL_RUN_ORIGIN";
const TROUTER_ENV: &str = "QA_MODEL_RUN_TROUTER";
const RELAY_ENV: &str = "QA_MODEL_RUN_RELAY";
const IC3_ENV: &str = "QA_MODEL_RUN_IC3";
const SKYPE_ENV: &str = "QA_MODEL_RUN_SKYPE";
const DIR_ENV: &str = "QA_MODEL_RUN_DIR";
/// A directory for the screenshots, the `camera-stats` answers and the notes.
const EVIDENCE_ENV: &str = "QA_MODEL_RUN_EVIDENCE";
/// How long the first call runs with blur on, in minutes.
const MINUTES_ENV: &str = "QA_MODEL_RUN_MINUTES";
const MINUTES: u64 = 3;
/// Set to `1`, a run with no GPU says so and passes after call 1 (CI has no hardware GPU); not set, it fails.
const SKIP_GPU_ENV: &str = "QA_MODEL_RUN_SKIP_GPU";
/// The longest time from the first frame of call 1 to the app's GPU threads.
const GPU_START: Duration = Duration::from_secs(10);
/// The least share of a core the `gpu` CPU row shows in a window with model runs on the GPU (about 30% at 30 fps);
/// 0 means the model fell back to the CPU while the GPU threads stayed.
const GPU_BUSY: u32 = 1;
/// The name of a's control socket in its dir.
const SOCKET: &str = "ctl.sock";
/// The camera loop's window (`teams_media::video::timings::PERIOD`).
const PERIOD: Duration = Duration::from_secs(10);
/// The longest time an `ngteamsctl` run may take: more means that the app does not answer.
const CTL_ANSWER: Duration = Duration::from_secs(5);
/// The quick changes: how many, and the time between two of them.
const BLUR_TOGGLES: usize = 20;
const EDGE_TOGGLES: usize = 10;
const CAMERA_TOGGLES: usize = 3;
const QUICK: Duration = Duration::from_millis(300);
/// A refine stage that takes this long or longer refined the edge (about 200 ms a frame in a test build); with
/// Smoother edges off it takes less than 1 µs.
const REFINED_US: u64 = 1_000;
/// The files in the sandbox dir the parent writes to have the child quit, change a setting, or show the settings.
const QUIT_TRIGGER: &str = "quit";
const CHANGE_TRIGGER: &str = "change";
const SETTINGS_TRIGGER: &str = "settings";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// The longest time from the camera key to the self view, and from the quit request to the exit.
const CAMERA_START: Duration = Duration::from_secs(10);
const EXIT: Duration = Duration::from_secs(15);
/// How long the camera stays off between its runs.
const IDLE: Duration = Duration::from_secs(5);
/// The most of a core the GPU threads may use while no frame comes.
const IDLE_SHARE: f64 = 1.0;
/// The frames the self view must present after each change, and in each window of the long run.
const PRESENTED: u64 = 30;
const CONTINUES: u64 = 10;
/// The longest wait for those frames: with blur on the self view presents about 3 frames a second, slower under load.
const FRAMES_WAIT: Duration = Duration::from_secs(180);
/// The app traces a key's call action when it handles the key, so no trace in this time means no window got the key.
const KEY_HANDLED: Duration = Duration::from_secs(5);
const KEY_TRIES: usize = 3;
/// The longest time the child takes to read a trigger file.
const TRIGGER_READ: Duration = Duration::from_secs(10);
/// a's screen: the main window and the call window side by side.
const SCREEN: (u32, u32) = (2048, 800);
const SIDE_BY_SIDE: &str = "layout {\n    gaps 0\n    default-column-width { proportion 0.5; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\n";

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var_os(CHILD_ENV).is_some() {
        child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa model run call window: {error}");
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

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: SIDE_BY_SIDE,
        pipewire: Some(ui_sandbox::pipewire::PipeWireOptions {
            tone: Tone {
                hz: 440.0,
                amplitude: 0.5,
            },
            ..ui_sandbox::pipewire::PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa model run call window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let dir = tempfile::tempdir()?;
    let relay = mock.start_media(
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
    let mut a = AppUnderTest::start(&sandbox, &lab, &mock)?;
    let mut user = User {
        keys: sandbox.input()?,
        sandbox: &sandbox,
        socket: lab.dir.join("a").join(SOCKET),
        notes: Vec::new(),
    };
    let outcome = model_runs_in_calls(&mut user, &mut a);
    if outcome.is_err() {
        let _ = user.shot("qa1264-failed.png");
        let _ = user.shot_screen("qa1264-failed-screen.png");
    }
    let outcome = outcome.map_err(|error| {
        format!(
            "{error}\n--- a: {}\n--- sandbox{}",
            a.running.fail(&"killed"),
            sandbox.logs()
        )
    });
    user.keep_notes();
    let last_call = outcome?;
    let exit = a.quit(&sandbox)?;
    user.note(format!(
        "quit with blur on after call {last_call} ended: exited cleanly {exit:?} after the request"
    ));
    user.keep_notes();
    drop(trouter);
    say("qa model run call window: ok");
    Ok(())
}

/// The calls with the checks; returns the number of the last call (1 with no GPU).
fn model_runs_in_calls(user: &mut User<'_>, a: &mut AppUnderTest) -> SandboxResult<u8> {
    a.trace.wait_for("status", "connected")?;
    a.trace.wait_for("calling", "registered")?;
    test_call(user, a, 1)?;
    if !a.has_gpu_threads() {
        let what = "no DSU-/DSD- thread in the app: the segmentation runs on the CPU, not on the GPU";
        if std::env::var(SKIP_GPU_ENV).is_ok_and(|value| value == "1") {
            user.note(format!("{what}: {SKIP_GPU_ENV}=1, so the GPU checks do not run"));
            a.leave(user)?;
            return Ok(1);
        }
        return Err(format!("{what} (set {SKIP_GPU_ENV}=1 only on a host with no GPU)").into());
    }
    user.shot("qa1264-call1-blur.png")?;
    long_run(user, a)?;
    user.shot("qa1264-call1-after-minutes.png")?;
    for _ in 0..BLUR_TOGGLES {
        user.change("none")?;
        thread::sleep(QUICK);
        user.change("blur")?;
        thread::sleep(QUICK);
    }
    settled(
        user,
        a,
        1,
        &format!("blur off and on {BLUR_TOGGLES} times"),
        Edges::Smooth,
    )?;
    user.shot("qa1264-after-blur-toggles.png")?;
    for _ in 0..EDGE_TOGGLES {
        user.change("smooth-off")?;
        thread::sleep(QUICK);
        user.change("smooth-on")?;
        thread::sleep(QUICK);
    }
    settled(
        user,
        a,
        1,
        &format!("Smoother edges off and on {EDGE_TOGGLES} times"),
        Edges::Smooth,
    )?;
    user.change("smooth-off")?;
    settled(user, a, 1, "Smoother edges off", Edges::Hard)?;
    user.shot("qa1264-smoother-edges-off.png")?;
    user.change("smooth-on")?;
    settled(user, a, 1, "Smoother edges on again", Edges::Smooth)?;
    user.shot("qa1264-smoother-edges-on.png")?;
    camera_off_and_on(user, a)?;
    user.shot("qa1264-camera-again.png")?;
    user.ctrl_shift('h')?;
    a.in_call(&["test-call", "ended", "hung-up"])?;
    idle_after(user, a, "call 1 ended with blur on")?;
    user.shot("qa1264-call1-ended.png")?;
    test_call(user, a, 2)?;
    settled(user, a, 2, "test call 2", Edges::Smooth)?;
    // The main window can take the keyboard from a second call window (Q1 of QA 1226), so this shot is of the full screen.
    user.shot_screen("qa1264-call2-blur.png")?;
    a.leave(user)?;
    idle_after(user, a, "call 2 ended with blur on")?;
    user.shot_screen("qa1264-call2-ended.png")?;
    Ok(2)
}

/// Call 1 for [`MINUTES_ENV`] minutes with the camera and blur on: each whole window has model runs on the GPU, and the
/// self view continues.
fn long_run(user: &mut User<'_>, a: &mut AppUnderTest) -> SandboxResult {
    let minutes = std::env::var(MINUTES_ENV)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(MINUTES);
    let start = Instant::now();
    let mut window = 0;
    while start.elapsed() < Duration::from_secs(minutes * 60) {
        window += 1;
        let what = format!("minute {}, window {window}", start.elapsed().as_secs() / 60);
        let stats = user.window_after(&format!("long-{window:02}"), Instant::now())?;
        let told = gpu_window(&stats, &what, Edges::Smooth)?;
        let more = a.presents_more(1, CONTINUES, &what)?;
        user.note(format!("{what}: {told}; {CONTINUES} more self view frames in {more:?}"));
    }
    user.note(format!(
        "call 1 ran {:?} with blur on, {window} windows",
        start.elapsed()
    ));
    Ok(())
}

/// After a change in call `call`: the self view continues, and the next whole window has model runs on the GPU.
fn settled(user: &mut User<'_>, a: &mut AppUnderTest, call: u64, what: &str, edges: Edges) -> SandboxResult {
    let from = Instant::now();
    let more = a.presents_more(call, PRESENTED, what)?;
    let name = what.replace(' ', "-").to_lowercase();
    let stats = user.window_after(&name, from)?;
    let told = gpu_window(&stats, what, edges)?;
    user.note(format!("{what}: {PRESENTED} self view frames in {more:?}; {told}"));
    Ok(())
}

/// The camera off and on [`CAMERA_TOGGLES`] times quickly, then off for [`IDLE`] and on.
fn camera_off_and_on(user: &mut User<'_>, a: &mut AppUnderTest) -> SandboxResult {
    for round in 1..=CAMERA_TOGGLES {
        user.ctrl_shift('o')?;
        a.self_view("hidden")?;
        thread::sleep(QUICK);
        user.ctrl_shift('o')?;
        a.self_view("shown")?;
        user.note(format!("camera off and on #{round}: the self view came again"));
        thread::sleep(QUICK);
    }
    user.ctrl_shift('o')?;
    a.self_view("hidden")?;
    let idle = a.gpu_share(IDLE);
    user.note(format!(
        "camera off, blur on, {IDLE:?}: the GPU threads use {idle:.1}% of a core"
    ));
    if idle > IDLE_SHARE {
        return Err(format!("camera off: the GPU threads use {idle:.1}% of a core").into());
    }
    let start = Instant::now();
    user.ctrl_shift('o')?;
    a.self_view("shown")?;
    let shown = start.elapsed();
    user.note(format!("camera on after {IDLE:?} off: the self view came in {shown:?}"));
    if shown > CAMERA_START {
        return Err(format!("camera on: the self view came in {shown:?}").into());
    }
    settled(
        user,
        a,
        1,
        &format!("the camera off and on {} times", CAMERA_TOGGLES + 1),
        Edges::Smooth,
    )
}

/// After a call ended: the GPU threads use almost no CPU, and the app answers `ngteamsctl`.
fn idle_after(user: &mut User<'_>, a: &AppUnderTest, what: &str) -> SandboxResult {
    thread::sleep(Duration::from_secs(1));
    let idle = a.gpu_share(IDLE);
    let answer = user.ngteamsctl(&["--json", "camera-stats"], &what.replace(' ', "-"))?;
    user.note(format!(
        "{what}, {IDLE:?}: the GPU threads use {idle:.1}% of a core; camera-stats answered ({} bytes)",
        answer.len()
    ));
    if idle > IDLE_SHARE {
        return Err(format!("{what}: the GPU threads use {idle:.1}% of a core").into());
    }
    Ok(())
}

/// The edge that the effect must have: refined (Smoother edges on) or not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edges {
    Smooth,
    Hard,
}

/// A whole window with blur on the GPU: model runs, a busy `gpu` CPU row, no dropped frame, and a `refine` stage that does
/// work only with Smoother edges on. A line that tells the window.
fn gpu_window(stats: &CameraStats, what: &str, edges: Edges) -> SandboxResult<String> {
    let stage = |name: &str| stats.stages.iter().find(|stage| stage.stage == name);
    let cpu = |name: &str| stats.cpu.iter().find(|cpu| cpu.threads == name).map(|cpu| cpu.percent);
    let Some(model) = stage("model").filter(|model| model.count > 0) else {
        return Err(format!("{what}: no model run in the window: {stats:?}").into());
    };
    let gpu = cpu("gpu").unwrap_or(0);
    if gpu < GPU_BUSY {
        return Err(format!("{what}: the GPU threads did no work: the model runs on the CPU: {stats:?}").into());
    }
    if stats.dropped != 0 {
        return Err(format!("{what}: {} frames dropped: {stats:?}", stats.dropped).into());
    }
    // with Smoother edges off the refine stage is still timed, but it does no work
    let refined = stage("refine").is_some_and(|refine| refine.mean_us >= REFINED_US);
    let skipped = stage("refine").is_none_or(|refine| refine.max_us < REFINED_US);
    if (edges == Edges::Smooth && !refined) || (edges == Edges::Hard && !skipped) {
        return Err(format!("{what}: the refine stage does not agree with Smoother edges: {stats:?}").into());
    }
    Ok(format!(
        "window {} ms, {} frames, 0 dropped, {} adapted, {} model runs (mean {} us, p95 {} us, max {} us), CPU gpu {gpu}% \
         segmentation {}% camera {}%",
        stats.window_ms,
        stats.frames,
        stats.adapted,
        model.count,
        model.mean_us,
        model.p95_us,
        model.max_us,
        cpu("segmentation").unwrap_or(0),
        cpu("camera").unwrap_or(0),
    ))
}

/// a's test call `number`, from the settings' Calls page: connected, the camera turned on, the self view presented.
fn test_call(user: &mut User<'_>, a: &mut AppUnderTest, number: u64) -> SandboxResult {
    user.ask_settings("calls")?;
    a.trace.wait_for("settings", "opened")?;
    let start = Instant::now();
    user.ask_settings("test-call")?;
    a.in_call(&["test-call", "connected"])?;
    a.call_window_opened(usize::try_from(number)?)?;
    user.note(format!("test call {number}: connected in {:?}", start.elapsed()));
    let start = Instant::now();
    a.camera_asked(user)?;
    a.in_call(&["test-call", "camera-on"])?;
    a.self_view("shown")?;
    let shown = start.elapsed();
    a.presents_more(number, PRESENTED, &format!("test call {number}'s self view"))?;
    user.note(format!(
        "test call {number}: camera on with blur, the self view came in {shown:?}, {PRESENTED} frames in {:?}",
        start.elapsed()
    ));
    if shown > CAMERA_START {
        return Err(format!("test call {number}: the self view came in {shown:?}").into());
    }
    Ok(())
}

/// The user at a's sandbox: its keyboard, and what the run noted.
struct User<'a> {
    keys: VirtualInput,
    sandbox: &'a Sandbox,
    socket: PathBuf,
    notes: Vec<String>,
}

impl User<'_> {
    fn ctrl_shift(&mut self, key: char) -> SandboxResult {
        let (code, _) = self.keys.keymap().key_for(key).ok_or("not on the US keymap")?;
        self.keys.key_with(&[Modifier::Ctrl, Modifier::Shift], code)
    }

    /// One `ngteamsctl` run on a's socket, which must exit 0 in [`CTL_ANSWER`]: its stdout, kept as `<name>.txt` in the
    /// evidence.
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
        if took > CTL_ANSWER {
            return Err(format!("ngteamsctl {args:?} took {took:?}: the app does not answer").into());
        }
        if code != 0 || !err.is_empty() {
            return Err(format!("ngteamsctl {args:?} exited {code}: {out}{err}").into());
        }
        Ok(out)
    }

    /// The first camera window that closed wholly after `from`, kept as `camstats-<name>.txt`.
    fn window_after(&self, name: &str, from: Instant) -> SandboxResult<CameraStats> {
        let deadline = Instant::now() + PERIOD * 4;
        loop {
            thread::sleep(Duration::from_secs(2));
            let json = self.ngteamsctl(&["--json", "camera-stats"], &format!("camstats-{name}"))?;
            if let Some(stats) = json_stats(&json)? {
                let ended = Instant::now().checked_sub(Duration::from_millis(stats.age_ms));
                let started = ended.and_then(|ended| ended.checked_sub(Duration::from_millis(stats.window_ms)));
                if started.is_some_and(|started| started >= from) {
                    return Ok(stats);
                }
            }
            if Instant::now() > deadline {
                return Err(format!("{name}: no whole camera window after {:?}: {json}", from.elapsed()).into());
            }
        }
    }

    /// Has the child change its settings, as the settings view does: `blur`, `none`, `smooth-on` or `smooth-off`.
    fn change(&self, what: &str) -> SandboxResult {
        trigger(self.sandbox, CHANGE_TRIGGER, what)
    }

    fn ask_settings(&self, what: &str) -> SandboxResult {
        trigger(self.sandbox, SETTINGS_TRIGGER, what)
    }

    fn note(&mut self, line: String) {
        say(&line);
        self.notes.push(line);
    }

    /// Screenshots the focused window into `target/ui-shots/` and the evidence directory.
    fn shot(&self, name: &str) -> SandboxResult {
        self.keep_shot(name, true)
    }

    /// Screenshots the full screen into `target/ui-shots/` and the evidence directory.
    fn shot_screen(&self, name: &str) -> SandboxResult {
        self.keep_shot(name, false)
    }

    fn keep_shot(&self, name: &str, focused: bool) -> SandboxResult {
        thread::sleep(Duration::from_millis(800));
        let png = self.sandbox.screenshot(name, focused)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        fs::copy(&png, dir.join(name))?;
        if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
            fs::create_dir_all(&evidence)?;
            fs::copy(&png, Path::new(&evidence).join(name))?;
        }
        Ok(())
    }

    fn keep_notes(&self) {
        if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
            let _ = fs::create_dir_all(&evidence);
            let _ = fs::write(
                Path::new(&evidence).join("qa1264-notes.txt"),
                self.notes.join("\n") + "\n",
            );
        }
    }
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

/// Keeps `text` as `name` in the evidence dir, if it is set.
fn keep_text(name: &str, text: &str) {
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) {
        let _ = fs::create_dir_all(&evidence);
        let _ = fs::write(evidence.join(name), text);
    }
}

fn trigger(sandbox: &Sandbox, name: &str, what: &str) -> SandboxResult {
    let staged = sandbox.path(&format!("{name}.staged"));
    fs::write(&staged, what)?;
    let path = sandbox.path(name);
    fs::rename(&staged, &path)?;
    let start = Instant::now();
    while path.exists() {
        if start.elapsed() > TRIGGER_READ {
            return Err(format!("the app didn't read the {name} trigger {what:?}").into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Where the child reaches the mock.
struct MockLab {
    origin: String,
    trouter: String,
    relay: String,
    dir: PathBuf,
}

/// The child app in its sandbox: its process and its trace.
struct AppUnderTest {
    running: Running,
    trace: TraceReader,
}

impl AppUnderTest {
    fn start(sandbox: &Sandbox, lab: &MockLab, mock: &ChatServiceMock) -> SandboxResult<Self> {
        let dir = lab.dir.join("a");
        fs::create_dir_all(&dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = mock.token(LAB_A).ok_or("the mock's token")?;
        let skype = mock.skypetoken(LAB_A).ok_or("the mock's skypetoken")?;
        let own = dir.to_string_lossy().into_owned();
        let child = sandbox.spawn_with_fds(
            &std::env::current_exe()?,
            &[],
            &[
                (CHILD_ENV, "a"),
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
        let mut running = Running::new(child)?;
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
        Ok(Self {
            running,
            trace: TraceReader::start(reader),
        })
    }

    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult<Value> {
        self.trace.next_where(&format!("in-call shown {kinds:?}"), |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })
    }

    /// Presses the camera key until the app asks for the camera, at most [`KEY_TRIES`] times.
    fn camera_asked(&mut self, user: &mut User<'_>) -> SandboxResult {
        for _ in 0..KEY_TRIES {
            user.ctrl_shift('o')?;
            let asked = self.trace.next_within(KEY_HANDLED, "call asked camera", |line| {
                line["view"] == "call" && line["change"] == "asked" && strings(line, "kinds") == ["camera"]
            });
            if asked.is_ok() {
                return Ok(());
            }
            // a key pressed while the focus moves to a new call window (Q1) can reach no window
            user.note("the camera key reached no window: pressed again".to_owned());
        }
        Err(format!("the camera key reached no window in {KEY_TRIES} tries").into())
    }

    /// Presses the Leave key until the call ends, at most [`KEY_TRIES`] times.
    fn leave(&mut self, user: &mut User<'_>) -> SandboxResult {
        for _ in 0..KEY_TRIES {
            user.ctrl_shift('h')?;
            let ended = self.trace.next_within(KEY_HANDLED, "the call ended", |line| {
                line["view"] == "in-call"
                    && line["change"] == "shown"
                    && ["test-call", "ended", "hung-up"]
                        .iter()
                        .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
            });
            if ended.is_ok() {
                return Ok(());
            }
            // a key pressed while the main window has the keyboard (Q1 of QA 1226) reaches no call window
            user.note("the Leave key reached no call window: pressed again".to_owned());
        }
        Err(format!("the Leave key reached no call window in {KEY_TRIES} tries").into())
    }

    /// Waits until the trace told `count` `call-window opened` lines in all.
    fn call_window_opened(&mut self, count: usize) -> SandboxResult {
        let is = |line: &Value| line["view"] == "call-window" && line["change"] == "opened";
        while self.trace.catch_up().iter().filter(|line| is(line)).count() < count {
            self.trace.next_where(&format!("call-window opened #{count}"), is)?;
        }
        Ok(())
    }

    /// Waits for the self view's next `video-tile <change>` line.
    fn self_view(&mut self, change: &str) -> SandboxResult {
        self.trace.next_where(&format!("the self view {change}"), |line| {
            line["view"] == "video-tile" && line["change"] == change && strings(line, "kinds") == ["self"]
        })?;
        Ok(())
    }

    /// Waits until the self view of call `call` presented `more` frames after its first traced count from now; the time
    /// it took.
    fn presents_more(&mut self, call: u64, more: u64, what: &str) -> SandboxResult<Duration> {
        let frames = |line: &Value| {
            (line["view"] == "video-tile"
                && line["change"] == "presented"
                && line["call"] == call
                && strings(line, "kinds") == ["self"])
            .then(|| line["frames"].as_u64())
            .flatten()
        };
        // the tile traces its count only now and then: the first count from now can hold frames from before the change
        self.trace.catch_up();
        let start = Instant::now();
        let first = self
            .trace
            .next_within(FRAMES_WAIT, &format!("{what}: the first frame count"), |line| {
                frames(line).is_some()
            })?;
        let first = frames(&first).unwrap_or(0);
        self.trace.next_within(
            FRAMES_WAIT.saturating_sub(start.elapsed()),
            &format!("{what}: {more} more frames presented"),
            |line| frames(line).is_some_and(|count| count >= first + more),
        )?;
        Ok(start.elapsed())
    }

    /// The CPU time so far of each of the app's GPU runtime threads (`DSU-*`, `DSD-*`), ns.
    fn gpu_threads(&self) -> Vec<u64> {
        let tasks = PathBuf::from(format!("/proc/{}/task", self.running.pid()));
        fs::read_dir(tasks)
            .into_iter()
            .flatten()
            .filter_map(|task| {
                let path = task.ok()?.path();
                let name = fs::read_to_string(path.join("comm")).ok()?;
                (name.starts_with("DSU-") || name.starts_with("DSD-")).then_some(())?;
                fs::read_to_string(path.join("schedstat"))
                    .ok()?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .collect()
    }

    /// Whether the app has GPU runtime threads within [`GPU_START`].
    fn has_gpu_threads(&self) -> bool {
        let start = Instant::now();
        while self.gpu_threads().is_empty() {
            if start.elapsed() > GPU_START {
                return false;
            }
            thread::sleep(Duration::from_millis(200));
        }
        true
    }

    /// The share of a core the GPU threads use over `stretch`, in percent.
    fn gpu_share(&self, stretch: Duration) -> f64 {
        let before: u64 = self.gpu_threads().iter().sum();
        thread::sleep(stretch);
        let after: u64 = self.gpu_threads().iter().sum();
        Duration::from_nanos(after.saturating_sub(before)).as_secs_f64() * 100.0 / stretch.as_secs_f64()
    }

    /// Asks the app to quit and waits for it to exit cleanly; the time it took.
    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult<Duration> {
        let start = Instant::now();
        fs::write(sandbox.path(QUIT_TRIGGER), "")?;
        self.running
            .line_where(EXIT, |line| line == "quit")
            .map_err(|error| self.running.fail(&format!("didn't quit: {error:?}")))?;
        let (status, stderr) = self.running.finish(EXIT)?;
        let took = start.elapsed();
        if !status.success() {
            return Err(format!("exited {status}: {stderr}").into());
        }
        if took > EXIT {
            return Err(format!("exited {took:?} after the request").into());
        }
        Ok(took)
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
        self.next_within(WAIT, what, found)
    }

    fn next_within(&mut self, within: Duration, what: &str, found: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| {
                let told: Vec<_> = self.seen.iter().filter(|line| line["view"] != "video-tile").collect();
                format!("no trace line {what}; seen (but the video tiles) {told:?}")
            })?;
            let hit = found(&line);
            self.seen.push(line.clone());
            if hit {
                return Ok(line);
            }
        }
    }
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

// --- the child ---

/// The mock's made-up tokens; they never run out in a test.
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

/// a's engine on the mock, its calls' media on `devices`, relayed through the mock's TURN server.
fn engine(devices: Arc<dyn Devices + Send + Sync>, feed: VideoFeed, dir: &Path) -> SandboxResult<EngineHandle> {
    let tokens = Arc::new(Tokens {
        ic3: env(IC3_ENV)?,
        skypetoken: env(SKYPE_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let tracker = Arc::new(teams_call::Tracker::new(Mri::new(LAB_A)));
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
    let name = display_name("bot-a@lab.example.test").to_owned();
    let identity = Identity {
        mri: Mri::new(LAB_A),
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
    Ok(engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?)
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    let pipewire = Arc::new(PipeWireDevices::connect(Reach::Sandbox)?);
    let devices: Arc<dyn Devices + Send + Sync> = pipewire.clone();
    let feed = VideoFeed::new();
    let engine = engine(Arc::clone(&devices), feed.clone(), &dir)?;
    let first = support::started(Alias::A, engine)?;
    let runner = support::runner(&dir)?;
    let settings = SettingsFile::new(dir.join("settings.toml"));
    let mut opened = Settings {
        selected_chat: Some(AB_CHAT.to_owned()),
        video_effect: VideoEffect::Blur,
        ..Settings::default()
    };
    opened.appearance.follow_system = false;
    opened.appearance.theme = teams_ui::theme::LIGHT_KEY;
    settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
    let ringer: Arc<dyn Ringer> = Arc::new(SoundBoard::new(devices));
    let ctl = Some(dir.join(SOCKET));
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
                change_when_asked(launched.desktop.clone(), cx);
                settings_when_asked(launched.desktop, cx);
                quit_when_asked(cx);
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

/// Each time the parent writes `name` in the sandbox dir: its text, given to `act` on the app's thread.
fn when_asked(name: &'static str, cx: &mut App, act: impl Fn(&str, &mut AsyncApp) + 'static) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let trigger = PathBuf::from(dir).join(name);
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(asked) = fs::read_to_string(&trigger) else {
                continue;
            };
            let _ = fs::remove_file(&trigger);
            act(&asked, cx);
        }
    })
    .detach();
}

/// The video effect or its Smoother edges changed through the settings model, as the settings view changes them.
fn change_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    when_asked(CHANGE_TRIGGER, cx, move |asked, cx| {
        let asked = asked.to_owned();
        cx.update(|cx| {
            let settings = desktop.read(cx).settings().clone();
            settings.update(cx, |model, cx| {
                model.change(
                    |settings| match asked.as_str() {
                        "blur" => settings.video_effect = VideoEffect::Blur,
                        "none" => settings.video_effect = VideoEffect::None,
                        "smooth-on" => settings.smooth_edges = true,
                        "smooth-off" => settings.smooth_edges = false,
                        _ => say("an unknown change ask"),
                    },
                    cx,
                );
            });
        });
    });
}

/// The shell shows the settings' Calls page, or its settings view's "Make a test call" is pressed.
fn settings_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    when_asked(SETTINGS_TRIGGER, cx, move |asked, cx| {
        let Some(window) = cx.update(|cx| desktop.read(cx).window()) else {
            say("no window");
            return;
        };
        let _ = window.update(cx, |kit, window, cx| {
            let Some(shell) = kit
                .view()
                .clone()
                .downcast::<Root>()
                .ok()
                .and_then(|root| root.read(cx).shell_in(cx).cloned())
            else {
                return;
            };
            let view = shell.read(cx).settings_view().clone();
            match asked {
                "calls" => shell.update(cx, |shell, cx| shell.open_settings_page(Page::Calls, window, cx)),
                "test-call" => view.update(cx, SettingsView::make_test_call),
                _ => say("an unknown settings ask"),
            }
        });
    });
}

/// Once the parent writes [`QUIT_TRIGGER`] in the sandbox dir: the app quits.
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
