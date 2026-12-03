//! The child of the open-link QA: the real app (`ngteams::app::launch`) in the sandbox, with mock account a on the
//! parent's mock chat service and Trouter, serving its control socket where the parent hands links to it. When the
//! parent gives a link to start with, the app opens it once it runs, as `ngteams <link>` does with no app running.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb>`; the answer is
//! `re <n> <answer>` on stdout): the state of the shell, a theme, quit.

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
use teams_mock::{CHAT_BASE, CSA_BASE, LAB_A};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::ChatView;
use teams_ui::desktop::Desktop;
use teams_ui::link_notice::LinkNotice;
use teams_ui::shell::Shell;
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
pub const CHILD_ENV: &str = "QA_OL_CHILD";
/// The directory of the app's files.
pub const ROOT_ENV: &str = "QA_OL_ROOT";
/// The mock's chat service origin.
pub const ORIGIN_ENV: &str = "QA_OL_ORIGIN";
/// The mock's Trouter origin.
pub const TROUTER_ENV: &str = "QA_OL_TROUTER";
/// Mock account a's token.
pub const TOKEN_ENV: &str = "QA_OL_TOKEN_A";
/// The control socket the app serves.
pub const SOCKET_ENV: &str = "QA_OL_SOCKET";
/// A link the app opens once it runs, as one on its command line.
pub const LINK_ENV: &str = "QA_OL_LINK";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa-ol-ask";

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
    let socket = PathBuf::from(env(SOCKET_ENV)?);
    let link = std::env::var(LINK_ENV).ok();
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
                ctl: Some(socket),
                settings: teams_ui::SettingsModel::load(settings),
                bus: teams_ui::bus::address_from_env(),
                sign_in_again: std::rc::Rc::new(|_| std::rc::Rc::new(|_| {})),
                runner,
                read_only: false,
            },
        );
        match launched {
            Ok(launched) => {
                if let Some(link) = link {
                    app::open_link(link, cx);
                }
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

fn on_window(kit: &KitRoot, desktop: &Entity<Desktop>, verb: &str, _: &mut Window, cx: &mut App) -> String {
    let (head, rest) = verb.split_once(' ').unwrap_or((verb, ""));
    let Some(shell) = shell_of(kit, cx) else {
        return "no shell".to_owned();
    };
    match head {
        "state" => state_of(&shell, cx).to_string(),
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

fn state_of(shell: &Entity<Shell>, cx: &App) -> Value {
    let shell = shell.read(cx);
    let channel = shell.channel().map(|channel| {
        let channel = channel.read(cx);
        json!({
            "id": channel.channel(),
            "thread": channel.thread().map(|(id, _)| id.to_owned()),
            "thread_selected": channel.thread().and_then(|(_, thread)| thread.read(cx).selected().map(str::to_owned)),
            "thread_pill": channel.thread().is_some_and(|(_, thread)| thread.read(cx).scrolled_up()),
            "posts_selected": channel.posts().read(cx).selected().map(str::to_owned),
            "posts_pill": channel.posts().read(cx).scrolled_up(),
            "posts_pill_drawn": channel.posts().read(cx).pill_drawn(),
            "thread_pill_drawn": channel.thread().is_some_and(|(_, thread)| thread.read(cx).pill_drawn()),
        })
    });
    let notice = shell
        .team_dialog()
        .and_then(|dialog| dialog.clone().downcast::<LinkNotice>().ok())
        .map(|notice| notice.read(cx).words().to_string());
    let chat = shell.chat().map(|chat| chat.read(cx));
    json!({
        "main": format!("{:?}", shell.main()),
        "chat": chat.map(|chat| chat.conversation().to_owned()),
        "selected": chat.and_then(|chat| chat.selected().map(str::to_owned)),
        "pill": chat.is_some_and(ChatView::scrolled_up),
        "pill_drawn": chat.is_some_and(ChatView::pill_drawn),
        "channel": channel,
        "notice": notice,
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
            client: Arc::new(Client::new(http()?.with_csa(CSA_BASE)?)),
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
