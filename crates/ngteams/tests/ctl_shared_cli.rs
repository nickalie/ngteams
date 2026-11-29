//! QA of task 1045: a person lists what a chat's Shared tab lists with `ngteamsctl shared` (also `files`), against
//! the running app, and downloads a listed file by its row. Each `ngteamsctl` run is a process of its own: this test
//! binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app runs in this process,
//! lab account a's engine on wiremock as Graph and SharePoint.
//!
//! - **A chat** with files and links in several messages, a deleted message's file, and a text message.
//! - **A channel** with a post's file and a reply's link, named by its id.
//! - **A chat with none**, and a name that no chat has.
//!
//! Every id, link, name and byte is made up. Nothing leaves loopback.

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
use serde_json::json;
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineOptions, Parts};
use teams_core::{CallFloor, Outbox};
use teams_ctl::cli::{self, Cli};
use teams_ctl::path::Env;
use teams_ctl::protocol::{Cut, ErrorCode, Outcome, Response, ResponseLine, Shared, SharedKind};
use teams_mock::{CHAT_BASE, LAB_A, LAB_B, TENANT};
use teams_proto::{Author, Client, Credentials, FileDownload, HttpTransport, Mri};
use teams_store::{Conversation, ConversationKind, Member, Message, Store};
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_SHARED_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_SHARED_CLI_OUT";
const CHILD_ERR: &str = "CTL_SHARED_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const CHAT: &str = "19:00000000000000000000000000cli00shared@thread.v2";
const TOPIC: &str = "Shared things";
const QUIET: &str = "19:00000000000000000000000000cli000quiet@thread.v2";
const QUIET_TOPIC: &str = "Nothing here";
const CHANNEL: &str = "19:00000000000000000000000000cli0channel@thread.tacv2";
const AMS_BASE: &str = "https://us-prod.asyncgw.teams.microsoft.com";
const SHARE: &str = "https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUpCliShared01";
const OTHER: &str = "https://contoso-my.sharepoint.com/:w:/g/personal/made_up_user_contoso_test/MadeUpCliShared02";
const DOWNLOAD: &str = "/personal/made_up_user_contoso_test/_layouts/15/cli-shared.aspx";
const FILE_BYTES: &[u8] = b"made-up cli shared bytes";
/// The newest message: a link.
const LINKED: &str = "1700000004000";
/// A message with two files.
const TWO: &str = "1700000003000";
/// A deleted message that carried a file.
const DELETED: &str = "1700000002000";
/// A message with a file and a link.
const BOTH: &str = "1700000001000";
/// A message with text only.
const BARE: &str = "1700000000000";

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

/// `ngteamsctl <args>` run in `cwd` against `socket`, while the test thread steps the app.
fn ngteamsctl(cx: &TestAppContext, socket: &Path, cwd: &Path, args: &[&str]) -> Run {
    std::fs::create_dir_all(cwd).unwrap();
    let logs = tempfile::tempdir().unwrap();
    let (out, err) = (logs.path().join("out"), logs.path().join("err"));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD_TEST, "--ignored", "--test-threads=1", "--quiet"])
        .current_dir(cwd)
        .env_clear()
        // a coverage run counts the child's runs too, and its profile stays out of the download folder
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
    // the harness of a child that panicked failed its one test; its output holds the panic's message
    assert!(
        output.status.code() != Some(101),
        "ngteamsctl {args:?} panicked: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: std::fs::read_to_string(out).unwrap_or_default(),
        stderr: std::fs::read_to_string(err).unwrap_or_default(),
    }
}

/// Placeholder tokens for every audience.
struct Tokens;

impl Credentials for Tokens {
    fn bearer(&self, audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(format!("placeholder-token-for-{audience}"))))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

fn entry(name: &str, link: &str) -> serde_json::Value {
    json!({"@type": "http://schema.skype.com/File", "fileName": name, "fileType": name.rsplit('.').next(),
        "objectUrl": link, "fileInfo": {"shareUrl": link, "fileUrl": link}})
}

fn message(chat: &str, id: &str, html: &str, files: &serde_json::Value) -> Message {
    let at: i64 = id.parse().unwrap();
    Message {
        conversation_id: chat.to_owned(),
        id: id.to_owned(),
        version: at,
        client_message_id: None,
        sender: Some(LAB_B.to_owned()),
        sender_name: Some("bot-b".to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: html.to_owned(),
        properties: Some(json!({ "files": files.to_string() }).to_string()),
        arrival_time: at,
        compose_time: Some(at),
        edit_time: None,
        delete_time: None,
    }
}

fn conversation(store: &mut Store, id: &str, kind: ConversationKind, topic: &str) {
    store
        .upsert_conversation(&Conversation {
            id: id.to_owned(),
            kind,
            topic: Some(topic.to_owned()),
            version: 1,
            last_activity: None,
        })
        .unwrap();
    store
        .replace_members(id, 1, &[Member::new(LAB_A, None), Member::new(LAB_B, None)])
        .unwrap();
}

fn seed(store: &mut Store) {
    conversation(store, CHAT, ConversationKind::Group, TOPIC);
    conversation(store, QUIET, ConversationKind::Group, QUIET_TOPIC);
    conversation(store, CHANNEL, ConversationKind::Channel, "Plans");
    let wiki = r#"<p>read <a href="https://example.com/made-up-wiki">the wiki</a></p>"#;
    let two = json!([entry("report.pdf", SHARE), entry("notes.docx", OTHER)]);
    let mut deleted = message(CHAT, DELETED, "", &json!([entry("gone.pdf", SHARE)]));
    deleted.delete_time = Some(1_700_000_009_000);
    let both = r#"<p>plan and <a href="https://example.com/made-up-plan">https://example.com/made-up-plan</a></p>"#;
    let reply = r#"<p>a reply <a href="https://example.com/made-up-reply">the reply's link</a></p>"#;
    for message in [
        message(CHAT, LINKED, wiki, &json!([])),
        message(CHAT, TWO, "<p>two files</p>", &two),
        deleted,
        message(CHAT, BOTH, both, &json!([entry("plan.pdf", SHARE)])),
        message(CHAT, BARE, "<p>no files here</p>", &json!([])),
        message(QUIET, BARE, "<p>only words</p>", &json!([])),
        message(
            CHANNEL,
            "1700000005000",
            "<p>the post</p>",
            &json!([entry("channel.pdf", SHARE)]),
        ),
        message(CHANNEL, "1700000006000", reply, &json!([])),
    ] {
        store.upsert_message(&message, None).unwrap();
    }
}

async fn serve(server: &MockServer) {
    let item = json!({
        "id": "made-up-cli-file", "size": FILE_BYTES.len(),
        "@microsoft.graph.downloadUrl": format!("https://contoso-my.sharepoint.com{DOWNLOAD}?UniqueId=made-up&tempauth=made-up"),
    });
    Mock::given(method("GET"))
        .and(path(format!(
            "/v1.0/shares/{}/driveItem",
            FileDownload::of(OTHER).unwrap().share()
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(item))
        .mount(server)
        .await;
    let range = format!("bytes 0-{}/{}", FILE_BYTES.len() - 1, FILE_BYTES.len());
    Mock::given(method("GET"))
        .and(path(DOWNLOAD))
        .respond_with(
            ResponseTemplate::new(206)
                .insert_header("Content-Range", range)
                .set_body_bytes(FILE_BYTES),
        )
        .mount(server)
        .await;
}

/// a's app with its engine on wiremock, serving its control socket.
struct Lab {
    socket: PathBuf,
    cx: TestAppContext,
    dir: tempfile::TempDir,
    _server: MockServer,
    _runtime: tokio::runtime::Runtime,
}

impl Lab {
    fn start(read_only: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let server = runtime.block_on(MockServer::start());
        runtime.block_on(serve(&server));
        let dir = tempfile::tempdir().unwrap();
        let http = || {
            let http = HttpTransport::with_mock_origin(Arc::new(Tokens), CHAT_BASE, &server.uri()).unwrap();
            if read_only { http.read_only() } else { http }
        };
        let mut store = Store::open(&dir.path().join("a.sqlite")).unwrap();
        seed(&mut store);
        let handle = engine::start(Parts {
            calls: None,
            store,
            client: Arc::new(Client::new(http().with_ams(AMS_BASE).unwrap())),
            outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
            push: None,
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })
        .unwrap();
        let mut account = PersonalAccount::new(UPN, LAB_A.strip_prefix("8:orgid:").unwrap(), TENANT).unwrap();
        account.name = Some("bot-a".to_owned());
        let session = Session::new(
            UPN,
            MemorySecretStore::new(),
            TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/")).unwrap(),
            AuthzClient::with_endpoint("http://127.0.0.1:9/authz").unwrap(),
            Region::default(),
        );
        let first = Started {
            account,
            engine: AccountEngine {
                handle,
                session: Arc::new(session),
            },
            calls: None,
        };
        let setup = Setup::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data"))).unwrap();
        let socket = dir.path().join("run/ngteams/ctl.sock");
        let cx = launch(first, setup, dir.path(), &socket, read_only);
        Self {
            socket,
            cx,
            dir,
            _server: server,
            _runtime: runtime,
        }
    }

    /// `ngteamsctl <args>` run in the folder `cwd` of the test's folder.
    fn ctl(&self, cwd: &str, args: &[&str]) -> Run {
        ngteamsctl(&self.cx, &self.socket, &self.folder(cwd), args)
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.dir.path().join("home").join(name)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// The app launched with `first`, serving its control socket at `socket`.
fn launch(
    first: Started<MemorySecretStore>,
    setup: Setup,
    dir: &Path,
    socket: &Path,
    read_only: bool,
) -> TestAppContext {
    let cx = TestAppContext::single();
    let settings = app::settings(SettingsFile::new(dir.join("settings.toml")), None);
    let launch = Launch {
        first,
        others: Vec::new(),
        settings: if read_only { settings.read_only() } else { settings },
        bus: Err(BusError::NotGiven),
        sign_in_again: Rc::new(|_| Rc::new(|_| {})),
        runner: Runner {
            setup,
            floor: CallFloor::new(),
            devices: None,
        },
        read_only,
        trace: Arc::new(ViewTrace::off()),
        ctl: Some(socket.to_owned()),
    };
    assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
    cx.run_until_parked();
    cx
}

/// The names of the files in `folder`, sorted.
fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The `shared` answer that `run` printed as JSON.
fn answer_of(run: &Run) -> Shared {
    assert_eq!(run.code, 0, "{run:?}");
    let line: ResponseLine = serde_json::from_str(run.stdout.trim()).unwrap();
    let Outcome::Ok(Response::Shared(shared)) = line.outcome else {
        panic!("{run:?}");
    };
    *shared
}

#[test]
fn a_person_lists_a_chat_s_files_and_links_newest_first_as_text_and_as_json() {
    let lab = Lab::start(false);
    let run = lab.ctl("list", &["shared", TOPIC]);
    assert_eq!(run.code, 0, "{run:?}");
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines[0], format!("title: {TOPIC}"), "{run:?}");
    assert_eq!(lines[1], format!("chat:  {CHAT}"), "{run:?}");
    let rows: Vec<Vec<&str>> = lines[4..]
        .iter()
        .map(|line| line.split_whitespace().skip(2).collect())
        .collect();
    let plan = "https://example.com/made-up-plan";
    let wiki = "https://example.com/made-up-wiki";
    assert_eq!(
        rows,
        [
            vec!["bot-b", "link", "the", "wiki", LINKED, "-", wiki],
            vec!["bot-b", "pdf", "report.pdf", TWO, "1", SHARE],
            vec!["bot-b", "word", "notes.docx", TWO, "2", OTHER],
            vec!["bot-b", "pdf", "plan.pdf", BOTH, "1", SHARE],
            vec!["bot-b", "link", plan, BOTH, "-", plan],
        ],
        "{run:?}"
    );

    let shared = answer_of(&lab.ctl("list", &["--json", "files", TOPIC, "--kind", "files", "--limit", "2"]));
    assert_eq!(shared.chat, CHAT);
    assert_eq!(shared.title.as_deref(), Some(TOPIC));
    let got: Vec<_> = shared
        .items
        .iter()
        .map(|row| (row.kind, row.name.as_str(), row.message.as_str(), row.index))
        .collect();
    assert_eq!(
        got,
        [
            (SharedKind::File, "report.pdf", TWO, Some(1)),
            (SharedKind::File, "notes.docx", TWO, Some(2)),
        ]
    );
    assert_eq!(shared.items[0].sender.as_deref(), Some(LAB_B));
    assert_eq!(shared.items[0].file_type.as_deref(), Some("pdf"));
    assert_eq!(shared.items[0].time, 1_700_000_003_000);
    // the next file is older than the page's one time
    assert_eq!((shared.cut, shared.until), (Some(Cut::Limit), Some(1_700_000_003_000)));

    let wiki_only = answer_of(&lab.ctl(
        "list",
        &["--json", "shared", CHAT, "--kind", "links", "--search", "WIKI"],
    ));
    let names: Vec<&str> = wiki_only.items.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["the wiki"]);
    assert_eq!(wiki_only.cut, None);

    let window = &[
        "--json",
        "shared",
        TOPIC,
        "--since",
        "2023-11-14T22:13:21Z",
        "--until",
        "2023-11-14T22:13:23Z",
    ];
    let window = answer_of(&lab.ctl("list", window));
    let names: Vec<&str> = window.items.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["plan.pdf", "https://example.com/made-up-plan"]);
}

#[test]
fn a_channel_s_post_and_reply_are_listed_and_a_chat_with_none_says_so() {
    let lab = Lab::start(false);
    let channel = answer_of(&lab.ctl("list", &["--json", "shared", CHANNEL]));
    assert_eq!(channel.chat, CHANNEL);
    let got: Vec<_> = channel
        .items
        .iter()
        .map(|row| (row.kind, row.name.as_str(), row.index))
        .collect();
    assert_eq!(
        got,
        [
            (SharedKind::Link, "the reply's link", None),
            (SharedKind::File, "channel.pdf", Some(1)),
        ]
    );

    let run = lab.ctl("list", &["shared", QUIET_TOPIC]);
    assert_eq!(run.code, 0, "{run:?}");
    assert!(
        run.stdout.ends_with("\nNothing has been shared in this chat yet.\n"),
        "{run:?}"
    );
    let quiet = answer_of(&lab.ctl("list", &["--json", "shared", QUIET]));
    assert!(quiet.items.is_empty() && quiet.cut.is_none(), "{quiet:?}");
}

#[test]
fn a_chat_that_is_not_one_is_unknown() {
    let lab = Lab::start(false);
    let run = lab.ctl("list", &["shared", "No such chat"]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(
        run.stderr
            .starts_with(&format!("ngteamsctl: {}: ", ErrorCode::UnknownChat)),
        "{run:?}"
    );
}

#[test]
fn a_listed_file_downloads_by_its_row_also_in_the_read_only_app() {
    let lab = Lab::start(true);
    let shared = answer_of(&lab.ctl("here", &["--json", "shared", TOPIC, "--search", "notes"]));
    let [row] = shared.items.as_slice() else {
        panic!("{shared:?}");
    };
    let index = row.index.unwrap().to_string();
    let run = lab.ctl("here", &["download", &shared.chat, &row.message, "--index", &index]);
    assert_eq!(run.code, 0, "{run:?}");
    let saved = lab.folder("here").join(&row.name);
    assert_eq!(std::fs::read(&saved).unwrap(), FILE_BYTES);
    assert_eq!(names_in(&lab.folder("here")), ["notes.docx"]);
}
