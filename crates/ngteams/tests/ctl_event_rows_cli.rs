//! QA of task 1038: a person follows new and edited messages with `ngteamsctl events` and `wait`, and each event
//! carries what a `messages` row carries. Each `ngteamsctl` run is a process of its own: this test binary started
//! again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app runs in this process, lab account a's
//! engine on the mock chat service and its Trouter (`teams-mock`, loopback only).
//!
//! b posts in a's chat with b while a run listens: a message with a file, which `download` then names by the event's
//! index; a reply that quotes a's message; an edit of b's message, with its new text. b replies to a channel post: the
//! event names the post and the channel's title. Every id, name, link and text is made up.
//!
//! The QA of round 1 adds: a message with two files, the same from `events`, `wait` and `messages`, and `download`
//! of the second file; a mention of a (`--mentions`), a card, a call's transcript (a system line) and a link's
//! preview; a group chat with no topic, titled by its people; a fast burst of a message, typing, a reaction
//! (`--detail`), two edits and a delete, which three `events --follow` runs print in the order it came, and
//! `--kind message` prints only the messages.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]
#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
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
    AB_CHAT, ABC_CHAT, CHAT_BASE, CSA_BASE, ChatEvent, ChatServiceMock, EventKind, LAB_A, LAB_B, MESSAGING_APP,
    MIDDLE_TIER_BASE, TEAM_CHANNEL, TENANT, TrouterMock,
};
use teams_proto::chat::card::{ADAPTIVE, CARD_TYPE};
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

/// The command that runs `ngteamsctl <args>` against `socket`, its stdout and stderr in files of `logs`.
fn ngteamsctl_command(socket: &Path, args: &[&str], logs: &Path) -> (Command, PathBuf, PathBuf) {
    let (out, err) = (logs.join("out"), logs.join("err"));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD_TEST, "--ignored", "--test-threads=1", "--quiet"])
        .current_dir(logs)
        .env_clear()
        .envs(std::env::var_os("LLVM_PROFILE_FILE").map(|value| ("LLVM_PROFILE_FILE", value)))
        .env(CHILD_ARGS, serde_json::to_string(args).unwrap())
        .env(CHILD_OUT, &out)
        .env(CHILD_ERR, &err)
        .env("NGTEAMS_CTL_SOCKET", socket)
        .env("HOME", logs)
        .env("XDG_RUNTIME_DIR", logs)
        .env("TZ", "UTC");
    (command, out, err)
}

/// `ngteamsctl <args>` against `socket`, while the test thread steps the app.
fn ngteamsctl(cx: &TestAppContext, socket: &Path, args: &[&str]) -> Run {
    let logs = tempfile::tempdir().unwrap();
    let (mut command, out, err) = ngteamsctl_command(socket, args, logs.path());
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

impl Lab {
    /// `ngteamsctl <args>` started in the background: a run of `events --follow` that the test reads while it runs.
    fn follow(&self, args: &[&str]) -> Follower {
        let logs = tempfile::tempdir().unwrap();
        let (mut command, out, _) = ngteamsctl_command(&self.socket, args, logs.path());
        let child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        Follower {
            child,
            out,
            _logs: logs,
        }
    }

    /// Steps the app while `write` changes the mock again and again, until `done`.
    fn until(&self, write: impl Fn(&ChatServiceMock) + Send + 'static, mut done: impl FnMut() -> bool) {
        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (mock, stop) = (Arc::clone(&self.mock), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    write(&mock);
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        pump_until(&self.cx, Duration::ZERO, |_| done());
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();
    }
}

/// A background `ngteamsctl` run; it stops when the test drops it.
struct Follower {
    child: Child,
    out: PathBuf,
    _logs: tempfile::TempDir,
}

impl Follower {
    fn stdout(&self) -> String {
        std::fs::read_to_string(&self.out).unwrap_or_default()
    }

    /// The lines it printed that do not hold `skip`.
    fn lines_without(&self, skip: &str) -> Vec<String> {
        self.stdout()
            .lines()
            .filter(|line| !line.contains(skip))
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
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
    serve_file(mock, FILE_LINK, FILE_DOWNLOAD, "application/pdf", FILE_BYTES).await;
}

/// Serves the file shared at `link` as Graph and SharePoint serve it: its drive item, then its bytes from `download`.
async fn serve_file(mock: &ChatServiceMock, link: &str, download: &str, content_type: &str, bytes: &[u8]) {
    let item = json!({
        "id": format!("made-up-file-{}", bytes.len()), "size": bytes.len(),
        "@microsoft.graph.downloadUrl":
            format!("https://contoso-my.sharepoint.com{download}?UniqueId=made-up&tempauth=made-up"),
    });
    let download_of = FileDownload::of(link).unwrap();
    let share = download_of.share();
    mock.mount(
        Mock::given(method("GET"))
            .and(path(format!("/v1.0/shares/{share}/driveItem")))
            .respond_with(ResponseTemplate::new(200).set_body_json(item))
            // over the mock's own answer to every request
            .with_priority(1),
    )
    .await;
    mock.serve_ranged(download, content_type, bytes.to_vec()).await;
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

/// A second file that b shares, and where it downloads from.
const NOTES_LINK: &str =
    "https://contoso-my.sharepoint.com/:t:/g/personal/made_up_user_contoso_test/MadeUpEventNotes02";
const NOTES_DOWNLOAD: &str = "/personal/made_up_user_contoso_test/_layouts/15/event-notes.aspx";
const NOTES_BYTES: &[u8] = b"made-up meeting notes";

/// The properties of a message that shares two files: plan.pdf, then notes.txt.
fn shares_two_files(message: &mut Value) {
    let file = |name: &str, kind: &str, link: &str| {
        json!({"@type": "http://schema.skype.com/File", "fileName": name, "fileType": kind,
            "objectUrl": link, "fileInfo": {"shareUrl": link, "fileUrl": link}})
    };
    let files = json!([file("plan.pdf", "pdf", FILE_LINK), file("notes.txt", "txt", NOTES_LINK)]);
    message["properties"]["files"] = Value::String(files.to_string());
}

/// An event line without what is different for each message: the message's id and the time.
fn without_ids(mut event: Value) -> Value {
    if let Some(fields) = event.as_object_mut() {
        fields.remove("message");
        fields.remove("at");
    }
    event
}

/// A text event line without the clock, and the message's id in it: the first word that is only digits.
fn text_and_id(run: &Run) -> (String, String) {
    assert_eq!(run.code, 0, "{run:?}");
    let line = run.stdout.trim();
    let rest = line.split_once(' ').map_or(line, |(_, rest)| rest);
    let id = rest
        .split_whitespace()
        .find(|word| word.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_default()
        .to_owned();
    (rest.replace(&id, "<id>"), id)
}

/// The `messages` row of message `id` in `chat`.
fn row_of(lab: &Lab, chat: &str, id: &Value) -> Value {
    let messages = lab.ctl(&["--json", "messages", chat]).json();
    messages["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| &row["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no row of message {id}: {messages}"))
}

/// b posts a message with two files in a's chat with b.
fn post_two_files(mock: &ChatServiceMock) {
    mock.add_message_with(AB_CHAT, B, HTML, "<p>the plan and the notes</p>", shares_two_files)
        .unwrap();
}

#[test]
fn a_message_with_two_files_comes_alike_from_events_wait_and_messages() {
    let (_runtime, _dir, lab) = started_lab();
    let title = chat_title(&lab);
    let args = ["--json", "events", "--kind", "message", "--chat", AB_CHAT];
    let followed = event_of(&lab.ctl_while(post_two_files, &args));
    assert_eq!(followed["event"], "message", "{followed}");
    assert_eq!(followed["chat_title"], title.as_str(), "{followed}");
    assert_eq!(
        followed["attachments"],
        json!([
            {"index": 1, "name": "plan.pdf", "kind": "file", "file_type": "pdf"},
            {"index": 2, "name": "notes.txt", "kind": "file", "file_type": "text"},
        ]),
        "{followed}"
    );
    let args = [
        "--json",
        "wait",
        "message",
        "--chat",
        AB_CHAT,
        "--match",
        "notes",
        "--timeout",
        "20",
    ];
    let waited = event_of(&lab.ctl_while(post_two_files, &args));
    assert_eq!(without_ids(waited), without_ids(followed.clone()));
    let row = row_of(&lab, AB_CHAT, &followed["message"]);
    for field in ["text", "sender", "attachments", "from_me", "mentions_me"] {
        assert_eq!(row[field], followed[field], "{field}: {row} {followed}");
    }

    let followed = lab.ctl_while(post_two_files, &["events", "--kind", "message", "--chat", AB_CHAT]);
    let waited = lab.ctl_while(
        post_two_files,
        &["wait", "message", "--chat", AB_CHAT, "--timeout", "20"],
    );
    let ((followed_text, id), (waited_text, _)) = (text_and_id(&followed), text_and_id(&waited));
    assert_eq!(followed_text, waited_text, "{followed:?} {waited:?}");
    assert!(
        followed.stdout.contains(&format!(
            "message {AB_CHAT} ({title}) {id} Lab B: the plan and the notes [1: plan.pdf, pdf] [2: notes.txt, text]"
        )),
        "{followed:?}"
    );
}

#[test]
fn download_saves_the_second_file_that_a_message_event_names() {
    let (runtime, _dir, lab) = started_lab();
    let args = ["--json", "events", "--kind", "message", "--chat", AB_CHAT];
    let event = event_of(&lab.ctl_while(post_two_files, &args));
    assert_eq!(event["attachments"][1]["name"], "notes.txt", "{event}");
    runtime.block_on(serve_file(
        &lab.mock,
        NOTES_LINK,
        NOTES_DOWNLOAD,
        "text/plain",
        NOTES_BYTES,
    ));
    let out = tempfile::tempdir().unwrap();
    let message = event["message"].as_str().unwrap();
    let index = event["attachments"][1]["index"].to_string();
    let run = lab.ctl(&[
        "download",
        AB_CHAT,
        message,
        "--index",
        &index,
        "--out",
        out.path().to_str().unwrap(),
    ]);
    let saved = out.path().join("notes.txt");
    assert_eq!(
        (run.code, run.stdout.trim()),
        (
            0,
            format!("saved {} ({} bytes)", saved.display(), NOTES_BYTES.len()).as_str()
        ),
        "{run:?}"
    );
    assert_eq!(std::fs::read(&saved).unwrap(), NOTES_BYTES, "{run:?}");
}

/// A message of b in which b mentions a.
fn mentions_a(message: &mut Value) {
    let mentions = json!([{"@type": "http://schema.skype.com/Mention", "itemid": "0", "mri": LAB_A,
        "mentionType": "person", "displayName": "bot-a"}]);
    message["properties"]["mentions"] = Value::String(mentions.to_string());
}

/// A card message, as a bot posts it: one Adaptive Card with one line of text.
fn card_message() -> String {
    let card = json!({"contentType": ADAPTIVE, "content": {"type": "AdaptiveCard", "version": "1.5",
        "body": [{"type": "TextBlock", "text": "Deploy 12 finished"}]}});
    let activity = json!({"type": "message/card", "attachments": [card]});
    let b64 = STANDARD.encode(activity.to_string());
    format!(
        "<URIObject type=\"SWIFT.1\">Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
         https://go.skype.com/cards.unsupported</a>. <Swift b64=\"{b64}\"></Swift></URIObject>"
    )
}

const BOT: (&str, &str) = ("28:00000000-0000-4000-8000-00000000f10e", "Workflows");
const PAGE: &str = "https://example.invalid/made-up-page";
const TRANSCRIBED_CALL: &str = "00000000-0000-4000-8000-0000000000c9";

#[test]
fn events_mark_a_mention_of_the_account_a_card_a_system_line_and_a_link_s_preview() {
    let (_runtime, _dir, lab) = started_lab();

    // b posts a plain line, then a line that mentions a: only the second passes --mentions
    let post = |mock: &ChatServiceMock| {
        mock.add_message(AB_CHAT, B, HTML, "<p>no mention here</p>").unwrap();
        mock.add_message_with(
            AB_CHAT,
            B,
            HTML,
            "<p><span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">bot-a</span> \
             check this</p>",
            mentions_a,
        )
        .unwrap();
    };
    let event = event_of(&lab.ctl_while(
        post,
        &["--json", "events", "--kind", "message", "--chat", AB_CHAT, "--mentions"],
    ));
    assert_eq!(event["text"], "@bot-a check this", "{event}");
    assert_eq!(event["mentions_me"], true, "{event}");
    let run = lab.ctl_while(post, &["events", "--kind", "message", "--chat", AB_CHAT, "--mentions"]);
    assert!(
        run.stdout.trim_end().ends_with("Lab B: @bot-a check this [@me]"),
        "{run:?}"
    );

    let card = card_message();
    let post = move |mock: &ChatServiceMock| {
        mock.add_message(AB_CHAT, BOT, CARD_TYPE, &card).unwrap();
    };
    let event = event_of(&lab.ctl_while(
        post.clone(),
        &["--json", "wait", "message", "--match", "Deploy 12", "--timeout", "20"],
    ));
    assert_eq!((&event["card"], &event["bot"]), (&json!(true), &json!(true)), "{event}");
    assert_eq!(event["text"], "Deploy 12 finished", "{event}");
    let run = lab.ctl_while(post, &["wait", "message", "--match", "Deploy 12", "--timeout", "20"]);
    assert!(run.stdout.contains("(card) Deploy 12 finished"), "{run:?}");

    // a call's transcript: a line that Teams says in the chat
    let transcript = format!(r#"{{"callId":"{TRANSCRIBED_CALL}","isDeleted":false}}"#);
    let post = move |mock: &ChatServiceMock| {
        mock.add_message(AB_CHAT, B, "RichText/Media_CallTranscript", &transcript)
            .unwrap();
    };
    let args = ["--json", "wait", "message", "--match", "Transcript", "--timeout", "20"];
    let event = event_of(&lab.ctl_while(post.clone(), &args));
    assert_eq!(event["system"], true, "{event}");
    assert_eq!(event["text"], "Transcript is available", "{event}");
    let run = lab.ctl_while(post, &["wait", "message", "--match", "Transcript", "--timeout", "20"]);
    assert!(
        run.stdout.contains("Lab B: (system) Transcript is available"),
        "{run:?}"
    );

    let post = |mock: &ChatServiceMock| {
        mock.add_message_with(AB_CHAT, B, HTML, &format!("<p>see {PAGE}</p>"), |message| {
            message["properties"]["links"] = json!(
                json!([{"@type": "http://schema.skype.com/HyperLink", "url": PAGE,
                    "preview": {"title": "A made-up page", "description": "Nothing real is on it."}}])
                .to_string()
            );
        })
        .unwrap();
    };
    let event = event_of(&lab.ctl_while(
        post,
        &[
            "--json",
            "wait",
            "message",
            "--chat",
            AB_CHAT,
            "--match",
            "made-up-page",
            "--timeout",
            "20",
        ],
    ));
    assert_eq!(event["links"][0]["url"], PAGE, "{event}");
    assert_eq!(event["links"][0]["title"], "A made-up page", "{event}");
    let row = row_of(&lab, AB_CHAT, &event["message"]);
    assert_eq!(row["links"], event["links"], "{row}");
}

#[test]
fn a_group_chat_with_no_topic_is_titled_by_its_people_as_chats_titles_it() {
    let (_runtime, _dir, lab) = started_lab();
    let chats = lab.ctl(&["--json", "chats"]).json();
    let group = chats["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|chat| chat["id"] == ABC_CHAT)
        .unwrap_or_else(|| panic!("no group chat: {chats}"));
    let title = group["title"].as_str().unwrap().to_owned();
    // the people's first names, as Teams titles a group chat with no topic
    assert_eq!(title, "Lab and Lab", "{group}");

    let post = |mock: &ChatServiceMock| {
        mock.add_message(ABC_CHAT, B, HTML, "<p>hello both</p>").unwrap();
    };
    let event = event_of(&lab.ctl_while(
        post,
        &["--json", "wait", "message", "--chat", ABC_CHAT, "--timeout", "20"],
    ));
    assert_eq!(event["chat_title"], title.as_str(), "{event}");
    let run = lab.ctl_while(post, &["wait", "message", "--chat", ABC_CHAT, "--timeout", "20"]);
    assert!(run.stdout.contains(&format!("{ABC_CHAT} ({title}) ")), "{run:?}");
}

/// b reacts with `like` to b's message `id` in a's chat with b, as a's push channel gets the reaction.
fn react(mock: &ChatServiceMock, id: &str, version: u64) {
    let client_id = (9_000_000_000_000_000_000_u64 + id.parse::<u64>().unwrap()).to_string();
    let mut reacted = Value::Null;
    assert!(mock.change_message(AB_CHAT, &client_id, |message| {
        message["properties"]["emotions"] =
            json!([{"key": "like", "users": [{"mri": LAB_B, "time": version, "value": version.to_string()}]}]);
        message["annotationsSummary"] = json!({"emotions": {"like": 1}});
        message["version"] = json!(version.to_string());
        reacted = message.clone();
    }));
    told(mock, EventKind::Reaction, reacted);
}

/// b deletes b's message `id` in a's chat with b, as a's push channel gets the delete.
fn delete(mock: &ChatServiceMock, id: &str, version: u64) {
    let client_id = (9_000_000_000_000_000_000_u64 + id.parse::<u64>().unwrap()).to_string();
    let mut deleted = Value::Null;
    assert!(mock.change_message(AB_CHAT, &client_id, |message| {
        message["content"] = json!("");
        message["version"] = json!(version.to_string());
        message["properties"] = json!({"deletetime": version});
        deleted = message.clone();
    }));
    told(mock, EventKind::Delete, deleted);
}

/// An edit of message `id`, which neither the mock nor a's store holds, made from the shape of b's message `like`.
fn edit_unknown(mock: &ChatServiceMock, like: &str, id: &str, version: u64) {
    let client_id = (9_000_000_000_000_000_000_u64 + like.parse::<u64>().unwrap()).to_string();
    let mut unknown = Value::Null;
    assert!(mock.change_message(AB_CHAT, &client_id, |message| unknown = message.clone()));
    unknown["id"] = json!(id);
    unknown["clientmessageid"] = json!("9100000000000000001");
    unknown["content"] = json!("<p>words of a message that a never read</p>");
    unknown["version"] = json!(version.to_string());
    unknown["properties"] = json!({"edittime": version});
    told(mock, EventKind::Edit, unknown);
}

/// A change of b in a's chat with b, queued for a's push channel.
fn told(mock: &ChatServiceMock, kind: EventKind, resource: Value) {
    mock.queue_event(
        LAB_A,
        ChatEvent {
            conversation: AB_CHAT.to_owned(),
            from: LAB_B.to_owned(),
            kind,
            resource,
        },
    );
}

/// The ids of what b changes in a fast burst ([`burst`]), and the chat's title.
struct Burst {
    title: String,
    posted: String,
    changed: String,
    unknown: String,
    gone: String,
    last: String,
}

/// b, in a's chat with b, at once: posts a message, types, reacts to `changed`, edits it, edits a message that a
/// never read, deletes `gone` and posts a last message.
fn burst(lab: &Lab, changed: String, gone: String) -> Burst {
    let mock = &lab.mock;
    let version = changed.parse::<u64>().unwrap() + 1_000;
    let posted = mock.add_message(AB_CHAT, B, HTML, "<p>the burst message</p>").unwrap();
    told(mock, EventKind::Typing, json!({"messagetype": "Control/Typing"}));
    react(mock, &changed, version);
    edit(mock, &changed, "<p>the new words</p>", version + 1);
    let unknown = "1799999999999".to_owned();
    edit_unknown(mock, &changed, &unknown, version + 2);
    delete(mock, &gone, version + 3);
    let last = mock.add_message(AB_CHAT, B, HTML, "<p>the last message</p>").unwrap();
    Burst {
        title: chat_title(lab),
        posted,
        changed,
        unknown,
        gone,
        last,
    }
}

/// The JSON lines of `--detail`: every event in the order it came, each with what its kind carries.
fn check_json(all: &Follower, burst: &Burst) {
    let events: Vec<Value> = all
        .lines_without("probe")
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let told: Vec<(&str, &str)> = events
        .iter()
        .map(|event| {
            (
                event["event"].as_str().unwrap(),
                event["message"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    let expected = [
        ("message", burst.posted.as_str()),
        ("typing", ""),
        ("reaction", burst.changed.as_str()),
        ("message_edited", burst.changed.as_str()),
        ("message_edited", burst.unknown.as_str()),
        ("message_deleted", burst.gone.as_str()),
        ("message", burst.last.as_str()),
    ];
    assert_eq!(told, expected, "{events:#?}");
    assert_eq!(events[0]["chat_title"], burst.title.as_str(), "{}", events[0]);
    assert_eq!(events[1]["who"], LAB_B, "{}", events[1]);
    let reactions = json!([{"reaction": "like", "count": 1, "mine": false}]);
    assert_eq!(events[2]["reactions"], reactions, "{}", events[2]);
    assert_eq!(events[3]["text"], "the new words", "{}", events[3]);
    assert_eq!(events[3]["chat_title"], burst.title.as_str(), "{}", events[3]);
    // the push carries the whole edited message: the app stores it, so the event has its text though no read gave it
    assert_eq!(
        events[4]["text"], "words of a message that a never read",
        "{}",
        events[4]
    );
    let mut keys: Vec<&String> = events[5].as_object().unwrap().keys().collect();
    keys.sort_unstable();
    assert_eq!(keys, ["account", "at", "chat", "event", "message"], "{}", events[5]);
}

/// The text lines: the same order, an edit with its new text, a delete with its ids only.
fn check_text(text: &Follower, burst: &Burst) {
    let Burst {
        title,
        changed,
        unknown,
        gone,
        ..
    } = burst;
    let lines = text.lines_without("probe");
    let kinds: Vec<&str> = lines
        .iter()
        .map(|line| line.split_whitespace().nth(2).unwrap_or_default())
        .collect();
    let expected = [
        "message",
        "typing",
        "reaction",
        "message_edited",
        "message_edited",
        "message_deleted",
        "message",
    ];
    assert_eq!(kinds, expected, "{lines:#?}");
    assert!(
        lines[2].ends_with(&format!("reaction {AB_CHAT} {changed} likex1")),
        "{lines:#?}"
    );
    let edited = format!("message_edited {AB_CHAT} ({title}) {changed} Lab B: the new words");
    assert!(lines[3].contains(&edited), "{lines:#?}");
    let unknown = format!("message_edited {AB_CHAT} ({title}) {unknown} Lab B: words of a message that a never read");
    assert!(lines[4].contains(&unknown), "{lines:#?}");
    assert!(
        lines[5].ends_with(&format!("message_deleted {AB_CHAT} {gone}")),
        "{lines:#?}"
    );
}

/// `--kind message`: only the two messages.
fn check_messages_only(messages: &Follower) {
    let only: Vec<Value> = messages
        .lines_without("probe")
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let texts: Vec<(&str, &str)> = only
        .iter()
        .map(|event| {
            (
                event["event"].as_str().unwrap(),
                event["text"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    let expected = [("message", "the burst message"), ("message", "the last message")];
    assert_eq!(texts, expected, "{only:#?}");
}

#[test]
fn a_fast_burst_of_events_comes_in_its_order_and_kind_message_lets_only_messages_through() {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let gone = mock
        .add_message(AB_CHAT, B, HTML, "<p>a line that b deletes</p>")
        .unwrap();
    let changed = mock.add_message(AB_CHAT, B, HTML, "<p>the old words</p>").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());

    let kinds = "message,typing,reaction,message_edited,message_deleted";
    let all = lab.follow(&[
        "--json", "events", "--follow", "--kind", kinds, "--detail", "--chat", AB_CHAT,
    ]);
    let text = lab.follow(&["events", "--follow", "--kind", kinds, "--detail", "--chat", AB_CHAT]);
    let messages = lab.follow(&["--json", "events", "--follow", "--kind", "message", "--chat", AB_CHAT]);
    let followers = [&all, &text, &messages];
    // b posts a probe again and again until each run prints it: then each run listens
    lab.until(
        |mock| {
            mock.add_message(AB_CHAT, B, HTML, "<p>probe</p>").unwrap();
        },
        || followers.iter().all(|follower| follower.stdout().contains("probe")),
    );
    let burst = burst(&lab, changed, gone);
    // a JSON line comes in many writes: wait for its newline too
    pump_until(&lab.cx, Duration::ZERO, |_| {
        followers.iter().all(|follower| {
            let out = follower.stdout();
            out.contains("the last message") && out.ends_with('\n')
        })
    });
    check_json(&all, &burst);
    check_text(&text, &burst);
    check_messages_only(&messages);
}

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, Lab) {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    (runtime, dir, lab)
}
