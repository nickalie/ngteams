//! The child of the Find in chat QA: the real app (`ngteams::app::launch`) in the sandbox, with mock account a on the
//! parent's mock chat service and Trouter.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb>`; the answer is
//! `re <n> <answer>` on stdout): the state of the shell, a theme, a chat or channel to open, the compose box to take
//! the keyboard, quit.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, future, io};

use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use ngteams::accounts::Runner;
use ngteams::accounts_file::PersonalPaths;
use ngteams::app::{self, Launch};
use ngteams::secrets::AppSecrets;
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallFloor, Outbox};
use teams_mock::{CHAT_BASE, LAB_A};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::ChatView;
use teams_ui::chat_find::Found;
use teams_ui::compose::Compose;
use teams_ui::desktop::Desktop;
use teams_ui::shell::{Main, Shell};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::SandboxResult;

#[path = "../window.rs"]
#[expect(
    dead_code,
    reason = "the GUI tests share this support; this one uses its account only"
)]
mod support;

/// The child's mode: set means "run the app".
pub const CHILD_ENV: &str = "QA_CF_CHILD";
/// The directory of the app's files.
pub const ROOT_ENV: &str = "QA_CF_ROOT";
/// The mock's chat service origin.
pub const ORIGIN_ENV: &str = "QA_CF_ORIGIN";
/// The mock's Trouter origin.
pub const TROUTER_ENV: &str = "QA_CF_TROUTER";
/// Mock account a's token.
pub const TOKEN_ENV: &str = "QA_CF_TOKEN_A";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa-cf-ask";

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
}

pub fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let root = PathBuf::from(env(ROOT_ENV)?);
    let lab = MockLab::start(&root)?;
    let first = support::started(support::Alias::A, lab.engine()?)?;
    let runner = Runner {
        setup: Setup::new(PersonalPaths::new(
            root.join("ngteams-config"),
            root.join("ngteams-data"),
        ))?
        .with_secrets(AppSecrets::in_memory()),
        floor: CallFloor::new(),
        devices: None,
    };
    let outcome = run_app(&root, runner, first);
    drop(lab);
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
        "open-chat" => {
            shell.update(cx, |shell, cx| shell.open_chat(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        "open-channel" => {
            shell.update(cx, |shell, cx| shell.open_channel_id(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        "focus-compose" => match compose_of(&shell, cx) {
            Some(compose) => {
                compose.update(cx, |compose, cx| compose.focus(window, cx));
                "ok".to_owned()
            }
            None => "no compose".to_owned(),
        },
        other => format!("unknown {other}"),
    }
}

/// The compose box of the conversation shown: the chat's, or in a channel the open thread's, else the posts'.
fn compose_of(shell: &Entity<Shell>, cx: &App) -> Option<Entity<Compose>> {
    let shell = shell.read(cx);
    match shell.main() {
        Main::Chat(_) => shell.chat().map(|chat| chat.read(cx).compose().clone()),
        Main::Channel(_) => shell.channel().map(|channel| {
            let channel = channel.read(cx);
            let view = channel
                .thread()
                .map_or_else(|| channel.posts().clone(), |(_, thread)| thread.clone());
            view.read(cx).compose().clone()
        }),
        _ => None,
    }
}

fn hex(colour: u32) -> String {
    format!("{colour:06x}")
}

fn held(view: &ChatView) -> usize {
    view.message_items().count() + view.pending_items().count()
}

fn state_of(shell: &Entity<Shell>, window: &Window, cx: &App) -> Value {
    let compose_focused = compose_of(shell, cx).is_some_and(|compose| compose.read(cx).focused(window, cx));
    let shell = shell.read(cx);
    let find = shell.chat_find().map(|find| {
        let find = find.read(cx);
        let (found, more) = match find.found() {
            Found::Nothing => ("nothing", false),
            Found::Searching => ("searching", false),
            Found::Failed => ("failed", false),
            Found::Hits { more, .. } => ("hits", *more),
            Found::Files { more, .. } => ("files", *more),
        };
        let hits: Vec<Value> = find
            .hits()
            .iter()
            .map(|hit| {
                let hit = &hit.hit;
                json!({
                    "message": hit.target.message,
                    "thread": hit.target.thread,
                    "sender": hit.sender.to_string(),
                    "snippet": hit.snippet.to_string(),
                    "marked": hit.matched.iter().filter_map(|range| hit.snippet.get(range.clone())).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({
            "conversation": find.conversation(),
            "title": find.title(),
            "found": found,
            "more": more,
            "hits": hits,
            "highlighted": find.highlighted(),
            "focused": find.holds_focus(window, cx),
            "results_focused": find.results_focused(window),
        })
    });
    let chat = shell.chat().map(|chat| chat.read(cx));
    let channel = shell.channel().map(|channel| {
        let channel = channel.read(cx);
        json!({
            "id": channel.channel(),
            "thread": channel.thread().map(|(id, _)| id.to_owned()),
            "thread_held": channel.thread().map_or(0, |(_, thread)| held(thread.read(cx))),
            "posts": channel.posts().read(cx).message_items().map(|item| item.id.clone()).collect::<Vec<_>>(),
        })
    });
    let palette = teams_ui::theme::current(cx);
    json!({
        "main": format!("{:?}", shell.main()),
        "chat": chat.map(|chat| chat.conversation().to_owned()),
        "selected": chat.and_then(|chat| chat.selected().map(str::to_owned)),
        "held": chat.map_or(0, held),
        "channel": channel,
        "compose_focused": compose_focused,
        "find": find,
        "palette": { "background": hex(palette.background), "brand": hex(palette.brand) },
    })
}

// --- the mock's account ---

/// The parent's mock, as a's engine reaches it.
struct MockLab {
    runtime: tokio::runtime::Runtime,
    origin: String,
    trouter: String,
    root: PathBuf,
}

impl MockLab {
    fn start(root: &Path) -> SandboxResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        Ok(Self {
            runtime,
            origin: env(ORIGIN_ENV)?,
            trouter: env(TROUTER_ENV)?,
            root: root.to_owned(),
        })
    }

    fn engine(&self) -> SandboxResult<EngineHandle> {
        let _entered = self.runtime.enter();
        let tokens = Arc::new(Tokens {
            token: env(TOKEN_ENV)?,
            renewals: broadcast::channel(4).0,
        });
        let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &self.origin);
        let transport = Arc::new(http()?);
        let trouter = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &self.trouter)?
            .with_options(Options {
                backoff_base: Duration::from_millis(50),
                backoff_cap: Duration::from_millis(50),
                backoff_jitter_percent: 0,
                ..Options::default()
            });
        let store = self.root.join("store").join("a.sqlite");
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(engine::start(Parts {
            calls: None,
            store: Store::open(&store)?,
            client: Arc::new(Client::new(http()?)),
            outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), "bot-a".to_owned())),
            push: Some(Push::new(trouter)),
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })?)
    }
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
