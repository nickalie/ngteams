//! QA of task 1033: a person reads the marks of `messages` rows with `ngteamsctl`, against the running app. Each
//! `ngteamsctl` run is a process of its own: this test binary started again, which runs `teams_ctl::cli` as the
//! `ngteamsctl` binary does (its arguments, its environment, its stdout, its stderr and its exit code). The app runs in
//! this process, lab account a's engine on the mock chat service (`teams-mock`, loopback only).
//!
//! The rows ([`ctl_marks_seed`]): an alert bot's card with reactions of several kinds and the account's own, an
//! outgoing webhook's reply, each kind of system line, a message that a tenant policy blocked and a link's preview; as
//! `--json` and as the table. `chats` shows each chat's preview in the table too. `thread` gives a channel thread's
//! rows the same marks, `search` rows of a chat keep the text and the marks of `messages`, and the `calendar` table shows each
//! event's organizer and location. Every id, name and text is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]
#![cfg(target_os = "linux")]

mod ctl_marks_seed;
#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;

use clap::Parser as _;
use ctl_marks_seed::{FILE_TYPE_BLOCKED, HOOK_NAME, LINK, LINK_TITLE, Posted, WORKFLOW, post};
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
use teams_ctl::protocol::local_today;
use teams_mock::{
    AB_CHAT, ABC_CHAT, CHANNEL, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, MIDDLE_TIER_BASE, TENANT,
};
use teams_proto::chat::card::{CARD_TYPE, CONNECTOR};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_MARKS_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_MARKS_CLI_OUT";
const CHILD_ERR: &str = "CTL_MARKS_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";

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

/// The runtime, the directory and the mock outlive the app: the bindings drop in reverse order.
fn started_lab() -> (tokio::runtime::Runtime, tempfile::TempDir, ChatServiceMock, Lab, Posted) {
    let runtime = runtime();
    let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
    let posted = post(&mock);
    let dir = tempfile::tempdir().unwrap();
    let lab = Lab::start(&mock, dir.path());
    (runtime, dir, mock, lab, posted)
}

#[test]
fn a_person_reads_the_marks_of_a_chat_as_json() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let answer = lab.ctl(&["--json", "messages", AB_CHAT]).json();

    let alert = row(&answer, &posted.alert);
    assert_eq!((&alert["bot"], alert.get("app")), (&json!(true), None), "{alert}");
    assert_eq!(
        alert["reactions"],
        json!([{"reaction": "like", "count": 2, "mine": true}, {"reaction": "heart", "count": 1, "mine": false}])
    );
    for (id, text) in &posted.lines()[..3] {
        let line = row(&answer, id);
        assert_eq!((&line["text"], &line["system"]), (&json!(text), &json!(true)), "{line}");
        assert!(line.get("bot").is_none() && line.get("reactions").is_none(), "{line}");
    }
    let blocked = row(&answer, &posted.blocked);
    assert_eq!(blocked["policy"], FILE_TYPE_BLOCKED, "{blocked}");
    let deleted = row(&answer, &posted.deleted);
    assert_eq!(
        (&deleted["deleted"], &deleted["edited"]),
        (&json!(true), &json!(false)),
        "{deleted}"
    );
    let linked = row(&answer, &posted.linked);
    assert_eq!(linked["links"][0]["url"], LINK, "{linked}");
    assert_eq!(linked["links"][0]["title"], LINK_TITLE, "{linked}");
    // a person's text message carries none of the new fields
    for plain in [blocked, linked] {
        for field in ["bot", "app", "system", "reactions"] {
            assert!(plain.get(field).is_none(), "{field}: {plain}");
        }
    }
    check_transcripts_json(&answer, &posted);

    let group = lab.ctl(&["--json", "messages", ABC_CHAT]).json();
    for (id, text) in &posted.lines()[3..] {
        let line = row(&group, id);
        assert_eq!((&line["text"], &line["system"]), (&json!(text), &json!(true)), "{line}");
    }

    check_channel_json(&lab, &posted);
}

/// A transcript is a row only where the chat view draws its card: not when its call's recording holds it.
fn check_transcripts_json(answer: &Value, posted: &Posted) {
    let ids: Vec<&Value> = answer["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["id"])
        .collect();
    assert!(!ids.contains(&&json!(posted.held_transcript)), "{answer}");
    for shown in [&posted.recording, &posted.lone_transcript] {
        row(answer, shown);
    }
}

/// The channel's rows as JSON: the hook's app, and no row for the channel's own event.
fn check_channel_json(lab: &Lab, posted: &Posted) {
    // the hook is found once the team is known: the Teams list's read, as in the app
    lab.ctl(&["teams"]).table();
    let channel = lab.ctl(&["--json", "messages", CHANNEL]).json();
    let ids = channel["messages"].as_array().unwrap().iter().map(|row| &row["id"]);
    assert!(
        ids.into_iter()
            .all(|id| id != posted.channel_event.as_str() && id != posted.channel_transcript.as_str()),
        "{channel}"
    );
    let hook = row(&channel, &posted.hook);
    assert_eq!(
        (&hook["bot"], &hook["app"], &hook["sender_name"]),
        (&json!(true), &json!(true), &json!(HOOK_NAME)),
        "{hook}"
    );
}

#[test]
fn a_person_reads_the_marks_of_a_chat_as_a_table_and_the_previews_of_chats() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let run = lab.ctl(&["messages", AB_CHAT]);
    let table = run.table();
    let alert = line(table, &posted.alert);
    assert!(alert.contains(" Workflows (bot) "), "{alert}");
    assert!(alert.ends_with(" {likex2* heartx1}"), "{alert}");
    for (id, text) in &posted.lines()[..3] {
        assert!(line(table, id).ends_with(&format!("(system) {text}")), "{table}");
    }
    let blocked = line(table, &posted.blocked);
    assert!(blocked.contains(&format!("(policy: {FILE_TYPE_BLOCKED})")), "{blocked}");
    let linked = line(table, &posted.linked);
    assert!(linked.ends_with(&format!(" <{LINK_TITLE} {LINK}>")), "{linked}");

    let run = lab.ctl(&["messages", ABC_CHAT]);
    let group = run.table();
    for (id, text) in &posted.lines()[3..] {
        assert!(line(group, id).ends_with(&format!("(system) {text}")), "{group}");
    }

    // the hook is found once the team is known: the Teams list's read, as in the app
    lab.ctl(&["teams"]).table();
    let run = lab.ctl(&["messages", CHANNEL]);
    let hook = line(run.table(), &posted.hook);
    assert!(hook.contains(&format!(" {HOOK_NAME} (app) ")), "{hook}");

    let run = lab.ctl(&["chats"]);
    let chats = run.table();
    assert!(chats.lines().next().unwrap().ends_with(" PREVIEW"), "{chats}");
    let json = lab.ctl(&["--json", "chats"]).json();
    for chat in json["chats"].as_array().unwrap() {
        let Some(preview) = chat["preview"].as_str() else {
            continue;
        };
        let id = chat["id"].as_str().unwrap();
        let shown = line(chats, id);
        assert!(shown.ends_with(&preview.replace('\n', " ↵ ")), "{shown}");
    }
}

/// The ids of the replies that [`reply_in_the_hook_s_thread`] adds.
struct Replies {
    alert: String,
    linked: String,
}

/// A bot's card with reactions and a person's link, as replies in the thread of the hook's post.
fn reply_in_the_hook_s_thread(mock: &ChatServiceMock, posted: &Posted) -> Replies {
    let chain = format!("{CHANNEL};messageid={}", posted.hook);
    let alert = mock
        .add_message_with(&chain, WORKFLOW, CARD_TYPE, &thread_alert(), |message| {
            message["properties"]["emotions"] = json!([{"key": "like", "users": [
                {"mri": LAB_A, "time": 1_700_000_001_000_u64, "value": "1700000001000"}]}]);
        })
        .unwrap();
    let linked = mock
        .add_message_with(
            &chain,
            (LAB_B, "Lab B"),
            "RichText/Html",
            &format!("<p>see {LINK}</p>"),
            |message| {
                message["properties"]["links"] = json!(
                json!([{"@type": "http://schema.skype.com/HyperLink", "url": LINK, "preview": {"title": LINK_TITLE}}])
                    .to_string()
            );
            },
        )
        .unwrap();
    Replies { alert, linked }
}

fn thread_alert() -> String {
    use base64::Engine as _;
    let activity = json!({"type": "message/card", "attachments": [{"contentType": CONNECTOR,
        "content": {"@type": "MessageCard", "title": "Synthetic queue full"}}]});
    let b64 = base64::engine::general_purpose::STANDARD.encode(activity.to_string());
    format!("<URIObject type=\"SWIFT.1\">Card <Swift b64=\"{b64}\"></Swift></URIObject>")
}

#[test]
fn a_person_reads_the_marks_of_a_channel_thread() {
    let (_runtime, _dir, mock, lab, posted) = started_lab();
    let replies = reply_in_the_hook_s_thread(&mock, &posted);
    // the hook is found once the team is known: the Teams list's read, as in the app
    lab.ctl(&["teams"]).table();

    let answer = lab.ctl(&["--json", "thread", CHANNEL, &posted.hook]).json();
    let hook = row(&answer, &posted.hook);
    assert_eq!(
        (&hook["bot"], &hook["app"], &hook["sender_name"]),
        (&json!(true), &json!(true), &json!(HOOK_NAME)),
        "{hook}"
    );
    let alert = row(&answer, &replies.alert);
    assert_eq!((&alert["bot"], alert.get("app")), (&json!(true), None), "{alert}");
    assert_eq!(alert["sender_name"], WORKFLOW.1, "{alert}");
    assert_eq!(
        alert["reactions"],
        json!([{"reaction": "like", "count": 1, "mine": true}]),
        "{alert}"
    );
    let linked = row(&answer, &replies.linked);
    assert_eq!(
        (&linked["links"][0]["url"], &linked["links"][0]["title"]),
        (&json!(LINK), &json!(LINK_TITLE)),
        "{linked}"
    );
    for field in ["bot", "app", "system", "reactions", "policy"] {
        assert!(linked.get(field).is_none(), "a person is not marked: {field}: {linked}");
    }

    let run = lab.ctl(&["thread", CHANNEL, &posted.hook]);
    let table = run.table();
    assert!(
        line(table, &posted.hook).contains(&format!(" {HOOK_NAME} (app) ")),
        "{table}"
    );
    let alert = line(table, &replies.alert);
    assert!(
        alert.contains(" Workflows (bot) ") && alert.ends_with(" {likex1*}"),
        "{alert}"
    );
    let linked = line(table, &replies.linked);
    assert!(linked.ends_with(&format!(" <{LINK_TITLE} {LINK}>")), "{linked}");
    assert!(!linked.contains("(bot)") && !linked.contains("(app)"), "{linked}");
}

#[test]
fn a_person_s_row_in_a_chat_has_no_mark() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let run = lab.ctl(&["messages", AB_CHAT]);
    let linked = line(run.table(), &posted.linked);
    for mark in ["(bot)", "(app)", "(system)", "(policy", "{"] {
        assert!(!linked.contains(mark), "{mark}: {linked}");
    }
}

/// The `search` row of message `id`, which must be among the hits of `query`.
fn hit(lab: &Lab, query: &str, id: &str) -> Value {
    let found = lab.ctl(&["--json", "search", query]).json();
    row(&found, id).clone()
}

#[test]
fn a_person_finds_marked_messages_and_their_rows_keep_their_text() {
    let (_runtime, _dir, _mock, lab, posted) = started_lab();
    let chat = lab.ctl(&["--json", "messages", AB_CHAT]).json();

    for (query, id) in [
        ("Disk full", &posted.alert),
        ("blocked words", &posted.blocked),
        ("synthetic-page", &posted.linked),
    ] {
        let found = hit(&lab, query, id);
        let shown = row(&chat, id);
        for field in ["text", "bot", "app", "reactions", "policy", "links"] {
            assert_eq!(
                found.get(field),
                shown.get(field),
                "{query}: {field}: {found} / {shown}"
            );
        }
    }
    let run = lab.ctl(&["search", "Disk full"]);
    let alert = line(run.table(), &posted.alert);
    assert!(
        alert.contains(" Workflows (bot) ") && alert.ends_with(" {likex2* heartx1}"),
        "{alert}"
    );
}

#[test]
fn a_person_reads_the_organizer_and_the_location_of_the_week_s_events() {
    let (_runtime, _dir, _mock, lab, _posted) = started_lab();
    let today = local_today();
    let last = (0..6).fold(today, |day, _| day.succ_opt().unwrap());
    let (from, to) = (
        today.format("%Y-%m-%d").to_string(),
        last.format("%Y-%m-%d").to_string(),
    );

    let run = lab.ctl(&["calendar", "--from", &from, "--to", &to]);
    let table = run.table();
    let header = table.lines().next().unwrap();
    assert!(
        header.contains(" ORGANIZER ") && header.ends_with(" LOCATION"),
        "{table}"
    );
    let all_hands = table
        .lines()
        .find(|line| line.contains(" Product all hands "))
        .unwrap_or_else(|| panic!("no all hands:\n{table}"));
    assert!(
        all_hands.contains(" Riley Placeholder ") && all_hands.ends_with(" Microsoft Teams Meeting"),
        "{all_hands}"
    );
    let release = table
        .lines()
        .find(|line| line.contains(" Release day"))
        .unwrap_or_else(|| panic!("no release day:\n{table}"));
    assert!(
        release.trim_end().ends_with(" Release day"),
        "an empty location is blank: {release}"
    );
}
