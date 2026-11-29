//! QA of task 1036: a person reads the structure of message text with `ngteamsctl`, against the running app. Each
//! `ngteamsctl` run is a process of its own: this test binary started again, which runs `teams_ctl::cli` as the
//! `ngteamsctl` binary does (its arguments, its environment, its stdout, its stderr and its exit code). The app runs in
//! this process, lab account a's engine on the mock chat service and its Trouter (`teams-mock`, loopback only).
//!
//! b's messages in a's chat with b: a reply that quotes a's message, a link whose text is not its URL and one whose
//! text is its URL, lists, a table, a block of code, a mention of a and of everyone, forwards (the captured shape, a
//! forward of a forward, a forward with a mention), a plain message and a message longer than the app reads.
//! `messages` gives their text with the marks and the structure in `--json` (`quotes`, `hyperlinks`, `mentions`,
//! `forwarded`, `truncated`); the table keeps the marks; `search` rows keep them too; a plain message's text is as
//! before. A channel post and its replies keep them in `thread` and `messages`. New messages that the push channel
//! delivers keep them in `wait message` and `events`. Every id, name, link and text is made up.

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
use std::sync::atomic::{AtomicBool, Ordering};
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
use teams_ctl::protocol::CUT_MARK;
use teams_mock::{
    AB_CHAT, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, MESSAGING_APP, MIDDLE_TIER_BASE, TEAM_CHANNEL, TENANT,
    TrouterMock,
};
use teams_proto::chat::{MAX_CONTENT, parse_html};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use tokio::sync::broadcast;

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
const RUNBOOK: &str = "https://example.invalid/runbook";
/// A plain message: no quote, link, list, table, code, mention, forward or cut.
const PLAIN: &str = "<p>Hello <b>team</b>, the build is <i>green</i> - 3 &gt; 2 | ok \u{1f389}</p>\
     <p>second line<br>third line</p>";
/// A forward in the captured shape: no `itemscope`, no `itemid`, the paragraphs joined by CRLFs.
const FORWARD: &str = "<blockquote itemtype=\"http://schema.skype.com/Forward\">\
     <p>first words</p>\r\n<p>more words</p></blockquote>";
/// A forward of a forward: the earlier forward's card in the new one.
const FORWARD_TWICE: &str = "<blockquote itemtype=\"http://schema.skype.com/Forward\">\
     <blockquote itemtype=\"http://schema.skype.com/Forward\"><p>the oldest words</p></blockquote>\
     </blockquote>";
/// A forward whose original mentions b: the mention is the original's, in its own chat.
const FORWARD_MENTION: &str = "<blockquote itemtype=\"http://schema.skype.com/Forward\">\
     <p><span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">bot-b</span> \
     look</p></blockquote>";
/// The forward that b posts while `wait` and `events` listen: a link whose text is its URL, a mention of everyone.
const PUSHED: &str = "<blockquote itemtype=\"http://schema.skype.com/Forward\">\
     <blockquote itemtype=\"http://schema.skype.com/Forward\"><p>pushed words</p></blockquote></blockquote>";
const PUSHED_TEXT: &str = "<p><span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">Alle</span> \
     read <a href=\"https://example.invalid/runbook\">https://example.invalid/runbook</a> now</p>";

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

    /// `ngteamsctl <args>` while b posts `content` in a's chat with b, again and again until the run ends: the run's
    /// subscription can start after the first post.
    fn ctl_while_posting(&self, content: &str, args: &[&str]) -> Run {
        let done = Arc::new(AtomicBool::new(false));
        let poster = {
            let (mock, done, content) = (Arc::clone(&self.mock), Arc::clone(&done), content.to_owned());
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    mock.add_message_with(AB_CHAT, B, HTML, &content, forwarded_by_a)
                        .unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        let run = self.ctl(args);
        done.store(true, Ordering::Relaxed);
        poster.join().unwrap();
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
    link_url: String,
    plain: String,
    forward_captured: String,
    forward_twice: String,
    forward_mention: String,
    everyone: String,
}

/// The properties of a message that b forwarded from a's message in their chat.
fn forwarded_by_a(message: &mut Value) {
    message["properties"]["originalMessageContext"] = json!({"originalSender": LAB_A,
        "originalSentTime": "2026-11-20T09:00:00.000Z", "messageId": "1763629200000",
        "originalThreadId": AB_CHAT, "threadType": "chat", "messageType": HTML});
    message["properties"]["forwardTemplateId"] = json!("basic_forward_message_template");
}

/// The properties of a message whose mention `0` is of everyone in a's chat with b.
fn mentions_everyone(message: &mut Value) {
    let mentions = json!([{"@type": "http://schema.skype.com/Mention", "itemid": "0", "mri": AB_CHAT,
        "mentionType": "everyone", "displayName": "Alle"}]);
    message["properties"]["mentions"] = Value::String(mentions.to_string());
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
    let link_url = add(&format!(
        "<p>see <a href=\"{RUNBOOK}\" rel=\"noreferrer noopener\" target=\"_blank\" title=\"{RUNBOOK}\">{RUNBOOK}</a></p>"
    ));
    let plain = add(PLAIN);
    let forwarded = |content: &str| {
        mock.add_message_with(AB_CHAT, B, HTML, content, forwarded_by_a)
            .unwrap()
    };
    let forward_captured = forwarded(FORWARD);
    let forward_twice = forwarded(FORWARD_TWICE);
    let forward_mention = forwarded(FORWARD_MENTION);
    let everyone = mock
        .add_message_with(AB_CHAT, B, HTML, PUSHED_TEXT, mentions_everyone)
        .unwrap();
    Posted {
        quote,
        link,
        lists,
        table,
        code,
        mention,
        forward,
        cut,
        link_url,
        plain,
        forward_captured,
        forward_twice,
        forward_mention,
        everyone,
    }
}

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, Lab, Posted) {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let posted = post(&mock);
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    (runtime, dir, lab, posted)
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
    assert_eq!(
        forward["text"], "> Forwarded from Lab A:\n> the forwarded words",
        "{forward}"
    );
    assert_eq!(forward["forwarded"]["sender_name"], "Lab A");
    assert_eq!(forward["forwarded"]["sender"], LAB_A);
    assert_eq!(forward["forwarded"]["at"], 1_795_165_200_000_i64);
    assert_eq!(forward["forwarded"]["chat"], AB_CHAT);
    assert_eq!(forward["forwarded"]["message"], "1763629200000");
    assert!(forward.get("quotes").is_none(), "{forward}");
}

#[test]
fn a_person_reads_the_structure_of_messages_as_json() {
    let (_runtime, _dir, lab, posted) = started_lab();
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
    let (_runtime, _dir, lab, posted) = started_lab();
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
    assert!(
        line(table, &posted.forward).contains("> Forwarded from Lab A: ↵ "),
        "{table}"
    );
}

#[test]
fn a_person_finds_a_message_and_its_row_keeps_the_structure() {
    let (_runtime, _dir, lab, posted) = started_lab();
    let found = lab.ctl(&["--json", "search", "synthetic doc"]).json();
    let link = row(&found, &posted.link);
    assert_eq!(link["text"], format!("read the synthetic doc ({DOC}) first"));
    assert_eq!(link["hyperlinks"], json!([{"text": "the synthetic doc", "url": DOC}]));

    let found = lab.ctl(&["--json", "search", "empty"]).json();
    let quote = row(&found, &posted.quote);
    assert_eq!(quote["quotes"][0]["message"], QUOTED, "{quote}");
}

#[test]
fn a_person_reads_a_link_whose_text_is_its_url_once_and_a_plain_message_as_before() {
    let (_runtime, _dir, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT, "--limit", "30"]).json();

    let link = row(&answer, &posted.link_url);
    assert_eq!(link["text"], format!("see {RUNBOOK}"), "{link}");
    assert_eq!(link["hyperlinks"], json!([{"text": RUNBOOK, "url": RUNBOOK}]));

    let plain = row(&answer, &posted.plain);
    let before = parse_html(PLAIN).plain_text().trim_end().to_owned();
    assert_eq!(plain["text"], before.as_str(), "{plain}");
    assert_eq!(
        plain["text"],
        "Hello team, the build is green - 3 > 2 | ok \u{1f389}\nsecond line\nthird line"
    );
    for field in ["quotes", "hyperlinks", "mentions", "forwarded", "truncated"] {
        assert!(plain.get(field).is_none(), "{field} in {plain}");
    }

    let everyone = row(&answer, &posted.everyone);
    assert_eq!(everyone["text"], format!("@Everyone read {RUNBOOK} now"), "{everyone}");
    assert_eq!(
        everyone["mentions"],
        json!([{"name": "Everyone", "mri": AB_CHAT, "kind": "everyone"}])
    );
    assert_eq!(everyone["mentions_me"], true, "{everyone}");

    let table = lab.ctl(&["messages", AB_CHAT, "--limit", "30"]);
    let table = table.table();
    assert!(
        line(table, &posted.link_url).ends_with(&format!("see {RUNBOOK}")),
        "{table}"
    );
    assert!(
        line(table, &posted.plain).ends_with("ok \u{1f389} ↵ second line ↵ third line"),
        "{table}"
    );
}

#[test]
fn a_person_reads_a_forward_in_the_captured_shape() {
    let (_runtime, _dir, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT, "--limit", "30"]).json();
    let forward = row(&answer, &posted.forward_captured);
    assert_eq!(
        forward["text"], "> Forwarded from Lab A:\n> first words\n> more words",
        "{forward}"
    );
    assert_eq!(forward["forwarded"]["sender"], LAB_A);
    assert_eq!(forward["forwarded"]["message"], "1763629200000");
    assert!(forward.get("quotes").is_none(), "{forward}");
}

#[test]
#[ignore = "product issue Q1 of QA 1036: an inner forward's header repeats the outer forward's origin"]
fn a_person_reads_a_forward_of_a_forward() {
    let (_runtime, _dir, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT, "--limit", "30"]).json();
    let forward = row(&answer, &posted.forward_twice);
    assert_eq!(forward["forwarded"]["sender_name"], "Lab A", "{forward}");
    assert!(forward.get("quotes").is_none(), "{forward}");
    // the message names one origin only: the earlier forward's origin is not known
    assert_eq!(
        forward["text"], "> Forwarded from Lab A:\n> > Forwarded:\n> > the oldest words",
        "{forward}"
    );
}

#[test]
#[ignore = "product issue Q2 of QA 1036: a mention in a forward's original is listed as the message's own"]
fn a_mention_in_a_forward_is_the_original_s() {
    let (_runtime, _dir, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT, "--limit", "30"]).json();
    let forward = row(&answer, &posted.forward_mention);
    assert_eq!(forward["text"], "> Forwarded from Lab A:\n> @bot-b look", "{forward}");
    assert!(forward.get("mentions").is_none(), "{forward}");
}

/// b's post with a quote and a link in a's team's other channel, and two replies: a table, a mention of the channel.
struct ChannelPosts {
    post: String,
    table: String,
    mention: String,
}

const OTHER: &str = "A made-up team > A made-up channel";

fn post_in_channel(mock: &ChatServiceMock) -> ChannelPosts {
    let post = mock
        .add_message(
            TEAM_CHANNEL,
            B,
            HTML,
            &format!(
                "<blockquote><p>the plan</p></blockquote><p>agreed, see <a href=\"{DOC}\">the synthetic doc</a></p>"
            ),
        )
        .unwrap();
    let reply_to = format!("{TEAM_CHANNEL};messageid={post}");
    let table = mock
        .add_message(
            &reply_to,
            B,
            HTML,
            "<table><tr><th>queue</th><th>depth</th></tr><tr><td>orders-q</td><td>12</td></tr></table>",
        )
        .unwrap();
    let mention = mock
        .add_message_with(
            &reply_to,
            B,
            HTML,
            "<p><span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">A made-up channel</span> \
             heads up</p>",
            |message| {
                let mentions = json!([{"@type": "http://schema.skype.com/Mention", "itemid": "0", "mri": TEAM_CHANNEL,
                    "mentionType": "channel", "displayName": "A made-up channel"}]);
                message["properties"]["mentions"] = Value::String(mentions.to_string());
            },
        )
        .unwrap();
    ChannelPosts { post, table, mention }
}

fn check_channel_rows(answer: &Value, posts: &ChannelPosts) {
    let post = row(answer, &posts.post);
    assert_eq!(
        post["text"],
        format!("> the plan\nagreed, see the synthetic doc ({DOC})"),
        "{post}"
    );
    assert_eq!(post["quotes"], json!([{"text": "the plan"}]), "{post}");
    assert_eq!(post["hyperlinks"], json!([{"text": "the synthetic doc", "url": DOC}]));
    assert_eq!(
        row(answer, &posts.table)["text"],
        "| queue | depth |\n| --- | --- |\n| orders-q | 12 |"
    );
    let mention = row(answer, &posts.mention);
    assert_eq!(mention["text"], "@A made-up channel heads up", "{mention}");
    assert_eq!(
        mention["mentions"],
        json!([{"name": "A made-up channel", "mri": TEAM_CHANNEL, "kind": "channel"}])
    );
}

#[test]
fn a_person_reads_a_channel_thread_with_its_structure() {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let posts = post_in_channel(&mock);
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());

    let thread = lab.ctl(&["--json", "thread", OTHER, &posts.post]).json();
    check_channel_rows(&thread, &posts);

    let messages = lab.ctl(&["--json", "messages", OTHER]).json();
    let post = row(&messages, &posts.post);
    assert_eq!(
        post["hyperlinks"],
        json!([{"text": "the synthetic doc", "url": DOC}]),
        "{post}"
    );

    let table = lab.ctl(&["thread", OTHER, &posts.post]);
    let table = table.table();
    assert!(
        line(table, &posts.post).contains(&format!("> the plan ↵ agreed, see the synthetic doc ({DOC})")),
        "{table}"
    );
    assert!(
        line(table, &posts.table).contains("| queue | depth | ↵ | --- | --- | ↵ | orders-q | 12 |"),
        "{table}"
    );
    assert!(
        line(table, &posts.mention).contains("@A made-up channel heads up"),
        "{table}"
    );
}

/// The args of `wait message` for b's pushed forward in a's chat with b.
fn wait_args<'a>(json: bool) -> Vec<&'a str> {
    let wait = [
        "wait",
        "message",
        "--chat",
        AB_CHAT,
        "--match",
        "pushed words",
        "--timeout",
        "20",
    ];
    if json {
        std::iter::once("--json").chain(wait).collect()
    } else {
        wait.to_vec()
    }
}

#[test]
fn a_person_waits_for_a_new_message_and_its_event_keeps_the_structure() {
    let (_runtime, _dir, lab, _posted) = started_lab();

    let run = lab.ctl_while_posting(PUSHED, &wait_args(true));
    assert_eq!(run.code, 0, "{run:?}");
    let event: Value = serde_json::from_str(run.stdout.trim()).unwrap_or_else(|error| panic!("{error}: {run:?}"));
    assert_eq!(event["event"], "message", "{event}");
    // the event does no name lookup: the header names the original's sender by MRI
    let header = format!("> Forwarded from {LAB_A}:");
    assert!(event["text"].as_str().unwrap().starts_with(&header), "{event}");
    assert!(event["text"].as_str().unwrap().ends_with("pushed words"), "{event}");
    assert_eq!(event["forwarded"]["sender"], LAB_A, "{event}");
    assert_eq!(event["forwarded"]["at"], 1_795_165_200_000_i64, "{event}");
    assert!(event["forwarded"].get("sender_name").is_none(), "{event}");

    let run = lab.ctl_while_posting(PUSHED, &wait_args(false));
    assert_eq!(run.code, 0, "{run:?}");
    assert!(run.stdout.contains(&format!("{header} ↵ ")), "{run:?}");
}

#[test]
fn a_person_follows_events_and_a_message_event_keeps_mentions_and_links() {
    let (_runtime, _dir, lab, _posted) = started_lab();
    let posting = |args: &[&str]| {
        let done = Arc::new(AtomicBool::new(false));
        let poster = {
            let (mock, done) = (Arc::clone(&lab.mock), Arc::clone(&done));
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    mock.add_message_with(AB_CHAT, B, HTML, PUSHED_TEXT, mentions_everyone)
                        .unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        let run = lab.ctl(args);
        done.store(true, Ordering::Relaxed);
        poster.join().unwrap();
        run
    };

    let run = posting(&["--json", "events", "--kind", "message", "--chat", AB_CHAT]);
    assert_eq!(run.code, 0, "{run:?}");
    let event: Value = serde_json::from_str(run.stdout.trim()).unwrap_or_else(|error| panic!("{error}: {run:?}"));
    assert_eq!(event["event"], "message", "{event}");
    assert_eq!(event["text"], format!("@Everyone read {RUNBOOK} now"), "{event}");
    assert_eq!(
        event["mentions"],
        json!([{"name": "Everyone", "mri": AB_CHAT, "kind": "everyone"}]),
        "{event}"
    );
    assert_eq!(
        event["hyperlinks"],
        json!([{"text": RUNBOOK, "url": RUNBOOK}]),
        "{event}"
    );
    for field in ["quotes", "forwarded", "truncated"] {
        assert!(event.get(field).is_none(), "{field} in {event}");
    }

    let run = posting(&["events", "--kind", "message", "--chat", AB_CHAT]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(run.stdout.contains(&format!("@Everyone read {RUNBOOK} now")), "{run:?}");
}
