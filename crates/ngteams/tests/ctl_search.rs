//! `ngteamsctl search` gives what the app's search gives (`ctl::search`): the command line run in this process against
//! the app of lab account a, its engine on the mock (`teams-mock`, loopback only, through the `test-support` mock
//! origins). Before a's engine starts, the test makes a group chat of a and b whose messages the store holds. The
//! service's search is a made-up Substrate answer that this test serves: a message the store holds too, a reply in
//! the mock team's other channel, a message of the group chat older than the store, a message of a chat that the app
//! does not know, people and files. Every id, name, address and text is made up or the mock's own.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser as _;
use ctl_support::{ask, pumped, pumped_advancing, quit};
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
use teams_core::engine::{self, EngineOptions, Parts};
use teams_core::{CallFloor, Outbox};
use teams_ctl::ClientError;
use teams_ctl::cli::{self, Cli};
use teams_ctl::path::Env;
use teams_ctl::protocol::{ErrorCode, Request, SearchTab};
use teams_mock::{CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, TEAM_CHANNEL, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request as Asked, ResponseTemplate};

const UPN: &str = "bot-a@lab.example.test";
const TOPIC: &str = "A made-up zebra chat";
/// The mock team's name and its other channel's (`csa/teams.json`).
const TEAM: &str = "A made-up team";
const OTHER: &str = "A made-up channel";
/// The service's hits that the store does not hold: a channel reply and its post, a message older than the store
/// (2020-09-13), and a message of a chat that the app does not know.
const CHANNEL_REPLY: &str = "1760000500000";
const CHANNEL_POST: &str = "1760000300000";
const OLDER: &str = "1600000000000";
const STRANGER_CHAT: &str = "19:made-up-stranger@thread.v2";
const STRANGER: &str = "1700000000000";
/// 2021-01-01T00:00:00Z: after the older hit, before the others.
const NEW_YEAR_2021: &str = "2021-01-01T00:00:00Z";
const DEE: &str = "8:orgid:00000000-0000-4000-8000-0000000000d1";
const QUERY_PATH: &str = "/searchservice/api/v2/query";

/// a's token, as its session would give it.
struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

/// A message result as Substrate gives one.
fn message_result(chat: &str, id: &str, parent: Option<&str>, to: Option<&str>, summary: &str) -> Value {
    let mut extensions = json!({ "SkypeSpaces_ConversationPost_Extension_FromSkypeInternalId": LAB_B });
    if let Some(parent) = parent {
        extensions["SkypeSpaces_ConversationPost_Extension_ParentMessageId"] = json!(parent);
    }
    let mut source = json!({
        "ClientThreadId": chat,
        "InternetMessageId": id,
        "Sender": { "EmailAddress": { "Name": "bot-b" } },
        "Extensions": extensions,
    });
    if let Some(to) = to {
        source["DisplayTo"] = json!(to);
    }
    json!({ "Type": "Message", "HitHighlightedSummary": summary, "Source": source })
}

/// Substrate's answer to a results request of one tab: the tab its `QueryType` names.
fn results_answer(stored: String, chat: String) -> impl Fn(&Asked) -> ResponseTemplate + Send + Sync + 'static {
    move |request: &Asked| {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let tab = body["scenario"]["Dimensions"][0]["DimensionValue"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let results = match tab.as_str() {
            "Messages" => vec![
                message_result(&chat, &stored, Some(&stored), None, "Made-up <c0>zebra</c0> one"),
                message_result(
                    TEAM_CHANNEL,
                    CHANNEL_REPLY,
                    Some(CHANNEL_POST),
                    None,
                    "A <c0>zebra</c0> in the channel",
                ),
                message_result(&chat, OLDER, Some(OLDER), None, "An old <c0>zebra</c0><ddd/>"),
                message_result(
                    STRANGER_CHAT,
                    STRANGER,
                    Some(STRANGER),
                    Some("Dee Example"),
                    "A stranger's <c0>zebra</c0>",
                ),
            ],
            "People" => vec![json!({ "Type": "People", "Source": {
                "DisplayName": "Dee Example", "MRI": DEE, "UserPrincipalName": "dee@lab.example.test",
                "JobTitle": "Writer", "Department": "Docs",
            }})],
            "Files" => vec![
                json!({ "Type": "File", "HitHighlightedSummary": "the <c0>zebra</c0> plan", "Source": {
                    "FileName": "Zebra plan.docx", "LinkingUrl": "https://lab.example.test/Zebra%20plan.docx",
                    "FileType": "docx", "SiteTitle": "Lab site", "ModifiedBy": "bot-b",
                    "LastModifiedTime": "2026-11-20T09:00:00Z",
                }}),
                json!({ "Type": "File", "Source": {
                    "FileName": "Old zebra.xlsx", "LinkingUrl": "https://lab.example.test/Old%20zebra.xlsx",
                    "FileType": "xlsx", "LastModifiedTime": "2020-09-13T12:26:40Z",
                }}),
            ],
            _ => Vec::new(),
        };
        let answer =
            json!({ "EntitySets": [{ "ResultSets": [{ "Results": results, "MoreResultsAvailable": false }] }] });
        ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/json")
    }
}

/// The mock, the app of lab account a on it serving its control socket, the group chat and its stored messages.
struct Lab {
    mock: ChatServiceMock,
    socket: PathBuf,
    cx: TestAppContext,
    chat: String,
    ids: Vec<String>,
    _dir: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

impl Lab {
    /// The app of a on the mock, its store caught up first.
    fn start() -> Self {
        Self::start_with(|_, _| {})
    }

    /// [`Self::start`], `prepare` given the mock and the group chat before a's engine starts.
    fn start_with(prepare: impl FnOnce(&ChatServiceMock, &str)) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        let chat = mock.add_group(TOPIC, &[LAB_B, LAB_A]).unwrap();
        let ids: Vec<String> = ["one", "two"]
            .iter()
            .map(|word| {
                mock.add_message(
                    &chat,
                    (LAB_B, "bot-b"),
                    "RichText/Html",
                    &format!("<p>Made-up zebra {word}</p>"),
                )
                .unwrap()
            })
            .collect();
        prepare(&mock, &chat);
        runtime.block_on(
            mock.mount(
                Mock::given(method("POST"))
                    .and(path(QUERY_PATH))
                    .respond_with(results_answer(ids[0].clone(), chat.clone()))
                    .with_priority(2),
            ),
        );
        let dir = tempfile::tempdir().unwrap();
        let http = || {
            let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
            HttpTransport::with_mock_origin(tokens, CHAT_BASE, &mock.origin()).unwrap()
        };
        let handle = engine::start(Parts {
            calls: None,
            store: Store::open(&dir.path().join("a.sqlite")).unwrap(),
            client: Arc::new(Client::new(http().with_csa(CSA_BASE).unwrap())),
            outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
            push: None,
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })
        .unwrap();
        handle.requests().sync().blocking_wait().unwrap();
        let socket = dir.path().join("run").join("ngteams").join("ctl.sock");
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
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
        cx.run_until_parked();
        let lab = Self {
            mock,
            socket,
            cx,
            chat,
            ids,
            _dir: dir,
            runtime,
        };
        // the teams' first read, which names the channel's place
        let (exit, _, err) = lab.ctl(&["teams"]);
        assert_eq!(exit, 0, "{err}");
        lab
    }

    /// `ngteamsctl <args>` as the binary runs it: its exit code, its stdout and its stderr.
    fn ctl(&self, args: &[&str]) -> (u8, String, String) {
        pumped(&self.cx, self.ctl_run(args))
    }

    /// The run of `ngteamsctl <args>` on the client's own thread.
    fn ctl_run(&self, args: &[&str]) -> impl FnOnce() -> (u8, String, String) + Send + 'static {
        let args: Vec<String> = ["ngteamsctl", "--socket", self.socket.to_str().unwrap()]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        move || {
            let parsed = Cli::try_parse_from(&args).unwrap();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = cli::run(&parsed, &Env::default(), &mut out, &mut err) as u8;
            (exit, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
        }
    }

    /// The `ok` of `ngteamsctl --json search <args>`, which must succeed.
    fn search(&self, args: &[&str]) -> Value {
        let args: Vec<&str> = ["--json", "search"].into_iter().chain(args.iter().copied()).collect();
        ok(&args, self.ctl(&args))
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// The `ok` of a run of `ngteamsctl <args>`, which must succeed.
fn ok(args: &[&str], (exit, out, err): (u8, String, String)) -> Value {
    assert_eq!(exit, 0, "{args:?}: {out}{err}");
    let line: Value = serde_json::from_str(&out).unwrap();
    line["ok"].clone()
}

/// a's engine as the app starts an account: its session only for the sign-out watch, reaching nothing.
fn started(handle: engine::EngineHandle) -> Started<MemorySecretStore> {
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

/// Each message row of a search answer as `(chat, id, source, place)`.
fn hits(answer: &Value) -> Vec<(String, String, String, String)> {
    answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or("-").to_owned();
            (text("chat"), text("id"), text("source"), text("place"))
        })
        .collect()
}

fn hit(chat: &str, id: &str, source: &str, place: &str) -> (String, String, String, String) {
    (chat.to_owned(), id.to_owned(), source.to_owned(), place.to_owned())
}

#[test]
fn a_search_gives_the_stores_and_the_services_hits_with_their_source_and_place() {
    let lab = Lab::start();
    let answer = lab.search(&["zebra"]);
    let channel = format!("{TEAM} > {OTHER}");
    let mut found = hits(&answer);
    let ats: Vec<i64> = answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["at"].as_i64().unwrap())
        .collect();
    assert!(
        ats.windows(2).all(|pair| pair[0] >= pair[1]),
        "the newest first: {answer}"
    );
    found.sort();
    let mut expected = vec![
        hit(&lab.chat, &lab.ids[0], "store", TOPIC),
        hit(&lab.chat, &lab.ids[1], "store", TOPIC),
        hit(&lab.chat, OLDER, "service", TOPIC),
        hit(TEAM_CHANNEL, CHANNEL_REPLY, "service", &channel),
        hit(STRANGER_CHAT, STRANGER, "service", "Dee Example"),
    ];
    expected.sort();
    assert_eq!(found, expected, "a message both found is the store's, once: {answer}");
    assert!(answer.get("service").is_none(), "{answer}");
    rows_carry_what_each_source_gave(&lab, &answer);
    the_table_names_each_hits_place_and_source(&lab, &channel);
}

/// The service's rows carry its snippet and its reply's post; a stored row its stored text and its sender's name.
fn rows_carry_what_each_source_gave(lab: &Lab, answer: &Value) {
    let rows = answer["messages"].as_array().unwrap();
    let reply = rows.iter().find(|row| row["id"] == CHANNEL_REPLY).unwrap();
    assert_eq!(reply["post"], CHANNEL_POST, "{reply}");
    assert_eq!(reply["text"], "A zebra in the channel", "the snippet: {reply}");
    assert_eq!(reply["sender"], LAB_B, "{reply}");
    let older = rows.iter().find(|row| row["id"] == OLDER).unwrap();
    assert_eq!(older["text"], "An old zebra…", "{older}");
    assert_eq!(older["at"], 1_600_000_000_000_i64, "{older}");
    let stored = rows.iter().find(|row| row["id"] == lab.ids[0].as_str()).unwrap();
    assert_eq!(stored["text"], "Made-up zebra one", "the stored text: {stored}");
    let read = ok(
        &["messages"],
        lab.ctl(&["--json", "messages", &lab.chat, "--limit", "5"]),
    );
    let same = read["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == lab.ids[0].as_str())
        .unwrap();
    assert!(stored["sender_name"].is_string(), "{stored}");
    assert_eq!(
        stored["sender_name"], same["sender_name"],
        "named as `messages` names it"
    );
}

fn the_table_names_each_hits_place_and_source(lab: &Lab, channel: &str) {
    let (exit, table, err) = lab.ctl(&["search", "zebra"]);
    assert_eq!(exit, 0, "{err}");
    assert!(table.starts_with("ID "), "{table}");
    let line = |id: &str| table.lines().find(|line| line.starts_with(id)).unwrap_or_default();
    for (id, shown) in [
        (
            CHANNEL_REPLY,
            vec![
                TEAM_CHANNEL,
                channel,
                "service",
                "(reply to 1760000300000) A zebra in the channel",
            ],
        ),
        (
            STRANGER,
            vec![STRANGER_CHAT, "Dee Example", "service", "A stranger's zebra"],
        ),
        (
            lab.ids[1].as_str(),
            vec![lab.chat.as_str(), TOPIC, "store", "Made-up zebra two"],
        ),
    ] {
        for part in shown {
            assert!(line(id).contains(part), "{part:?} not in the row of {id}:\n{table}");
        }
    }
    assert!(!table.contains("its results are missing"), "{table}");
}

#[test]
fn the_date_filters_and_the_limit_keep_the_hits_of_both_sources() {
    let lab = Lab::start();
    let ids = |answer: &Value| -> Vec<String> { hits(answer).into_iter().map(|(_, id, _, _)| id).collect() };
    let until = lab.search(&["zebra", "--until", NEW_YEAR_2021]);
    assert_eq!(ids(&until), [OLDER], "{until}");
    let since = lab.search(&["zebra", "--since", NEW_YEAR_2021]);
    assert!(!ids(&since).contains(&OLDER.to_owned()), "{since}");
    assert_eq!(ids(&since).len(), 4, "{since}");
    let one = lab.search(&["zebra", "--limit", "1"]);
    assert_eq!(one["messages"].as_array().unwrap().len(), 1, "{one}");
}

#[test]
fn a_failed_or_late_service_leaves_the_stores_hits_and_says_so() {
    let lab = Lab::start();
    lab.runtime.block_on(lab.mock.refuse_next("POST", QUERY_PATH, 500));
    let failed = lab.search(&["zebra"]);
    assert_eq!(failed["service"], "failed", "{failed}");
    let mut found = hits(&failed);
    found.sort();
    let mut stored = vec![
        hit(&lab.chat, &lab.ids[0], "store", TOPIC),
        hit(&lab.chat, &lab.ids[1], "store", TOPIC),
    ];
    stored.sort();
    assert_eq!(found, stored, "{failed}");

    lab.runtime.block_on(lab.mock.refuse_next("POST", QUERY_PATH, 500));
    let (exit, table, err) = lab.ctl(&["search", "zebra"]);
    assert_eq!(exit, 0, "never an error for that alone: {err}");
    assert!(
        table.ends_with("(the service's search failed: its results are missing)\n"),
        "{table}"
    );

    // held past the bound on the app's clock: the store's hits, and a timeout
    lab.runtime.block_on(
        lab.mock
            .refuse_next_after("POST", QUERY_PATH, 500, Duration::from_secs(3)),
    );
    let args = ["--json", "search", "zebra"];
    let late = ok(
        &args,
        pumped_advancing(&lab.cx, Duration::from_secs(1), lab.ctl_run(&args)),
    );
    assert_eq!(late["service"], "timeout", "{late}");
    assert_eq!(late["messages"].as_array().unwrap().len(), 2, "{late}");

    lab.runtime.block_on(lab.mock.refuse_next("POST", QUERY_PATH, 500));
    let people = lab.search(&["--kind", "people", "dee"]);
    assert_eq!(people["service"], "failed", "{people}");
    assert_eq!(people["tab"], "people", "{people}");
    assert!(people.get("people").is_none(), "{people}");
}

#[test]
fn the_people_tab_gives_the_services_people_without_a_window() {
    let lab = Lab::start();
    let people = lab.search(&["--kind", "people", "dee"]);
    assert_eq!(people["tab"], "people", "{people}");
    assert_eq!(people["messages"], json!([]), "{people}");
    assert_eq!(
        people["people"],
        json!([{ "mri": DEE, "name": "Dee Example", "email": "dee@lab.example.test", "job_title": "Writer",
                 "department": "Docs" }]),
        "{people}"
    );
    let (exit, table, err) = lab.ctl(&["search", "--kind", "people", "dee"]);
    assert_eq!(exit, 0, "{err}");
    assert!(table.starts_with("MRI "), "{table}");
    assert!(table.contains("Dee Example"), "{table}");
    let (exit, out, err) = lab.ctl(&["search", "--kind", "people", "dee", "--since", NEW_YEAR_2021]);
    assert_eq!(exit, 2, "{out}");
    assert!(err.contains("not people"), "{err}");

    // the app refuses the window too, for a client that does not check it
    let request = Request::Search {
        query: "dee".to_owned(),
        limit: None,
        since: Some(1_609_459_200_000),
        until: None,
        tab: SearchTab::People,
    };
    match ask(&lab.cx, &lab.socket, None, request) {
        Err(ClientError::Server(error)) => assert_eq!(error.code, ErrorCode::BadRequest, "{error:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_files_tab_gives_the_services_files_in_the_window() {
    let lab = Lab::start();
    let files = lab.search(&["--kind", "files", "zebra"]);
    let names: Vec<&str> = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Zebra plan.docx", "Old zebra.xlsx"], "{files}");
    assert_eq!(files["files"][0]["url"], "https://lab.example.test/Zebra%20plan.docx");
    assert_eq!(files["files"][0]["location"], "Lab site");
    assert_eq!(files["files"][0]["snippet"], "the zebra plan");
    let recent = lab.search(&["--kind", "files", "zebra", "--since", NEW_YEAR_2021]);
    assert_eq!(recent["files"].as_array().unwrap().len(), 1, "{recent}");
    let (exit, table, err) = lab.ctl(&["search", "--kind", "files", "zebra"]);
    assert_eq!(exit, 0, "{err}");
    assert!(table.starts_with("NAME "), "{table}");
    assert!(table.contains("https://lab.example.test/Old%20zebra.xlsx"), "{table}");
}

/// Long messages of b in the group chat: more than one line of the wire holds, each holding the query's word.
const LONG_COUNT: usize = 40;
const LONG_BYTES: usize = 300 * 1024;

#[test]
fn the_hits_stop_where_the_line_is_full() {
    let lab = Lab::start_with(|mock, chat| {
        for index in 0..LONG_COUNT {
            let text = format!("<p>long zebra {index} {}</p>", "x".repeat(LONG_BYTES));
            mock.add_message(chat, (LAB_B, "bot-b"), "RichText/Html", &text)
                .unwrap();
        }
    });
    let answer = lab.search(&["zebra", "--limit", "1000"]);
    let rows = answer["messages"].as_array().unwrap().len();
    assert!(rows > 0 && rows < LONG_COUNT, "{rows} rows");
    let line = serde_json::to_string(&json!({ "id": 1, "ok": answer })).unwrap();
    assert!(line.len() <= teams_ctl::codec::MAX_LINE, "{} bytes", line.len());
}
