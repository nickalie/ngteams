//! A chat opened during a large account's first sync, seen in the app's window in the UI sandbox (`harness = false`:
//! GPUI runs on the process's main thread).
//!
//! The parent runs the mock (`teams-mock`) with [`CHATS`] more chats of a's and holds the catch-up's messages read of
//! [`HELD`]. It runs the app (a's engine on that mock, its debug log on) as a child in the sandbox, with a control
//! socket and every thread's stack at [`SMALL_STACK`]. The push channel's first catch-up waits on the held read, and
//! the user opens [`OPENED`], which the catch-up has not synced yet. The app must not abort: the opened chat shows its
//! message while the read is held, the catch-up ends once it goes, and the app quits cleanly. This runs [`STARTS`]
//! times, each on a new mock and a new store.
//!
//! The debug build of the real app once overflowed the engine thread's 2 MiB stack on this path. The mock's token
//! type makes the engine's frames about 4 times smaller than the real session's. The child's stack is an eighth of the
//! default, so the path keeps a margin: the unfixed engine overflows it in its first catch-up. Screenshots are kept
//! under `target/ui-shots/first-sync-stack-*.png`.
//!
//! Without weston 15, niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _, RawFd};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, future, thread};

use gpui::{App, Window, WindowingModes};
use ngteams::app::{self, Launch};
#[path = "../window.rs"]
mod support;
use ngteams::descriptors::adopt_trace;
use support::{Alias, display_name};
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::Outbox;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_ctl::protocol::{CtlEvent, EventFilter, EventLine, OpenTarget, Request, Response};
use teams_ctl::{Client, Timeouts};
use teams_mock::{
    CHAT_BASE, CSA_BASE, ChatServiceMock, Front, Hold, LAB_A, TrouterMock, synthetic_chat, synthetic_text,
};
use teams_proto::{Author, Client as ChatClient, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::tray::{MENU_PATH, MENU_QUIT};
use tokio::sync::broadcast;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

/// Which mode the process runs in: unset the parent, `app` the child.
const CHILD_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_TEST";
const TRACE_FD_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_TRACE_FD";
const ORIGIN_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_ORIGIN";
const TROUTER_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_TROUTER";
const TOKEN_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_TOKEN";
const DIR_ENV: &str = "NGTEAMS_FIRST_SYNC_STACK_DIR";
/// The child's threads' stack: an eighth of Rust's default 2 MiB.
const SMALL_STACK: &str = "262144";
/// The synthetic chats the account has besides the lab's.
const CHATS: usize = 200;
/// The chat whose catch-up messages read is held.
const HELD: usize = 10;
/// The chat the user opens while the held read waits: the catch-up has not synced it yet.
const OPENED: usize = 40;
/// How many times the app starts on a new account.
const STARTS: usize = 3;
const STARTUP: Duration = Duration::from_secs(90);
const WAIT: Duration = Duration::from_secs(30);

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV).as_deref() {
        Ok("app") => child(),
        Ok(other) => Err(format!("unknown mode {other}").into()),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("first_sync_stack_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("ngteams first sync stack", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    for start in 1..=STARTS {
        let service = Service::start(&runtime)?;
        a_chat_opened_during_the_first_sync_shows_its_message(&sandbox, &service, start)
            .map_err(|error| format!("start {start}: {error}{}", sandbox.logs()))?;
        say(&format!("start {start}: ok"));
    }
    say("ngteams first sync stack: ok");
    Ok(())
}

fn a_chat_opened_during_the_first_sync_shows_its_message(
    sandbox: &Sandbox,
    service: &Service,
    start: usize,
) -> SandboxResult {
    let dir = tempfile::tempdir()?;
    let held = service.hold_messages(HELD);
    let mut run = AppRun::launch(sandbox, service, dir.path())?;
    let caught_up = run.follow_catch_up()?;
    if !held.wait_entered(STARTUP) {
        return Err(run.running.fail(&"the catch-up never read the held chat's messages"));
    }
    let opened = synthetic_chat(OPENED);
    run.open(&opened)?;
    run.wait_chat_view(&opened, 1)?;
    let texts: Vec<String> = run.messages(&opened)?.into_iter().map(|(_, text)| text).collect();
    if texts != [synthetic_text(OPENED)] {
        return Err(run.running.fail(&format!("{opened} holds {texts:?}")));
    }
    if let Ok(event) = caught_up.try_recv() {
        return Err(run
            .running
            .fail(&format!("the catch-up ended before the held read went: {event:?}")));
    }
    AppRun::shot(sandbox, &format!("first-sync-stack-{start}-opened.png"))?;
    if !held.release() {
        return Err(run
            .running
            .fail(&"the held read went at its limit before the checks ended"));
    }
    if let Err(error) = wait_event(&caught_up, "caught_up", Duration::from_secs(120)) {
        return Err(run.running.fail(&error));
    }
    let held_texts: Vec<String> = run
        .messages(&synthetic_chat(HELD))?
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    if held_texts != [synthetic_text(HELD)] {
        return Err(run.running.fail(&format!("the held chat holds {held_texts:?}")));
    }
    run.quit(sandbox)
}

/// The mock with the large account.
struct Service {
    mock: ChatServiceMock,
    /// The app reaches the mock through it, where the holds wait.
    front: Front,
    trouter: TrouterMock,
}

impl Service {
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<Self> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        let front = mock.start_front()?;
        if mock.add_synthetic_chats(CHATS).len() != CHATS {
            return Err("the mock made no synthetic chats".into());
        }
        Ok(Self { mock, front, trouter })
    }

    /// Holds the messages reads of synthetic chat `n`.
    fn hold_messages(&self, n: usize) -> Hold {
        let id = synthetic_chat(n);
        let segment = id.replace(':', "%3A").replace('@', "%40");
        self.mock.hold(move |target| {
            let path = target.split('?').next().unwrap_or_default();
            path.ends_with(&format!("/conversations/{segment}/messages")) || path.ends_with(&format!("/{id}/messages"))
        })
    }
}

/// The waits on an event of the catch-up, which fail on its failure.
fn wait_event(events: &mpsc::Receiver<EventLine>, kind: &str, within: Duration) -> SandboxResult<EventLine> {
    loop {
        let event = events.recv_timeout(within).map_err(|_| format!("no {kind} event"))?;
        if event.event.kind() == kind {
            return Ok(event);
        }
        if let CtlEvent::CatchUpFailed { .. } = event.event {
            return Err(format!("the catch-up failed: {event:?}").into());
        }
    }
}

/// The app running in the sandbox: its process, its view trace and its control socket.
struct AppRun {
    running: Running,
    trace: mpsc::Receiver<serde_json::Value>,
    ctl: PathBuf,
}

impl AppRun {
    /// Starts the app on `service` with its store, settings and log in `dir`; once its window is drawn.
    fn launch(sandbox: &Sandbox, service: &Service, dir: &Path) -> SandboxResult<Self> {
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let token = service.mock.token(LAB_A).ok_or("the mock's token for a")?;
        let origin = service.front.origin().to_owned();
        let dir_text = dir.to_string_lossy().into_owned();
        let child = sandbox.spawn_with_fds(
            &std::env::current_exe()?,
            &[],
            &[
                (CHILD_ENV, "app"),
                (TRACE_FD_ENV, &fd),
                (ORIGIN_ENV, &origin),
                (TROUTER_ENV, service.trouter.origin()),
                (TOKEN_ENV, &token),
                (DIR_ENV, &dir_text),
                ("RUST_MIN_STACK", SMALL_STACK),
            ],
            &[writer.as_fd()],
        )?;
        drop(writer);
        let mut running = Running::new(child)?;
        let (sender, trace) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or(serde_json::Value::String(line));
                let _ = sender.send(value);
            }
        });
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
        let run = Self {
            running,
            trace,
            ctl: dir.join("ctl.sock"),
        };
        wait_until(WAIT, || Client::connect(&run.ctl, Timeouts::default()).ok()).ok_or("no control socket")?;
        Ok(run)
    }

    /// `request` over the control socket, as `ngteamsctl` sends it.
    fn ask(&mut self, request: Request) -> SandboxResult<Response> {
        let answer =
            Client::connect(&self.ctl, Timeouts::default()).and_then(|mut client| client.request(None, request));
        answer.map_err(|error| self.running.fail(&format!("the control socket: {error}")))
    }

    /// The next trace line that `found` takes, named `what` in the error.
    fn next_where(&mut self, what: &str, found: impl Fn(&serde_json::Value) -> bool) -> SandboxResult {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.trace.recv_timeout(left) {
                Ok(line) if found(&line) => return Ok(()),
                Ok(_) => {}
                Err(_) => return Err(self.running.fail(&format!("no trace line {what}"))),
            }
        }
    }

    /// `ngteamsctl open chat <chat>`, then the trace's `chat opened`.
    fn open(&mut self, chat: &str) -> SandboxResult {
        self.ask(Request::Open {
            target: OpenTarget::Chat { chat: chat.to_owned() },
        })?;
        self.next_where(&format!("chat {chat} opened"), |line| {
            line["view"] == "chat" && line["change"] == "opened" && line["conversation"] == chat
        })
    }

    /// Waits for the chat view of `chat` to show `count` messages.
    fn wait_chat_view(&mut self, chat: &str, count: usize) -> SandboxResult {
        self.next_where(&format!("chat-view shown for {chat} with {count} messages"), |line| {
            line["view"] == "chat-view"
                && line["change"] == "shown"
                && line["conversation"] == chat
                && line["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.len() == count)
        })
    }

    /// `ngteamsctl messages <chat>`: its messages' ids and texts.
    fn messages(&mut self, chat: &str) -> SandboxResult<Vec<(String, String)>> {
        match self.ask(Request::Messages {
            chat: chat.to_owned(),
            limit: Some(50),
            before: None,
            since: None,
            until: None,
        })? {
            Response::Messages { messages, .. } => {
                Ok(messages.into_iter().map(|message| (message.id, message.text)).collect())
            }
            other => Err(format!("messages answered {other:?}").into()),
        }
    }

    /// `ngteamsctl events --kind caught_up,catch_up_failed --follow`, read on a thread of its own.
    fn follow_catch_up(&self) -> SandboxResult<mpsc::Receiver<EventLine>> {
        let client = Client::connect(&self.ctl, Timeouts::default())?;
        let filter = EventFilter {
            kinds: vec!["caught_up".to_owned(), "catch_up_failed".to_owned()],
            ..EventFilter::default()
        };
        let mut events = client.subscribe(None, filter)?;
        events.set_read_timeout(None)?;
        let (sender, received) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(Some(event)) = events.next_event() {
                if sender.send(event).is_err() {
                    return;
                }
            }
        });
        Ok(received)
    }

    /// A screenshot of the window, kept as `target/ui-shots/<name>`.
    fn shot(sandbox: &Sandbox, name: &str) -> SandboxResult {
        // the frames after the trace's line
        thread::sleep(Duration::from_millis(500));
        let png = sandbox.screenshot(name, true)?;
        fs::copy(&png, shots_dir()?.join(name))?;
        Ok(())
    }

    /// Quits through the tray menu, as a user does; once the app ended and released its engine.
    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        let name = format!("org.kde.StatusNotifierItem-{}-1", self.running.pid());
        let host = sandbox.bus().connect()?;
        let menu = zbus::blocking::Proxy::new(&host, name.as_str(), MENU_PATH, "com.canonical.dbusmenu")?;
        menu.call_method("Event", &(MENU_QUIT, "clicked", zbus::zvariant::Value::from(""), 0_u32))?;
        self.running
            .line_where(WAIT, |line| line == "engine-released")
            .map_err(|error| self.running.fail(&format!("the engine wasn't released: {error:?}")))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        if !status.success() {
            return Err(format!("the app exited {status}: {stderr}").into());
        }
        Ok(())
    }
}

/// Where the screenshots are kept: `target/ui-shots/`, never committed.
fn shots_dir() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

// --- the child ---

/// One account's mock token, for the transport and the push channel alike.
struct Tokens {
    token: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }

    fn bearer_rejected(
        &self,
        _audience: &str,
        _rejected: &Secret,
    ) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(self.access()))
    }

    fn ic3_after(&self, _old: &Secret) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(self.access()))
    }

    fn renewals(&self) -> broadcast::Receiver<Renewal> {
        self.renewals.subscribe()
    }
}

impl Tokens {
    fn access(&self) -> AccessToken {
        AccessToken {
            token: Secret::new(self.token.clone()),
            expires_at: std::time::SystemTime::now() + Duration::from_secs(7_200),
            scopes: Vec::new(),
        }
    }
}

/// a's engine on the parent's mock with its push channel, its store in `dir`.
fn engine_on_the_mock(dir: &Path) -> SandboxResult<EngineHandle> {
    let origin = std::env::var(ORIGIN_ENV)?;
    let tokens = Arc::new(Tokens {
        token: std::env::var(TOKEN_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin);
    let transport = Arc::new(http()?);
    let trouter = Trouter::with_mock_origin(
        Arc::clone(&transport),
        Arc::clone(&tokens),
        &std::env::var(TROUTER_ENV)?,
    )?
    .with_options(Options {
        backoff_base: Duration::from_millis(50),
        backoff_cap: Duration::from_millis(50),
        backoff_jitter_percent: 0,
        ..Options::default()
    });
    let author = Author::new(Mri::new(LAB_A), display_name("bot-a@lab.example.test"));
    Ok(engine::start(Parts {
        calls: None,
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(ChatClient::new(http()?.with_csa(CSA_BASE)?)),
        outbox: Outbox::new(transport, author),
        push: Some(Push::new(trouter)),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?)
}

/// Runs `done` once `frames` more frames of `window` have been presented.
fn after_frames(window: &Window, frames: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if frames <= 1 {
            done(window, cx);
        } else {
            after_frames(window, frames - 1, done);
        }
    });
}

/// The app's debug log in `dir`, as the user's "Debug" setting writes it: every request and answer in full.
fn debug_log(dir: &Path) -> SandboxResult {
    let config = teams_log::Config {
        dir: dir.join("log"),
        setting: teams_log::Level::Debug,
        env: None,
        rotation: teams_log::file::Rotation::default(),
    };
    teams_log::install(&config).map_err(|error| format!("the app's log: {error}"))?;
    Ok(())
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let fd: RawFd = std::env::var(TRACE_FD_ENV)?.parse()?;
    let trace = teams_ui::ViewTrace::new(adopt_trace(fd)?);
    let dir = PathBuf::from(std::env::var(DIR_ENV)?);
    debug_log(&dir)?;
    let engine = engine_on_the_mock(&dir)?;
    let first = support::started(Alias::A, engine)?;
    let settings = teams_ui::SettingsFile::new(dir.join("ui").join("a.toml"));
    let runner = support::runner(&dir)?;
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let ctl = dir.join("ctl.sock");
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first,
                others: Vec::new(),
                trace: Arc::new(trace),
                ctl: Some(ctl),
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
                    after_frames(window, 3, |_, _| say("ready"));
                });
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
    let store = Store::open(&support::store_file(&dir, Alias::A))?;
    if store.engine_lock().is_ok() {
        say("engine-released");
    }
    Ok(())
}
