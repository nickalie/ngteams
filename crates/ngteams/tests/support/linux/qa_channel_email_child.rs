//! The child of the channel email QA: the real app (`ngteams::app::launch`) in the sandbox.
//!
//! - `mock`: mock account a on the parent's mock chat service and Trouter.
//! - `own`: the made-up account a of the parent's own server, signed in with its password.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb>`; the answer is
//! `re <n> <answer>` on stdout): the state of the shell, a theme, the Teams page, the channel's "Get email address", quit.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, future, io};

use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{self, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::secrets::AppSecrets;
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallFloor, Outbox};
use teams_mock::{
    AMS_BASE, CHAT_BASE, CSA_BASE, LAB_A, MIDDLE_TIER_BASE, PRESENCE_BASE, PROVISIONING_BASE, USER_PROFILE_BASE,
};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::channel_menu::ChannelChoice;
use teams_ui::desktop::Desktop;
use teams_ui::shell::Shell;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::SandboxResult;

#[path = "../window.rs"]
#[expect(
    dead_code,
    reason = "the GUI tests share this support; this one uses its account and runner"
)]
mod support;

/// The child's mode (see the module docs).
pub const CHILD_ENV: &str = "QA_CE_CHILD";
/// The directory of the app's files.
pub const ROOT_ENV: &str = "QA_CE_ROOT";
/// The mock's chat service origin, or the own server's.
pub const ORIGIN_ENV: &str = "QA_CE_ORIGIN";
/// The mock's Trouter origin.
pub const TROUTER_ENV: &str = "QA_CE_TROUTER";
/// Mock account a's token.
pub const TOKEN_ENV: &str = "QA_CE_TOKEN";
/// The own server's certificate authority (PEM file).
pub const CA_ENV: &str = "QA_CE_CA";
/// The own server's made-up user that a signs in as.
pub const OWN_UPN_ENV: &str = "QA_CE_OWN_UPN";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa-ce-ask";

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
}

pub fn child(mode: &str) -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let root = PathBuf::from(env(ROOT_ENV)?);
    if mode == "own" {
        return own(&root);
    }
    if mode != "mock" {
        return Err(format!("unknown mode {mode}").into());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let engine = mock_engine(&runtime, &root)?;
    let first = support::started(support::Alias::A, engine)?;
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
    drop(runtime);
    outcome
}

/// The own server's account a, signed in with its password, as the app starts it.
fn own(root: &Path) -> SandboxResult {
    let (origin, ca, upn) = (env(ORIGIN_ENV)?, env(CA_ENV)?, env(OWN_UPN_ENV)?);
    let paths = PersonalPaths::new(root.join("account").join("config"), root.join("account").join("data"));
    let setup = Setup::new(paths)?;
    let server = accounts_file::OwnServer::parse(&origin, &ca)?;
    let store = MemorySecretStore::new();
    let runtime = ngteams::accounts::runtime()?;
    let password = Secret::new(super::own_password());
    let account = runtime.block_on(ngteams::signin::add_own(&setup, &upn, &server, &password, &store))?;
    let engine = ngteams::engine::start(&setup.paths, &account, CallFloor::new(), store, true, None)?;
    let first = Started {
        account,
        engine,
        calls: None,
    };
    let runner = support::runner(root)?;
    run_app(root, runner, first)
}

fn run_app(root: &Path, runner: Runner, first: Started<MemorySecretStore>) -> SandboxResult {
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
    match head {
        "state" => state_of(kit, cx).to_string(),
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
        "open-email" => open_email(kit, rest, window, cx),
        "teams-page" => {
            let Some(shell) = shell_of(kit, cx) else {
                return "no shell".to_owned();
            };
            shell.update(cx, |shell, cx| shell.open_teams_page(window, cx));
            "ok".to_owned()
        }
        other => format!("unknown {other}"),
    }
}

/// "Get email address" of the channel named `name` of the first team that has it, as its menu opens it.
fn open_email(kit: &KitRoot, name: &str, window: &mut Window, cx: &mut App) -> String {
    let Some(shell) = shell_of(kit, cx) else {
        return "no shell".to_owned();
    };
    shell.update(cx, Shell::close_team_dialog);
    let found = shell.read(cx).teams().read(cx).teams().and_then(|teams| {
        teams.iter().find_map(|team| {
            team.channels
                .iter()
                .find(|channel| channel.name == name)
                .map(|channel| (team.clone(), channel.clone()))
        })
    });
    let Some((team, channel)) = found else {
        return format!("no channel {name}");
    };
    shell.update(cx, |shell, cx| {
        shell.channel_chosen(&team, &channel, ChannelChoice::Email, window, cx);
    });
    "ok".to_owned()
}

fn hex(colour: u32) -> String {
    format!("{colour:06x}")
}

fn state_of(kit: &KitRoot, cx: &App) -> Value {
    let palette = teams_ui::theme::current(cx);
    let shell = shell_of(kit, cx);
    let shell = shell.as_ref().map(|shell| shell.read(cx));
    let channels: Vec<String> = shell
        .and_then(|shell| shell.teams().read(cx).teams())
        .map(|teams| {
            teams
                .iter()
                .flat_map(|team| team.channels.iter().map(|channel| channel.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "dialog": shell.is_some_and(|shell| shell.team_dialog().is_some()),
        "channels": channels,
        "toast": shell.and_then(|shell| shell.toast().map(ToString::to_string)),
        "palette": {
            "background": hex(palette.background),
            "surface": hex(palette.surface),
            "brand": hex(palette.brand),
        },
    })
}

// --- the mock's account ---

/// Mock account a's engine on the parent's mock.
fn mock_engine(runtime: &tokio::runtime::Runtime, root: &Path) -> SandboxResult<EngineHandle> {
    let _entered = runtime.enter();
    let (origin, trouter) = (env(ORIGIN_ENV)?, env(TROUTER_ENV)?);
    let tokens = Arc::new(Tokens {
        token: env(TOKEN_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let http = || -> SandboxResult<HttpTransport<Tokens>> {
        Ok(
            HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)?
                .with_ams(AMS_BASE)?
                .with_presence(PRESENCE_BASE)?
                .with_csa(CSA_BASE)?
                .with_user_profile(USER_PROFILE_BASE)?
                .with_provisioning(PROVISIONING_BASE)?
                .with_middle_tier(MIDDLE_TIER_BASE)?,
        )
    };
    let transport = Arc::new(http()?);
    let trouter =
        Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &trouter)?.with_options(Options {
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
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), "bot-a".to_owned())),
        push: Some(Push::new(trouter)),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?)
}

/// The mock token, for the transport and the push channel alike; it never runs out in a test.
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
