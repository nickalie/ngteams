//! The child of the spoken-language QA: the real app (`ngteams::app::launch`) in the sandbox as mock account a, on
//! the mock's chat service and Trouter, its view trace in a file of the parent's directory.
//!
//! The child answers the parent's questions through a file in the sandbox dir (`<n> <verb>`; the answer is
//! `re <n> <answer>` on stdout). It tells the app made-up calls (1:1, group, meeting), their captions and the changes
//! of their spoken language as the engine tells them. Every name, code and text is made up.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, future, io};

use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::secrets::AppSecrets;
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::{AccessToken, Renewal, Session};
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallFloor, Outbox};
use teams_mock::{ABC_CHAT, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, TrouterMock};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::call_stage::CallStage;
use teams_ui::desktop::Desktop;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::SandboxResult;

/// Set in the child.
pub const CHILD_ENV: &str = "QA1313_CHILD";
/// The directory of the app's files.
pub const ROOT_ENV: &str = "QA1313_ROOT";
/// The file in the sandbox dir the parent writes a question to.
pub const ASK: &str = "qa1313-ask";
/// The meeting's made-up chat.
const MEETING_CHAT: &str = "19:meeting_SyntheticSpokenLanguage01@thread.v2";

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// The view trace's file in `root`.
pub fn trace_file(root: &Path) -> PathBuf {
    root.join("trace.jsonl")
}

/// The settings file of the app in `root`.
pub fn settings_file(root: &Path) -> PathBuf {
    root.join("ui").join("settings.toml")
}

pub fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let root = PathBuf::from(std::env::var(ROOT_ENV)?);
    let lab = MockLab::start(&root)?;
    let first = started('a', LAB_A, lab.engine('a', LAB_A)?)?;
    run_app(&lab, first)
}

fn run_app(lab: &MockLab, first: Started<MemorySecretStore>) -> SandboxResult {
    let paths = PersonalPaths::new(lab.root.join("ngteams-config"), lab.root.join("ngteams-data"));
    let runner = Runner {
        setup: Setup::new(paths)?.with_secrets(AppSecrets::in_memory()),
        floor: CallFloor::new(),
        devices: None,
    };
    let settings = teams_ui::SettingsFile::new(settings_file(&lab.root));
    let trace = fs::File::create(trace_file(&lab.root))?;
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first,
                others: Vec::new(),
                trace: Arc::new(teams_ui::ViewTrace::new(trace)),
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
                .update(cx, |kit, _, cx| on_app(kit, &desktop, verb, cx))
                .unwrap_or_else(|_| "no window".to_owned());
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

/// What the made-up captions of the current call hold, as the engine tells them whole each time.
#[derive(Default)]
struct Told {
    call: u64,
    spoken: String,
    lines: Vec<teams_core::Caption>,
    switched: Option<teams_core::LanguageSwitch>,
}

static TOLD: Mutex<Option<Told>> = Mutex::new(None);

fn on_app(kit: &KitRoot, desktop: &Entity<Desktop>, verb: &str, cx: &mut App) -> String {
    let words: Vec<&str> = verb.split(' ').collect();
    let Some(models) = models_of(kit, cx) else {
        return "no shell".to_owned();
    };
    match words.as_slice() {
        ["state"] => state_of(&models, cx).to_string(),
        ["theme", theme] => {
            set_theme(desktop, theme == &"dark", cx);
            "ok".to_owned()
        }
        ["call", kind, number] => {
            let Ok(number) = number.parse() else {
                return "bad call".to_owned();
            };
            // the app has no call engine here; a later call must find the model as the earlier call left it
            models.calls.update(cx, |calls, _| {
                if !calls.shows() {
                    *calls = teams_ui::Calls::shown(Some(Mri::new(teams_mock::ECHO)));
                }
            });
            call(&models, kind, number, cx);
            *TOLD.lock().unwrap_or_else(PoisonError::into_inner) = Some(Told {
                call: number,
                spoken: "en-us".to_owned(),
                ..Told::default()
            });
            tell(&models, cx);
            "ok".to_owned()
        }
        ["say", text @ ..] => {
            told(|told| {
                let index = told.lines.len() as u64 + 1;
                told.lines.push(line(index, &told.spoken, &text.join(" ")));
            });
            tell(&models, cx);
            "ok".to_owned()
        }
        ["switch", from, to, serial] => {
            let Ok(serial) = serial.parse() else {
                return "bad switch".to_owned();
            };
            told(|told| {
                (*to).clone_into(&mut told.spoken);
                told.switched = Some(teams_core::LanguageSwitch {
                    from: (*from).to_owned(),
                    to: (*to).to_owned(),
                    serial,
                });
            });
            tell(&models, cx);
            "ok".to_owned()
        }
        ["undone", spoken] => {
            told(|told| {
                (*spoken).clone_into(&mut told.spoken);
                told.switched = None;
            });
            tell(&models, cx);
            "ok".to_owned()
        }
        ["end"] => end(&models, cx),
        ["activate"] => {
            with_stage_window(cx, |stage, window, cx| {
                window.activate_window();
                window.focus(&stage.focus_handle(), cx);
            });
            "ok".to_owned()
        }
        other => format!("unknown {other:?}"),
    }
}

fn set_theme(desktop: &Entity<Desktop>, dark: bool, cx: &mut App) {
    let key = if dark {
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
}

/// The current call ends as the engine tells it: its captions reset, then its end.
fn end(models: &teams_ui::Models, cx: &mut App) -> String {
    let Some(call) = TOLD
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .map(|told| told.call)
    else {
        return "no call".to_owned();
    };
    let call = teams_core::CallId::for_tests(call);
    models.apply(
        teams_core::Event::CallCaptions {
            call,
            captions: teams_core::CallCaptions::default(),
        },
        cx,
    );
    models.apply(
        teams_core::Event::Call {
            call,
            status: teams_core::CallStatus::Ended(teams_core::End::HungUp),
        },
        cx,
    );
    "ok".to_owned()
}

fn told(change: impl FnOnce(&mut Told)) {
    if let Some(told) = TOLD.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        change(told);
    }
}

/// The captions of the current call, on, as the engine tells them.
fn tell(models: &teams_ui::Models, cx: &mut App) {
    let Some((call, captions)) = TOLD
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|told| {
            (
                told.call,
                teams_core::CallCaptions {
                    phase: teams_core::CaptionPhase::On,
                    spoken_language: told.spoken.clone(),
                    error: None,
                    lines: told.lines.clone(),
                    switched: told.switched.clone(),
                },
            )
        })
    else {
        return;
    };
    models.apply(
        teams_core::Event::CallCaptions {
            call: teams_core::CallId::for_tests(call),
            captions,
        },
        cx,
    );
}

/// Made-up line `index`: b and c in turns, each a final result.
fn line(index: u64, spoken: &str, text: &str) -> teams_core::Caption {
    let who = if index.is_multiple_of(2) {
        (LAB_C, "Lab Sea")
    } else {
        (LAB_B, "Lab Bee")
    };
    teams_core::Caption {
        id: format!("synthetic-qa1313/{index}"),
        speaker: Some(who.0.to_owned()),
        display_name: Some(who.1.to_owned()),
        text: text.to_owned(),
        final_result: true,
        spoken_language: spoken.to_owned(),
        track_language: spoken.to_owned(),
        audio_timestamp: index * 3_000_000,
        duration: 20_000,
    }
}

fn models_of(kit: &KitRoot, cx: &App) -> Option<teams_ui::Models> {
    let root = kit.view().clone().downcast::<Root>().ok()?;
    let shell = root.read(cx).shell_in(cx)?.clone();
    Some(shell.read(cx).models().clone())
}

/// Whether the call window shows, and what the calls' captions hold.
fn state_of(models: &teams_ui::Models, cx: &App) -> Value {
    let calls = models.calls.read(cx);
    let captions = calls.captions();
    json!({
        "stage": stage_of(cx).is_some(),
        "shown": calls.captions_shown(),
        "lines": captions.lines.len(),
        "spoken": captions.spoken_language,
        "switched": captions.switched.as_ref().map(|switch| switch.serial),
    })
}

fn stage_of(cx: &App) -> Option<(WindowHandle<KitRoot>, Entity<CallStage>)> {
    cx.windows().into_iter().find_map(|window| {
        let kit = window.downcast::<KitRoot>()?;
        let stage = kit.read(cx).ok()?.view().clone().downcast::<CallStage>().ok()?;
        Some((kit, stage))
    })
}

fn with_stage_window(cx: &mut App, change: impl FnOnce(&mut CallStage, &mut Window, &mut gpui::Context<CallStage>)) {
    if let Some((kit, stage)) = stage_of(cx) {
        let _ = kit.update(cx, |_, window, cx| {
            stage.update(cx, |stage, cx| change(stage, window, cx));
        });
    }
}

/// Made-up call `number` of `kind` (`one`: b calls a; `group`: b in the a, b and c chat; `meeting`: c asks a into a
/// meeting), answered and connected, with its people in its roster.
fn call(models: &teams_ui::Models, kind: &str, number: u64, cx: &mut App) {
    let call = teams_core::CallId::for_tests(number);
    let person = |mri: &str, name: &str| teams_core::CallParticipant {
        mri: mri.to_owned(),
        name: Some(name.to_owned()),
        video_on: false,
        line: None,
        speaking: false,
        muted: false,
        hand_raised: false,
        organizer: false,
        joined: None,
        sharing: false,
    };
    let (caller, caller_name, group_chat, meeting, people) = match kind {
        "one" => (LAB_B, "Lab Bee", None, None, vec![person(LAB_B, "Lab Bee")]),
        "group" => (
            LAB_B,
            "Lab Bee",
            Some(ABC_CHAT.to_owned()),
            None,
            vec![person(LAB_B, "Lab Bee"), person(LAB_C, "Lab Sea")],
        ),
        _ => (
            LAB_C,
            "Lab Sea",
            Some(MEETING_CHAT.to_owned()),
            Some(teams_core::MeetingInfo {
                organizer_id: LAB_C.trim_start_matches("8:orgid:").to_owned(),
                tenant_id: teams_mock::TENANT.to_owned(),
            }),
            vec![person(LAB_B, "Lab Bee"), person(LAB_C, "Lab Sea")],
        ),
    };
    let events = [
        teams_core::Event::IncomingCall(teams_core::IncomingCall {
            call,
            caller: Mri::new(caller),
            caller_name: Some(caller_name.to_owned()),
            group_chat,
            meeting,
        }),
        teams_core::Event::Call {
            call,
            status: teams_core::CallStatus::Answering,
        },
        teams_core::Event::Call {
            call,
            status: teams_core::CallStatus::Connected,
        },
        teams_core::Event::CallParticipants {
            call,
            view: teams_core::CallView {
                participants: people,
                speaking: false,
                hearing: false,
            },
        },
    ];
    for event in events {
        models.apply(event, cx);
    }
}

/// The mock account `letter` as the app starts an account. Its session reaches only loopback.
fn started(letter: char, mri: &str, handle: EngineHandle) -> SandboxResult<Started<MemorySecretStore>> {
    let upn = format!("bot-{letter}@lab.example.test");
    let mut account = PersonalAccount::new(
        &upn,
        mri.strip_prefix("8:orgid:").ok_or("mock orgid")?,
        teams_mock::TENANT,
    )?;
    account.name = Some(format!("bot-{letter}"));
    let session = Session::new(
        upn,
        MemorySecretStore::new(),
        TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/"))?,
        AuthzClient::with_endpoint("http://127.0.0.1:9/authz")?,
        Region::default(),
    );
    Ok(Started {
        account,
        engine: AccountEngine {
            handle,
            session: Arc::new(session),
        },
        calls: None,
    })
}

// --- the mock ---

struct MockLab {
    runtime: tokio::runtime::Runtime,
    mock: Arc<ChatServiceMock>,
    trouter: TrouterMock,
    root: PathBuf,
}

impl MockLab {
    fn start(root: &Path) -> SandboxResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        Ok(Self {
            runtime,
            mock: Arc::new(mock),
            trouter,
            root: root.to_owned(),
        })
    }

    fn engine(&self, letter: char, mri: &str) -> SandboxResult<EngineHandle> {
        let _entered = self.runtime.enter();
        let tokens = Arc::new(Tokens {
            token: self.mock.token(mri).ok_or("the mock's token")?,
            renewals: broadcast::channel(4).0,
        });
        let origin = self.mock.origin();
        let transport = Arc::new(HttpTransport::with_mock_origin(
            Arc::clone(&tokens),
            CHAT_BASE,
            &origin,
        )?);
        let trouter = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), self.trouter.origin())?
            .with_options(Options {
                backoff_base: Duration::from_millis(50),
                backoff_cap: Duration::from_millis(50),
                backoff_jitter_percent: 0,
                ..Options::default()
            });
        let store = self.root.join("store").join(format!("{letter}.sqlite"));
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(engine::start(Parts {
            calls: None,
            store: Store::open(&store)?,
            client: Arc::new(Client::new(HttpTransport::with_mock_origin(
                Arc::clone(&tokens),
                CHAT_BASE,
                &origin,
            )?)),
            outbox: Outbox::new(transport, Author::new(Mri::new(mri), format!("bot-{letter}"))),
            push: Some(Push::new(trouter)),
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })?)
    }
}

/// One account's mock token, for the transport and the push channel alike; it never runs out in a test.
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
