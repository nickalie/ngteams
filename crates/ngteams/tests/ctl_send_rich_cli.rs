//! QA of task 1042: a person sends mentions and markdown with `ngteamsctl`, against the running app. Each
//! `ngteamsctl` run is a process of its own: this test binary started again, which runs `teams_ctl::cli` as the
//! `ngteamsctl` binary does (its arguments, its environment, its stdout, its stderr and its exit code). The app runs in
//! this process, lab account a's engine on the mock chat service and its Trouter (`teams-mock`, loopback only).
//!
//! - **plain**: `send` as before: the same escaped paragraphs, no mention.
//! - **mention**: `send --mention` to the group chat of a, b and c: the mock gets the compose box's mention HTML and
//!   its `mentions` property, for b with the name the app shows and with another, and for everyone; `messages` reads it back as `@<name>`.
//! - **markdown**: `send --markdown` and `edit --markdown`: the mock gets the format bar's HTML; `messages` reads its
//!   marks back in the text form of task 1036.
//! - **refusals**: a mention of someone outside the chat, of everyone in a 1:1 chat, or without its `@<name>` in the
//!   text: nothing goes out.
//!
//! Every text is made up.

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
    AB_CHAT, ABC_CHAT, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, MESSAGING_APP, MIDDLE_TIER_BASE, OUTSIDER,
    TENANT, TrouterMock,
};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use tokio::sync::broadcast;

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_SEND_RICH_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_SEND_RICH_CLI_OUT";
const CHILD_ERR: &str = "CTL_SEND_RICH_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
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

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, Lab) {
    let runtime = runtime();
    let mock = Arc::new(runtime.block_on(ChatServiceMock::start()).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(mock, dir.path());
    (runtime, dir, lab)
}

/// A message post the mock got: its content and its `mentions` property, read from its JSON string.
#[derive(Debug, PartialEq)]
struct Posted {
    content: String,
    mentions: Value,
}

/// The message posts to `chat` the mock got, in order.
fn posts(runtime: &tokio::runtime::Runtime, lab: &Lab, chat: &str) -> Vec<Posted> {
    bodies(runtime, lab, "POST", &format!("/conversations/{chat}/messages"))
}

/// The bodies of the `method` requests whose path ends in `path_end`, in order.
fn bodies(runtime: &tokio::runtime::Runtime, lab: &Lab, method: &str, path_end: &str) -> Vec<Posted> {
    runtime
        .block_on(lab.mock.received_requests())
        .iter()
        .filter(|request| request.method.as_str() == method)
        .filter(|request| urlencoding_free(request.url.path()).ends_with(path_end))
        .map(|request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let mentions = body["properties"]["mentions"].as_str().unwrap_or("[]");
            Posted {
                content: body["content"].as_str().unwrap().to_owned(),
                mentions: serde_json::from_str(mentions).unwrap(),
            }
        })
        .collect()
}

/// `path` with its `%3A` and `%40` (the `:` and `@` of a chat's id) read back.
fn urlencoding_free(path: &str) -> String {
    path.replace("%3A", ":").replace("%3a", ":").replace("%40", "@")
}

/// The compose box's mention span of mention `item`, shown as `name`.
fn span(item: usize, name: &str) -> String {
    format!(
        "<readonly class=\"skipProofing\" itemtype=\"http://schema.skype.com/Mention\" spellcheck=\"false\">\
         <span itemtype=\"http://schema.skype.com/Mention\" itemscope itemid=\"{item}\">{name}</span></readonly>"
    )
}

/// The `mentions` property's entry of mention `item`.
fn entry(item: usize, mri: &str, kind: &str, name: &str) -> Value {
    json!({"@type": "http://schema.skype.com/Mention", "itemid": item.to_string(), "mri": mri, "mentionType": kind,
        "displayName": name})
}

/// `ngteamsctl --json send … --wait`: the row of a send that went out, and the message it made.
fn sent(lab: &Lab, args: &[&str]) -> String {
    let mut all = vec!["--json", "send"];
    all.extend_from_slice(args);
    all.push("--wait");
    let row = lab.ctl(&all).json();
    assert_eq!(row["state"], "sent", "{row}");
    row["message"].as_str().unwrap().to_owned()
}

/// The row of message `id` in `messages <chat> --json`.
fn read_back(lab: &Lab, chat: &str, id: &str) -> Value {
    let answer = lab.ctl(&["--json", "messages", chat, "--limit", "20"]).json();
    answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no message {id}: {answer}"))
}

#[test]
fn a_plain_send_goes_out_as_before() {
    let (runtime, _dir, lab) = started_lab();
    let id = sent(&lab, &[AB_CHAT, "**not bold** <b>\n@Lab B"]);
    assert_eq!(
        posts(&runtime, &lab, AB_CHAT),
        [Posted {
            content: "<p>**not bold** &lt;b&gt;</p><p>@Lab B</p>".to_owned(),
            mentions: json!([]),
        }]
    );
    assert_eq!(read_back(&lab, AB_CHAT, &id)["text"], "**not bold** <b>\n@Lab B");
}

#[test]
fn a_send_mentions_a_member_by_its_name_and_by_another_and_everyone_in_a_group_chat() {
    let (runtime, _dir, lab) = started_lab();
    let b_again = format!("{LAB_B}=B");
    let id = sent(
        &lab,
        &[
            ABC_CHAT,
            "@Lab B and @B again, @Everyone",
            "--mention",
            LAB_B,
            "--mention",
            &b_again,
            "--mention",
            "everyone",
        ],
    );
    assert_eq!(
        posts(&runtime, &lab, ABC_CHAT),
        [Posted {
            content: format!(
                "<p>{} and {} again, {}</p>",
                span(0, "Lab B"),
                span(1, "B"),
                span(2, "Everyone")
            ),
            mentions: json!([
                entry(0, LAB_B, "person", "Lab B"),
                entry(1, LAB_B, "person", "B"),
                entry(2, ABC_CHAT, "everyone", "Everyone")
            ]),
        }]
    );
    let row = read_back(&lab, ABC_CHAT, &id);
    assert_eq!(row["text"], "@Lab B and @B again, @Everyone", "{row}");
    assert_eq!(
        row["mentions"],
        json!([{"name": "Lab B", "mri": LAB_B, "kind": "person"}, {"name": "B", "mri": LAB_B, "kind": "person"},
            {"name": "Everyone", "mri": ABC_CHAT, "kind": "everyone"}]),
        "{row}"
    );
}

#[test]
fn a_markdown_send_and_edit_go_out_as_the_format_bar_writes_them() {
    let (runtime, _dir, lab) = started_lab();
    let source = "## Plan\n**bold** *italic* ~~old~~ `code` [doc](https://example.invalid/doc) @Lab B\n\n\
                  - one\n  - inner\n- two\n\n1. first\n\n> quoted\n\n```\nexit 0\n```";
    let id = sent(&lab, &[AB_CHAT, source, "--markdown", "--mention", LAB_B]);
    let link = "<a href=\"https://example.invalid/doc\" rel=\"noreferrer noopener\" \
                title=\"https://example.invalid/doc\" target=\"_blank\">doc</a>";
    assert_eq!(
        posts(&runtime, &lab, AB_CHAT),
        [Posted {
            content: format!(
                "<h2>Plan</h2><p><strong>bold</strong> <i>italic</i> <s>old</s> <code>code</code> {link} {}</p>\
                 <ul><li>one<ul><li>inner</li></ul></li><li>two</li></ul><ol><li>first</li></ol>\
                 <blockquote><p>quoted</p></blockquote>\
                 <pre class=\"language-plaintext\"><code>exit&nbsp;0</code></pre>",
                span(0, "Lab B")
            ),
            mentions: json!([entry(0, LAB_B, "person", "Lab B")]),
        }]
    );
    let row = read_back(&lab, AB_CHAT, &id);
    assert_eq!(
        row["text"],
        "Plan\nbold italic old code doc (https://example.invalid/doc) @Lab B\n- one\n  - inner\n- two\n1. first\n\
         > quoted\n```plaintext\nexit 0\n```",
        "{row}"
    );
    assert_eq!(
        row["hyperlinks"],
        json!([{"text": "doc", "url": "https://example.invalid/doc"}])
    );
    assert_eq!(row["quotes"], json!([{"text": "quoted"}]));
    assert_eq!(
        row["mentions"],
        json!([{"name": "Lab B", "mri": LAB_B, "kind": "person"}])
    );

    let edited = lab
        .ctl(&["--json", "edit", AB_CHAT, &id, "*now* fixed", "--markdown", "--wait"])
        .json();
    assert_eq!(edited["state"], "sent", "{edited}");
    let edits = bodies(
        &runtime,
        &lab,
        "PUT",
        &format!("/conversations/{AB_CHAT}/messages/{id}"),
    );
    assert_eq!(
        edits,
        [Posted {
            content: "<p><i>now</i> fixed</p>".to_owned(),
            mentions: json!([]),
        }]
    );
    assert_eq!(read_back(&lab, AB_CHAT, &id)["text"], "now fixed");
}

#[test]
fn a_mention_outside_the_chat_of_everyone_in_a_1_1_chat_or_not_in_the_text_sends_nothing() {
    let (runtime, _dir, lab) = started_lab();
    for (chat, args, code, why) in [
        (
            AB_CHAT,
            vec!["@X", "--mention", OUTSIDER],
            1,
            "isn't someone to mention here",
        ),
        (
            AB_CHAT,
            vec!["@Everyone", "--mention", "everyone"],
            1,
            "only a group chat",
        ),
        (AB_CHAT, vec!["hi", "--mention", LAB_B], 1, "the text holds no @Lab B"),
        (
            AB_CHAT,
            vec!["hi", "--mention", "8:orgid:x=Lab B"],
            2,
            "the text holds no @Lab B",
        ),
    ] {
        let mut all = vec!["send", chat];
        all.extend(args);
        let run = lab.ctl(&all);
        assert_eq!(run.code, code, "{all:?}: {run:?}");
        assert!(run.stderr.contains(why), "{all:?}: {run:?}");
    }
    assert_eq!(posts(&runtime, &lab, AB_CHAT), []);
}
