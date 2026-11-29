//! QA of task 1038: a person follows new and edited messages with `ngteamsctl events` and `wait`, and each event
//! carries what a `messages` row carries. Each `ngteamsctl` run is a process of its own: this test binary started
//! again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app runs in this process, lab account a's
//! engine on the mock chat service and its Trouter (`teams-mock`, loopback only).
//!
//! b posts in a's chat with b while a run listens: a message with a file, which `download` then names by the event's
//! index; a reply that quotes a's message; an edit of b's message, with its new text. b replies to a channel post: the
//! event names the post and the channel's title. Every id, name, link and text is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]
#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use clap::Parser as _;
use ctl_support::{pump_until, pump_until_done, quit};
use gpui::TestAppContext;
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::{AccessToken, Renewal, Session};
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallFloor, Outbox};
use teams_ctl::cli::{self, Cli};
use teams_ctl::path::Env;
use teams_mock::{
    AB_CHAT, CHAT_BASE, CSA_BASE, ChatEvent, ChatServiceMock, EventKind, LAB_A, LAB_B, MESSAGING_APP, MIDDLE_TIER_BASE,
    TEAM_CHANNEL, TENANT, TrouterMock,
};
use teams_proto::{Author, Client, Credentials, FileDownload, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use tokio::sync::broadcast;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_EVENT_ROWS_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_EVENT_ROWS_CLI_OUT";
const CHILD_ERR: &str = "CTL_EVENT_ROWS_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const B: (&str, &str) = (LAB_B, "Lab B");
const HTML: &str = "RichText/Html";
/// The channel's title as `teams` gives it.
const CHANNEL_TITLE: &str = "A made-up team > A made-up channel";
/// A file that b shares.
const FILE_LINK: &str = "https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUpEventPlan01";
/// Where the shared file downloads from.
const FILE_DOWNLOAD: &str = "/personal/made_up_user_contoso_test/_layouts/15/event-download.aspx";
const FILE_BYTES: &[u8] = b"made-up event plan bytes";

/// When this binary runs as `ngteamsctl` (see the module docs), it does what the `ngteamsctl` binary does.
#[test]
#[ignore = "run by ngteamsctl() as the ngteamsctl binary"]
fn ngteamsctl_child() {
    let args: Vec<String> = serde_json::from_str(&std::env::var(CHILD_ARGS).unwrap()).unwrap();
    let mut out = std::fs::File::create(std::env::var(CHILD_OUT).unwrap()).unwrap();
    let mut err = std::fs::File::create(std::env::var(CHILD_ERR).unwrap()).unwrap();
    let code = match Cli::try_parse_from(std::iter::once("ngteamsctl".to_owned()).chain(args)) {
        Ok(parsed) => cli::run(&parsed, &Env::from_process(), &mut out, &mut err) as i32,
        Err(error) => {
            use std::io::Write as _;
            let _ = write!(err, "{error}");
            error.exit_code()
        }
    };
    std::process::exit(code);
}

/// What an `ngteamsctl` run printed and how it exited.
#[derive(Debug)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        assert_eq!(self.code, 0, "{}", self.stderr);
        let line: Value = serde_json::from_str(&self.stdout).unwrap_or_else(|error| panic!("{error}: {self:?}"));
        line["ok"].clone()
    }
}

/// `ngteamsctl <args>` against `socket`, while the test thread steps the app.
fn ngteamsctl(cx: &TestAppContext, socket: &Path, args: &[&str]) -> Run {
    let logs = tempfile::tempdir().unwrap();
    let (out, err) = (logs.path().join("out"), logs.path().join("err"));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD_TEST, "--ignored", "--test-threads=1", "--quiet"])
        .current_dir(logs.path())
        .env_clear()
        .envs(std::env::var_os("LLVM_PROFILE_FILE").map(|value| ("LLVM_PROFILE_FILE", value)))
        .env(CHILD_ARGS, serde_json::to_string(args).unwrap())
        .env(CHILD_OUT, &out)
        .env(CHILD_ERR, &err)
        .env("NGTEAMS_CTL_SOCKET", socket)
        .env("HOME", logs.path())
        .env("XDG_RUNTIME_DIR", logs.path())
        .env("TZ", "UTC");
    let thread = std::thread::spawn(move || command.output().unwrap());
    pump_until_done(cx, &thread);
    let output = thread.join().unwrap();
    assert!(
        output.status.code() != Some(101),
        "ngteamsctl {args:?} panicked: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: std::fs::read_to_string(&out).unwrap_or_default(),
        stderr: std::fs::read_to_string(&err).unwrap_or_default(),
    }
}

/// The mock token of account a, for its transport and its push channel alike.
struct Tokens {
    token: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(AccessToken {
            token: Secret::new(self.token.clone()),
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

/// Account a's engine on `mock`, its push channel on `trouter`.
fn engine_on(mock: &ChatServiceMock, trouter: &TrouterMock, store: &Path) -> EngineHandle {
    let tokens = Arc::new(Tokens {
        token: mock.token(LAB_A).unwrap(),
        renewals: broadcast::channel(4).0,
    });
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &mock.origin()).unwrap();
    let channel = Trouter::with_mock_origin(Arc::new(http()), Arc::clone(&tokens), trouter.origin())
        .unwrap()
        .with_options(Options {
            backoff_base: Duration::from_millis(50),
            backoff_cap: Duration::from_millis(50),
            backoff_jitter_percent: 0,
            ..Options::default()
        });
    let handle = engine::start(Parts {
        calls: None,
        store: Store::open(store).unwrap(),
        client: Arc::new(Client::new(
            http()
                .with_csa(CSA_BASE)
                .unwrap()
                .with_middle_tier(MIDDLE_TIER_BASE)
                .unwrap(),
        )),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
        push: Some(Push::new(channel)),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })
    .unwrap();
    handle.requests().sync().blocking_wait().unwrap();
    handle
}

fn started(handle: EngineHandle) -> Started<MemorySecretStore> {
    let mut account = PersonalAccount::new(UPN, LAB_A.strip_prefix("8:orgid:").unwrap(), TENANT).unwrap();
    account.name = Some("bot-a".to_owned());
    let session = Session::new(
        UPN,
        MemorySecretStore::new(),
        TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/")).unwrap(),
        AuthzClient::with_endpoint("http://127.0.0.1:9/authz").unwrap(),
        Region::default(),
    );
    Started {
        account,
        engine: AccountEngine {
            handle,
            session: Arc::new(session),
        },
        calls: None,
    }
}

/// a's app on the mock, its push channel registered, serving its control socket.
struct Lab {
    mock: Arc<ChatServiceMock>,
    socket: PathBuf,
    cx: TestAppContext,
    _trouter: TrouterMock,
}

impl Lab {
    fn start(mock: Arc<ChatServiceMock>, dir: &Path) -> Self {
        let trouter = mock.start_trouter().unwrap();
        let handle = engine_on(&mock, &trouter, &dir.join("a.sqlite"));
        let socket = dir.join("run/ngteams/ctl.sock");
        let cx = TestAppContext::single();
        let launch = Launch {
            first: started(handle),
            others: Vec::new(),
            settings: app::settings(SettingsFile::new(dir.join("settings.toml")), None),
            bus: Err(BusError::NotGiven),
            sign_in_again: Rc::new(|_| Rc::new(|_| {})),
            runner: Runner {
                setup: Setup::new(PersonalPaths::new(dir.join("config"), dir.join("data"))).unwrap(),
                floor: CallFloor::new(),
                devices: None,
            },
            read_only: false,
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
        pump_until(&cx, Duration::ZERO, |_| {
            trouter
                .registrations()
                .iter()
                .any(|registration| registration.app_id == MESSAGING_APP)
        });
        Self {
            mock,
            socket,
            cx,
            _trouter: trouter,
        }
    }

    fn ctl(&self, args: &[&str]) -> Run {
        ngteamsctl(&self.cx, &self.socket, args)
    }

    /// `ngteamsctl <args>` while `write` changes the mock again and again until the run ends: the run's subscription
    /// can start after the first change.
    fn ctl_while(&self, write: impl Fn(&ChatServiceMock) + Send + 'static, args: &[&str]) -> Run {
        let done = Arc::new(AtomicBool::new(false));
        let writer = {
            let (mock, done) = (Arc::clone(&self.mock), Arc::clone(&done));
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    write(&mock);
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        let run = self.ctl(args);
        done.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        run
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// The one event line that a run printed with `--json`.
fn event_of(run: &Run) -> Value {
    assert_eq!(run.code, 0, "{run:?}");
    serde_json::from_str(run.stdout.trim()).unwrap_or_else(|error| panic!("{error}: {run:?}"))
}

/// The properties of a message that shares the file plan.pdf.
fn shares_a_file(message: &mut Value) {
    let files = json!([{"@type": "http://schema.skype.com/File", "fileName": "plan.pdf", "fileType": "pdf",
        "objectUrl": FILE_LINK, "fileInfo": {"shareUrl": FILE_LINK, "fileUrl": FILE_LINK}}]);
    message["properties"]["files"] = Value::String(files.to_string());
}

/// Serves the file that b shares as Graph and SharePoint serve it: its drive item, then its bytes.
async fn serve_the_file(mock: &ChatServiceMock) {
    let item = json!({
        "id": "made-up-event-file", "size": FILE_BYTES.len(),
        "@microsoft.graph.downloadUrl":
            format!("https://contoso-my.sharepoint.com{FILE_DOWNLOAD}?UniqueId=made-up&tempauth=made-up"),
    });
    let download = FileDownload::of(FILE_LINK).unwrap();
    let share = download.share();
    mock.mount(
        Mock::given(method("GET"))
            .and(path(format!("/v1.0/shares/{share}/driveItem")))
            .respond_with(ResponseTemplate::new(200).set_body_json(item))
            // over the mock's own answer to every request
            .with_priority(1),
    )
    .await;
    mock.serve_ranged(FILE_DOWNLOAD, "application/pdf", FILE_BYTES.to_vec())
        .await;
}

/// The title of a's chat with b, as `chats` gives it.
fn chat_title(lab: &Lab) -> String {
    let chats = lab.ctl(&["--json", "chats"]).json();
    let chat = chats["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|chat| chat["id"] == AB_CHAT)
        .unwrap_or_else(|| panic!("no chat with b: {chats}"));
    chat["title"].as_str().unwrap().to_owned()
}

#[test]
fn a_message_event_carries_its_file_and_its_chat_s_title_and_download_saves_the_file() {
    let (runtime, _dir, lab) = started_lab();
    let title = chat_title(&lab);
    let args = [
        "--json",
        "wait",
        "message",
        "--chat",
        AB_CHAT,
        "--match",
        "the plan",
        "--timeout",
        "20",
    ];
    let post = |mock: &ChatServiceMock| {
        mock.add_message_with(AB_CHAT, B, HTML, "<p>the plan</p>", shares_a_file)
            .unwrap();
    };
    let event = event_of(&lab.ctl_while(post, &args));
    assert_eq!(event["event"], "message", "{event}");
    assert_eq!(event["chat_title"], title.as_str(), "{event}");
    assert_eq!(
        event["attachments"],
        json!([{"index": 1, "name": "plan.pdf", "kind": "file", "file_type": "pdf"}]),
        "{event}"
    );
    // the event's message and index are what `messages` names the file by
    let messages = lab.ctl(&["--json", "messages", AB_CHAT]).json();
    let row = messages["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == event["message"])
        .unwrap_or_else(|| panic!("no row of the event: {messages}"));
    assert_eq!(row["attachments"], event["attachments"], "{row}");
    runtime.block_on(serve_the_file(&lab.mock));
    let out = tempfile::tempdir().unwrap();
    let message = event["message"].as_str().unwrap();
    let args = [
        "download",
        AB_CHAT,
        message,
        "--index",
        "1",
        "--out",
        out.path().to_str().unwrap(),
    ];
    let run = lab.ctl(&args);
    let saved = out.path().join("plan.pdf");
    assert_eq!(
        (run.code, run.stdout.trim()),
        (
            0,
            format!("saved {} ({} bytes)", saved.display(), FILE_BYTES.len()).as_str()
        ),
        "{run:?}"
    );
    assert_eq!(std::fs::read(&saved).unwrap(), FILE_BYTES);

    let args = [
        "wait",
        "message",
        "--chat",
        AB_CHAT,
        "--match",
        "the plan",
        "--timeout",
        "20",
    ];
    let run = lab.ctl_while(post, &args);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(run.stdout.contains(&format!("{AB_CHAT} ({title}) ")), "{run:?}");
    assert!(run.stdout.contains("Lab B: the plan [1: plan.pdf, pdf]"), "{run:?}");
}

#[test]
fn a_reply_s_event_carries_its_quote() {
    let (_runtime, _dir, lab) = started_lab();
    let quoted = "1700000000000";
    let reply = format!(
        "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{quoted}\">\
         <strong itemprop=\"mri\" itemid=\"{LAB_A}\">bot-a</strong><span itemprop=\"time\" itemid=\"{quoted}\"></span>\
         <p itemprop=\"preview\">is the queue empty?</p></blockquote><p>yes, it is empty</p>"
    );
    let post = move |mock: &ChatServiceMock| {
        mock.add_message(AB_CHAT, B, HTML, &reply).unwrap();
    };
    let args = ["--json", "events", "--kind", "message", "--chat", AB_CHAT];
    let event = event_of(&lab.ctl_while(post, &args));
    assert_eq!(
        event["text"], "> bot-a wrote:\n> is the queue empty?\nyes, it is empty",
        "{event}"
    );
    assert_eq!(
        event["quotes"],
        json!([{"message": quoted, "sender": LAB_A, "sender_name": "bot-a", "text": "is the queue empty?"}]),
        "{event}"
    );
}

#[test]
fn a_channel_reply_s_event_names_its_post_and_the_channel() {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let post = mock.add_message(TEAM_CHANNEL, B, HTML, "<p>the release</p>").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    // the channel and its post are read once, as a person reads them before they follow it
    let _ = lab.ctl(&["--json", "thread", CHANNEL_TITLE, &post]).json();

    let thread = format!("{TEAM_CHANNEL};messageid={post}");
    let reply = move |mock: &ChatServiceMock| {
        mock.add_message(&thread, B, HTML, "<p>shipped</p>").unwrap();
    };
    let args = ["--json", "wait", "message", "--match", "shipped", "--timeout", "20"];
    let event = event_of(&lab.ctl_while(reply.clone(), &args));
    assert_eq!(event["chat"], TEAM_CHANNEL, "{event}");
    assert_eq!(event["post"], post.as_str(), "{event}");
    assert_eq!(event["chat_title"], CHANNEL_TITLE, "{event}");

    let args = ["wait", "message", "--match", "shipped", "--timeout", "20"];
    let run = lab.ctl_while(reply, &args);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        run.stdout.contains(&format!("({CHANNEL_TITLE}) "))
            && run.stdout.contains(&format!("(reply to {post}) shipped")),
        "{run:?}"
    );
}

/// b's message `id` in a's chat with b, edited to `html` at the next version, as a's push channel gets the edit.
fn edit(mock: &ChatServiceMock, id: &str, html: &str, version: u64) {
    let client_id = (9_000_000_000_000_000_000_u64 + id.parse::<u64>().unwrap()).to_string();
    let mut edited = Value::Null;
    assert!(mock.change_message(AB_CHAT, &client_id, |message| {
        message["content"] = json!(html);
        message["version"] = json!(version.to_string());
        message["properties"]["edittime"] = json!(version);
        edited = message.clone();
    }));
    mock.queue_event(
        LAB_A,
        ChatEvent {
            conversation: AB_CHAT.to_owned(),
            from: LAB_B.to_owned(),
            kind: EventKind::Edit,
            resource: edited,
        },
    );
}

#[test]
fn an_edit_s_event_carries_the_new_text_and_the_row() {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let id = mock
        .add_message_with(AB_CHAT, B, HTML, "<p>the first plan</p>", shares_a_file)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    let title = chat_title(&lab);

    let version = Arc::new(AtomicU64::new(id.parse::<u64>().unwrap() + 1_000));
    let edits = {
        let (id, version) = (id.clone(), Arc::clone(&version));
        move |mock: &ChatServiceMock| {
            let next = version.fetch_add(1, Ordering::Relaxed);
            edit(
                mock,
                &id,
                "<p>the <b>new</b> plan, see <a href=\"https://example.invalid/doc\">the doc</a></p>",
                next,
            );
        }
    };
    let args = ["--json", "wait", "message_edited", "--chat", AB_CHAT, "--timeout", "20"];
    let event = event_of(&lab.ctl_while(edits.clone(), &args));
    assert_eq!(event["event"], "message_edited", "{event}");
    assert_eq!(event["message"], id.as_str(), "{event}");
    assert_eq!(
        event["text"], "the new plan, see the doc (https://example.invalid/doc)",
        "{event}"
    );
    assert_eq!(event["sender"], LAB_B, "{event}");
    assert_eq!(
        event["hyperlinks"],
        json!([{"text": "the doc", "url": "https://example.invalid/doc"}]),
        "{event}"
    );
    assert_eq!(event["chat_title"], title.as_str(), "{event}");
    assert_eq!(event["attachments"][0]["name"], "plan.pdf", "{event}");

    let args = ["wait", "message_edited", "--chat", AB_CHAT, "--timeout", "20"];
    let run = lab.ctl_while(edits, &args);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        run.stdout.contains(&format!(
            "message_edited {AB_CHAT} ({title}) {id} Lab B: the new plan, see the doc (https://example.invalid/doc) \
             [1: plan.pdf, pdf]"
        )),
        "{run:?}"
    );
}

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, Lab) {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    (runtime, dir, lab)
}
