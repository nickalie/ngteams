//! QA of task 1039: a person searches with `ngteamsctl search` against the running app. Each `ngteamsctl` run is a
//! process of its own: this test binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does
//! (its arguments, its environment, its stdout, its stderr and its exit code). The app runs in this process, lab
//! account a's engine on the mock (`teams-mock`, loopback only). Before a's engine starts, the test puts messages in
//! a group chat of a and b and in the team's general channel, which the store then holds. The service's search and
//! UPS are made-up answers that this test serves. `ctl_search` covers the rest in one process.
//!
//! - **sources**: words that only the store finds, words that only the service finds, words that both find (one
//!   row, `store`), the newest first; a service hit of a general channel message that the store holds (the stored
//!   row) and of a channel post, each with its `<team> > <channel>` place.
//! - **window**: `--since` with `--until` over both sources, and `--limit` over both.
//! - **people**: the presence that `people` gives; `--since` and `--until` refused as a usage error.
//! - **files**: `--until` on the time last changed, `--limit`, the table's times.
//! - **service**: a slow service in the table and in `--json`, a failed service on the files tab: exit 0.
//! - **usage**: an unknown `--kind` and no words.
//!
//! Every id, name, address and text is made up or the mock's own.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]
#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser as _;
use ctl_support::{pumped, pumped_advancing, quit};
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
use teams_mock::{CHANNEL, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, PRESENCE_BASE, TEAM_CHANNEL, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request as Asked, ResponseTemplate};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_SEARCH_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_SEARCH_CLI_OUT";
const CHILD_ERR: &str = "CTL_SEARCH_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const TOPIC: &str = "A made-up okapi chat";
/// The places of the mock team's general channel and of its other channel (`csa/teams.json`).
const GENERAL: &str = "A made-up team > General";
const OTHER: &str = "A made-up team > A made-up channel";
const QUERY_PATH: &str = "/searchservice/api/v2/query";

/// The service's hits that the store does not hold, the oldest first: a message of the group chat older than the
/// store, a channel post, a reply to it, and a message of the group chat newer than the store. The store's messages
/// come at 1760001000001 and later, on the mock's clock.
const OLDER: &str = "1600000000000";
const POST: &str = "1760000300000";
const REPLY: &str = "1760000500000";
const LATER: &str = "1760009000000";
/// 2025-10-09T09:05:00Z: after the reply, before the store's messages.
const BEFORE_STORE: &str = "2025-10-09T09:05:00Z";
const NEW_YEAR_2021: &str = "2021-01-01T00:00:00Z";

/// The presence that UPS gives b.
const B_PRESENCE: &str = "Busy";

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
    fn ok(&self) -> &str {
        assert_eq!(self.code, 0, "{self:?}");
        &self.stdout
    }

    fn json(&self) -> Value {
        let line: Value = serde_json::from_str(self.ok()).unwrap_or_else(|error| panic!("{error}: {self:?}"));
        line["ok"].clone()
    }

    fn usage_error(&self) -> &str {
        assert_eq!(self.code, 2, "a usage error: {self:?}");
        assert!(self.stdout.is_empty(), "{self:?}");
        &self.stderr
    }
}

/// a's token, as the mock hands it out.
struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

/// A message result as Substrate gives one; a post is its own parent.
fn message_result(chat: &str, id: &str, parent: &str, summary: &str) -> Value {
    json!({ "Type": "Message", "HitHighlightedSummary": summary, "Source": {
        "ClientThreadId": chat,
        "InternetMessageId": id,
        "Sender": { "EmailAddress": { "Name": "bot-b" } },
        "Extensions": {
            "SkypeSpaces_ConversationPost_Extension_FromSkypeInternalId": LAB_B,
            "SkypeSpaces_ConversationPost_Extension_ParentMessageId": parent,
        },
    }})
}

/// The service's messages for `query`: for "zebra" a message the store holds too (`stored`), a channel reply and a
/// message older than the store; for "giraffe" a channel post and a message newer than the store; for "ibex" the
/// general channel's message (`general`); else none.
fn found_messages(query: &str, chat: &str, stored: &str, general: &str) -> Vec<Value> {
    match query {
        "zebra" => vec![
            message_result(chat, stored, stored, "Made-up <c0>zebra</c0> one"),
            message_result(TEAM_CHANNEL, REPLY, POST, "A <c0>zebra</c0> in the channel"),
            message_result(chat, OLDER, OLDER, "An old <c0>zebra</c0>"),
        ],
        "giraffe" => vec![
            message_result(TEAM_CHANNEL, POST, POST, "A <c0>giraffe</c0> post"),
            message_result(chat, LATER, LATER, "A later <c0>giraffe</c0>"),
        ],
        "ibex" => vec![message_result(CHANNEL, general, general, "The <c0>ibex</c0> snippet")],
        _ => Vec::new(),
    }
}

fn found_files() -> Vec<Value> {
    vec![
        json!({ "Type": "File", "Source": {
            "FileName": "Zebra plan.docx", "LinkingUrl": "https://lab.example.test/Zebra%20plan.docx",
            "FileType": "docx", "SiteTitle": "Lab site", "ModifiedBy": "bot-b",
            "LastModifiedTime": "2026-11-20T09:00:00Z",
        }}),
        json!({ "Type": "File", "Source": {
            "FileName": "Old zebra.xlsx", "LinkingUrl": "https://lab.example.test/Old%20zebra.xlsx",
            "FileType": "xlsx", "LastModifiedTime": "2020-09-13T12:26:40Z",
        }}),
    ]
}

/// Substrate's answer to a results request: the entity type of its first request names the tab, and its query
/// string the words. The People tab and `people` both find b for "bee".
fn results_answer(
    stored: String,
    chat: String,
    general: String,
) -> impl Fn(&Asked) -> ResponseTemplate + Send + Sync + 'static {
    move |request: &Asked| {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let asked = &body["EntityRequests"][0];
        let query = asked["query"]["queryString"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let results = match asked["entityType"].as_str().unwrap_or_default() {
            "Message" => found_messages(&query, &chat, &stored, &general),
            "People" if query.contains("bee") => vec![json!({ "Type": "People", "Source": {
                "DisplayName": "Bee Example", "MRI": LAB_B, "UserPrincipalName": "bee@lab.example.test",
                "EmailAddresses": ["bee@lab.example.test"], "JobTitle": "Tester", "Department": "Lab",
            }})],
            "File" if query.contains("zebra") => found_files(),
            _ => Vec::new(),
        };
        let answer =
            json!({ "EntitySets": [{ "ResultSets": [{ "Results": results, "MoreResultsAvailable": false }] }] });
        ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/json")
    }
}

/// UPS's answer to a presence read: b is busy, every other person offline.
fn presence_answer(request: &Asked) -> ResponseTemplate {
    let asked: Vec<Value> = serde_json::from_slice(&request.body).unwrap_or_default();
    let items: Vec<Value> = asked
        .iter()
        .filter_map(|ask| ask["mri"].as_str())
        .map(|mri| {
            let availability = if mri == LAB_B { B_PRESENCE } else { "Offline" };
            json!({
                "mri": mri,
                "presence": {
                    "sourceNetwork": "SameEnterprise",
                    "calendarData": {"isOutOfOffice": false},
                    "capabilities": [],
                    "availability": availability,
                    "activity": availability,
                },
                "etagMatch": false,
                "etag": "made-up-tag",
                "status": 20000,
            })
        })
        .collect();
    ResponseTemplate::new(200).set_body_raw(Value::Array(items).to_string(), "application/json")
}

/// The mock, the app of lab account a on it serving its control socket, the group chat and its stored messages.
struct Lab {
    socket: PathBuf,
    cx: TestAppContext,
    mock: ChatServiceMock,
    chat: String,
    /// The group chat's zebra messages, the oldest first.
    zebras: Vec<String>,
    /// The group chat's okapi message, which only the store finds.
    okapi: String,
    /// The general channel's ibex message, which the store holds and only the service finds.
    ibex: String,
    dir: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

impl Lab {
    fn start() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        let chat = mock.add_group(TOPIC, &[LAB_B, LAB_A]).unwrap();
        let say = |conversation: &str, text: &str| {
            mock.add_message(
                conversation,
                (LAB_B, "bot-b"),
                "RichText/Html",
                &format!("<p>{text}</p>"),
            )
            .unwrap()
        };
        let zebras = vec![say(&chat, "Made-up zebra one"), say(&chat, "Made-up zebra two")];
        let okapi = say(&chat, "A made-up okapi");
        let ibex = say(CHANNEL, "An ibex in general");
        runtime.block_on(async {
            mock.mount(
                Mock::given(method("POST"))
                    .and(path(QUERY_PATH))
                    .respond_with(results_answer(zebras[0].clone(), chat.clone(), ibex.clone()))
                    .with_priority(2),
            )
            .await;
            mock.mount(
                Mock::given(method("POST"))
                    .and(path(format!(
                        "{}/v1/presence/getpresence/",
                        PRESENCE_BASE.trim_start_matches("https://teams.microsoft.com")
                    )))
                    .respond_with(presence_answer)
                    .with_priority(1),
            )
            .await;
        });
        let dir = tempfile::tempdir().unwrap();
        let handle = a_engine(&mock, &dir);
        handle.requests().sync().blocking_wait().unwrap();
        let socket = dir.path().join("run/ngteams/ctl.sock");
        let cx = TestAppContext::single();
        let launch = Launch {
            first: started(handle),
            others: Vec::new(),
            settings: app::settings(SettingsFile::new(dir.path().join("settings.toml")), None),
            bus: Err(BusError::NotGiven),
            sign_in_again: Rc::new(|_| Rc::new(|_| {})),
            runner: Runner {
                setup: Setup::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data"))).unwrap(),
                floor: CallFloor::new(),
                devices: None,
            },
            read_only: false,
            trace: Arc::new(ViewTrace::new(std::io::sink())),
            ctl: Some(socket.clone()),
        };
        let Ok(_launched) = cx.update(|cx| app::launch(cx, launch)) else {
            panic!("the window opens");
        };
        cx.run_until_parked();
        let lab = Self {
            socket,
            cx,
            mock,
            chat,
            zebras,
            okapi,
            ibex,
            dir,
            runtime,
        };
        // the teams' first read, as a person who opened the Teams pane: it names the channels' places
        lab.ngteamsctl(&["teams"]).ok();
        lab
    }

    /// `ngteamsctl <args>` against the app, while the test thread steps the app.
    fn ngteamsctl(&self, args: &[&str]) -> Run {
        self.run_child(args, None)
    }

    /// [`Self::ngteamsctl`] while the app's clock goes on by `step` at each turn: a run that waits on an app timer.
    fn ngteamsctl_advancing(&self, step: Duration, args: &[&str]) -> Run {
        self.run_child(args, Some(step))
    }

    fn run_child(&self, args: &[&str], step: Option<Duration>) -> Run {
        let logs = tempfile::tempdir_in(self.dir.path()).unwrap();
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
            .env("NGTEAMS_CTL_SOCKET", &self.socket)
            .env("HOME", logs.path())
            .env("XDG_RUNTIME_DIR", logs.path())
            .env("TZ", "UTC");
        let work = move || command.output().unwrap();
        let output: Output = if let Some(step) = step {
            pumped_advancing(&self.cx, step, work)
        } else {
            pumped(&self.cx, work)
        };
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

    /// The `ok` of `ngteamsctl --json search <args>`, which must succeed.
    fn search(&self, args: &[&str]) -> Value {
        let args: Vec<&str> = ["--json", "search"].into_iter().chain(args.iter().copied()).collect();
        self.ngteamsctl(&args).json()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// a's engine on the mock without a push channel or calling; its reads find CSA and UPS on the mock.
fn a_engine(mock: &ChatServiceMock, dir: &tempfile::TempDir) -> EngineHandle {
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let origin = mock.origin();
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin).unwrap();
    let reads = http().with_csa(CSA_BASE).unwrap().with_presence(PRESENCE_BASE).unwrap();
    engine::start(Parts {
        calls: None,
        store: Store::open(&dir.path().join("a.sqlite")).unwrap(),
        client: Arc::new(Client::new(reads)),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
        push: None,
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })
    .unwrap()
}

/// a's engine as the app starts an account: its session only for the sign-out watch, reaching nothing.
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

/// Each message row of a search answer as `(id, chat, source, place)`, in the answer's order.
fn hits(answer: &Value) -> Vec<(String, String, String, String)> {
    answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or("-").to_owned();
            (text("id"), text("chat"), text("source"), text("place"))
        })
        .collect()
}

fn hit(id: &str, chat: &str, source: &str, place: &str) -> (String, String, String, String) {
    (id.to_owned(), chat.to_owned(), source.to_owned(), place.to_owned())
}

/// The ids of a search answer's message rows, in order.
fn ids(answer: &Value) -> Vec<String> {
    hits(answer).into_iter().map(|(id, ..)| id).collect()
}

/// The first word of each row of a table, its heading left out.
fn first_column(table: &str) -> Vec<&str> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .collect()
}

#[test]
fn a_person_finds_words_that_only_the_store_only_the_service_or_both_hold() {
    let lab = Lab::start();
    // only the store: the group chat's message with the chat's title
    let okapi = lab.search(&["okapi"]);
    assert_eq!(hits(&okapi), [hit(&lab.okapi, &lab.chat, "store", TOPIC)], "{okapi}");
    assert!(okapi.get("service").is_none(), "{okapi}");

    // only the service, in the general channel that the store holds: the stored row, with its team and channel
    let ibex = lab.search(&["ibex"]);
    assert_eq!(hits(&ibex), [hit(&lab.ibex, CHANNEL, "service", GENERAL)], "{ibex}");
    assert_eq!(
        ibex["messages"][0]["text"], "An ibex in general",
        "the stored text: {ibex}"
    );

    // only the service: a message newer than the store, and a channel post that is no reply
    let giraffe = lab.search(&["giraffe"]);
    assert_eq!(
        hits(&giraffe),
        [
            hit(LATER, &lab.chat, "service", TOPIC),
            hit(POST, TEAM_CHANNEL, "service", OTHER),
        ],
        "the newest first: {giraffe}"
    );
    let post = &giraffe["messages"][1];
    assert!(
        post.get("post").is_none_or(Value::is_null),
        "a post has no post: {post}"
    );
    assert_eq!(post["text"], "A giraffe post", "the snippet: {post}");
    let table = lab.ngteamsctl(&["search", "giraffe"]).ok().to_owned();
    assert_eq!(first_column(&table), [LATER, POST], "{table}");
    assert!(!table.contains("reply to"), "{table}");
    assert!(table.lines().nth(2).unwrap_or_default().contains(OTHER), "{table}");

    // both: the message both found is one `store` row, between the service's hits by time
    let zebra = lab.search(&["zebra"]);
    let [one, two] = [&lab.zebras[0], &lab.zebras[1]];
    assert_eq!(
        hits(&zebra),
        [
            hit(two, &lab.chat, "store", TOPIC),
            hit(one, &lab.chat, "store", TOPIC),
            hit(REPLY, TEAM_CHANNEL, "service", OTHER),
            hit(OLDER, &lab.chat, "service", TOPIC),
        ],
        "{zebra}"
    );
    let table = lab.ngteamsctl(&["search", "zebra"]).ok().to_owned();
    assert_eq!(first_column(&table), [two.as_str(), one, REPLY, OLDER], "{table}");

    // words that nothing finds: the heading alone
    let none = lab.ngteamsctl(&["search", "quagga"]).ok().to_owned();
    assert_eq!(none.lines().count(), 1, "{none}");
    assert_eq!(lab.search(&["quagga"])["messages"], json!([]));
}

#[test]
fn a_person_narrows_the_hits_of_both_sources_by_time_and_count() {
    let lab = Lab::start();
    let window = lab.search(&["zebra", "--since", NEW_YEAR_2021, "--until", BEFORE_STORE]);
    assert_eq!(ids(&window), [REPLY], "{window}");
    let table = lab
        .ngteamsctl(&["search", "zebra", "--since", NEW_YEAR_2021, "--until", BEFORE_STORE])
        .ok()
        .to_owned();
    assert_eq!(first_column(&table), [REPLY], "{table}");

    let two = lab.search(&["zebra", "--limit", "2"]);
    assert_eq!(
        ids(&two),
        [lab.zebras[1].as_str(), &lab.zebras[0]],
        "the two newest: {two}"
    );
    let newest = lab.search(&["giraffe", "--limit", "1"]);
    assert_eq!(ids(&newest), [LATER], "the service's newer hit: {newest}");
    let old = lab.search(&["zebra", "--until", BEFORE_STORE, "--limit", "1"]);
    assert_eq!(ids(&old), [REPLY], "the newest in the window: {old}");
}

#[test]
fn the_people_tab_gives_the_presence_that_people_gives() {
    let lab = Lab::start();
    let people = |lab: &Lab| lab.ngteamsctl(&["--json", "people", "bee"]).json()["people"].clone();
    let found = lab.search(&["--kind", "people", "bee"]);
    assert_eq!(found["tab"], "people", "{found}");
    assert_eq!(found["people"], people(&lab), "{found}");

    let read = lab.ngteamsctl(&["--json", "presence", LAB_B]).json();
    assert_eq!(read["people"][0]["availability"], "busy", "{read}");
    let found = lab.search(&["--kind", "people", "bee"]);
    assert_eq!(found["people"][0]["mri"], LAB_B, "{found}");
    assert_eq!(found["people"][0]["presence"], "busy", "{found}");
    assert_eq!(found["people"], people(&lab), "{found}");
    let table = lab.ngteamsctl(&["search", "--kind", "people", "bee"]).ok().to_owned();
    let row: Vec<&str> = table.lines().nth(1).unwrap_or_default().split_whitespace().collect();
    assert_eq!(
        row,
        [LAB_B, "busy", "Bee", "Example", "bee@lab.example.test", "Tester", "Lab"],
        "{table}"
    );
}

#[test]
fn a_time_window_on_the_people_tab_is_a_usage_error() {
    let lab = Lab::start();
    for window in [
        &["--since", NEW_YEAR_2021][..],
        &["--until", NEW_YEAR_2021],
        &["--since", NEW_YEAR_2021, "--until", "2021-02-01T00:00:00Z"],
    ] {
        let args = [&["search", "--kind", "people", "bee"][..], window].concat();
        let run = lab.ngteamsctl(&args);
        let told = run.usage_error();
        assert!(told.contains("people"), "{run:?}");
    }
}

#[test]
fn the_files_tab_keeps_the_files_changed_in_the_window_and_the_limit() {
    let lab = Lab::start();
    let names = |answer: &Value| -> Vec<String> {
        answer["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let old = lab.search(&["--kind", "files", "zebra", "--until", NEW_YEAR_2021]);
    assert_eq!(names(&old), ["Old zebra.xlsx"], "{old}");
    let first = lab.search(&["--kind", "files", "zebra", "--limit", "1"]);
    assert_eq!(names(&first), ["Zebra plan.docx"], "{first}");
    let none = lab.search(&["--kind", "files", "zebra", "--since", "2026-11-21T00:00:00Z"]);
    assert!(none.get("files").is_none(), "an empty tab is left out: {none}");

    let table = lab.ngteamsctl(&["search", "--kind", "files", "zebra"]).ok().to_owned();
    let plan = table.lines().nth(1).unwrap_or_default();
    for part in ["Zebra plan.docx", "docx", "2026-11-20 09:00", "bot-b", "Lab site"] {
        assert!(plan.contains(part), "{part:?} not in\n{table}");
    }
    assert!(
        table.lines().nth(2).unwrap_or_default().contains("2020-09-13 12:26"),
        "{table}"
    );
}

#[test]
fn a_slow_or_failed_service_leaves_the_stores_rows_in_both_forms() {
    let lab = Lab::start();
    let stored = [lab.zebras[1].as_str(), &lab.zebras[0]];
    let slow = |lab: &Lab| {
        lab.runtime.block_on(
            lab.mock
                .refuse_next_after("POST", QUERY_PATH, 500, Duration::from_secs(3)),
        );
    };

    slow(&lab);
    let run = lab.ngteamsctl_advancing(Duration::from_secs(1), &["search", "zebra"]);
    let table = run.ok();
    assert_eq!(
        first_column(table).split_last().map(|(_, rows)| rows),
        Some(&stored[..]),
        "{run:?}"
    );
    assert!(
        table.ends_with("(the service's search did not answer in time: its results are missing)\n"),
        "{run:?}"
    );
    slow(&lab);
    let late = lab
        .ngteamsctl_advancing(Duration::from_secs(1), &["--json", "search", "zebra"])
        .json();
    assert_eq!(late["service"], "timeout", "{late}");
    assert_eq!(ids(&late), stored, "{late}");

    lab.runtime.block_on(lab.mock.refuse_next("POST", QUERY_PATH, 500));
    let files = lab.search(&["--kind", "files", "zebra"]);
    assert_eq!(
        (&files["tab"], &files["service"]),
        (&json!("files"), &json!("failed")),
        "{files}"
    );
    assert!(files.get("files").is_none(), "{files}");
    lab.runtime.block_on(lab.mock.refuse_next("POST", QUERY_PATH, 500));
    let run = lab.ngteamsctl(&["search", "--kind", "files", "zebra"]);
    assert!(
        run.ok()
            .ends_with("(the service's search failed: its results are missing)\n"),
        "{run:?}"
    );

    let again = lab.search(&["zebra"]);
    assert!(
        again.get("service").is_none(),
        "the next search asks the service again: {again}"
    );
    assert_eq!(ids(&again).len(), 4, "{again}");
}

#[test]
fn an_unknown_kind_or_no_words_is_a_usage_error() {
    let lab = Lab::start();
    for args in [
        &["search", "--kind", "chats", "zebra"][..],
        &["--json", "search", "zebra", "--kind", "teams"],
    ] {
        let run = lab.ngteamsctl(args);
        let told = run.usage_error();
        assert!(told.contains("possible values: messages, people, files"), "{run:?}");
    }
    let run = lab.ngteamsctl(&["search"]);
    assert!(run.usage_error().contains("<QUERY>"), "{run:?}");
    let run = lab.ngteamsctl(&["search", "--kind", "files"]);
    assert!(run.usage_error().contains("<QUERY>"), "{run:?}");
}
