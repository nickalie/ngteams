//! An e2e of the chat admin commands with `ngteamsctl`, against the running app. Each `ngteamsctl` run is a process
//! of its own: this test binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app
//! runs in this process, lab account a's engine on the mock (`teams-mock`, loopback only).
//!
//! - `rename`, `add-people`, `mark-unread`, `activity read|unread` and `new-chat --topic`: each changes what a later
//!   `chats`, `members` or `activity` shows.
//! - The errors: `not_a_group_chat`, `unknown_chat`, `unknown_person` and `unknown_activity`, each with exit 1; a
//!   usage error with exit 2.
//! - The read-only app refuses each write with `refused_read_only`.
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
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, TENANT};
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

/// The people search's answer: c for a query that c's name or mail holds.
fn directory_answer(request: &Asked) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
    let query = body["EntityRequests"][0]["query"]["queryString"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let results: Vec<Value> = if "cee example".contains(&query) || C_MAIL.contains(&query) {
        vec![json!({ "Type": "People", "Source": {
            "DisplayName": "Cee Example", "MRI": LAB_C, "UserPrincipalName": C_MAIL, "EmailAddresses": [C_MAIL],
        }})]
    } else {
        Vec::new()
    };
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
    _runtime: tokio::runtime::Runtime,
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
            _runtime: runtime,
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
