//! QA of task 1229 (round 1), in the UI sandbox: the self view of a camera that sends packed 24-bit RGB or BGR, which
//! libyuv converts to I420 (`RAWToI420`, `RGB24ToI420`). The parent runs the mock chat service with its calling
//! service, its Trouter and its media (a loopback TURN server). For each camera form it starts a UI sandbox whose
//! private PipeWire camera sends the sandbox's still colour chart (`ui_sandbox::pipewire::chart`) packed in that byte
//! order, and runs this test again in it as lab account a's app (`ngteams::app::launch` over an engine on the mock).
//!
//! The forms: `rgb-720p` and `bgr-720p` (1280x720), `rgb-odd` and `bgr-odd` (641x481: odd sides, so a row is 1923 bytes
//! and the conversion drops the last column and row). In each, a places the test call from the settings' Calls page and
//! turns its camera on (Ctrl+Shift+O). The call window is screenshotted in Teams Light and Teams Dark, each with the
//! background as it is and blurred (the camera turned off and on again after each change). In each shot, the test finds
//! the chart's 4x2 grid in the self view and looks at the middle of each cell: at least a quarter of its pixels (the
//! "You" label covers part of one) must be within [`NEAR`] levels of the patch's colour, the mean of those pixels
//! within [`PATCH_OFF`] levels of it, and the patches on average within [`MEAN_OFF`] levels. A swap of red and blue
//! moves the red and blue patches by more than 100 levels; the grid's aspect in a shot without blur must match the
//! camera's.
//!
//! Screenshots go to `target/ui-shots/qa1229-*.png` and, with `QA_RGB_EVIDENCE` set, to that directory too.
//! `QA_RGB_FORMS` runs only the named forms (comma-separated; an unknown name fails). Every name, id and text is
//! made up.
//!
//! Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::ops::Range;
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use gpui::{App, AsyncApp, WindowingModes};
use image::{GenericImageView as _, RgbImage};
use ngteams::app::{self, Launch};
#[path = "../window.rs"]
mod support;
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use support::Alias;
use support::display_name;
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_media::devices::Devices;
use teams_media::devices::file::PatternCamera;
use teams_media::devices::pipewire::{PipeWireDevices, Reach};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::session::SessionConfig;
use teams_media::tone::Tone;
use teams_mock::{CHAT_BASE, ChatServiceMock, ECHO, LAB_A, TENANT};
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
use ui_sandbox::pipewire::chart::{Order, PATCHES};
use ui_sandbox::pipewire::{CameraForm, PipeWireOptions};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

/// Set in the child; unset in the parent.
const CHILD_ENV: &str = "QA_RGB_CHILD";
const TRACE_FD_ENV: &str = "QA_RGB_TRACE_FD";
const ORIGIN_ENV: &str = "QA_RGB_ORIGIN";
const TROUTER_ENV: &str = "QA_RGB_TROUTER";
const RELAY_ENV: &str = "QA_RGB_RELAY";
const IC3_ENV: &str = "QA_RGB_IC3";
const SKYPE_ENV: &str = "QA_RGB_SKYPE";
const DIR_ENV: &str = "QA_RGB_DIR";
const EVIDENCE_ENV: &str = "QA_RGB_EVIDENCE";
const FORMS_ENV: &str = "QA_RGB_FORMS";
/// The files in the sandbox dir the parent writes to have the child quit, open its settings or press "Make a test
/// call", or change its settings ([`CHANGE_DARK`], [`CHANGE_LIGHT`], [`CHANGE_BLUR`], [`CHANGE_NO_EFFECT`]).
const QUIT_TRIGGER: &str = "quit";
const SETTINGS_TRIGGER: &str = "settings";
const SETTINGS_CALLS: &str = "calls";
const SETTINGS_TEST_CALL: &str = "test-call";
const CHANGE_TRIGGER: &str = "change";
const CHANGE_DARK: &str = "dark";
const CHANGE_LIGHT: &str = "light";
const CHANGE_BLUR: &str = "blur";
const CHANGE_NO_EFFECT: &str = "no-effect";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// The frames the self view must have presented (traced at the first and every 30th).
const PRESENTED: u64 = 30;
/// A pixel shows a patch when each channel is within this many levels of the patch's colour.
const NEAR: u8 = 24;
/// The most levels a patch's mean may be off in any channel (at most 3 in a good run).
const PATCH_OFF: u8 = 6;
/// The most levels the patches' means may be off on average, each by its worst channel (about 2 in a good run).
const MEAN_OFF: usize = 4;
/// The most the chart's aspect in the self view may differ from the camera's, as a fraction.
const ASPECT_OFF: f64 = 0.05;

/// One camera form: its name, size and byte order.
struct Form {
    name: &'static str,
    width: u32,
    height: u32,
    order: Order,
}

const FORMS: [Form; 4] = [
    Form {
        name: "rgb-720p",
        width: 1280,
        height: 720,
        order: Order::Rgb,
    },
    Form {
        name: "bgr-720p",
        width: 1280,
        height: 720,
        order: Order::Bgr,
    },
    Form {
        name: "rgb-odd",
        width: 641,
        height: 481,
        order: Order::Rgb,
    },
    Form {
        name: "bgr-odd",
        width: 641,
        height: 481,
        order: Order::Bgr,
    },
];

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var_os(CHILD_ENV).is_some() {
        child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa rgb camera: {error}");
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

fn sandbox_options(form: &Form) -> SandboxOptions {
    SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        pipewire: Some(PipeWireOptions {
            camera: PatternCamera {
                width: form.width,
                height: form.height,
                fps: 15,
            },
            camera_form: CameraForm::Packed(form.order),
            ..PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    }
}

/// The forms `QA_RGB_FORMS` names, or all of them without it.
fn chosen() -> SandboxResult<Vec<&'static Form>> {
    let Ok(names) = std::env::var(FORMS_ENV) else {
        return Ok(FORMS.iter().collect());
    };
    let mut forms = Vec::new();
    for name in names.split(',').map(str::trim) {
        let form = FORMS.iter().find(|form| form.name == name);
        forms.push(form.ok_or_else(|| format!("{FORMS_ENV} names no form {name:?}"))?);
    }
    Ok(forms)
}

fn parent() -> SandboxResult {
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
    for form in chosen()? {
        let Some(sandbox) = sandbox_or_skip("qa rgb camera", &sandbox_options(form))? else {
            return Ok(());
        };
        let lab = MockLab {
            origin: mock.origin(),
            trouter: trouter.origin().to_owned(),
            relay: relay.to_string(),
            dir: dir.path().join(form.name),
        };
        say(&format!("form {}", form.name));
        let mut a = AppUnderTest::start(&sandbox, &lab, &mock)?;
        let outcome = self_views(&mut a, &sandbox, form);
        let outcome = outcome.map_err(|error| {
            format!(
                "{}: {error}\n--- a: {}\n--- the sandbox{}",
                form.name,
                a.running.fail(&"killed"),
                sandbox.logs()
            )
        });
        outcome?;
        a.quit(&sandbox)?;
    }
    drop(trouter);
    say("qa rgb camera: ok");
    Ok(())
}

/// The test call with the camera on, in each theme and effect: a shot of each, its patches checked.
fn self_views(a: &mut AppUnderTest, sandbox: &Sandbox, form: &Form) -> SandboxResult {
    let mut keys = sandbox.input()?;
    ask(sandbox, SETTINGS_TRIGGER, SETTINGS_CALLS)?;
    a.trace.wait_for("settings", "opened")?;
    ask(sandbox, SETTINGS_TRIGGER, SETTINGS_TEST_CALL)?;
    a.in_call(&["test-call", "connected"])?;
    ctrl_shift(&mut keys, 'o')?;
    a.in_call(&["test-call", "camera-on"])?;
    a.self_view_presented()?;
    for (theme, change) in [("light", CHANGE_LIGHT), ("dark", CHANGE_DARK)] {
        ask(sandbox, CHANGE_TRIGGER, change)?;
        for (effect, change) in [("no-blur", CHANGE_NO_EFFECT), ("blur", CHANGE_BLUR)] {
            ask(sandbox, CHANGE_TRIGGER, change)?;
            camera_again(a, &mut keys)?;
            let name = format!("qa1229-{}-{theme}-{effect}.png", form.name);
            let png = shot(sandbox, &name)?;
            let (patches, grid) = patches(&png)?;
            say(&format!("{name}: {patches}cells {}x{}", grid.step.0, grid.step.1));
            patches.check().map_err(|error| format!("{name}: {error}"))?;
            // the blur softens every edge of the chart (it has no person), so only a sharp shot shows its grid exactly
            if change == CHANGE_NO_EFFECT {
                check_aspect(&grid, form).map_err(|error| format!("{name}: {error}"))?;
            }
        }
    }
    ctrl_shift(&mut keys, 'h')?;
    a.in_call(&["test-call", "ended", "hung-up"])?;
    Ok(())
}

/// Turns the camera off and on again, so it starts with the settings' effect; waits for the self view.
fn camera_again(a: &mut AppUnderTest, keys: &mut VirtualInput) -> SandboxResult {
    ctrl_shift(keys, 'o')?;
    a.in_call(&["test-call", "camera-off"])?;
    ctrl_shift(keys, 'o')?;
    a.in_call(&["test-call", "camera-on"])?;
    a.self_view_presented()
}

/// Writes `what` into the trigger file `name` in the sandbox dir, at once.
fn ask(sandbox: &Sandbox, name: &str, what: &str) -> SandboxResult {
    let staged = sandbox.path(&format!("{name}.staged"));
    fs::write(&staged, what)?;
    fs::rename(&staged, sandbox.path(name))?;
    let until = Instant::now() + WAIT;
    while sandbox.path(name).exists() {
        if Instant::now() > until {
            return Err(format!("the child did not take {name} {what}").into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// What a shot shows in the middle of each cell of the chart: its patch, the pixels near the patch's colour, all the
/// pixels, and the mean of the near ones.
struct Patches(Vec<Patch>);

struct Patch {
    colour: [u8; 3],
    near: usize,
    pixels: usize,
    mean: [u8; 3],
}

impl Patch {
    /// The levels the mean is off in its worst channel.
    fn off(&self) -> u8 {
        self.mean
            .iter()
            .zip(self.colour)
            .map(|(seen, wanted)| seen.abs_diff(wanted))
            .max()
            .unwrap_or(u8::MAX)
    }
}

impl std::fmt::Display for Patches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for patch in &self.0 {
            let Patch {
                colour,
                near,
                pixels,
                mean,
            } = patch;
            write!(
                f,
                "{colour:?}: {near} of {pixels} px, mean {mean:?} ({} off); ",
                patch.off()
            )?;
        }
        Ok(())
    }
}

impl Patches {
    fn check(&self) -> SandboxResult {
        if let Some(patch) = self.0.iter().find(|patch| patch.near * 4 < patch.pixels) {
            return Err(format!(
                "the patch {:?} shows in only {} of {} px: {self}",
                patch.colour, patch.near, patch.pixels
            )
            .into());
        }
        if let Some(patch) = self.0.iter().find(|patch| patch.off() > PATCH_OFF) {
            return Err(format!("the patch {:?} is off by more than {PATCH_OFF}: {self}", patch.colour).into());
        }
        let total: usize = self.0.iter().map(|patch| usize::from(patch.off())).sum();
        if total > MEAN_OFF * self.0.len() {
            return Err(
                format!("the patches are off by {total} levels in all, more than {MEAN_OFF} each: {self}").into(),
            );
        }
        Ok(())
    }
}

fn near(pixel: [u8; 3], colour: [u8; 3]) -> bool {
    pixel
        .iter()
        .zip(colour)
        .all(|(seen, wanted)| seen.abs_diff(wanted) <= NEAR)
}

/// The chart in a shot: where its top-left cell starts and the step from one cell to the next.
#[derive(Clone, Copy)]
struct Grid {
    left: u32,
    top: u32,
    step: (u32, u32),
}

/// Finds the chart from its green, magenta and cyan patches, whose colours nothing else in the call window has.
fn grid(image: &RgbImage) -> SandboxResult<Grid> {
    let [top_row, bottom_row] = &PATCHES;
    let (green_columns, green_rows) = extent(image, top_row[1])?;
    let (magenta_columns, magenta_rows) = extent(image, bottom_row[1])?;
    let (cyan_columns, _) = extent(image, bottom_row[2])?;
    let lost = || {
        format!(
            "no 4x2 chart in the shot: green {green_columns:?} {green_rows:?}, magenta {magenta_columns:?} {magenta_rows:?}, cyan {cyan_columns:?}"
        )
    };
    let step_x = cyan_columns
        .start
        .checked_sub(magenta_columns.start)
        .filter(|step| *step > 0)
        .ok_or_else(lost)?;
    let step_y = magenta_rows
        .start
        .checked_sub(green_rows.start)
        .filter(|step| *step > 0)
        .ok_or_else(lost)?;
    let left = green_columns.start.checked_sub(step_x).ok_or_else(lost)?;
    if left + 4 * step_x > image.width() || green_rows.start + 2 * step_y > image.height() {
        return Err(lost().into());
    }
    Ok(Grid {
        left,
        top: green_rows.start,
        step: (step_x, step_y),
    })
}

/// Where a patch shows: the longest run of columns with at least half the most pixels near its colour that any column
/// has, then the same for the rows within those columns.
fn extent(image: &RgbImage, colour: [u8; 3]) -> SandboxResult<(Range<u32>, Range<u32>)> {
    let count = |columns: Range<u32>, rows: Range<u32>| {
        columns
            .flat_map(|x| rows.clone().map(move |y| (x, y)))
            .filter(|&(x, y)| near(image.get_pixel(x, y).0, colour))
            .count()
    };
    let by_column: Vec<usize> = (0..image.width()).map(|x| count(x..x + 1, 0..image.height())).collect();
    let columns = longest_run(&by_column);
    let by_row: Vec<usize> = (0..image.height()).map(|y| count(columns.clone(), y..y + 1)).collect();
    let rows = longest_run(&by_row);
    if columns.is_empty() || rows.is_empty() {
        return Err(format!("no patch {colour:?} in the shot").into());
    }
    Ok((columns, rows))
}

fn longest_run(counts: &[usize]) -> Range<u32> {
    let floor = (counts.iter().copied().max().unwrap_or(0) / 2).max(1);
    let (mut best, mut start) = (0..0, 0);
    for (at, count) in (0_u32..).zip(counts.iter().copied().chain([0])) {
        if count < floor {
            if at - start > best.end - best.start {
                best = start..at;
            }
            start = at + 1;
        }
    }
    best
}

/// The chart's cells (four wide, two high) keep the camera's aspect within [`ASPECT_OFF`].
fn check_aspect(grid: &Grid, form: &Form) -> SandboxResult {
    let shown = f64::from(grid.step.0 * 4) / f64::from(grid.step.1 * 2);
    let sent = f64::from(form.width) / f64::from(form.height);
    if (shown / sent - 1.0).abs() > ASPECT_OFF {
        return Err(format!("the chart shows at an aspect of {shown:.3}, the camera sends {sent:.3}").into());
    }
    Ok(())
}

fn patches(png: &Path) -> SandboxResult<(Patches, Grid)> {
    let image: RgbImage = image::open(png)?.into_rgb8();
    let found = grid(&image)?;
    let Grid { left, top, step } = found;
    let mut seen = Vec::new();
    for (row, colours) in (0_u32..).zip(&PATCHES) {
        for (column, colour) in (0_u32..).zip(colours) {
            let x = left + column * step.0 + step.0 / 4;
            let y = top + row * step.1 + step.1 / 4;
            seen.push(look(&image, (x, y, step.0 / 2, step.1 / 2), *colour));
        }
    }
    Ok((Patches(seen), found))
}

/// What the `(x, y, width, height)` part of a shot shows of `colour`.
fn look(image: &RgbImage, (x, y, width, height): (u32, u32, u32, u32), colour: [u8; 3]) -> Patch {
    let middle = image::imageops::crop_imm(image, x, y, width, height);
    let (mut near_count, mut sums) = (0_usize, [0_usize; 3]);
    for (_, _, pixel) in middle.pixels().filter(|(_, _, pixel)| near(pixel.0, colour)) {
        near_count += 1;
        for (sum, value) in sums.iter_mut().zip(pixel.0) {
            *sum += usize::from(value);
        }
    }
    Patch {
        colour,
        near: near_count,
        pixels: usize::try_from(u64::from(width) * u64::from(height)).unwrap_or(usize::MAX),
        mean: sums.map(|sum| u8::try_from(sum / near_count.max(1)).unwrap_or(u8::MAX)),
    }
}

/// Where the children reach the mock.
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
        fs::create_dir_all(&lab.dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = mock.token(LAB_A).ok_or("the mock's token")?;
        let skype = mock.skypetoken(LAB_A).ok_or("the mock's skypetoken")?;
        let own = lab.dir.to_string_lossy().into_owned();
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
        let running = Running::new(child)?;
        let mut app = Self {
            running,
            trace: TraceReader::start(reader),
        };
        app.running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| app.running.fail(&format!("no ready line: {error:?}")))?;
        app.trace.wait_for("status", "connected")?;
        app.trace.wait_for("calling", "registered")?;
        Ok(app)
    }

    /// Waits for an `in-call shown` line whose kinds hold every one of `kinds`.
    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult {
        let what = format!("in-call shown {kinds:?}");
        self.trace.next_where(&what, |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })?;
        Ok(())
    }

    /// Waits for the self view to present [`PRESENTED`] frames since the last wait.
    fn self_view_presented(&mut self) -> SandboxResult {
        self.trace.next_where("the self view presented", |line| {
            line["view"] == "video-tile"
                && line["change"] == "presented"
                && strings(line, "kinds") == ["self"]
                && line["frames"].as_u64().is_some_and(|frames| frames >= PRESENTED)
        })?;
        Ok(())
    }

    /// Asks the app to quit and waits for it to exit cleanly.
    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        fs::write(sandbox.path(QUIT_TRIGGER), "")?;
        self.running
            .line_where(WAIT, |line| line == "quit")
            .map_err(|error| self.running.fail(&format!("didn't quit: {error:?}")))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        if !status.success() {
            return Err(format!("exited {status}: {stderr}").into());
        }
        Ok(())
    }
}

/// The child's view trace, line by line as it comes.
struct TraceReader {
    lines: mpsc::Receiver<serde_json::Value>,
    seen: Vec<serde_json::Value>,
}

impl TraceReader {
    fn start(reader: io::PipeReader) -> Self {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or(serde_json::Value::String(line));
                let _ = sender.send(value);
            }
        });
        Self {
            lines,
            seen: Vec::new(),
        }
    }

    fn wait_for(&mut self, view: &str, change: &str) -> SandboxResult<serde_json::Value> {
        if let Some(line) = self
            .seen
            .iter()
            .find(|line| line["view"] == view && line["change"] == change)
        {
            return Ok(line.clone());
        }
        self.next_where(&format!("{view} {change}"), |line| {
            line["view"] == view && line["change"] == change
        })
    }

    fn next_where(
        &mut self,
        what: &str,
        found: impl Fn(&serde_json::Value) -> bool,
    ) -> SandboxResult<serde_json::Value> {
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

fn strings(line: &serde_json::Value, key: &str) -> Vec<String> {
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

/// Ctrl+Shift+`key` on the sandbox's keyboard.
fn ctrl_shift(input: &mut VirtualInput, key: char) -> SandboxResult {
    let (code, _) = input.keymap().key_for(key).ok_or("not on the US keymap")?;
    input.key_with(&[Modifier::Ctrl, Modifier::Shift], code)
}

/// Screenshots the focused window into `name` under `target/ui-shots/` (and the evidence dir, if set); its path.
fn shot(sandbox: &Sandbox, name: &str) -> SandboxResult<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    // the frames after the trace's line, and the theme's change drawn
    thread::sleep(Duration::from_secs(1));
    let png = sandbox.screenshot(name, true)?;
    let kept = dir.join(name);
    fs::copy(&png, &kept)?;
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
        fs::create_dir_all(&evidence)?;
        fs::copy(&png, Path::new(&evidence).join(name))?;
    }
    Ok(kept)
}

// --- the child ---

/// a's mock tokens: its `ic3` token and its skypetoken; they never run out in a test.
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

/// a's engine on the mock, with its calls' media on `devices`, relayed through the mock TURN server.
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
    let handle = engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?;
    Ok(handle)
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
    settings
        .save(&Settings::default())
        .map_err(|problem| format!("{problem:?}"))?;
    let ringer: Arc<dyn Ringer> = Arc::new(SoundBoard::new(devices));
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
                ctl: None,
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

/// The trigger file `name` in the sandbox dir, each time it comes: its text, the file removed.
fn each_trigger(name: &str, cx: &mut App, mut then: impl FnMut(&str, &mut AsyncApp) + 'static) {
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
            then(&asked, cx);
            let _ = fs::remove_file(&trigger);
        }
    })
    .detach();
}

/// Each [`CHANGE_TRIGGER`]: the theme or the camera's background changes, through the settings model as the
/// settings view changes it.
fn change_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    each_trigger(CHANGE_TRIGGER, cx, move |asked, cx| {
        let asked = asked.to_owned();
        cx.update(|cx| {
            let settings = desktop.read(cx).settings().clone();
            settings.update(cx, |model, cx| model.change(|settings| apply(&asked, settings), cx));
        });
    });
}

/// The settings as [`CHANGE_TRIGGER`]'s `asked` changes them.
fn apply(asked: &str, settings: &mut Settings) {
    match asked {
        CHANGE_DARK => settings.appearance.theme = teams_ui::theme::DARK_KEY,
        CHANGE_LIGHT => settings.appearance.theme = teams_ui::theme::LIGHT_KEY,
        CHANGE_BLUR => settings.video_effect = VideoEffect::Blur,
        _ => settings.video_effect = VideoEffect::None,
    }
    if asked == CHANGE_DARK || asked == CHANGE_LIGHT {
        settings.appearance.follow_system = false;
    }
}

/// Each [`SETTINGS_TRIGGER`]: the shell shows the settings' Calls page, or its "Make a test call" is pressed.
fn settings_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    each_trigger(SETTINGS_TRIGGER, cx, move |asked, cx| {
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
                SETTINGS_CALLS => shell.update(cx, |shell, cx| shell.open_settings_page(Page::Calls, window, cx)),
                SETTINGS_TEST_CALL => view.update(cx, SettingsView::make_test_call),
                _ => say("an unknown settings ask"),
            }
        });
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
