//! The child of the notification settings QA: the real app (`ngteams::app::launch`) in the sandbox, with mock account
//! a (and b, when the parent asks for two accounts) on the parent's mock chat service and Trouter.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb>`; the answer is
//! `re <n> <answer>` on stdout): the state of the window, the Notifications page, a scroll of the page, a change of
//! one option (the `NotificationChange` that its control sends, given to the page), a theme, an account to show, quit.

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
use teams_mock::{AB_CHAT, CHAT_BASE, LAB_A, LAB_B};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri, NotificationChange, NotificationSettings};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::desktop::Desktop;
use teams_ui::settings_view::Page;
use teams_ui::shell::Shell;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::SandboxResult;

#[path = "../window.rs"]
#[expect(
    dead_code,
    reason = "the GUI tests share this support; this one uses its accounts only"
)]
mod support;

/// The child's mode: set means "run the app".
pub const CHILD_ENV: &str = "QA1255_CHILD";
/// The directory of the app's files.
pub const ROOT_ENV: &str = "QA1255_ROOT";
/// The mock's chat service origin.
pub const ORIGIN_ENV: &str = "QA1255_ORIGIN";
/// The mock's Trouter origin.
pub const TROUTER_ENV: &str = "QA1255_TROUTER";
/// Mock account a's token.
pub const TOKEN_A_ENV: &str = "QA1255_TOKEN_A";
/// Mock account b's token; set means "b signs in too".
pub const TOKEN_B_ENV: &str = "QA1255_TOKEN_B";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa1255-ask";

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
}

/// Each option the page shows, by its field name, as JSON.
pub fn settings_json(settings: &NotificationSettings) -> Value {
    json!({
        "mute_all": settings.mute_all,
        "allow_urgent": settings.allow_urgent,
        "play_sounds": settings.play_sounds,
        "alert_sound": json!(settings.alert_sound),
        "urgent_sounds": settings.urgent_sounds,
        "urgent_sound": json!(settings.urgent_sound),
        "call_sounds": settings.call_sounds,
        "busy_sounds": settings.busy_sounds,
        "previews": settings.previews,
        "during_meetings": settings.during_meetings,
        "missed_activity_emails": json!(settings.missed_activity_emails),
        "chat_messages": json!(settings.chat_messages),
        "mentions": settings.mentions,
        "channel_mentions": json!(settings.channel_mentions),
        "tag_mentions": json!(settings.tag_mentions),
        "everyone_mentions": json!(settings.everyone_mentions),
        "personal_mentions": json!(settings.personal_mentions),
        "replies": json!(settings.replies),
        "likes": json!(settings.likes),
        "channel_posts": json!(settings.channel_posts),
        "include_replies": settings.include_replies,
        "meeting_start": settings.meeting_start,
        "meeting_join_bar": settings.meeting_join_bar,
        "meet_now_start": settings.meet_now_start,
        "accepted_meeting_chat": json!(settings.accepted_meeting_chat),
        "tentative_meeting_chat": json!(settings.tentative_meeting_chat),
        "calendar_invites": json!(settings.calendar_invites),
        "calendar_forwards": json!(settings.calendar_forwards),
        "unfamiliar": settings.unfamiliar,
    })
}

pub fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let root = PathBuf::from(env(ROOT_ENV)?);
    let lab = MockLab::start(&root)?;
    let first = support::started(support::Alias::A, lab.engine(LAB_A, &env(TOKEN_A_ENV)?, "a")?)?;
    let others = match std::env::var(TOKEN_B_ENV) {
        Ok(token) => vec![support::started(support::Alias::B, lab.engine(LAB_B, &token, "b")?)?],
        Err(_) => Vec::new(),
    };
    let runner = Runner {
        setup: Setup::new(PersonalPaths::new(
            root.join("ngteams-config"),
            root.join("ngteams-data"),
        ))?
        .with_secrets(AppSecrets::in_memory()),
        floor: CallFloor::new(),
        devices: None,
    };
    for account in std::iter::once(&first.account).chain(others.iter().map(|started| &started.account)) {
        account.save(&runner.setup.paths)?;
    }
    let outcome = run_app(&root, runner, first, others);
    drop(lab);
    outcome
}

type Started = ngteams::accounts::Started<teams_auth::secrets::MemorySecretStore>;

fn run_app(root: &Path, runner: Runner, first: Started, others: Vec<Started>) -> SandboxResult {
    let settings = teams_ui::SettingsFile::new(root.join("ui").join("settings.toml"));
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first,
                others,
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
    if head == "switch" {
        return switch(desktop, rest, cx);
    }
    let Some(shell) = shell_of(kit, cx) else {
        return "no shell".to_owned();
    };
    match head {
        "state" => state_of(desktop, &shell, cx).to_string(),
        "page" => {
            shell.update(cx, |shell, cx| {
                shell.open_settings_page(Page::Notifications, window, cx);
            });
            "ok".to_owned()
        }
        "scroll" => {
            let top = rest.parse::<f32>().unwrap_or_default();
            shell.read(cx).settings_view().read(cx).scroll_page_to(top);
            window.refresh();
            "ok".to_owned()
        }
        "change" => match serde_json::from_str::<NotificationChange>(rest) {
            Ok(change) => {
                let view = shell.read(cx).settings_view().clone();
                view.update(cx, |view, cx| view.change_notification(change, cx));
                "ok".to_owned()
            }
            Err(error) => format!("bad change: {error}"),
        },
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

fn switch(desktop: &Entity<Desktop>, alias: &str, cx: &mut App) -> String {
    let upn = format!("bot-{alias}@");
    let key = desktop
        .read(cx)
        .accounts()
        .read(cx)
        .tiles()
        .iter()
        .find(|tile| tile.detail.starts_with(&upn))
        .map(|tile| tile.key.clone());
    let Some(key) = key else {
        return format!("no account {alias}");
    };
    desktop.update(cx, |desktop, cx| desktop.switch(&key, cx));
    "ok".to_owned()
}

fn state_of(desktop: &Entity<Desktop>, shell: &Entity<Shell>, cx: &App) -> Value {
    let shell = shell.read(cx);
    let view = shell.settings_view().read(cx);
    json!({
        "account": desktop.read(cx).accounts().read(cx).active().map(|tile| tile.detail.to_string()),
        "main": format!("{:?}", shell.main()),
        "page": format!("{:?}", view.page()),
        "shown": view.shown_notification_settings().as_ref().map(settings_json),
        "rules": settings_json(shell.models().notifications.read(cx).settings()),
        "chat_changed": shell.models().chats.read(cx).changed_at(AB_CHAT),
    })
}

// --- the mock's accounts ---

/// The parent's mock, as the engines reach it.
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

    fn engine(&self, mri: &str, token: &str, alias: &str) -> SandboxResult<EngineHandle> {
        let _entered = self.runtime.enter();
        let tokens = Arc::new(Tokens {
            token: token.to_owned(),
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
        let store = self.root.join("store").join(format!("{alias}.sqlite"));
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(engine::start(Parts {
            calls: None,
            store: Store::open(&store)?,
            client: Arc::new(Client::new(http()?)),
            outbox: Outbox::new(transport, Author::new(Mri::new(mri), format!("bot-{alias}"))),
            push: Some(Push::new(trouter)),
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })?)
    }
}

/// An account's mock token, for the transport and the push channel alike; it never runs out in a test.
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
