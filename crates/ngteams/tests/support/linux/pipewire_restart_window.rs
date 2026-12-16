//! Calls over a restart of the audio server, in the UI sandbox on the mock (`harness = false`: GPUI runs on the
//! process's main thread).
//!
//! Each child is lab account a's or b's app (`ngteams::app::launch`) over an engine on the mock with its calling, its
//! devices the app's own call devices (`ngteams::calling::CallDevices`) over the sandbox's private PipeWire, as
//! `ngteams` opens them. a's settings remember its USB microphone. The parent stops and starts a's PipeWire, as a
//! restart of the desktop's audio services does, and plugs the USB microphone in again after each start:
//!
//! - no call: a's device list goes empty and comes back with the USB microphone still chosen; b calls a and a's
//!   ringtone plays; a answers, b hears a's USB microphone and a hears b.
//! - in the call: b hears a's USB microphone again and a hears b again, with no new call or answer.
//! - muted: a stays muted over a restart and an unmute is heard.
//! - a long outage: the call mutes a, a's speaker comes back by itself, and an unmute is heard.
//!
//! The `late-start` scenario stops a's PipeWire before a starts, as a desktop whose sound system starts after the app:
//!
//! - a's window and chat list come while the server is away; the chat offers no call, the calls are unavailable with
//!   no device listed, and Settings → Calls and devices warns that calls come by themselves.
//! - the server starts with no restart of the app: the warning goes, the list comes with the remembered USB microphone
//!   chosen, and the chat offers a call again.
//! - b calls a: a's ringtone plays; a answers, b hears a's USB microphone and a hears b.
//!
//! `NGTEAMS_RESTART_SCENARIO=restart` or `late-start` runs one. Screenshots go to
//! `target/ui-shots/pipewire-restart-*.png` and `target/ui-shots/pipewire-late-start-*.png`. Without weston 15, niri, `dbus-daemon`, PipeWire or
//! WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use gpui::{App, AsyncApp, WindowingModes};
use ngteams::app::{self, Launch};
#[path = "../window.rs"]
mod support;
use ngteams::calling::{CallDevices, PersonalCalls};
use ngteams::descriptors::adopt_trace;
use support::Alias;
use support::display_name;
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_media::devices::catalog::{DeviceDirectory, DeviceKind, DeviceStatus};
use teams_media::devices::pipewire::Reach;
use teams_media::devices::{SAMPLE_RATE, wav};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::session::SessionConfig;
use teams_media::tone::{Tone, amplitude_at};
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, ECHO, LAB_A, LAB_B, LAB_C, TENANT, TrouterMock};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::Desktop;
use teams_ui::SettingsFile;
use teams_ui::settings::Settings;
use teams_ui::settings_view::{MEDIA_UNAVAILABLE_UNTIL_SOUND, Page, media_unavailable_text};
use teams_ui::view::Root;
use tokio::sync::broadcast;
use ui_sandbox::input::{Modifier, VirtualInput};
use ui_sandbox::pipewire::nodes::{AddedNode, NodeSpec};
use ui_sandbox::pipewire::{DEVICE_PRIORITY, PipeWireOptions, PrivatePipeWire};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "NGTEAMS_RESTART_TEST";
const TRACE_FD_ENV: &str = "NGTEAMS_RESTART_TRACE_FD";
const ORIGIN_ENV: &str = "NGTEAMS_RESTART_ORIGIN";
const TROUTER_ENV: &str = "NGTEAMS_RESTART_TROUTER";
const RELAY_ENV: &str = "NGTEAMS_RESTART_RELAY";
const IC3_ENV: &str = "NGTEAMS_RESTART_IC3";
const SKYPE_ENV: &str = "NGTEAMS_RESTART_SKYPE";
const DIR_ENV: &str = "NGTEAMS_RESTART_DIR";
/// The microphone the child's settings remember from an earlier run; unset: none.
const MICROPHONE_ENV: &str = "NGTEAMS_RESTART_MICROPHONE";
const SCENARIO_ENV: &str = "NGTEAMS_RESTART_SCENARIO";
/// The sandbox file the parent writes one ask to ([`AppUnderTest::ask`]); the child answers `did <ask>`.
const ASK: &str = "ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// How long nothing is watched for, where nothing should happen.
const QUIET_FOR: Duration = Duration::from_secs(3);
/// Longer than the 10 seconds the devices wait for the server before they close.
const LONG_OUTAGE: Duration = Duration::from_secs(12);
const READY_FRAMES: usize = 3;
const A_TONE: Tone = Tone {
    hz: 440.0,
    amplitude: 0.5,
};
const B_TONE: Tone = Tone {
    hz: 660.0,
    amplitude: 0.5,
};
/// a's USB microphone, the one its settings remember.
const USB_TONE: Tone = Tone {
    hz: 550.0,
    amplitude: 0.5,
};
const USB_MIC: &str = "sandbox-usb-mic";
const HEARD: f32 = 0.1;
const QUIET: f32 = 0.03;
/// The level of a's speaker recording with nothing played, and with the ringtone played.
const SILENT_RMS: f32 = 0.002;
const RINGING_RMS: f32 = 0.01;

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
            eprintln!("pipewire restart window test: {error}");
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
        niri_extra: NIRI_FULL_WINDOW,
        pipewire: Some(PipeWireOptions {
            tone,
            ..PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    }
}

type Scenario = fn(&World, &mut Apps, &mut Sandbox, &Sandbox) -> SandboxResult;

fn parent() -> SandboxResult {
    let chosen = std::env::var(SCENARIO_ENV).unwrap_or_default();
    let scenarios: [(&str, Scenario); 2] = [("restart", restart), ("late-start", late_start)];
    for (name, scenario) in scenarios {
        if !chosen.is_empty() && chosen != name {
            continue;
        }
        let Some(mut a_box) = sandbox_or_skip("ngteams pipewire restart", &sandbox_options(A_TONE))? else {
            return Ok(());
        };
        let Some(b_box) = sandbox_or_skip("ngteams pipewire restart", &sandbox_options(B_TONE))? else {
            return Ok(());
        };
        run(&mut a_box, &b_box, scenario)?;
        say(&format!("pipewire restart: {name}: ok"));
    }
    Ok(())
}

fn run(a_box: &mut Sandbox, b_box: &Sandbox, scenario: Scenario) -> SandboxResult {
    let world = World::start()?;
    let mut apps = Apps::default();
    if let Err(error) = scenario(&world, &mut apps, a_box, b_box) {
        let a = apps
            .a
            .as_mut()
            .map_or_else(String::new, |app| app.running.fail(&"killed").to_string());
        let b = apps
            .b
            .as_mut()
            .map_or_else(String::new, |app| app.running.fail(&"killed").to_string());
        return Err(format!(
            "{error}\n--- a: {a}\n--- b: {b}\n--- a's sandbox{}\n--- b's sandbox{}",
            a_box.logs(),
            b_box.logs()
        )
        .into());
    }
    if let Some(a) = apps.a.take() {
        a.quit(a_box)?;
    }
    if let Some(b) = apps.b.take() {
        b.quit(b_box)?;
    }
    Ok(())
}

/// The mock and its services.
struct World {
    mock: ChatServiceMock,
    lab: MockLab,
    _trouter: TrouterMock,
    _dir: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
}

impl World {
    fn start() -> SandboxResult<Self> {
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
        Ok(Self {
            mock,
            lab,
            _trouter: trouter,
            _dir: dir,
            _runtime: runtime,
        })
    }
}

/// The two apps, started by the scenario.
#[derive(Default)]
struct Apps {
    a: Option<AppUnderTest>,
    b: Option<AppUnderTest>,
}

impl Apps {
    fn a(&mut self) -> SandboxResult<&mut AppUnderTest> {
        Ok(self.a.as_mut().ok_or("a isn't running")?)
    }

    fn b(&mut self) -> SandboxResult<&mut AppUnderTest> {
        Ok(self.b.as_mut().ok_or("b isn't running")?)
    }
}

/// Where the children reach the mock.
struct MockLab {
    origin: String,
    trouter: String,
    relay: String,
    dir: PathBuf,
}

/// A child app in its sandbox: its process, its trace.
struct AppUnderTest {
    alias: Alias,
    running: Running,
    trace: TraceReader,
    asked: usize,
}

/// What the app's models say ([`answer`]).
#[derive(Debug, PartialEq, Eq)]
struct Probe {
    button: String,
    media: String,
    devices: usize,
    usb: bool,
    microphone: String,
    setting: String,
    warning: String,
}

impl AppUnderTest {
    fn start(sandbox: &Sandbox, world: &World, alias: Alias, microphone: Option<&str>) -> SandboxResult<Self> {
        let lab = &world.lab;
        let mri = mri_of(alias);
        let dir = lab.dir.join(alias.to_string());
        fs::create_dir_all(&dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = world.mock.token(mri).ok_or("the mock's token")?;
        let skype = world.mock.skypetoken(mri).ok_or("the mock's skypetoken")?;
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
                (MICROPHONE_ENV, microphone.unwrap_or_default()),
            ],
            &[writer.as_fd()],
        )?;
        drop(writer);
        let running = Running::new(child)?;
        let mut app = Self {
            alias,
            running,
            trace: TraceReader::start(reader),
            asked: 0,
        };
        let ready = app
            .running
            .line_where(STARTUP, |line| line.starts_with("ready "))
            .map_err(|error| app.running.fail(&format!("{alias}: no ready line: {error:?}")))?;
        say(&format!("{alias}: window presented: {ready}"));
        app.trace.wait_for("status", "connected")?;
        app.trace.next_where(&format!("{alias}: the a–b chat listed"), |line| {
            line["view"] == "chat-list" && line.to_string().contains(AB_CHAT)
        })?;
        Ok(app)
    }

    /// Asks the app `what` ([`answer_asks`]) and waits for its answer: the line after `did`.
    fn ask(&mut self, sandbox: &Sandbox, what: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = sandbox.path("ask.staged");
        fs::write(&staged, format!("{} {what}", self.asked))?;
        fs::rename(&staged, sandbox.path(ASK))?;
        let did = format!("did {} {what}", self.asked);
        let line = self
            .running
            .line_where(WAIT, |line| line.starts_with(&did))
            .map_err(|error| self.running.fail(&format!("{}: no {did}: {error:?}", self.alias)))?;
        Ok(line.trim_start_matches(&did).trim().to_owned())
    }

    fn probe(&mut self, sandbox: &Sandbox) -> SandboxResult<Probe> {
        let line = self.ask(sandbox, "probe")?;
        let field = |name: &str| {
            line.split(' ')
                .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
                .unwrap_or_default()
                .to_owned()
        };
        Ok(Probe {
            button: field("button"),
            media: field("media"),
            devices: field("devices").parse().unwrap_or_default(),
            usb: field("usb") == "true",
            microphone: field("microphone"),
            setting: field("setting"),
            warning: field("warning"),
        })
    }

    /// Probes the app until `wanted` holds, for up to [`WAIT`].
    fn probe_until(&mut self, sandbox: &Sandbox, what: &str, wanted: impl Fn(&Probe) -> bool) -> SandboxResult<Probe> {
        let deadline = Instant::now() + WAIT;
        loop {
            let probe = self.probe(sandbox)?;
            if wanted(&probe) {
                say(&format!("{}: {what}: {probe:?}", self.alias));
                return Ok(probe);
            }
            if Instant::now() > deadline {
                return Err(format!("{}: {what}: never; last {probe:?}", self.alias).into());
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult<serde_json::Value> {
        let what = format!("{}: in-call shown {kinds:?}", self.alias);
        self.trace.next_where(&what, |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })
    }

    fn main_window_active(&mut self) -> SandboxResult {
        let activation = |line: &serde_json::Value| {
            line["view"] == "window" && (line["change"] == "activated" || line["change"] == "deactivated")
        };
        let what = format!("{}: window activated", self.alias);
        let last = self
            .trace
            .catch_up()
            .iter()
            .rev()
            .find(|line| activation(line))
            .cloned();
        if last.is_some_and(|line| line["change"] == "activated") {
            return Ok(());
        }
        self.trace
            .next_where(&what, |line| line["view"] == "window" && line["change"] == "activated")?;
        Ok(())
    }

    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        self.asked += 1;
        fs::write(sandbox.path("ask.staged"), format!("{} quit", self.asked))?;
        fs::rename(sandbox.path("ask.staged"), sandbox.path(ASK))?;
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

    fn catch_up(&mut self) -> &[serde_json::Value] {
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line);
        }
        &self.seen
    }

    /// Where the trace is now; the lines still queued come after it.
    fn mark(&self) -> usize {
        self.seen.len()
    }

    /// The first in-call line after `mark` that shows `kind`.
    fn in_call_since(&mut self, mark: usize, kind: &str) -> Option<serde_json::Value> {
        self.catch_up()[mark..]
            .iter()
            .find(|line| line["view"] == "in-call" && strings(line, "kinds").iter().any(|shown| shown == kind))
            .cloned()
    }

    fn wait_for(&mut self, view: &str, change: &str) -> SandboxResult<serde_json::Value> {
        let what = format!("{view} {change}");
        if let Some(line) = self
            .seen
            .iter()
            .find(|line| line["view"] == view && line["change"] == change)
        {
            return Ok(line.clone());
        }
        self.next_where(&what, |line| line["view"] == view && line["change"] == change)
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

fn ctrl_shift(input: &mut VirtualInput, key: char) -> SandboxResult {
    let (code, _) = input.keymap().key_for(key).ok_or("not on the US keymap")?;
    input.key_with(&[Modifier::Ctrl, Modifier::Shift], code)
}

/// The last `stretch` of the recording at `path`.
fn tail(path: &Path, stretch: Duration) -> SandboxResult<Vec<f32>> {
    let samples = wav::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let per_ms = usize::try_from(SAMPLE_RATE / 1_000)?;
    let wanted = usize::try_from(stretch.as_millis())? * per_ms;
    if samples.len() < wanted {
        return Err(format!("{} holds {} samples", path.display(), samples.len()).into());
    }
    Ok(samples[samples.len() - wanted..].to_vec())
}

fn loudest(path: &Path, hz: f32, stretch: Duration) -> SandboxResult<f32> {
    let tail = tail(path, stretch)?;
    let window = 400 * usize::try_from(SAMPLE_RATE / 1_000)?;
    if tail.len() < window {
        return Err(format!("{} holds too few samples", path.display()).into());
    }
    Ok((0..=tail.len() - window)
        .step_by(window / 4)
        .map(|at| amplitude_at(&tail[at..at + window], hz))
        .fold(0.0, f32::max))
}

/// The root mean square of the last second of the recording at `path`.
fn level(path: &Path) -> SandboxResult<f32> {
    let tail = tail(path, Duration::from_secs(1))?;
    #[expect(clippy::cast_precision_loss, reason = "a second of samples")]
    let count = tail.len() as f32;
    Ok((tail.iter().map(|sample| sample * sample).sum::<f32>() / count).sqrt())
}

fn pipewire(sandbox: &Sandbox) -> SandboxResult<&PrivatePipeWire> {
    Ok(sandbox.pipewire().ok_or("no PipeWire")?)
}

fn recording(sandbox: &Sandbox) -> SandboxResult<PathBuf> {
    Ok(pipewire(sandbox)?.recording())
}

/// Waits until the recording at `path` holds `wanted` and not `other` at its end.
fn hears_alone(path: &Path, wanted: f32, other: f32, what: &str) -> SandboxResult {
    let alone = wait_until(WAIT, || {
        let heard = loudest(path, wanted, Duration::from_secs(1)).ok()?;
        let left = loudest(path, other, Duration::from_millis(600)).ok()?;
        (heard >= HEARD && left < QUIET).then_some((heard, left))
    });
    match alone {
        Some((heard, left)) => {
            say(&format!("{what}: {wanted} Hz at {heard:.3} ({other} Hz at {left:.3})"));
            Ok(())
        }
        None => Err(format!(
            "{what}: {wanted} Hz isn't heard alone (at {:?}, {other} Hz at {:?})",
            loudest(path, wanted, Duration::from_secs(1)).ok(),
            loudest(path, other, Duration::from_millis(600)).ok()
        )
        .into()),
    }
}

/// Waits until the recording at `path` holds `hz` at its end.
fn hears(path: &Path, hz: f32, what: &str) -> SandboxResult {
    let heard = wait_until(WAIT, || {
        loudest(path, hz, Duration::from_secs(1))
            .ok()
            .filter(|heard| *heard >= HEARD)
    });
    let heard = heard.ok_or_else(|| {
        format!(
            "{what}: {hz} Hz isn't heard (at {:?})",
            loudest(path, hz, Duration::from_secs(1)).ok()
        )
    })?;
    say(&format!("{what}: {hz} Hz at {heard:.3}"));
    Ok(())
}

/// Waits until the recording at `path` holds no `hz` over the second that [`hears_alone`] reads.
fn goes_quiet(path: &Path, hz: f32, what: &str) -> SandboxResult {
    let quiet = wait_until(WAIT, || {
        loudest(path, hz, Duration::from_secs(1))
            .ok()
            .filter(|left| *left < QUIET)
    });
    let left = quiet.ok_or_else(|| {
        format!(
            "{what}: {hz} Hz is still heard (at {:?})",
            loudest(path, hz, Duration::from_secs(1)).ok()
        )
    })?;
    say(&format!("{what}: {hz} Hz at {left:.3}"));
    Ok(())
}

/// Fails if b heard a's USB microphone in the last [`QUIET_FOR`] or a's call showed a unmuted after `mark`.
fn stayed_muted(a: &mut AppUnderTest, mark: usize, b_speaker: &Path, what: &str) -> SandboxResult {
    thread::sleep(QUIET_FOR);
    let heard = loudest(b_speaker, USB_TONE.hz, QUIET_FOR)?;
    let unmuted = a.trace.in_call_since(mark, "unmuted");
    if heard >= QUIET || unmuted.is_some() {
        return Err(format!("{what}: a's mute didn't hold: b heard {heard:.3}, {unmuted:?}").into());
    }
    say(&format!("{what}: a stayed muted, b heard {heard:.3}"));
    Ok(())
}

/// Screenshots the focused window (`window`) or the screen of `sandbox` into `target/ui-shots/<name>`.
fn shot_of(sandbox: &Sandbox, name: &str, window: bool) -> SandboxResult {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    thread::sleep(Duration::from_millis(700));
    let png = sandbox.screenshot(name, window)?;
    fs::copy(&png, dir.join(name))?;
    Ok(())
}

fn call_notification(sandbox: &Sandbox) -> SandboxResult<u32> {
    wait_until(WAIT, || {
        sandbox
            .bus()
            .notifications()
            .into_iter()
            .find(|notification| notification.actions.iter().any(|action| action == "answer"))
    })
    .map(|notification| notification.id)
    .ok_or_else(|| format!("no incoming call's notification: {:?}", sandbox.bus().notifications()).into())
}

/// Every call request of `account` on the mock, by its operation.
fn requests_of(world: &World, account: &str) -> Vec<String> {
    world
        .mock
        .calls()
        .iter()
        .flat_map(|call| call.requests.iter())
        .filter(|(_, from)| from == account)
        .map(|(op, _)| op.clone())
        .collect()
}

/// a's USB microphone, plugged in.
fn plug_in_usb(sandbox: &Sandbox) -> SandboxResult<AddedNode> {
    pipewire(sandbox)?.add_microphone(
        NodeSpec {
            name: USB_MIC.to_owned(),
            description: "USB microphone".to_owned(),
            priority: DEVICE_PRIORITY - 1_000,
        },
        USB_TONE,
    )
}

/// Stops a's PipeWire, as a restart of the desktop's audio services does; the USB microphone goes with it.
fn stop_server(sandbox: &mut Sandbox, usb: AddedNode) -> SandboxResult {
    sandbox.pipewire_mut().ok_or("no PipeWire")?.stop();
    // it went with the server: nobody is left to answer its removal
    std::mem::forget(usb);
    say("a's PipeWire stopped");
    Ok(())
}

/// Starts a's PipeWire again and plugs the USB microphone in again.
fn start_server(sandbox: &mut Sandbox) -> SandboxResult<AddedNode> {
    sandbox.pipewire_mut().ok_or("no PipeWire")?.restart()?;
    say("a's PipeWire started again");
    plug_in_usb(sandbox)
}

// --- the scenario ---

fn restart(world: &World, apps: &mut Apps, a_box: &mut Sandbox, b_box: &Sandbox) -> SandboxResult {
    let usb = plug_in_usb(a_box)?;
    apps.a = Some(AppUnderTest::start(a_box, world, Alias::A, Some(USB_MIC))?);
    apps.b = Some(AppUnderTest::start(b_box, world, Alias::B, None)?);
    let usb = restarted_with_no_call(apps.a()?, a_box, usb)?;
    rings_and_joins(apps, a_box, b_box, "after the restart")?;
    shot_of(a_box, "pipewire-restart-call.png", true)?;
    let usb = restarted_in_the_call(world, apps.a()?, a_box, b_box, usb)?;
    let usb = restarted_muted(apps.a()?, a_box, b_box, usb)?;
    let _usb = long_outage(apps.a()?, a_box, b_box, usb)?;
    let mut a_keys = a_box.input()?;
    ctrl_shift(&mut a_keys, 'h')?;
    apps.a()?.in_call(&["ended", "hung-up"])?;
    apps.b()?.in_call(&["ended", "remote"])?;
    Ok(())
}

/// PipeWire restarts while a runs with no call: the list empties and comes back, the USB microphone still chosen.
fn restarted_with_no_call(a: &mut AppUnderTest, a_box: &mut Sandbox, usb: AddedNode) -> SandboxResult<AddedNode> {
    let before = a.probe_until(a_box, "ready on its USB microphone", |probe| {
        probe.media == "Ready" && probe.devices > 0 && probe.microphone == USB_MIC
    })?;
    stop_server(a_box, usb)?;
    a.probe_until(a_box, "the list while the server is away", |probe| probe.devices == 0)?;
    let usb = start_server(a_box)?;
    let after = a.probe_until(a_box, "the list after the restart", |probe| {
        probe.devices == before.devices
    })?;
    if after.microphone != USB_MIC || after.setting != USB_MIC || after.media != "Ready" {
        return Err(format!("a's choice after the restart: {after:?}, before {before:?}").into());
    }
    a.ask(a_box, "calls")?;
    a.trace.wait_for("settings", "opened")?;
    shot_of(a_box, "pipewire-restart-settings.png", true)?;
    a.ask(a_box, "chat")?;
    a.main_window_active()?;
    Ok(usb)
}

/// b calls a after a's server came (`when`): a's ringtone plays; a answers, b hears a's USB microphone and a hears b.
fn rings_and_joins(apps: &mut Apps, a_box: &Sandbox, b_box: &Sandbox, when: &str) -> SandboxResult {
    let a_speaker = recording(a_box)?;
    let silent = wait_until(WAIT, || level(&a_speaker).ok().filter(|level| *level < SILENT_RMS));
    say(&format!("a's speaker before the ring: {silent:?}"));
    silent.ok_or("a's speaker plays something before the ring")?;
    let mut b_keys = b_box.input()?;
    let b = apps.b()?;
    b.trace.wait_for("calling", "registered")?;
    b.trace.wait_for("call-button", "shown")?;
    ctrl_shift(&mut b_keys, 'c')?;
    b.in_call(&["chat", "ringing"])?;
    apps.a()?.trace.wait_for("call-banner", "shown")?;
    let ringing = wait_until(WAIT, || level(&a_speaker).ok().filter(|level| *level > RINGING_RMS));
    let ringing = ringing.ok_or_else(|| format!("a's ringtone isn't heard (at {:?})", level(&a_speaker).ok()))?;
    say(&format!("a's ringtone {when}: level {ringing:.4}"));
    let notification = call_notification(a_box)?;
    a_box.bus().invoke_action(notification, "answer")?;
    apps.a()?.in_call(&["incoming", "connected"])?;
    apps.b()?.in_call(&["chat", "connected"])?;
    hears_alone(
        &recording(b_box)?,
        USB_TONE.hz,
        A_TONE.hz,
        &format!("b hears a's chosen USB microphone {when}"),
    )?;
    hears(&a_speaker, B_TONE.hz, &format!("a hears b {when}"))?;
    Ok(())
}

/// PipeWire restarts in the call: the microphone and the speaker come back with no new call or answer.
fn restarted_in_the_call(
    world: &World,
    a: &mut AppUnderTest,
    a_box: &mut Sandbox,
    b_box: &Sandbox,
    usb: AddedNode,
) -> SandboxResult<AddedNode> {
    let calls = world.mock.calls().len();
    let sent = requests_of(world, LAB_A).len();
    let b_speaker = recording(b_box)?;
    let mark = a.trace.mark();
    stop_server(a_box, usb)?;
    goes_quiet(&b_speaker, USB_TONE.hz, "b while a's server is away")?;
    let usb = start_server(a_box)?;
    hears_alone(&b_speaker, USB_TONE.hz, A_TONE.hz, "b hears a's USB microphone again")?;
    hears(&recording(a_box)?, B_TONE.hz, "a's speaker plays b again")?;
    let new = requests_of(world, LAB_A).split_off(sent);
    say(&format!("a's call requests over the restart: {new:?}"));
    if world.mock.calls().len() != calls || new.iter().any(|op| op == "start" || op == "accept") {
        return Err(format!("a joined again over the restart: {new:?}").into());
    }
    for kind in ["ended", "muted"] {
        if let Some(line) = a.trace.in_call_since(mark, kind) {
            return Err(format!("a's call {kind} over the restart: {line}").into());
        }
    }
    Ok(usb)
}

/// A muted call stays muted over a restart; an unmute is then heard.
fn restarted_muted(
    a: &mut AppUnderTest,
    a_box: &mut Sandbox,
    b_box: &Sandbox,
    usb: AddedNode,
) -> SandboxResult<AddedNode> {
    let b_speaker = recording(b_box)?;
    let mut a_keys = a_box.input()?;
    ctrl_shift(&mut a_keys, 'm')?;
    a.in_call(&["muted"])?;
    goes_quiet(&b_speaker, USB_TONE.hz, "b while a is muted")?;
    let mark = a.trace.mark();
    stop_server(a_box, usb)?;
    thread::sleep(Duration::from_secs(2));
    let usb = start_server(a_box)?;
    hears(&recording(a_box)?, B_TONE.hz, "a's speaker plays b again while muted")?;
    shot_of(a_box, "pipewire-restart-muted.png", true)?;
    stayed_muted(a, mark, &b_speaker, "over a restart")?;
    ctrl_shift(&mut a_keys, 'm')?;
    a.in_call(&["unmuted"])?;
    hears_alone(&b_speaker, USB_TONE.hz, A_TONE.hz, "b hears a after the unmute")?;
    Ok(usb)
}

/// The server stays away longer than the devices wait: the call mutes a, the speaker comes back by itself, and an
/// unmute is heard.
fn long_outage(a: &mut AppUnderTest, a_box: &mut Sandbox, b_box: &Sandbox, usb: AddedNode) -> SandboxResult<AddedNode> {
    let b_speaker = recording(b_box)?;
    let stopped = Instant::now();
    stop_server(a_box, usb)?;
    a.in_call(&["muted"])?;
    let mark = a.trace.mark();
    say(&format!(
        "a's call muted a {} ms after the stop",
        stopped.elapsed().as_millis()
    ));
    thread::sleep(LONG_OUTAGE.saturating_sub(stopped.elapsed()));
    let usb = start_server(a_box)?;
    hears(
        &recording(a_box)?,
        B_TONE.hz,
        "a's speaker plays b again after a long outage",
    )?;
    shot_of(a_box, "pipewire-restart-long-outage.png", true)?;
    stayed_muted(a, mark, &b_speaker, "after a long outage")?;
    let mut a_keys = a_box.input()?;
    ctrl_shift(&mut a_keys, 'm')?;
    a.in_call(&["unmuted"])?;
    hears_alone(
        &b_speaker,
        USB_TONE.hz,
        A_TONE.hz,
        "b hears a's USB microphone after a long outage and an unmute",
    )?;
    Ok(usb)
}

// --- the late start ---

/// a starts while its PipeWire is away; the server starts later, and the calls come with no restart of the app.
fn late_start(world: &World, apps: &mut Apps, a_box: &mut Sandbox, b_box: &Sandbox) -> SandboxResult {
    a_box.pipewire_mut().ok_or("no PipeWire")?.stop();
    say("a's PipeWire stopped before a starts");
    apps.a = Some(AppUnderTest::start(a_box, world, Alias::A, Some(USB_MIC))?);
    say("a's window and chat list came while its PipeWire is away");
    apps.b = Some(AppUnderTest::start(b_box, world, Alias::B, None)?);
    apps.b()?.trace.wait_for("calling", "registered")?;
    waits_for_the_server(apps.a()?, a_box)?;
    let _usb = start_server(a_box)?;
    calls_come(apps.a()?, a_box)?;
    rings_and_joins(apps, a_box, b_box, "after the late start")?;
    shot_of(a_box, "pipewire-late-start-call.png", true)?;
    let mut a_keys = a_box.input()?;
    ctrl_shift(&mut a_keys, 'h')?;
    apps.a()?.in_call(&["ended", "hung-up"])?;
    apps.b()?.in_call(&["ended", "remote"])?;
    Ok(())
}

/// While the server is away: the chat offers no call, the calls are unavailable with no device, and the Calls page
/// warns that calls come by themselves. The Calls page stays open for [`calls_come`].
fn waits_for_the_server(a: &mut AppUnderTest, a_box: &Sandbox) -> SandboxResult {
    a.main_window_active()?;
    a.probe_until(a_box, "calls unavailable while the server is away", |probe| {
        probe.media == "Unavailable"
    })?;
    thread::sleep(QUIET_FOR);
    let waiting = a.probe(a_box)?;
    say(&format!("a while its server is away: {waiting:?}"));
    if waiting.media != "Unavailable" || waiting.devices != 0 || waiting.button != "none" || waiting.warning != "sound"
    {
        return Err(format!("a while its server is away: {waiting:?}").into());
    }
    shot_of(a_box, "pipewire-late-start-chat-waiting.png", true)?;
    a.ask(a_box, "calls")?;
    a.trace.next_where("a's settings opened", |line| {
        line["view"] == "settings" && line["change"] == "opened"
    })?;
    shot_of(a_box, "pipewire-late-start-settings-waiting.png", true)
}

/// The server came: the warning goes and the list comes with the remembered USB microphone chosen, on the Calls page
/// that stayed open; then the chat offers a call again.
fn calls_come(a: &mut AppUnderTest, a_box: &Sandbox) -> SandboxResult {
    let ready = a.probe_until(a_box, "the devices after the late start", |probe| {
        probe.media == "Ready" && probe.usb && probe.microphone == USB_MIC
    })?;
    if ready.setting != USB_MIC || ready.warning != "none" {
        return Err(format!("a's settings after the late start: {ready:?}").into());
    }
    shot_of(a_box, "pipewire-late-start-settings-ready.png", true)?;
    a.ask(a_box, "chat")?;
    a.main_window_active()?;
    a.probe_until(a_box, "the call button after the late start", |probe| {
        probe.button == "call"
    })?;
    shot_of(a_box, "pipewire-late-start-chat-ready.png", true)
}

// --- the children ---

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

fn engine(alias: Alias, media: CallMedia, dir: &Path) -> SandboxResult<EngineHandle> {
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
    let push = Push::new(trouter()?);
    let handle = engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, alias))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(mri), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?;
    Ok(handle)
}

/// The app's call devices over the sandbox's PipeWire, as `ngteams` opens them: the engine's media on the mock's
/// relay, and the window's calls.
fn call_devices() -> SandboxResult<(CallMedia, PersonalCalls)> {
    let (account, calls) = CallDevices::open(Reach::Sandbox).for_account();
    let media = CallMedia {
        relay: Relay::Fixed(vec![RelayServer::udp(env(RELAY_ENV)?.parse()?)]),
        session: SessionConfig {
            processing: ProcessingConfig::OFF,
            ..account.media.session
        },
        ..account.media
    };
    let calls = PersonalCalls {
        echo: Mri::new(ECHO),
        ..calls
    };
    Ok((media, calls))
}

fn child(alias: Alias) -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let started = Instant::now();
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    let sandbox = PathBuf::from(std::env::var_os(ui_sandbox::SANDBOX_ENV).ok_or("no sandbox dir")?);
    let (media, calls) = call_devices()?;
    let directory = calls.devices.clone().ok_or("no device directory")?;
    let engine = engine(alias, media, &dir)?;
    let first = support::started(alias, engine)?;
    let runner = support::runner(&dir)?;
    let settings = SettingsFile::new(dir.join("settings.toml"));
    let microphone = std::env::var(MICROPHONE_ENV).ok().filter(|name| !name.is_empty());
    let opened = Settings {
        selected_chat: Some(AB_CHAT.to_owned()),
        microphone,
        ..Settings::default()
    };
    settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first: ngteams::accounts::Started {
                    calls: Some(calls),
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
                let _ = launched.window.update(cx, |_, window, _| {
                    after_frames(window, READY_FRAMES, move |_, _| {
                        say(&format!("ready {} ms", started.elapsed().as_millis()));
                    });
                });
                answer_asks(launched.desktop, directory, sandbox.join(ASK), cx);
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

fn after_frames(window: &gpui::Window, frames: usize, done: impl FnOnce(&mut gpui::Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if frames <= 1 {
            done(window, cx);
        } else {
            after_frames(window, frames - 1, done);
        }
    });
}

/// Each ask the parent writes to `trigger` (`<n> <ask>`), answered with `did <n> <ask>` and what it read: `calls`
/// (Settings → Calls and devices, as the rail's Settings opens it), `chat` (the a–b chat), `probe` (the chat's call
/// button, the media's status, the devices listed, if the USB microphone is listed, the microphone chosen, the one the
/// settings keep, and the Calls page's warning: `sound`, `restart` or `none`), `quit`.
fn answer_asks(desktop: gpui::Entity<Desktop>, directory: Arc<dyn DeviceDirectory>, trigger: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(asked) = fs::read_to_string(&trigger) else {
                continue;
            };
            let _ = fs::remove_file(&trigger);
            let what = asked.split_once(' ').map_or("", |(_, what)| what);
            if what == "quit" {
                cx.update(app::quit);
                return;
            }
            let answer = cx.update(|cx| answer(&desktop, directory.as_ref(), what, cx));
            say(&format!("did {asked} {answer}"));
        }
    })
    .detach();
}

fn answer(desktop: &gpui::Entity<Desktop>, directory: &dyn DeviceDirectory, what: &str, cx: &mut App) -> String {
    let settings = desktop.read(cx).settings().clone();
    let Some(window) = desktop.read(cx).window() else {
        return "no-window".to_owned();
    };
    let mut answer = String::new();
    let _ = window.update(cx, |kit, window, cx| {
        let Some(shell) = kit
            .view()
            .clone()
            .downcast::<Root>()
            .ok()
            .and_then(|root| root.read(cx).shell_in(cx).cloned())
        else {
            "no-shell".clone_into(&mut answer);
            return;
        };
        match what {
            "calls" => shell.update(cx, |shell, cx| shell.open_settings_page(Page::Calls, window, cx)),
            "chat" => shell.update(cx, |shell, cx| shell.open_chat(AB_CHAT.to_owned(), window, cx)),
            "probe" => answer = probe_line(shell.read(cx).call_button(cx), settings.read(cx), directory),
            _ => "unknown".clone_into(&mut answer),
        }
    });
    answer
}

/// The probe's answer ([`answer_asks`]); the Calls page shows its warning when the media is unavailable.
fn probe_line(button: &str, model: &teams_ui::SettingsModel, directory: &dyn DeviceDirectory) -> String {
    let media = model.media_status();
    let warning = match media {
        DeviceStatus::Unavailable if media_unavailable_text() == MEDIA_UNAVAILABLE_UNTIL_SOUND => "sound",
        DeviceStatus::Unavailable => "restart",
        DeviceStatus::Preparing | DeviceStatus::Ready => "none",
    };
    let listed = model.devices().map_or(&[][..], |list| list.all());
    format!(
        "button={button} media={media:?} devices={} usb={} microphone={} setting={} warning={warning}",
        listed.len(),
        listed.iter().any(|device| device.name == USB_MIC),
        directory.chosen(DeviceKind::Microphone).unwrap_or_default(),
        model.settings().microphone.clone().unwrap_or_default(),
    )
}
