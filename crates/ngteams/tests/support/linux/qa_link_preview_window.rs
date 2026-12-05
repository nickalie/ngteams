//! Task 1209 in the UI sandbox: "When I send url in a message it doesn't show as url in the chat". The real app runs
//! mock account a as a child in the sandbox ([`child`]) on the parent's mock, which answers the gateway's preview of a
//! made-up site (`link-preview-compose.json`). The parent is the user at the keyboard:
//!
//! - it types a message with the site's address and a space, and the box shows the link's preview card;
//! - Enter sends it: the post's `properties.links` carries the preview as Teams' box sends it, and the sent message
//!   shows the card;
//! - the same in Teams Dark.
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1209-*.png`. Without weston 15, niri or
//! `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::Value;
use teams_mock::{AB_CHAT, ChatServiceMock, LAB_A, LAB_B};
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "../window.rs"]
#[expect(
    dead_code,
    reason = "the GUI tests share this support; this one uses its account only"
)]
mod support;

const FIXTURE: &str = include_str!("../../../../../tests/fixtures/chatsvc/link-preview-compose.json");
const SITE: &str = "https://www.example.org";
const PICTURE: &str = "https://www.example.org/static/made-up-social.jpg";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const STEP: Duration = Duration::from_millis(120);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_link_preview_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn ensure(holds: bool, what: impl FnOnce() -> String) -> SandboxResult {
    if holds { Ok(()) } else { Err(what().into()) }
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: WIDTH,
        height: HEIGHT,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_link_preview_window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    mock.post_as(LAB_B, AB_CHAT, "<p>Made-up hello from b</p>")
        .ok_or("the mock refused b's message")?;
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(240, 240, image::Rgba([206, 66, 43, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    runtime.block_on(mock.serve_link_preview(SITE, fixture["richInfo"].clone(), PICTURE, png));
    let root = tempfile::tempdir()?;
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (
            child::TOKEN_ENV.to_owned(),
            mock.token(LAB_A).ok_or("the mock's token")?,
        ),
    ];
    let mut user = User::start(&sandbox, root.path(), &env)?;
    let outcome = flows(&mut user, &runtime, &mock, &fixture);
    user.finish(outcome)?;
    drop(trouter);
    say("qa_link_preview_window: ok");
    Ok(())
}

// --- the user ---

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, env: &[(String, String)]) -> SandboxResult<Self> {
        let root = root.to_string_lossy().into_owned();
        let mut vars: Vec<(&str, &str)> = vec![(child::CHILD_ENV, "1"), (child::ROOT_ENV, &root)];
        vars.extend(env.iter().map(|(name, value)| (name.as_str(), value.as_str())));
        let spawned = sandbox.spawn(&std::env::current_exe()?, &[], &vars)?;
        let mut running = Running::new(spawned)?;
        if let Err(error) = running.line_where(STARTUP, |line| line == "ready") {
            return Err(running.fail(&format!("no ready line: {error:?}{}", sandbox.logs())));
        }
        let user = Self {
            sandbox,
            running: Some(running),
            input: sandbox.input()?,
            asked: 0,
        };
        thread::sleep(SETTLE);
        Ok(user)
    }

    fn finish(&mut self, outcome: SandboxResult) -> SandboxResult {
        if outcome.is_err() {
            let _ = self.shot("failed");
        }
        let quit = self.quit();
        outcome?;
        quit
    }

    fn running(&self) -> SandboxResult<&Running> {
        self.running.as_ref().ok_or_else(|| "the app has quit".into())
    }

    fn ask(&mut self, verb: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.sandbox.path(&format!("{}.staged", child::ASK));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.sandbox.path(child::ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running()?
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
    }

    fn until(&mut self, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let start = Instant::now();
        loop {
            let state: Value = serde_json::from_str(&self.ask("state")?)?;
            if wanted(&state) {
                return Ok(state);
            }
            if start.elapsed() > WAIT {
                return Err(format!("{what}: never came; last {state}").into());
            }
            thread::sleep(POLL);
        }
    }

    fn quit(&mut self) -> SandboxResult {
        if self.running.is_none() {
            return Ok(());
        }
        self.ask("quit")?;
        let running = self.running.take().ok_or("the app has quit")?;
        let (status, stderr) = running.finish(WAIT)?;
        ensure(status.success(), || format!("the app exited {status}: {stderr}"))
    }

    fn keys(&mut self, specs: &[&str]) -> SandboxResult {
        for spec in specs {
            let (modifiers, key) =
                ui_sandbox::input::parse_key(spec, self.input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
            self.input.key_with(&modifiers, key)?;
            thread::sleep(STEP);
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> SandboxResult {
        self.input.type_text(text)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// A screenshot as `qa1209-<name>.png`, under `target/ui-shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.input.move_to(30, HEIGHT - 60)?;
        thread::sleep(SETTLE);
        let file = format!("qa1209-{name}.png");
        let png = self.sandbox.screenshot(&file, false)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        let kept = dir.join(&file);
        fs::copy(&png, &kept)?;
        say(&format!("shot {}", kept.display()));
        Ok(kept)
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

// --- the flows ---

fn flows(
    user: &mut User<'_>,
    runtime: &tokio::runtime::Runtime,
    mock: &ChatServiceMock,
    fixture: &Value,
) -> SandboxResult {
    for (sent, (theme, words)) in [("light", "Made-up light check"), ("dark", "Made-up dark check")]
        .into_iter()
        .enumerate()
    {
        user.ask(&format!("theme {theme}"))?;
        user.ask("open")?;
        user.until("the a-b chat and its box", |state| {
            state["chat"] == AB_CHAT && state["focused"] == true
        })?;
        user.type_text(&format!("{words} {SITE}"))?;
        user.keys(&["space"])?;
        let state = user.until("the box shows the link's preview", |state| {
            state["box_preview"].as_str() == Some(SITE)
        })?;
        picture_read(runtime, mock)?;
        say(&format!("box preview: {}", state["box_title"]));
        user.shot(&format!("1-box-{theme}"))?;
        user.keys(&["enter"])?;
        let state = user.until("the sent message shows the card", |state| {
            state["box_preview"].is_null()
                && state["cards"].as_array().is_some_and(|cards| {
                    cards.len() == sent + 1 && cards.iter().all(|card| card == "A Made-up Example Site")
                })
        })?;
        say(&format!("sent cards: {}", state["cards"]));
        user.shot(&format!("2-sent-{theme}"))?;
        let posted = runtime.block_on(mock.received_requests());
        let body = posted
            .iter()
            .filter(|request| request.method.as_str() == "POST" && request.url.path().ends_with("/messages"))
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .find(|body| body.contains(words))
            .ok_or("the post never reached the mock")?;
        let body: Value = serde_json::from_str(&body)?;
        let links: Value = serde_json::from_str(body["properties"]["links"].as_str().ok_or("no links")?)?;
        ensure(links == fixture["sent"]["on"], || format!("the post's links: {links}"))?;
    }
    Ok(())
}

/// Waits until a's app read the card's picture from the gateway's thumbnail, at most [`WAIT`].
fn picture_read(runtime: &tokio::runtime::Runtime, mock: &ChatServiceMock) -> SandboxResult {
    let start = Instant::now();
    loop {
        let read = runtime.block_on(mock.received_requests()).iter().any(|request| {
            request.url.path() == "/urlp/v1/url/image/Thumbnail" && request.url.as_str().contains("made-up-social")
        });
        if read {
            return Ok(());
        }
        ensure(start.elapsed() < WAIT, || {
            "the card's picture was not read from the gateway".to_owned()
        })?;
        thread::sleep(POLL);
    }
}

mod child {
    //! The child: the real app (`ngteams::app::launch`) in the sandbox, with mock account a on the parent's mock chat
    //! service, async gateway and Trouter. It answers the parent's questions through a file in the sandbox dir
    //! (`<n> <verb>`; the answer is `re <n> <answer>` on stdout): the state, open the a-b chat, a theme, quit.

    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;
    use std::{fs, future};

    use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
    use ngteams::accounts::Runner;
    use ngteams::app::{self, Launch};
    use ngteams::secrets::AppSecrets;
    use ngteams::setup::Setup;
    use serde_json::{Value, json};
    use teams_auth::secrets::Secret;
    use teams_auth::session::{AccessToken, Renewal};
    use teams_auth::token::TokenError;
    use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
    use teams_core::{CallFloor, Outbox};
    use teams_mock::{AB_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, LAB_A};
    use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
    use teams_store::Store;
    use teams_trouter::{Options, Trouter, TrouterCredentials};
    use teams_ui::desktop::Desktop;
    use teams_ui::shell::Shell;
    use teams_ui::view::Root;
    use teams_ui::window::KitRoot;
    use tokio::sync::broadcast;
    use ui_sandbox::SandboxResult;

    use super::{say, support};

    pub const CHILD_ENV: &str = "QA1209_CHILD";
    pub const ROOT_ENV: &str = "QA1209_ROOT";
    pub const ORIGIN_ENV: &str = "QA1209_ORIGIN";
    pub const TROUTER_ENV: &str = "QA1209_TROUTER";
    pub const TOKEN_ENV: &str = "QA1209_TOKEN_A";
    pub const ASK: &str = "qa1209-ask";

    fn env(name: &str) -> SandboxResult<String> {
        Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
    }

    pub fn child() -> SandboxResult {
        ngteams::read_only::window_allowed_here()?;
        let root = PathBuf::from(env(ROOT_ENV)?);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let first = support::started(support::Alias::A, engine(&runtime, &root)?)?;
        let runner = Runner {
            setup: Setup::new(ngteams::accounts_file::PersonalPaths::new(
                root.join("ngteams-config"),
                root.join("ngteams-data"),
            ))?
            .with_secrets(AppSecrets::in_memory()),
            floor: CallFloor::new(),
            devices: None,
        };
        let outcome = run_app(&root, runner, first);
        drop(runtime);
        outcome
    }

    fn run_app(
        root: &Path,
        runner: Runner,
        first: ngteams::accounts::Started<teams_auth::secrets::MemorySecretStore>,
    ) -> SandboxResult {
        let settings = teams_ui::SettingsFile::new(root.join("ui").join("settings.toml"));
        let failed = Arc::new(Mutex::new(None));
        let failed_in_app = Arc::clone(&failed);
        let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
        application.run(move |cx: &mut App| {
            let launched = app::launch(
                cx,
                Launch {
                    first,
                    others: Vec::new(),
                    trace: Arc::new(teams_ui::ViewTrace::off()),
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
                        after_frames(window, 3, |_, _| say("ready"));
                    });
                    answer(launched.window, launched.desktop, cx);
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

    fn after_frames(window: &Window, frames: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
        window.on_next_frame(move |window, cx| {
            if frames <= 1 {
                done(window, cx);
            } else {
                after_frames(window, frames - 1, done);
            }
        });
    }

    fn shell_of(kit: &KitRoot, cx: &App) -> Option<Entity<Shell>> {
        kit.view()
            .clone()
            .downcast::<Root>()
            .ok()?
            .read(cx)
            .shell_in(cx)
            .cloned()
    }

    fn answer(window: WindowHandle<KitRoot>, desktop: Entity<Desktop>, cx: &mut App) {
        let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
            say("no sandbox dir");
            return;
        };
        let ask = PathBuf::from(dir).join(ASK);
        cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(Duration::from_millis(20)).await;
                let Ok(question) = fs::read_to_string(&ask) else {
                    continue;
                };
                let _ = fs::remove_file(&ask);
                let (seq, verb) = question.split_once(' ').unwrap_or((question.as_str(), ""));
                if verb == "quit" {
                    say(&format!("re {seq} ok"));
                    cx.update(|cx| desktop.update(cx, Desktop::quit));
                    continue;
                }
                let reply = window
                    .update(cx, |kit, window, cx| on_window(kit, &desktop, verb, window, cx))
                    .unwrap_or_else(|_| "no window".to_owned());
                say(&format!("re {seq} {reply}"));
            }
        })
        .detach();
    }

    fn on_window(kit: &KitRoot, desktop: &Entity<Desktop>, verb: &str, window: &mut Window, cx: &mut App) -> String {
        let (head, rest) = verb.split_once(' ').unwrap_or((verb, ""));
        let Some(shell) = shell_of(kit, cx) else {
            return "no shell".to_owned();
        };
        match head {
            "state" => state_of(&shell, window, cx).to_string(),
            "open" => {
                shell.update(cx, |shell, cx| shell.open_chat(AB_CHAT.to_owned(), window, cx));
                if let Some(chat) = shell.read(cx).chat().cloned() {
                    let compose = chat.read(cx).compose().clone();
                    compose.update(cx, |compose, cx| compose.focus(window, cx));
                }
                "ok".to_owned()
            }
            "theme" => {
                let key = if rest == "dark" {
                    teams_ui::theme::DARK_KEY
                } else {
                    teams_ui::theme::LIGHT_KEY
                };
                let model = desktop.read(cx).settings().clone();
                model.update(cx, |model, cx| {
                    model.change(
                        move |settings| {
                            settings.appearance.follow_system = false;
                            settings.appearance.theme = key;
                        },
                        cx,
                    );
                });
                "ok".to_owned()
            }
            other => format!("unknown {other}"),
        }
    }

    /// The open chat, whether its box has the keys, the preview its box shows, and the titles of its messages' cards.
    fn state_of(shell: &Entity<Shell>, window: &Window, cx: &App) -> Value {
        let Some(chat) = shell.read(cx).chat() else {
            return json!({"chat": null});
        };
        let chat = chat.read(cx);
        let compose = chat.compose().read(cx);
        let preview = compose.shown_link_preview();
        let cards: Vec<String> = chat
            .message_items()
            .flat_map(|item| item.links.iter().map(|card| card.title.clone()))
            .collect();
        json!({
            "chat": chat.conversation(),
            "focused": compose.focused(window, cx),
            "box_preview": preview.map(|preview| preview.url.clone()),
            "box_title": preview.map(|preview| preview.title.trim().to_owned()),
            "cards": cards,
        })
    }

    fn engine(runtime: &tokio::runtime::Runtime, root: &Path) -> SandboxResult<EngineHandle> {
        let _entered = runtime.enter();
        let tokens = Arc::new(Tokens {
            token: env(TOKEN_ENV)?,
            renewals: broadcast::channel(4).0,
        });
        let origin = env(ORIGIN_ENV)?;
        let http = || -> SandboxResult<HttpTransport<Tokens>> {
            Ok(HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)?.with_ams(AMS_BASE)?)
        };
        let transport = Arc::new(http()?);
        let trouter = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &env(TROUTER_ENV)?)?
            .with_options(Options {
                backoff_base: Duration::from_millis(50),
                backoff_cap: Duration::from_millis(50),
                backoff_jitter_percent: 0,
                ..Options::default()
            });
        let store = root.join("store").join("a.sqlite");
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(engine::start(Parts {
            calls: None,
            store: Store::open(&store)?,
            client: Arc::new(Client::new(http()?.with_csa(CSA_BASE)?)),
            outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), "bot-a".to_owned())),
            push: Some(Push::new(trouter)),
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })?)
    }

    /// a's mock token, for the transport and the push channel alike; it never runs out in a test.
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
}
