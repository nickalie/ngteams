//! QA of task 1227 (round 1), in the UI sandbox: the self view of a camera that sends Motion JPEG. The parent runs
//! the mock chat service with its calling service, its Trouter and its media (a loopback TURN server). For each
//! camera form it starts a UI sandbox whose private PipeWire camera sends the sandbox's still colour chart
//! (`ui_sandbox::pipewire::chart`) as Motion JPEG, and runs this test again in it as lab account a's app
//! (`ngteams::app::launch` over an engine on the mock).
//!
//! The forms: `422-720p` and `420-720p` (1280x720, chroma 4:2:2 and 4:2:0, which libyuv decodes) and `odd-portrait`
//! (481x641, 4:2:2: odd sides, so the decode goes through RGB). In each, a places the test call from the settings'
//! Calls page and turns its camera on (Ctrl+Shift+O). The call window is screenshotted in Teams Light and Teams Dark,
//! each with the background as it is and blurred (the camera turned off and on again after each change). In each
//! shot without blur, every patch of the chart must show in its colour: at least [`PATCH_PIXELS`] pixels within
//! [`NEAR`] levels of it. The mean colour of those pixels is printed for each patch.
//!
//! Screenshots go to `target/ui-shots/qa1227-*.png` and, with `QA_MJPEG_EVIDENCE` set, to that directory too.
//! `QA_MJPEG_FORMS` runs only the named forms (comma-separated). Every name, id and text is made up.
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

use gpui::{App, AsyncApp, WindowingModes};
use image::RgbImage;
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
use ui_sandbox::pipewire::chart::{Chroma, PATCHES};
use ui_sandbox::pipewire::{CameraForm, PipeWireOptions};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

/// Set in the child; unset in the parent.
const CHILD_ENV: &str = "QA_MJPEG_CHILD";
const TRACE_FD_ENV: &str = "QA_MJPEG_TRACE_FD";
const ORIGIN_ENV: &str = "QA_MJPEG_ORIGIN";
const TROUTER_ENV: &str = "QA_MJPEG_TROUTER";
const RELAY_ENV: &str = "QA_MJPEG_RELAY";
const IC3_ENV: &str = "QA_MJPEG_IC3";
const SKYPE_ENV: &str = "QA_MJPEG_SKYPE";
const DIR_ENV: &str = "QA_MJPEG_DIR";
const EVIDENCE_ENV: &str = "QA_MJPEG_EVIDENCE";
const FORMS_ENV: &str = "QA_MJPEG_FORMS";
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
/// The pixels each patch must show in a shot.
const PATCH_PIXELS: usize = 400;

/// One camera form: its name, size and chroma.
struct Form {
    name: &'static str,
    width: u32,
    height: u32,
    chroma: Chroma,
}

const FORMS: [Form; 3] = [
    Form {
        name: "422-720p",
        width: 1280,
        height: 720,
        chroma: Chroma::Half422,
    },
    Form {
        name: "420-720p",
        width: 1280,
        height: 720,
        chroma: Chroma::Quarter420,
    },
    Form {
        name: "odd-portrait",
        width: 481,
        height: 641,
        chroma: Chroma::Half422,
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
            eprintln!("qa mjpeg camera: {error}");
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
            camera_form: CameraForm::Mjpeg(form.chroma),
            ..PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    }
}

fn chosen(form: &Form) -> bool {
    std::env::var(FORMS_ENV).map_or(true, |names| names.split(',').any(|name| name.trim() == form.name))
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
    for form in FORMS.iter().filter(|form| chosen(form)) {
        let Some(sandbox) = sandbox_or_skip("qa mjpeg camera", &sandbox_options(form))? else {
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
    say("qa mjpeg camera: ok");
    Ok(())
}

/// The test call with the camera on, in each theme and effect: a shot of each, the patches checked without blur.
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
            let name = format!("qa1227-{}-{theme}-{effect}.png", form.name);
            let png = shot(sandbox, &name)?;
            let patches = patches(&png)?;
            say(&format!("{name}: {patches}"));
            if effect == "no-blur" {
                patches.check()?;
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

/// What a shot shows of each patch: how many pixels are near its colour, and their mean.
struct Patches(Vec<([u8; 3], usize, [u8; 3])>);

impl std::fmt::Display for Patches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (colour, count, mean) in &self.0 {
            write!(f, "{colour:?}: {count} px, mean {mean:?}; ")?;
        }
        Ok(())
    }
}

impl Patches {
    fn check(&self) -> SandboxResult {
        match self.0.iter().find(|(_, count, _)| *count < PATCH_PIXELS) {
            Some((colour, count, _)) => {
                Err(format!("the patch {colour:?} shows in {count} px, not {PATCH_PIXELS}: {self}").into())
            }
            None => Ok(()),
        }
    }
}

fn patches(png: &Path) -> SandboxResult<Patches> {
    let image: RgbImage = image::open(png)?.into_rgb8();
    let mut seen = Vec::new();
    for colour in PATCHES.iter().flatten() {
        let near = image
            .pixels()
            .filter(|pixel| pixel.0.iter().zip(colour).all(|(a, b)| a.abs_diff(*b) <= NEAR));
        let (mut count, mut sums) = (0_usize, [0_usize; 3]);
        for pixel in near {
            count += 1;
            for (sum, value) in sums.iter_mut().zip(pixel.0) {
                *sum += usize::from(value);
            }
        }
        let mean = sums.map(|sum| u8::try_from(sum / count.max(1)).unwrap_or(u8::MAX));
        seen.push((*colour, count, mean));
    }
    Ok(Patches(seen))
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
