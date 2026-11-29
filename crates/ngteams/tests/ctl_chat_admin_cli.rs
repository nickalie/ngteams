//! An e2e of the chat admin commands with `ngteamsctl`, against the running app. Each `ngteamsctl` run is a process
//! of its own: this test binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app
//! runs in this process, lab account a's engine on the mock (`teams-mock`, loopback only).
//!
//! - `rename`, `add-people`, `mark-unread`, `activity read|unread` and `new-chat --topic`: each changes what a later
//!   `chats`, `messages`, `members` or `activity` shows. `rename`, `mark-unread` and `activity` run with and without
//!   `--wait`, in the text and the `--json` form; `add-people` and `new-chat --topic` run with `--wait`.
//! - `add-people --history`: each choice goes out as its `shareHistoryTime`; `read` ends each unread mark.
//! - The errors: `not_a_group_chat`, `unknown_chat`, `unknown_person`, `ambiguous_person`, `bad_request` and
//!   `unknown_activity`, each with exit 1 and nothing sent; a usage error with exit 2.
//! - The read-only app refuses each write with `refused_read_only` and sends nothing.
//!
//! Every name, address and id is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]
#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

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
use teams_mock::{AB_CHAT, CHANNEL, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request as Asked, ResponseTemplate};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_CHAT_ADMIN_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_CHAT_ADMIN_CLI_OUT";
const CHILD_ERR: &str = "CTL_CHAT_ADMIN_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const C_MAIL: &str = "cee@lab.example.test";
const MEETING_CHAT: &str = "19:meeting_madeupcli@thread.v2";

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

    fn json_error(&self) -> Value {
        assert_eq!(self.code, 1, "{self:?}");
        let line: Value = serde_json::from_str(&self.stdout).unwrap_or_else(|error| panic!("{error}: {self:?}"));
        line["error"].clone()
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

/// The people search's answer: b and c, each for a query that their name or mail holds.
fn directory_answer(request: &Asked) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
    let query = body["EntityRequests"][0]["query"]["queryString"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let results: Vec<Value> = [
        (LAB_B, "Bee Example", "bee@lab.example.test"),
        (LAB_C, "Cee Example", C_MAIL),
    ]
    .iter()
    .filter(|(_, name, mail)| name.to_lowercase().contains(&query) || mail.contains(&query))
    .map(|(mri, name, mail)| {
        json!({ "Type": "People", "Source": {
            "DisplayName": name, "MRI": mri, "UserPrincipalName": mail, "EmailAddresses": [mail],
        }})
    })
    .collect();
    let answer = json!({ "EntitySets": [{ "ResultSets": [{ "Results": results, "MoreResultsAvailable": false }] }] });
    ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/json")
}

/// The mock, and the app of lab account a on it serving its control socket.
struct Lab {
    socket: PathBuf,
    cx: TestAppContext,
    mock: ChatServiceMock,
    /// The group chat of a and b, "Lab plans".
    group: String,
    dir: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

impl Lab {
    fn start(read_only: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(async {
            let mock = ChatServiceMock::start().await.unwrap();
            mock.mount(
                Mock::given(method("POST"))
                    .and(path("/searchservice/api/v2/query"))
                    .respond_with(directory_answer)
                    .with_priority(1),
            )
            .await;
            mock
        });
        let group = mock.add_group("Lab plans", &[LAB_A, LAB_B]).unwrap();
        assert!(mock.add_meeting_chat(MEETING_CHAT, "Made-up sync", &[LAB_A, LAB_B]));
        let dir = tempfile::tempdir().unwrap();
        let handle = {
            let _entered = runtime.enter();
            a_engine(&mock, &dir, read_only)
        };
        let socket = dir.path().join("run/ngteams/ctl.sock");
        let cx = TestAppContext::single();
        let settings = app::settings(SettingsFile::new(dir.path().join("settings.toml")), None);
        let launch = Launch {
            first: started(handle),
            others: Vec::new(),
            settings: if read_only { settings.read_only() } else { settings },
            bus: Err(BusError::NotGiven),
            sign_in_again: Rc::new(|_| Rc::new(|_| {})),
            runner: Runner {
                setup: Setup::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data"))).unwrap(),
                floor: CallFloor::new(),
                devices: None,
            },
            read_only,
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
            group,
            dir,
            runtime,
        };
        lab.ngteamsctl(&["sync"]).ok();
        lab
    }

    /// `ngteamsctl <args>` against the app, while the test thread steps the app.
    fn ngteamsctl(&self, args: &[&str]) -> Run {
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
        let thread = std::thread::spawn(move || command.output().unwrap());
        pump_until_done(&self.cx, &thread);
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

    /// The chat `id`'s row of `chats --json`.
    fn chat(&self, id: &str) -> Value {
        let chats = self.ngteamsctl(&["--json", "chats"]).json();
        chats["chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|chat| chat["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} is listed: {chats}"))
    }

    /// Asks `done` again until it holds: a write without `--wait` goes out after its answer.
    fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..50 {
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("{what}: not in time");
    }

    /// The chat `id`'s unread count, as `chats --json` shows it.
    fn unread(&self, id: &str) -> u64 {
        self.chat(id)["unread"].as_u64().unwrap_or(0)
    }

    /// The members' MRIs of `chat`, sorted, as `members --json` shows them.
    fn members(&self, chat: &str) -> Vec<String> {
        let members = self.ngteamsctl(&["--json", "members", chat]).json();
        let mut mris: Vec<String> = members["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|member| member["mri"].as_str().map(str::to_owned))
            .collect();
        mris.sort();
        mris
    }

    /// The writes the mock received: every request but a read or a people search.
    fn writes(&self) -> Vec<String> {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() != "GET" && !request.url.path().contains("searchservice"))
            .map(|request| format!("{} {}", request.method, request.url.path()))
            .collect()
    }

    /// Each `shareHistoryTime` that an add of people to `chat` sent, by the MRI added, in the order sent.
    fn share_times(&self, chat: &str) -> Vec<(String, i64)> {
        let members = format!("/threads/{chat}/members");
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == "PUT" && request.url.path().ends_with(&members))
            .flat_map(|request| {
                let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
                body["members"].as_array().cloned().unwrap_or_default()
            })
            .map(|member| {
                (
                    member["id"].as_str().unwrap_or_default().to_owned(),
                    member["shareHistoryTime"].as_i64().unwrap_or(i64::MIN),
                )
            })
            .collect()
    }
}

fn sorted(mris: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = mris.iter().map(|&mri| mri.to_owned()).collect();
    all.sort();
    all
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// a's engine on the mock without a push channel or calling. In the read-only mode, its transports send reads only.
fn a_engine(mock: &ChatServiceMock, dir: &tempfile::TempDir, read_only: bool) -> EngineHandle {
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let origin = mock.origin();
    let http = || {
        let transport = HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin).unwrap();
        if read_only { transport.read_only() } else { transport }
    };
    engine::start(Parts {
        calls: None,
        store: Store::open(&dir.path().join("a.sqlite")).unwrap(),
        client: Arc::new(Client::new(http())),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
        push: None,
        options: EngineOptions {
            tick: Duration::from_millis(50),
            ..EngineOptions::default()
        },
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

/// A made-up mention of a by b in a–b, as the feed carries it.
fn mention(message: u64) -> Value {
    json!({
        "activityType": "mentionInChat", "activitySubtype": "person", "activityId": 400_000 + message,
        "sourceThreadId": AB_CHAT, "sourceMessageId": message, "sourceUserId": LAB_B,
        "sourceUserImDisplayName": "Lab B", "messagePreview": "Made-up mention", "sourceThreadType": "chat",
    })
}

/// The `read` state of the feed item `id`, as `activity --json` shows it.
fn item_read(lab: &Lab, id: &str) -> bool {
    let feed = lab.ngteamsctl(&["--json", "activity"]).json();
    feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .and_then(|item| item["read"].as_bool())
        .unwrap_or_else(|| panic!("{id} is in the feed: {feed}"))
}

#[test]
fn each_chat_admin_command_changes_what_a_later_read_shows() {
    let lab = Lab::start(false);
    let group = lab.group.clone();

    let renamed = lab.ngteamsctl(&["rename", &group, "Lab roadmap", "--wait"]);
    assert!(renamed.ok().contains("rename_chat"), "{renamed:?}");
    assert_eq!(lab.chat(&group)["title"], "Lab roadmap");

    lab.ngteamsctl(&["add-people", "Lab roadmap", "Cee Example", "--history", "7", "--wait"])
        .ok();
    let members = lab.ngteamsctl(&["--json", "members", &group]).json();
    let mris: Vec<&str> = members["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|member| member["mri"].as_str())
        .collect();
    assert!(mris.contains(&LAB_C), "{members}");

    lab.mock.post_as(LAB_B, AB_CHAT, "<p>from b</p>").unwrap();
    lab.ngteamsctl(&["sync"]).ok();
    lab.ngteamsctl(&["read", AB_CHAT, "--wait"]).ok();
    assert_eq!(lab.chat(AB_CHAT)["unread"], 0);
    let marked = lab.ngteamsctl(&["mark-unread", AB_CHAT, "--wait"]);
    assert!(marked.ok().contains("unread_mark"), "{marked:?}");
    assert!(lab.chat(AB_CHAT)["unread"].as_u64().unwrap_or(0) > 0, "unread again");
    let again = lab.ngteamsctl(&["--json", "mark-unread", AB_CHAT]).json();
    assert_eq!(again["kind"], "done", "unread already: {again}");

    let item = lab.mock.add_activity(LAB_A, &mention(21), false).unwrap();
    lab.ngteamsctl(&["sync"]).ok();
    assert!(!item_read(&lab, &item));
    lab.ngteamsctl(&["activity", "read", &item, "--wait"]).ok();
    assert!(item_read(&lab, &item), "marked read");
    lab.ngteamsctl(&["activity", "unread", &item, "--wait"]).ok();
    assert!(!item_read(&lab, &item), "marked unread");
    lab.ngteamsctl(&["activity", "read", "--all", "--wait"]).ok();
    assert!(item_read(&lab, &item), "all read");

    let made = lab
        .ngteamsctl(&["--json", "new-chat", LAB_B, LAB_C, "--topic", "Lab launch", "--wait"])
        .json();
    let chat = made["chat"]
        .as_str()
        .unwrap_or_else(|| panic!("the chat made: {made}"))
        .to_owned();
    lab.ngteamsctl(&["sync"]).ok();
    assert_eq!(lab.chat(&chat)["title"], "Lab launch");
}

#[test]
fn each_refusal_has_its_code_and_exit() {
    let lab = Lab::start(false);
    let code = |args: &[&str]| {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        lab.ngteamsctl(&all).json_error()["code"]
            .as_str()
            .unwrap_or("-")
            .to_owned()
    };
    assert_eq!(code(&["rename", AB_CHAT, "Name"]), "not_a_group_chat");
    assert_eq!(code(&["add-people", AB_CHAT, LAB_C]), "not_a_group_chat");
    assert_eq!(code(&["rename", "No such chat", "Name"]), "unknown_chat");
    assert_eq!(
        code(&["add-people", &lab.group, "nobody@lab.example.test"]),
        "unknown_person"
    );
    assert_eq!(code(&["add-people", &lab.group, LAB_B]), "bad_request");
    assert_eq!(code(&["activity", "read", "1"]), "unknown_activity");
    let usage = lab.ngteamsctl(&["activity", "read"]);
    assert_eq!(usage.code, 2, "{usage:?}");
    let table = lab.ngteamsctl(&["rename", AB_CHAT, "Name"]);
    assert_eq!(table.code, 1, "{table:?}");
    assert!(table.stderr.contains("not_a_group_chat"), "{table:?}");
}

#[test]
fn the_read_only_app_refuses_each_chat_admin_write() {
    let lab = Lab::start(true);
    let group = lab.group.clone();
    for args in [
        &["--json", "rename", &group, "Name"][..],
        &["--json", "add-people", &group, LAB_C],
        &["--json", "mark-unread", AB_CHAT],
        &["--json", "activity", "read", "1"],
        &["--json", "activity", "unread", "1"],
        &["--json", "activity", "read", "--all"],
        &["--json", "new-chat", LAB_B, LAB_C, "--topic", "Name"],
    ] {
        let error = lab.ngteamsctl(args).json_error();
        assert_eq!(error["code"], "refused_read_only", "{args:?}: {error}");
    }
}

#[test]
fn a_renamed_chat_is_listed_and_read_by_its_new_name_and_the_old_name_is_gone() {
    let lab = Lab::start(false);
    let group = lab.group.clone();

    let sent = lab.ngteamsctl(&["rename", "lab plans", "Lab roadmap"]);
    assert!(sent.ok().contains(&format!("rename_chat {group}")), "{sent:?}");
    lab.until("the new name is listed", |lab| {
        lab.chat(&group)["title"] == "Lab roadmap"
    });
    let chats = lab.ngteamsctl(&["chats"]);
    assert!(chats.ok().contains("Lab roadmap"), "{chats:?}");
    let messages = lab.ngteamsctl(&["messages", "Lab roadmap"]);
    assert!(messages.ok().contains("Lab roadmap"), "the name's line: {messages:?}");
    let old = lab.ngteamsctl(&["--json", "messages", "Lab plans"]).json_error();
    assert_eq!(old["code"], "unknown_chat", "{old}");

    let off = lab.ngteamsctl(&["--json", "rename", &group, "", "--wait"]).json();
    assert_eq!(
        (off["write"].as_str(), off["state"].as_str()),
        (Some("rename_chat"), Some("sent")),
        "{off}"
    );
    // b has no profile on the mock, so the name of b's people is "Unknown user"
    assert_eq!(
        lab.chat(&group)["title"],
        "Unknown user",
        "the chat is called by its people again"
    );
}

#[test]
fn add_people_sends_each_history_choice_and_members_shows_who_was_added() {
    let lab = Lab::start(false);
    let none = lab.mock.add_group("Lab none", &[LAB_A, LAB_B]).unwrap();
    let all = lab.mock.add_group("Lab all", &[LAB_A, LAB_B]).unwrap();
    let days = lab.mock.add_group("Lab days", &[LAB_A, LAB_B]).unwrap();
    let alone = lab.mock.add_group("Lab alone", &[LAB_A]).unwrap();
    lab.ngteamsctl(&["sync"]).ok();

    lab.ngteamsctl(&["add-people", &lab.group, C_MAIL, "--wait"]).ok();
    lab.ngteamsctl(&["add-people", &none, LAB_C, "--history", "none", "--wait"])
        .ok();
    lab.ngteamsctl(&["add-people", &all, "cee example", "--history", "all", "--wait"])
        .ok();
    let before = teams_now_ms();
    let row = lab
        .ngteamsctl(&["--json", "add-people", &days, LAB_C, "--history", "3", "--wait"])
        .json();
    assert_eq!(
        (row["write"].as_str(), row["state"].as_str()),
        (Some("add_members"), Some("sent")),
        "{row}"
    );
    lab.ngteamsctl(&["add-people", &alone, LAB_B, C_MAIL, "--history", "all", "--wait"])
        .ok();

    let c = LAB_C.to_owned();
    assert_eq!(
        lab.share_times(&lab.group),
        vec![(c.clone(), -1)],
        "the default is none"
    );
    assert_eq!(lab.share_times(&none), vec![(c.clone(), -1)]);
    assert_eq!(lab.share_times(&all), vec![(c.clone(), 0)]);
    let three_days = 3 * 86_400_000;
    let since = lab.share_times(&days);
    assert!(
        matches!(since.as_slice(), [(mri, at)] if *mri == c && (before - three_days - 60_000..=teams_now_ms() - three_days).contains(at)),
        "three days back from now: {since:?}"
    );
    assert_eq!(lab.share_times(&alone), vec![(LAB_B.to_owned(), 0), (c, 0)]);

    lab.ngteamsctl(&["sync"]).ok();
    for chat in [&lab.group, &none, &all, &days] {
        assert_eq!(lab.members(chat), sorted(&[LAB_A, LAB_B, LAB_C]), "{chat}");
    }
    assert_eq!(lab.members(&alone), sorted(&[LAB_A, LAB_B, LAB_C]));
}

fn teams_now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

#[test]
fn each_refusal_of_a_chat_or_a_person_has_its_code_sends_nothing_and_the_text_form_tells_it() {
    let lab = Lab::start(false);
    let group = lab.group.clone();
    lab.ngteamsctl(&["add-people", &group, LAB_C, "--wait"]).ok();
    let before = lab.writes();
    let error = |args: &[&str]| {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        lab.ngteamsctl(&all).json_error()
    };
    let ambiguous = error(&["add-people", &group, "example"]);
    assert_eq!(ambiguous["candidates"].as_array().map(Vec::len), Some(2), "{ambiguous}");
    for (args, code) in [
        (&["rename", MEETING_CHAT, "Name"][..], "not_a_group_chat"),
        (&["add-people", MEETING_CHAT, LAB_C], "not_a_group_chat"),
        (&["rename", CHANNEL, "Name"], "not_a_group_chat"),
        (&["rename", "No such chat", "Name"], "unknown_chat"),
        (&["add-people", CHANNEL, LAB_C], "not_a_group_chat"),
        (&["mark-unread", CHANNEL], "bad_request"),
        (&["add-people", &group, "example"], "ambiguous_person"),
        // a part of a name
        (&["add-people", &group, "Cee"], "ambiguous_person"),
        // the account itself, and a member already
        (&["add-people", &group, LAB_A], "bad_request"),
        (&["add-people", &group, C_MAIL], "bad_request"),
        (&["add-people", &group, "No Such Person"], "unknown_person"),
        (&["mark-unread", AB_CHAT, "--from", "1"], "bad_request"),
        // a 1:1 chat takes no name
        (&["new-chat", LAB_B, "--topic", "Name"], "bad_request"),
        (&["activity", "unread", "1"], "unknown_activity"),
    ] {
        assert_eq!(error(args)["code"], code, "{args:?}");
    }

    let text = lab.ngteamsctl(&["add-people", &group, "example", "--wait"]);
    assert_eq!(text.code, 1, "{text:?}");
    assert!(
        text.stderr.contains("ambiguous_person") && text.stdout.is_empty(),
        "{text:?}"
    );
    assert_eq!(lab.writes(), before, "nothing went out");
}

#[test]
fn mark_unread_from_a_message_and_from_the_newest_shows_in_chats_and_read_ends_each_mark() {
    let lab = Lab::start(false);
    let group = lab.group.clone();
    let first = lab.mock.post_as(LAB_B, &group, "<p>first from b</p>").unwrap();
    lab.mock.post_as(LAB_B, &group, "<p>second from b</p>").unwrap();
    lab.ngteamsctl(&["sync"]).ok();
    lab.ngteamsctl(&["read", &group, "--wait"]).ok();
    assert_eq!(lab.unread(&group), 0);

    let from = lab.ngteamsctl(&["mark-unread", &group, "--from", &first, "--wait"]);
    assert!(from.ok().contains(&format!("unread_mark {group} sent")), "{from:?}");
    assert_eq!(lab.unread(&group), 2, "unread from b's first message on");
    let listed = lab.ngteamsctl(&["--json", "chats", "--unread"]).json();
    assert!(
        listed["chats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|chat| chat["id"] == group.as_str()),
        "{listed}"
    );

    lab.ngteamsctl(&["read", &group, "--wait"]).ok();
    assert_eq!(lab.unread(&group), 0, "read ends the mark");

    let newest = lab.ngteamsctl(&["mark-unread", "Lab plans"]);
    assert!(newest.ok().contains("unread_mark"), "{newest:?}");
    lab.until("unread from the newest message", |lab| lab.unread(&group) > 0);

    lab.ngteamsctl(&["read", "Lab plans", "--wait"]).ok();
    assert_eq!(lab.unread(&group), 0, "read ends the mark again");
    let listed = lab.ngteamsctl(&["--json", "chats", "--unread"]).json();
    assert!(
        !listed["chats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|chat| chat["id"] == group.as_str()),
        "{listed}"
    );
}

#[test]
fn activity_read_unread_and_read_all_in_the_text_form_show_in_a_later_activity() {
    let lab = Lab::start(false);
    let first = lab.mock.add_activity(LAB_A, &mention(31), false).unwrap();
    let second = lab.mock.add_activity(LAB_A, &mention(32), false).unwrap();
    lab.ngteamsctl(&["sync"]).ok();

    let read = lab.ngteamsctl(&["activity", "read", &first, "--wait"]);
    assert!(read.ok().contains("activity_read"), "{read:?}");
    assert!(item_read(&lab, &first), "marked read");
    assert!(!item_read(&lab, &second), "the other item stays unread");
    let unread_only = lab.ngteamsctl(&["--json", "activity", "--filter", "unread"]).json();
    let ids: Vec<&str> = unread_only["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(
        ids.contains(&second.as_str()) && !ids.contains(&first.as_str()),
        "{unread_only}"
    );

    // the first item marked unread again in the json form, then the second one read
    let again = lab
        .ngteamsctl(&["--json", "activity", "unread", &first, "--wait"])
        .json();
    assert_eq!(
        (again["write"].as_str(), again["state"].as_str()),
        (Some("activity_read"), Some("sent")),
        "{again}"
    );
    assert!(!item_read(&lab, &first), "marked unread again");
    lab.ngteamsctl(&["activity", "read", &second, "--wait"]).ok();
    assert!(
        item_read(&lab, &second) && !item_read(&lab, &first),
        "only the second item is read"
    );

    // without --wait: the row's answer first, the feed read a moment later
    let all = lab.ngteamsctl(&["activity", "read", "--all"]);
    assert!(all.ok().contains("feed_read"), "{all:?}");
    lab.until("all read", |lab| item_read(lab, &first) && item_read(lab, &second));
}

#[test]
fn a_usage_error_of_a_chat_admin_command_exits_2_and_sends_nothing() {
    let lab = Lab::start(false);
    let group = lab.group.clone();
    let before = lab.writes();
    for args in [
        &["rename", &group][..],
        &["rename"],
        &["add-people", &group],
        &["add-people", &group, LAB_C, "--history", "0"],
        &["add-people", &group, LAB_C, "--history", "some"],
        &["add-people", &group, LAB_C, "--history"],
        &["mark-unread"],
        &["mark-unread", &group, "--from"],
        &["activity", "read", "1", "--all"],
        &["activity", "unread"],
        &["activity", "unread", "--all"],
        &["new-chat", LAB_B, LAB_C, "--topic"],
    ] {
        let run = lab.ngteamsctl(args);
        assert_eq!(run.code, 2, "{args:?}: {run:?}");
        assert!(run.stdout.is_empty() && !run.stderr.is_empty(), "{args:?}: {run:?}");
    }
    assert_eq!(lab.writes(), before, "nothing went out");
}

#[test]
fn the_read_only_app_refuses_each_chat_admin_write_in_the_text_form_and_with_wait_and_sends_nothing() {
    let lab = Lab::start(true);
    let group = lab.group.clone();
    for args in [
        &["rename", &group, "Name", "--wait"][..],
        &["add-people", &group, LAB_C, "--history", "all", "--wait"],
        &["mark-unread", AB_CHAT, "--from", "1", "--wait"],
        &["activity", "read", "--all", "--wait"],
        &["activity", "unread", "1", "--wait"],
        &["new-chat", LAB_B, LAB_C, "--topic", "Name", "--wait"],
    ] {
        let run = lab.ngteamsctl(args);
        assert_eq!(run.code, 1, "{args:?}: {run:?}");
        assert!(run.stderr.contains("refused_read_only"), "{args:?}: {run:?}");
    }
    assert_eq!(lab.writes(), Vec::<String>::new());
}
