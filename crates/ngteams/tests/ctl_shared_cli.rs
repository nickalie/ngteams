//! QA of task 1045: a person lists what a chat's Shared tab lists with `ngteamsctl shared` (also `files`), against
//! the running app, and downloads a listed file by its row. Each `ngteamsctl` run is a process of its own: this test
//! binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app runs in this process,
//! lab account a's engine on wiremock as Graph and SharePoint.
//!
//! - **A chat** with files and links in several messages, a deleted message's file, and a text message.
//! - **A channel** with a post's file and a reply's link, named by its id.
//! - **A chat with none**, and a name that no chat has.
//! - **A mixed chat**: the account's own file and link, a message with two files and a link, and an edited message
//!   that kept one of its files. Each file has its own link and bytes, so a download by a wrong index shows.
//! - **A paged chat** with two links at one time, and **a big chat** whose 1000 rows do not fit on one answer's line.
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
use teams_ctl::render::{MORE_SHARED, SHARED_CUT, older_shared};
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
const MIXED: &str = "19:00000000000000000000000000cli000mixed@thread.v2";
const MIXED_TOPIC: &str = "Mixed things";
/// The account's own message: a file and a link.
const OWN: &str = "1700000013000";
/// Two files and a link.
const PAIR: &str = "1700000012000";
/// An edit removed the first of its two files.
const EDITED: &str = "1700000011000";
/// Each file of `MIXED`: its name, its link, its download's path and its bytes.
const MIXED_FILES: [(&str, &str, &str, &[u8]); 4] = [
    (
        "own.xlsx",
        "https://contoso-my.sharepoint.com/:x:/g/personal/made_up_user_contoso_test/MadeUpCliMixed01",
        "/personal/made_up_user_contoso_test/_layouts/15/mixed-own.aspx",
        b"made-up own sheet",
    ),
    (
        "alpha.pdf",
        "https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUpCliMixed02",
        "/personal/made_up_user_contoso_test/_layouts/15/mixed-alpha.aspx",
        b"made-up alpha bytes",
    ),
    (
        "beta.docx",
        "https://contoso-my.sharepoint.com/:w:/g/personal/made_up_user_contoso_test/MadeUpCliMixed03",
        "/personal/made_up_user_contoso_test/_layouts/15/mixed-beta.aspx",
        b"made-up beta, other bytes",
    ),
    (
        "final.pdf",
        "https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUpCliMixed04",
        "/personal/made_up_user_contoso_test/_layouts/15/mixed-final.aspx",
        b"made-up final bytes",
    ),
];
const PAGED: &str = "19:00000000000000000000000000cli000paged@thread.v2";
const PAGED_TOPIC: &str = "Paged things";
const BIG: &str = "19:00000000000000000000000000cli00000big@thread.v2";
const BIG_TOPIC: &str = "Big things";
/// The messages of `BIG` and the links of each: 1000 rows that do not fit on one answer's line.
const BIG_MESSAGES: usize = 200;
/// Five links of 4.5 kB stay under the 64 KiB of text that a message is read to.
const BIG_LINKS: usize = 5;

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

/// `MIXED`: the account's own file and link, two files and a link, and an edited message that kept one file.
fn seed_mixed(store: &mut Store) {
    conversation(store, MIXED, ConversationKind::Group, MIXED_TOPIC);
    let [own, alpha, beta, last] = MIXED_FILES.map(|(name, link, _, _)| entry(name, link));
    let mut mine = message(
        MIXED,
        OWN,
        r#"<p>mine <a href="https://example.com/made-up-own">https://example.com/made-up-own</a></p>"#,
        &json!([own]),
    );
    mine.sender = Some(LAB_A.to_owned());
    mine.sender_name = Some("bot-a".to_owned());
    let pair = message(
        MIXED,
        PAIR,
        r#"<p>both <a href="https://example.com/made-up-pair">pair-link</a></p>"#,
        &json!([alpha, beta]),
    );
    // the store keeps the edit: the draft's file is gone from its files
    let mut edited = message(MIXED, EDITED, "<p>only the final one</p>", &json!([last]));
    edited.edit_time = Some(1_700_000_019_000);
    edited.version = 1_700_000_019_000;
    for message in [mine, pair, edited] {
        store.upsert_message(&message, None).unwrap();
    }
}

/// The link of `PAGED`'s item `n`.
fn paged_link(n: usize) -> String {
    format!("https://example.com/made-up-paged-{n}")
}

/// `PAGED`: seven links in six messages, the two of the fourth message at one time.
fn seed_paged(store: &mut Store) {
    conversation(store, PAGED, ConversationKind::Group, PAGED_TOPIC);
    let anchor = |n: usize| format!(r#"<a href="{0}">{0}</a>"#, paged_link(n));
    let bodies = [
        anchor(1),
        anchor(2),
        anchor(3),
        format!("{} {}", anchor(4), anchor(5)),
        anchor(6),
        anchor(7),
    ];
    for (at, body) in bodies.iter().enumerate() {
        let id = (1_700_000_100_000 - 1000 * i64::try_from(at).unwrap()).to_string();
        store
            .upsert_message(&message(PAGED, &id, &format!("<p>{body}</p>"), &json!([])), None)
            .unwrap();
    }
}

/// The link `n` of `BIG`'s message `m`: about 4.5 kB, so 1000 rows are more than one answer's line.
fn big_link(m: usize, n: usize) -> String {
    format!("https://example.com/made-up-big/{m}/{n}?pad={}", "p".repeat(4500))
}

fn seed_big(store: &mut Store) {
    conversation(store, BIG, ConversationKind::Group, BIG_TOPIC);
    for m in 0..BIG_MESSAGES {
        let body = (0..BIG_LINKS)
            .map(|n| format!(r#"<a href="{0}">{0}</a>"#, big_link(m, n)))
            .collect::<Vec<_>>()
            .join(" ");
        let id = (1_700_001_000_000 - 1000 * i64::try_from(m).unwrap()).to_string();
        store
            .upsert_message(&message(BIG, &id, &format!("<p>{body}</p>"), &json!([])), None)
            .unwrap();
    }
}

fn seed(store: &mut Store) {
    seed_mixed(store);
    seed_paged(store);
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

/// `link`'s file at `download`, with `bytes`.
async fn serve_file(server: &MockServer, link: &str, download: &str, bytes: &[u8]) {
    let item = json!({
        "id": "made-up-cli-file", "size": bytes.len(),
        "@microsoft.graph.downloadUrl": format!("https://contoso-my.sharepoint.com{download}?UniqueId=made-up&tempauth=made-up"),
    });
    Mock::given(method("GET"))
        .and(path(format!(
            "/v1.0/shares/{}/driveItem",
            FileDownload::of(link).unwrap().share()
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(item))
        .mount(server)
        .await;
    let range = format!("bytes 0-{}/{}", bytes.len() - 1, bytes.len());
    Mock::given(method("GET"))
        .and(path(download))
        .respond_with(
            ResponseTemplate::new(206)
                .insert_header("Content-Range", range)
                .set_body_bytes(bytes),
        )
        .mount(server)
        .await;
}

async fn serve(server: &MockServer) {
    for (_, link, download, bytes) in MIXED_FILES {
        serve_file(server, link, download, bytes).await;
    }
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
        Self::seeded(read_only, seed)
    }

    /// The lab whose store also holds `BIG`.
    fn big() -> Self {
        Self::seeded(false, |store| {
            seed(store);
            seed_big(store);
        })
    }

    fn seeded(read_only: bool, seed: impl FnOnce(&mut Store)) -> Self {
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

/// The rows of `run`'s table, each as its words after the time; and the lines under the table.
fn table_of(run: &Run) -> (Vec<Vec<String>>, Vec<String>) {
    assert_eq!(run.code, 0, "{run:?}");
    let (rows, notes): (Vec<&str>, Vec<&str>) = run.stdout.lines().skip(4).partition(|line| !line.starts_with('('));
    let rows = rows
        .iter()
        .map(|line| line.split_whitespace().skip(2).map(str::to_owned).collect())
        .collect();
    (rows, notes.into_iter().map(str::to_owned).collect())
}

/// The `--until` that the line under a cut page gives.
fn until_of(notes: &[String]) -> Option<String> {
    notes.iter().find_map(|note| {
        let rest = note.strip_prefix("(--until ")?;
        Some(rest.split_whitespace().next()?.to_owned())
    })
}

#[test]
fn an_agent_downloads_each_listed_file_by_its_row_and_gets_its_bytes() {
    let lab = Lab::start(false);
    let (rows, notes) = table_of(&lab.ctl("list", &["shared", MIXED_TOPIC]));
    let short: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| [1, 2, 3, 4].iter().map(|&at| row[at].as_str()).collect())
        .collect();
    assert_eq!(
        short,
        [
            ["excel", "own.xlsx", OWN, "1"],
            ["link", "https://example.com/made-up-own", OWN, "-"],
            ["pdf", "alpha.pdf", PAIR, "1"],
            ["word", "beta.docx", PAIR, "2"],
            ["link", "pair-link", PAIR, "-"],
            ["pdf", "final.pdf", EDITED, "1"],
        ],
        "{rows:?}"
    );
    assert!(notes.is_empty(), "{notes:?}");

    let shared = answer_of(&lab.ctl("list", &["--json", "shared", MIXED_TOPIC, "--kind", "files"]));
    let got: Vec<_> = shared
        .items
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.message.as_str(),
                row.index,
                row.sender.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("own.xlsx", OWN, Some(1), Some(LAB_A)),
            ("alpha.pdf", PAIR, Some(1), Some(LAB_B)),
            ("beta.docx", PAIR, Some(2), Some(LAB_B)),
            ("final.pdf", EDITED, Some(1), Some(LAB_B)),
        ]
    );
    assert_eq!(shared.items[0].sender_name.as_deref(), Some("bot-a"));
    for (at, row) in shared.items.iter().enumerate() {
        let folder = format!("row-{at}");
        let index = row.index.unwrap().to_string();
        let run = lab.ctl(&folder, &["download", MIXED_TOPIC, &row.message, "--index", &index]);
        assert_eq!(run.code, 0, "{run:?}");
        let (_, _, _, bytes) = MIXED_FILES.iter().find(|file| file.0 == row.name).unwrap();
        assert_eq!(
            std::fs::read(lab.folder(&folder).join(&row.name)).unwrap(),
            *bytes,
            "{row:?}"
        );
        assert_eq!(names_in(&lab.folder(&folder)), std::slice::from_ref(&row.name));
    }
}

#[test]
fn a_person_follows_each_page_s_until_line_to_the_last_page() {
    let lab = Lab::start(false);
    let (mut until, mut links, mut pages) = (None::<String>, Vec::new(), Vec::new());
    loop {
        let mut args = vec!["shared", PAGED_TOPIC, "--limit", "4"];
        if let Some(until) = &until {
            args.extend(["--until", until.as_str()]);
        }
        let (rows, notes) = table_of(&lab.ctl("list", &args));
        pages.push((rows.len(), notes.clone()));
        links.extend(rows.into_iter().map(|row| row.last().unwrap().clone()));
        until = until_of(&notes);
        if until.is_none() {
            break;
        }
    }
    assert_eq!(links, (1..=7).map(paged_link).collect::<Vec<_>>());
    // the first page leaves out the second link of the fourth message's time, so it holds three
    assert_eq!(
        pages,
        [
            (3, vec![MORE_SHARED.to_owned(), older_shared(1_700_000_098_000)]),
            (4, vec![]),
        ]
    );
}

#[test]
fn a_page_too_large_for_one_line_is_cut_on_a_whole_time_and_its_until_gives_the_rest() {
    let lab = Lab::big();
    let first = answer_of(&lab.ctl("big", &["--json", "shared", BIG_TOPIC, "--limit", "1000"]));
    assert_eq!(first.cut, Some(Cut::Line), "{} rows", first.items.len());
    let kept = first.items.len();
    assert!(kept > 0 && kept < BIG_MESSAGES * BIG_LINKS, "{kept}");
    assert_eq!(kept % BIG_LINKS, 0, "a cut page holds the whole of each message's time");
    let until = first.until.unwrap();
    assert_eq!(Some(until), first.items.last().map(|row| row.time));

    let (rows, notes) = table_of(&lab.ctl("big", &["shared", BIG_TOPIC, "--limit", "1000"]));
    assert_eq!(rows.len(), kept);
    assert_eq!(notes, [SHARED_CUT.to_owned(), older_shared(until)]);

    let next = until_of(&notes).unwrap();
    let rest = answer_of(&lab.ctl(
        "big",
        &["--json", "shared", BIG_TOPIC, "--limit", "1000", "--until", &next],
    ));
    assert_eq!((rest.cut, rest.until), (None, None));
    let all: Vec<String> = first
        .items
        .iter()
        .chain(&rest.items)
        .map(|row| row.url.clone())
        .collect();
    let want: Vec<String> = (0..BIG_MESSAGES)
        .flat_map(|m| (0..BIG_LINKS).map(move |n| big_link(m, n)))
        .collect();
    assert_eq!(all.len(), want.len());
    assert!(all == want, "the two pages give each link once, the newest first");
}

#[test]
fn the_files_alias_prints_what_shared_prints() {
    let lab = Lab::start(false);
    for options in [
        &[TOPIC][..],
        &["--json", MIXED_TOPIC][..],
        &[MIXED_TOPIC, "--kind", "files", "--search", "ALPH"][..],
        &["--json", MIXED_TOPIC, "--kind", "links", "--limit", "1"][..],
        &[QUIET_TOPIC][..],
    ] {
        let run = |command: &str| {
            let (json, rest) = match options.split_first() {
                Some((&"--json", rest)) => (true, rest),
                _ => (false, options),
            };
            let mut args: Vec<&str> = json.then_some("--json").into_iter().collect();
            args.push(command);
            args.extend(rest);
            lab.ctl("alias", &args)
        };
        let (shared, files) = (run("shared"), run("files"));
        assert_eq!(shared.code, 0, "{shared:?}");
        assert_eq!((shared.stdout, shared.code), (files.stdout, files.code), "{options:?}");
    }
    let alpha = answer_of(&lab.ctl("alias", &["--json", "files", MIXED_TOPIC, "--search", "ALPH"]));
    let names: Vec<_> = alpha.items.iter().map(|row| (row.name.as_str(), row.index)).collect();
    assert_eq!(names, [("alpha.pdf", Some(1))]);
}

#[test]
fn an_unknown_chat_is_an_error_in_json_too() {
    let lab = Lab::start(false);
    let run = lab.ctl("list", &["--json", "files", "No such chat"]);
    assert_eq!(run.code, 1, "{run:?}");
    let line: ResponseLine = serde_json::from_str(run.stdout.trim()).unwrap();
    let Outcome::Error(error) = line.outcome else {
        panic!("{run:?}");
    };
    assert_eq!(error.code, ErrorCode::UnknownChat, "{run:?}");
}
