//! `ngteamsctl messages` loads older history from the service (`ctl::reads`): the command line run in this process
//! against the app of lab account a, its engine on the mock chat service (`teams-mock`, loopback only, through the
//! `test-support` mock origins). Before a's engine starts, the test makes a group chat of a and b with more messages
//! than the first sync's page: the store holds the newest page, the service the rest. Every id, name and text is made
//! up or the mock's own.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat};
use clap::Parser as _;
use ctl_support::{pumped, quit};
use gpui::TestAppContext;
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::setup::Setup;
use serde_json::Value;
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineOptions, Parts};
use teams_core::{CallFloor, EngineRequests, Outbox};
use teams_ctl::cli::{self, Cli};
use teams_ctl::path::Env;
use teams_mock::{CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, TENANT};
use teams_proto::chat::MAX_PAGE_SIZE;
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};

const UPN: &str = "bot-a@lab.example.test";
const TOPIC: &str = "A made-up long chat";
/// The messages the service holds beyond the first sync's page.
const OLDER: usize = 60;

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

/// The mock, the app of lab account a on it serving its control socket, and the long chat with its message ids, the
/// oldest first.
struct Lab {
    mock: ChatServiceMock,
    requests: EngineRequests,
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
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        let chat = mock.add_group(TOPIC, &[LAB_B, LAB_A]).unwrap();
        let total = usize::try_from(MAX_PAGE_SIZE).unwrap() + OLDER;
        let ids = (0..total)
            .map(|index| {
                mock.add_message(
                    &chat,
                    (LAB_B, "bot-b"),
                    "RichText/Html",
                    &format!("<p>Message {index}</p>"),
                )
                .unwrap()
            })
            .collect();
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
        let requests = handle.requests();
        requests.sync().blocking_wait().unwrap();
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
        Self {
            mock,
            requests,
            socket,
            cx,
            chat,
            ids,
            _dir: dir,
            runtime,
        }
    }

    /// `ngteamsctl <args>` as the binary runs it: its exit code, its stdout and its stderr.
    fn ctl(&self, args: &[&str]) -> (u8, String, String) {
        let args: Vec<String> = ["ngteamsctl", "--socket", self.socket.to_str().unwrap()]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        pumped(&self.cx, move || {
            let parsed = Cli::try_parse_from(&args).unwrap();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = cli::run(&parsed, &Env::default(), &mut out, &mut err) as u8;
            (exit, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
        })
    }

    /// The JSON answer of `ngteamsctl --json messages <the long chat> <args>`, which must succeed.
    fn messages(&self, args: &[&str]) -> Value {
        let args: Vec<&str> = ["--json", "messages", &self.chat]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        let (exit, out, err) = self.ctl(&args);
        assert_eq!(exit, 0, "{args:?}: {out}{err}");
        serde_json::from_str(&out).unwrap()
    }

    /// How many messages of the long chat the store holds.
    fn stored(&self) -> usize {
        self.requests
            .messages(self.chat.clone(), None, 1000)
            .blocking_wait()
            .unwrap()
            .messages
            .len()
    }

    /// The ids from message `from` back to message `to` of the long chat, the newest first, as an answer lists them.
    fn newest_first(&self, from: usize, to: usize) -> Vec<&str> {
        self.ids[to..=from].iter().rev().map(String::as_str).collect()
    }

    /// Message `index`'s arrival time in RFC 3339, to the millisecond (the mock's ids are their arrival times).
    fn time_of(&self, index: usize) -> String {
        let ms = self.ids[index].parse().unwrap();
        DateTime::from_timestamp_millis(ms)
            .unwrap()
            .to_rfc3339_opts(SecondsFormat::Millis, true)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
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

fn ids(answer: &Value) -> Vec<&str> {
    answer["ok"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

/// `answer`'s `end` and `cut`, `null` for one it leaves out.
fn stop(answer: &Value) -> (&Value, &Value) {
    (&answer["ok"]["end"], &answer["ok"]["cut"])
}

#[test]
fn before_past_the_store_loads_older_history_from_the_service_until_its_start() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let newest = page + OLDER - 1;
    assert_eq!(lab.stored(), page, "the first sync stored one page");

    // the oldest stored message: the older ones come from the service, 50 by default
    let older = lab.messages(&["--before", &lab.ids[OLDER]]);
    assert_eq!(ids(&older), lab.newest_first(OLDER - 1, OLDER - 50), "{older}");
    assert_eq!(stop(&older), (&Value::Null, &Value::from("limit")), "{older}");
    assert_eq!(lab.stored(), page + OLDER, "the service's older page is stored");

    // the start: the service said nothing is older
    let first = lab.messages(&["--before", &lab.ids[OLDER - 50]]);
    assert_eq!(ids(&first), lab.newest_first(OLDER - 51, 0), "{first}");
    assert_eq!(stop(&first), (&Value::from("beginning"), &Value::Null), "{first}");

    let all = lab.messages(&["--limit", "1000"]);
    assert_eq!(ids(&all), lab.newest_first(newest, 0));
    assert_eq!(stop(&all), (&Value::from("beginning"), &Value::Null));
    let (exit, table, err) = lab.ctl(&["messages", &lab.chat, "--limit", "1000"]);
    assert_eq!(exit, 0, "{err}");
    assert!(
        table.ends_with("(the first message: there is nothing older)\n"),
        "{table}"
    );

    let cut = lab.messages(&["--limit", "5"]);
    assert_eq!(ids(&cut), lab.newest_first(newest, newest - 4));
    assert_eq!(stop(&cut), (&Value::Null, &Value::from("limit")));
    let (exit, table, err) = lab.ctl(&["messages", &lab.chat, "--limit", "5"]);
    assert_eq!(exit, 0, "{err}");
    assert!(
        table.ends_with("(the limit cut the answer: --before <last id> gives older messages)\n"),
        "{table}"
    );
}

#[test]
fn since_and_until_keep_a_window_and_since_past_the_store_loads_until_it() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let newest = page + OLDER - 1;

    // from message 20 on: 20 to 59 are only on the service
    let since = lab.messages(&["--since", &lab.time_of(20), "--limit", "1000"]);
    assert_eq!(ids(&since), lab.newest_first(newest, 20), "{since}");
    assert_eq!(stop(&since), (&Value::from("since"), &Value::Null), "{since}");
    let (exit, table, err) = lab.ctl(&["messages", &lab.chat, "--since", &lab.time_of(20), "--limit", "1000"]);
    assert_eq!(exit, 0, "{err}");
    assert!(table.ends_with("(older messages arrived before --since)\n"), "{table}");

    let window = lab.messages(&["--since", &lab.time_of(100), "--until", &lab.time_of(110)]);
    assert_eq!(ids(&window), lab.newest_first(109, 100), "{window}");
    assert_eq!(stop(&window), (&Value::from("since"), &Value::Null));
    // as many rows as the limit, and the next message is older than since: no older row remains
    let full = lab.messages(&[
        "--since",
        &lab.time_of(100),
        "--until",
        &lab.time_of(110),
        "--limit",
        "10",
    ]);
    assert_eq!(ids(&full), lab.newest_first(109, 100), "{full}");
    assert_eq!(stop(&full), (&Value::from("since"), &Value::Null), "{full}");

    // until before the store's oldest message, and before with until: the earlier of the two
    let until = lab.messages(&["--until", &lab.time_of(5), "--before", &lab.ids[150]]);
    assert_eq!(ids(&until), lab.newest_first(4, 0), "{until}");
    assert_eq!(stop(&until), (&Value::from("beginning"), &Value::Null));
}

#[test]
fn a_failed_load_says_the_store_ended_and_the_next_ask_loads() {
    let lab = Lab::start();
    lab.runtime.block_on(lab.mock.refuse_next("GET", "/messages", 500));
    let refused = lab.messages(&["--before", &lab.ids[OLDER]]);
    assert_eq!(ids(&refused), Vec::<&str>::new(), "{refused}");
    assert_eq!(stop(&refused), (&Value::from("store"), &Value::Null), "{refused}");

    let loaded = lab.messages(&["--before", &lab.ids[OLDER], "--limit", "1000"]);
    assert_eq!(ids(&loaded), lab.newest_first(OLDER - 1, 0), "{loaded}");
    assert_eq!(stop(&loaded), (&Value::from("beginning"), &Value::Null));
}
