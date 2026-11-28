//! QA of task 1036: a person reads the structure of message text with `ngteamsctl`, against the running app. Each
//! `ngteamsctl` run is a process of its own: this test binary started again, which runs `teams_ctl::cli` as the
//! `ngteamsctl` binary does (its arguments, its environment, its stdout, its stderr and its exit code). The app runs in
//! this process, lab account a's engine on the mock chat service (`teams-mock`, loopback only).
//!
//! b's messages in a's chat with b: a reply that quotes a's message, a link whose text is not its URL, lists, a table,
//! a block of code, a mention of a, a forwarded message and a message longer than the app reads. `messages` gives
//! their text with the marks and the structure in `--json` (`quotes`, `hyperlinks`, `mentions`, `forwarded`,
//! `truncated`); the table keeps the marks; `search` rows keep them too. Every id, name, link and text is made up.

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

use clap::Parser as _;
use ctl_support::{pump_until_done, quit};
use gpui::TestAppContext;
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts};
use teams_core::{CallFloor, Outbox};
use teams_ctl::cli::{self, Cli};
use teams_ctl::path::Env;
use teams_ctl::protocol::CUT_MARK;
use teams_mock::{AB_CHAT, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, MIDDLE_TIER_BASE, TENANT};
use teams_proto::chat::MAX_CONTENT;
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_TEXT_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_TEXT_CLI_OUT";
const CHILD_ERR: &str = "CTL_TEXT_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const B: (&str, &str) = (LAB_B, "Lab B");
const HTML: &str = "RichText/Html";
/// The id of a's message that b's reply quotes.
const QUOTED: &str = "1700000000000";
const DOC: &str = "https://example.invalid/synthetic-doc";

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

    fn table(&self) -> &str {
        assert_eq!(self.code, 0, "{self:?}");
        &self.stdout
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

struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

fn engine_on(mock: &ChatServiceMock, store: &Path) -> EngineHandle {
    let http = || {
        let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
        HttpTransport::with_mock_origin(tokens, CHAT_BASE, &mock.origin()).unwrap()
    };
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
        push: None,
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

/// a's app on the mock, serving its control socket.
struct Lab {
    socket: PathBuf,
    cx: TestAppContext,
}

impl Lab {
    fn start(mock: &ChatServiceMock, dir: &Path) -> Self {
        let handle = engine_on(mock, &dir.join("a.sqlite"));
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
        cx.run_until_parked();
        Self { socket, cx }
    }

    fn ctl(&self, args: &[&str]) -> Run {
        ngteamsctl(&self.cx, &self.socket, args)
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

/// The row of message `id` in the `--json` answer of `messages`.
fn row<'a>(answer: &'a Value, id: &str) -> &'a Value {
    answer["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("no messages: {answer}"))
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("no message {id}: {answer}"))
}

/// The line of the table that `ngteamsctl` printed for the row that starts with `id`.
fn line<'a>(table: &'a str, id: &str) -> &'a str {
    table
        .lines()
        .find(|line| line.starts_with(id))
        .unwrap_or_else(|| panic!("no line of {id}:\n{table}"))
}

/// The ids of b's messages.
struct Posted {
    quote: String,
    link: String,
    lists: String,
    table: String,
    code: String,
    mention: String,
    forward: String,
    cut: String,
}

fn post(mock: &ChatServiceMock) -> Posted {
    let add = |content: &str| mock.add_message(AB_CHAT, B, HTML, content).unwrap();
    let quote = add(&format!(
        "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{QUOTED}\">\
         <strong itemprop=\"mri\" itemid=\"{LAB_A}\">bot-a</strong><span itemprop=\"time\" itemid=\"{QUOTED}\"></span>\
         <p itemprop=\"preview\">is the queue empty?</p></blockquote><p>yes, it is empty</p>"
    ));
    let link = add(&format!("<p>read <a href=\"{DOC}\">the synthetic doc</a> first</p>"));
    let lists =
        add("<ul><li>alpha<ul><li>inner</li></ul></li><li>beta</li></ul><ol><li>first</li><li>second</li></ol>");
    let table = add("<table><tr><th>queue</th><th>depth</th></tr><tr><td>orders-q</td><td>12</td></tr></table>");
    let code = add("<pre class=\"language-bash\"><code>echo synthetic\nexit 0</code></pre>");
    let mention = mock
        .add_message_with(
            AB_CHAT,
            B,
            HTML,
            "<p>look <span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">bot-a</span></p>",
            |message| {
                let mentions = json!([{"@type": "http://schema.skype.com/Mention", "itemid": "0", "mri": LAB_A,
                    "mentionType": "person", "displayName": "bot-a"}]);
                message["properties"]["mentions"] = Value::String(mentions.to_string());
            },
        )
        .unwrap();
    let forward = mock
        .add_message_with(
            AB_CHAT,
            B,
            HTML,
            "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Forward\" itemid=\"0\">\
             <p>the forwarded words</p></blockquote>",
            |message| {
                message["properties"]["originalMessageContext"] = json!({"originalSender": LAB_A,
                    "originalSentTime": "2026-11-20T09:00:00.000Z", "messageId": "1763629200000",
                    "originalThreadId": AB_CHAT, "threadType": "chat"});
            },
        )
        .unwrap();
    let cut = add(&format!("<p>long {}</p>", "y".repeat(MAX_CONTENT)));
    Posted {
        quote,
        link,
        lists,
        table,
        code,
        mention,
        forward,
        cut,
    }
}

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, ChatServiceMock, Lab, Posted) {
    let runtime = runtime();
    let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
    let posted = post(&mock);
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(&mock, dir.path());
    (runtime, dir, mock, lab, posted)
}

/// The mention's MRI and the forward's origin in the `--json` answer of `messages`.
fn check_mention_and_forward(answer: &Value, posted: &Posted) {
    let mention = row(answer, &posted.mention);
    assert_eq!(mention["text"], "look @bot-a");
    assert_eq!(
        mention["mentions"],
        json!([{"name": "bot-a", "mri": LAB_A, "kind": "person"}])
    );
    assert_eq!(mention["mentions_me"], true);

    let forward = row(answer, &posted.forward);
    let from = forward["forwarded"]["sender_name"].as_str().unwrap_or(LAB_A).to_owned();
    assert_eq!(
        forward["text"],
        format!("> Forwarded from {from}:\n> the forwarded words"),
        "{forward}"
    );
    assert_eq!(forward["forwarded"]["sender"], LAB_A);
    assert_eq!(forward["forwarded"]["at"], 1_795_165_200_000_i64);
    assert_eq!(forward["forwarded"]["chat"], AB_CHAT);
    assert_eq!(forward["forwarded"]["message"], "1763629200000");
    assert!(forward.get("quotes").is_none(), "{forward}");
}

#[test]
fn a_person_reads_the_structure_of_messages_as_json() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT, "--limit", "20"]).json();

    let quote = row(&answer, &posted.quote);
    assert_eq!(
        quote["text"], "> bot-a wrote:\n> is the queue empty?\nyes, it is empty",
        "{quote}"
    );
    assert_eq!(
        quote["quotes"],
        json!([{"message": QUOTED, "sender": LAB_A, "sender_name": "bot-a", "text": "is the queue empty?"}])
    );

    let link = row(&answer, &posted.link);
    assert_eq!(link["text"], format!("read the synthetic doc ({DOC}) first"));
    assert_eq!(link["hyperlinks"], json!([{"text": "the synthetic doc", "url": DOC}]));

    assert_eq!(
        row(&answer, &posted.lists)["text"],
        "- alpha\n  - inner\n- beta\n1. first\n2. second"
    );
    assert_eq!(
        row(&answer, &posted.table)["text"],
        "| queue | depth |\n| --- | --- |\n| orders-q | 12 |"
    );
    assert_eq!(
        row(&answer, &posted.code)["text"],
        "```bash\necho synthetic\nexit 0\n```"
    );

    check_mention_and_forward(&answer, &posted);

    let cut = row(&answer, &posted.cut);
    assert_eq!(cut["truncated"], true);
    assert!(cut["text"].as_str().unwrap().ends_with(&format!("\n{CUT_MARK}")));

    let plain = [&posted.lists, &posted.table, &posted.code];
    for id in plain {
        let row = row(&answer, id);
        for field in ["quotes", "hyperlinks", "mentions", "forwarded", "truncated"] {
            assert!(row.get(field).is_none(), "{field} in {row}");
        }
    }
}

#[test]
fn a_person_reads_the_marks_in_the_table() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let table = lab.ctl(&["messages", AB_CHAT, "--limit", "20"]);
    let table = table.table();
    let marks = [
        (
            &posted.quote,
            "> bot-a wrote: ↵ > is the queue empty? ↵ yes, it is empty",
        ),
        (
            &posted.link,
            "read the synthetic doc (https://example.invalid/synthetic-doc) first",
        ),
        (&posted.lists, "- alpha ↵   - inner ↵ - beta ↵ 1. first ↵ 2. second"),
        (&posted.table, "| queue | depth | ↵ | --- | --- | ↵ | orders-q | 12 |"),
        (&posted.code, "```bash ↵ echo synthetic ↵ exit 0 ↵ ```"),
        (&posted.mention, "look @bot-a"),
        (&posted.cut, CUT_MARK),
    ];
    for (id, mark) in marks {
        let line = line(table, id);
        assert!(line.contains(mark), "{mark} not in {line}");
    }
    assert!(line(table, &posted.forward).contains("> Forwarded from "), "{table}");
}

#[test]
fn a_person_finds_a_message_and_its_row_keeps_the_structure() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let found = lab.ctl(&["--json", "search", "synthetic doc"]).json();
    let link = row(&found, &posted.link);
    assert_eq!(link["text"], format!("read the synthetic doc ({DOC}) first"));
    assert_eq!(link["hyperlinks"], json!([{"text": "the synthetic doc", "url": DOC}]));

    let found = lab.ctl(&["--json", "search", "empty"]).json();
    let quote = row(&found, &posted.quote);
    assert_eq!(quote["quotes"][0]["message"], QUOTED, "{quote}");
}
