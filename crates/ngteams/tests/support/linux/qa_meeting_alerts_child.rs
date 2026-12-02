//! The child of the meeting alerts QA: the real app (`ngteams::app::launch`) in the sandbox, with mock account a on
//! the parent's mock (its chat service, calendar, Trouter and calling). In the read-only mode, its transports send
//! nothing and it shows no calls.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb> <rest>`; the answer is
//! `answer <n> <json>` on stdout): the theme, the calendar and its day view, the events shown, a card to open or
//! close, the state, quit.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use std::{fs, future, io};

use gpui::{App, AsyncApp, Entity, WindowHandle, WindowingModes};
use ngteams::app::{self, Launch};
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::{Value, json};
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_media::devices::Devices;
use teams_media::devices::file::{AudioInput, FileDevices, Pacing, PatternCamera};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::session::SessionConfig;
use teams_mock::{ABC_CHAT, CHAT_BASE, ECHO, LAB_A, LAB_B, LAB_C, MIDDLE_TIER_BASE, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::calendar::Mode;
use teams_ui::settings::Settings;
use teams_ui::shell::Shell;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use teams_ui::{SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::SandboxResult;

use super::support::{self, Alias};

/// The child's mode: `normal` or `read-only`; unset in the parent.
pub const CHILD_ENV: &str = "QA_MA_CHILD";
pub const TRACE_FD_ENV: &str = "QA_MA_TRACE_FD";
/// The child's own directory, its mock's origins and a's made-up tokens.
pub const DIR_ENV: &str = "QA_MA_DIR";
pub const ORIGIN_ENV: &str = "QA_MA_ORIGIN";
pub const TROUTER_ENV: &str = "QA_MA_TROUTER";
pub const RELAY_ENV: &str = "QA_MA_RELAY";
pub const IC3_ENV: &str = "QA_MA_IC3";
pub const SKYPE_ENV: &str = "QA_MA_SKYPE";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa-ma-ask";

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
}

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

/// a's calling identity.
fn identity(name: &str) -> Identity {
    Identity {
        mri: Mri::new(LAB_A),
        display_name: Some(name.to_owned()),
        endpoint_id: String::new(),
        language_id: Some("en-us".into()),
        tenant_id: TENANT.into(),
        client: web_client_info(),
        region: Some("amer".into()),
        partition: Some("amer01".into()),
    }
}

/// a's calls' media: file devices, through the mock's TURN server.
fn call_media(feed: VideoFeed) -> SandboxResult<CallMedia> {
    let devices: Arc<dyn Devices + Send + Sync> = Arc::new(FileDevices {
        input: AudioInput::Silence,
        recording: None,
        camera: PatternCamera::default(),
        pacing: Pacing::RealTime,
    });
    Ok(CallMedia {
        devices,
        video: Some(teams_core::account::call_video(Arc::new(feed))),
        relay: Relay::Fixed(vec![RelayServer::udp(env(RELAY_ENV)?.parse()?)]),
        session: SessionConfig {
            processing: ProcessingConfig::OFF,
            ..Default::default()
        },
    })
}

/// a's engine on the mock; read-only (its transports send nothing, no calls) when `read_only`.
fn mock_engine(dir: &Path, feed: VideoFeed, read_only: bool) -> SandboxResult<EngineHandle> {
    let tokens = Arc::new(Tokens {
        ic3: env(IC3_ENV)?,
        skypetoken: env(SKYPE_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let tracker = Arc::new(teams_call::Tracker::new(Mri::new(LAB_A)));
    let (origin, trouter_origin) = (env(ORIGIN_ENV)?, env(TROUTER_ENV)?);
    let http = || -> SandboxResult<HttpTransport<Tokens>> {
        let transport = HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)?
            .with_middle_tier(MIDDLE_TIER_BASE)?;
        Ok(if read_only { transport.read_only() } else { transport })
    };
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
    let name = support::display_name("bot-a@lab.example.test").to_owned();
    let calls = if read_only {
        None
    } else {
        let calling = trouter()?.for_calls(CallStack::new(Arc::clone(&tracker)));
        Some(CallParts::new(calling, identity(&name), call_media(feed)?))
    };
    Ok(engine::start(Parts {
        calls,
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(Arc::clone(&transport), Author::new(Mri::new(LAB_A), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(Push::new(trouter()?)),
        options: EngineOptions::default(),
        known_names: vec![
            (LAB_B.to_owned(), "Lab B".to_owned()),
            (LAB_C.to_owned(), "Lab C".to_owned()),
        ],
    })?)
}

/// a's settings: the a–b–c chat open, Teams Light, the meeting reminders off (their cards would cover the calendar).
fn settings(dir: &Path) -> SandboxResult<SettingsFile> {
    let file = SettingsFile::new(dir.join("settings.toml"));
    let mut opened = Settings {
        selected_chat: Some(ABC_CHAT.to_owned()),
        meeting_reminders: false,
        ..Settings::default()
    };
    opened.appearance.follow_system = false;
    opened.appearance.theme = teams_ui::theme::LIGHT_KEY;
    file.save(&opened).map_err(|problem| format!("{problem:?}"))?;
    Ok(file)
}

pub fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let read_only = env(CHILD_ENV)? == "read-only";
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    let feed = VideoFeed::new();
    let engine = mock_engine(&dir, feed.clone(), read_only)?;
    let calls = (!read_only).then(|| PersonalCalls {
        ringer: None,
        sounds: None,
        echo: Mri::new(ECHO),
        video: Some(feed),
        camera: None,
        devices: None,
        noise: teams_media::processing::NoiseControl::default(),
    });
    let first = ngteams::accounts::Started {
        calls,
        ..support::started(Alias::A, engine)?
    };
    let launch = Launch {
        first,
        others: Vec::new(),
        trace: Arc::new(trace),
        ctl: None,
        settings: teams_ui::SettingsModel::load(settings(&dir)?),
        bus: teams_ui::bus::address_from_env(),
        sign_in_again: std::rc::Rc::new(|_| std::rc::Rc::new(|_| {})),
        runner: support::runner(&dir)?,
        read_only,
    };
    run_app(launch)
}

fn run_app(launch: Launch<teams_auth::secrets::MemorySecretStore>) -> SandboxResult {
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| match app::launch(cx, launch) {
        Ok(launched) => {
            answer_asks(launched.window, cx);
            say("ready");
        }
        Err(failed) => {
            *failed_in_app.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed.error);
            app::quit_after(failed.stopped, cx);
        }
    });
    if let Some(error) = failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(error.into());
    }
    say("quit");
    Ok(())
}

fn shell_of(window: WindowHandle<KitRoot>, cx: &mut AsyncApp) -> Option<Entity<Shell>> {
    window
        .update(cx, |kit, _, cx| {
            let root = kit.view().clone().downcast::<Root>().ok()?;
            root.read(cx).shell_in(cx).cloned()
        })
        .ok()
        .flatten()
}

/// Each time the parent writes [`ASK`] in the sandbox dir: the answer, on stdout.
fn answer_asks(window: WindowHandle<KitRoot>, cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let ask = PathBuf::from(dir).join(ASK);
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(asked) = fs::read_to_string(&ask) else {
                continue;
            };
            let _ = fs::remove_file(&ask);
            let (id, question) = asked.split_once(' ').unwrap_or(("0", asked.as_str()));
            if question == "quit" {
                cx.update(app::quit);
                return;
            }
            let answer = shell_of(window, cx).map_or_else(
                || json!({"error": "no shell"}),
                |shell| {
                    window
                        .update(cx, |_, window, cx| answer(question, &shell, window, cx))
                        .unwrap_or_else(|_| json!({"error": "no window"}))
                },
            );
            say(&format!("answer {id} {answer}"));
        }
    })
    .detach();
}

/// The answer to `question` (`<verb> <rest>`).
fn answer(question: &str, shell: &Entity<Shell>, window: &mut gpui::Window, cx: &mut App) -> Value {
    let (verb, rest) = question.split_once(' ').unwrap_or((question, ""));
    let calendar = shell.read(cx).calendar_view().clone();
    match verb {
        "theme" => {
            let key = if rest == "dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            };
            let model = shell.read(cx).settings().clone();
            model.update(cx, |model, cx| {
                model.change(
                    move |settings| {
                        settings.appearance.follow_system = false;
                        settings.appearance.theme = key;
                    },
                    cx,
                );
            });
            json!({"theme": rest})
        }
        "calendar" => {
            shell.update(cx, |shell, cx| shell.show_calendar(window, cx));
            json!({"calendar": true})
        }
        "day" => {
            calendar.update(cx, |view, cx| {
                view.set_mode(Mode::Day, cx);
                view.today(cx);
            });
            json!({"day": true})
        }
        "events" => events(&calendar, cx),
        "card" => open_card(&calendar, rest, cx),
        "close-card" => {
            calendar.update(cx, teams_ui::calendar_view::CalendarView::close_card);
            json!({"closed": true})
        }
        "state" => state(&calendar, cx),
        _ => json!({"error": format!("unknown question {question}")}),
    }
}

fn events(calendar: &Entity<teams_ui::calendar_view::CalendarView>, cx: &App) -> Value {
    let shown = calendar.read(cx).events().map_or_else(Vec::new, |events| {
        events
            .iter()
            .map(|shown| {
                let event = &shown.event;
                json!({
                    "id": event.id, "subject": event.subject, "kind": format!("{:?}", event.kind),
                    "master": event.series_master_id, "online": event.online, "cancelled": event.cancelled,
                    "all_day": event.all_day, "chat": event.meeting_chat,
                })
            })
            .collect()
    });
    json!({"events": shown})
}

/// Opens the card of the first event shown titled `subject`, centred, as a click on it opens its full view.
fn open_card(calendar: &Entity<teams_ui::calendar_view::CalendarView>, subject: &str, cx: &mut App) -> Value {
    let found = calendar
        .read(cx)
        .events()
        .and_then(|events| events.iter().find(|shown| shown.event.subject == subject).cloned());
    let Some(shown) = found else {
        return json!({"error": format!("no event {subject} shown")});
    };
    let id = shown.event.id.clone();
    calendar.update(cx, |view, cx| view.open_card(shown, cx));
    json!({"card": id})
}

fn hex(colour: u32) -> String {
    format!("{colour:06x}")
}

fn state(calendar: &Entity<teams_ui::calendar_view::CalendarView>, cx: &App) -> Value {
    let view = calendar.read(cx);
    let palette = teams_ui::theme::current(cx);
    json!({
        "card": view.card().map(|shown| shown.event.id.clone()),
        "reminder": view.card().map(|shown| format!("{:?}", shown.event.reminder)),
        "notice": view.notice(),
        "card_notice": view.card_notice(),
        "palette": {"background": hex(palette.background), "brand": hex(palette.brand)},
    })
}
