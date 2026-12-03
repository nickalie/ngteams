//! A second test call's window keeps the keyboard, in the UI sandbox on the mock. The parent runs the mock chat
//! service with its calling service, its Trouter and its media, and one UI sandbox with its private PipeWire and its
//! test pattern camera. In the sandbox this test runs again as lab account a's app (`ngteams::app::launch` over an
//! engine on the mock).
//!
//! - a places the test call from the settings' Calls page. Its call window gets the keyboard: Ctrl+Shift+O turns
//!   the camera on. Ctrl+Shift+H ends the call, and the window stays on the results with the keyboard.
//! - niri moves the keyboard to the main window, as the user's click on it does. a places a second test call from
//!   it. The second call takes the results window, and that window gets the keyboard back: niri tells it as the
//!   focused window, and one Ctrl+Shift+O turns its camera on.
//!
//! Every name, id and text is made up. Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and
//! passes, unless `GPUI_SMOKE_REQUIRE=1`.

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
use teams_ui::settings::Settings;
use teams_ui::settings_view::{Page, SettingsView};
use teams_ui::sounds::SoundBoard;
use teams_ui::view::Root;
use teams_ui::{Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{Modifier, VirtualInput};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

const CHILD_ENV: &str = "SECOND_CALL_CHILD";
const TRACE_FD_ENV: &str = "SECOND_CALL_TRACE_FD";
const ORIGIN_ENV: &str = "SECOND_CALL_ORIGIN";
const TROUTER_ENV: &str = "SECOND_CALL_TROUTER";
const RELAY_ENV: &str = "SECOND_CALL_RELAY";
const IC3_ENV: &str = "SECOND_CALL_IC3";
const SKYPE_ENV: &str = "SECOND_CALL_SKYPE";
const DIR_ENV: &str = "SECOND_CALL_DIR";
/// The files in the sandbox dir the parent writes to have the child quit or show the settings.
const QUIT_TRIGGER: &str = "quit";
const SETTINGS_TRIGGER: &str = "settings";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
const EXIT: Duration = Duration::from_secs(15);
/// The app traces a key's call action when it handles the key, so no trace in this time means no window got the key.
const KEY_HANDLED: Duration = Duration::from_secs(5);
/// The time the compositor gets to move the keyboard after a call window opens.
const SETTLE: Duration = Duration::from_secs(2);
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
            eprintln!("second test call window: {error}");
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
    let Some(sandbox) = sandbox_or_skip("second test call window", &options)? else {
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
    };
    let outcome = two_test_calls(&mut user, &mut a).map_err(|error| {
        let _ = user.shot("second-test-call-failed.png");
        format!(
            "{error}\n--- a: {}\n--- sandbox{}",
            a.running.fail(&"killed"),
            sandbox.logs()
        )
    });
    outcome?;
    a.quit(&sandbox)?;
    drop(trouter);
    say("second test call window: ok");
    Ok(())
}

fn two_test_calls(user: &mut User<'_>, a: &mut AppUnderTest) -> SandboxResult {
    a.trace.wait_for("status", "connected")?;
    a.trace.wait_for("calling", "registered")?;
    user.ask_settings("calls")?;
    a.trace.wait_for("settings", "opened")?;
    let (main_id, main) = user.focused()?;
    test_call(user, a, 1, &main)?;
    user.ctrl_shift('h')?;
    a.in_call(&["test-call", "ended", "hung-up"])?;
    a.trace.wait_for("test-call", "results")?;
    user.focus(main_id)?;
    a.trace.catch_up();
    a.trace.next_where("main window activated", |line| {
        line["view"] == "window" && line["change"] == "activated"
    })?;
    if user.focused()?.0 != main_id {
        return Err("niri didn't move the keyboard to the main window".into());
    }
    test_call(user, a, 2, &main)?;
    user.shot("second-test-call.png")
}

/// a's test call `number`, from the settings' Calls page: the camera key pressed as soon as its window opened turns
/// the camera on, the main window never takes the keyboard, and niri still focuses the call window, not the `main`
/// one, after [`SETTLE`].
fn test_call(user: &mut User<'_>, a: &mut AppUnderTest, number: usize, main: &str) -> SandboxResult {
    user.ask_settings("calls")?;
    let asked = a.trace.catch_up().len();
    user.ask_settings("test-call")?;
    a.in_call(&["test-call", "connected"])?;
    a.call_window_opened(number)?;
    user.ctrl_shift('o')?;
    a.trace
        .next_within(KEY_HANDLED, &format!("test call {number}: call asked camera"), |line| {
            line["view"] == "call" && line["change"] == "asked" && strings(line, "kinds") == ["camera"]
        })?;
    a.in_call(&["test-call", "camera-on"])?;
    thread::sleep(SETTLE);
    let (_, focused) = user.focused()?;
    say(&format!("test call {number}: niri focuses {focused:?}"));
    if focused == main {
        return Err(format!("test call {number}: niri focuses the main window {focused:?}").into());
    }
    let main_active = a.trace.catch_up()[asked..]
        .iter()
        .any(|line| line["view"] == "window" && line["change"] == "activated");
    if main_active {
        return Err(format!("test call {number}: the main window took the keyboard from the call window").into());
    }
    Ok(())
}

/// The user at a's sandbox: its keyboard.
struct User<'a> {
    keys: VirtualInput,
    sandbox: &'a Sandbox,
}

impl User<'_> {
    fn ctrl_shift(&mut self, key: char) -> SandboxResult {
        let (code, _) = self.keys.keymap().key_for(key).ok_or("not on the US keymap")?;
        self.keys.key_with(&[Modifier::Ctrl, Modifier::Shift], code)
    }

    fn ask_settings(&self, what: &str) -> SandboxResult {
        trigger(self.sandbox, SETTINGS_TRIGGER, what)
    }

    /// The id and the title of the window niri focuses.
    fn focused(&self) -> SandboxResult<(u64, String)> {
        let told: Value = serde_json::from_str(&self.sandbox.niri_msg(&["--json", "focused-window"])?)?;
        let id = told["id"].as_u64().ok_or("niri focuses no window")?;
        Ok((id, told["title"].as_str().unwrap_or_default().to_owned()))
    }

    /// Moves the keyboard to window `id`, as the user's click on it does.
    fn focus(&self, id: u64) -> SandboxResult {
        self.sandbox
            .niri_msg(&["action", "focus-window", "--id", &id.to_string()])?;
        Ok(())
    }

    /// Screenshots the full screen into `target/ui-shots/`.
    fn shot(&self, name: &str) -> SandboxResult {
        thread::sleep(Duration::from_millis(800));
        let png = self.sandbox.screenshot(name, false)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        fs::copy(&png, dir.join(name))?;
        Ok(())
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

    /// Waits until the trace told `count` `call-window opened` lines in all.
    fn call_window_opened(&mut self, count: usize) -> SandboxResult {
        let is = |line: &Value| line["view"] == "call-window" && line["change"] == "opened";
        while self.trace.catch_up().iter().filter(|line| is(line)).count() < count {
            self.trace.next_where(&format!("call-window opened #{count}"), is)?;
        }
        Ok(())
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
        ..Settings::default()
    };
    opened.appearance.follow_system = false;
    opened.appearance.theme = teams_ui::theme::LIGHT_KEY;
    settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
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
