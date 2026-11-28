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
use std::time::Duration;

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
use teams_ctl::protocol::HISTORY_LOAD;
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

    /// The arguments of `ngteamsctl --json messages <the long chat> <args>`.
    fn messages_args<'a>(&'a self, args: &[&'a str]) -> Vec<&'a str> {
        ["--json", "messages", &self.chat]
            .into_iter()
            .chain(args.iter().copied())
            .collect()
    }

    /// The JSON answer of `ngteamsctl --json messages <the long chat> <args>`, which must succeed.
    fn messages(&self, args: &[&str]) -> Value {
        let args = self.messages_args(args);
        json_answer(&args, self.ctl(&args))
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

/// The JSON of a run of `ngteamsctl <args>`, which must succeed.
fn json_answer(args: &[&str], (exit, out, err): (u8, String, String)) -> Value {
    assert_eq!(exit, 0, "{args:?}: {out}{err}");
    serde_json::from_str(&out).unwrap()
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

impl Lab {
    /// [`Self::messages`] with a load that the mock holds: once the load's request is at the mock, the app's clock
    /// goes past [`HISTORY_LOAD`], so the bound fires whatever the speed of each turn.
    fn messages_past_the_bound(&self, args: &[&str]) -> Value {
        let args = self.messages_args(args);
        let loads_before = self.loads();
        let read = std::thread::spawn(self.ctl_run(&args));
        let start = std::time::Instant::now();
        let mut past = false;
        while !read.is_finished() {
            if !past && self.loads() > loads_before {
                self.cx.executor().advance_clock(HISTORY_LOAD);
                past = true;
            }
            self.cx.run_until_parked();
            assert!(
                start.elapsed() < ctl_support::WAIT,
                "the client wasn't answered in time"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        json_answer(&args, read.join().unwrap())
    }

    /// How many message pages the mock was asked for.
    fn loads(&self) -> usize {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == "GET" && request.url.path().ends_with("/messages"))
            .count()
    }

    /// The JSON answer of `ngteamsctl --json search <args>`, which must succeed.
    fn search(&self, args: &[&str]) -> Value {
        let args: Vec<&str> = ["--json", "search"].into_iter().chain(args.iter().copied()).collect();
        json_answer(&args, self.ctl(&args))
    }

    /// The local date on which message `index` arrived, as a person types it, and `days` after it.
    fn date_of(&self, index: usize, days: i64) -> String {
        let ms = self.ids[index].parse().unwrap();
        let day = DateTime::from_timestamp_millis(ms)
            .unwrap()
            .with_timezone(&chrono::Local)
            .date_naive();
        (day + chrono::TimeDelta::days(days)).format("%Y-%m-%d").to_string()
    }

    /// Waits until the store holds `count` messages of the long chat.
    fn wait_stored(&self, count: usize) {
        let start = std::time::Instant::now();
        while self.stored() < count {
            assert!(
                start.elapsed() < Duration::from_secs(40),
                "the store holds {} of {count}",
                self.stored()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn a_limit_past_the_store_loads_and_a_failed_load_answers_the_stored_rows() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let newest = page + OLDER - 1;

    lab.runtime.block_on(lab.mock.refuse_next("GET", "/messages", 500));
    let refused = lab.messages(&["--limit", "250"]);
    assert_eq!(ids(&refused), lab.newest_first(newest, OLDER), "{refused}");
    assert_eq!(stop(&refused), (&Value::from("store"), &Value::Null), "{refused}");
    lab.runtime.block_on(lab.mock.refuse_next("GET", "/messages", 500));
    let (exit, table, err) = lab.ctl(&["messages", &lab.chat, "--limit", "250"]);
    assert_eq!(exit, 0, "{err}");
    assert_eq!(
        table.lines().count(),
        1 + page + 1,
        "a heading, the stored rows and a note: {table}"
    );
    assert!(
        !table.contains("nothing older") && !table.contains("the limit cut"),
        "{table}"
    );

    let loaded = lab.messages(&["--limit", "250"]);
    assert_eq!(ids(&loaded), lab.newest_first(newest, newest - 249), "{loaded}");
    assert_eq!(stop(&loaded), (&Value::Null, &Value::from("limit")), "{loaded}");
}

#[test]
fn a_load_slower_than_its_bound_answers_the_stored_rows_and_the_engine_goes_on() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let newest = page + OLDER - 1;
    let delay = Duration::from_secs(15);
    lab.runtime
        .block_on(lab.mock.answer_next_after("GET", "/messages", delay));
    let asked = std::time::Instant::now();
    let slow = lab.messages_past_the_bound(&["--limit", "250"]);
    assert!(
        asked.elapsed() < delay,
        "the app answered at its own bound, before the slow load: {slow}"
    );
    assert_eq!(ids(&slow), lab.newest_first(newest, OLDER), "{slow}");
    assert_eq!(stop(&slow), (&Value::from("store"), &Value::Null), "{slow}");

    lab.wait_stored(page + OLDER);
    let all = lab.messages(&["--limit", "1000"]);
    assert_eq!(ids(&all), lab.newest_first(newest, 0), "{all}");
    assert_eq!(stop(&all), (&Value::from("beginning"), &Value::Null), "{all}");
}

#[test]
fn a_limit_of_zero_or_of_the_whole_chat_says_what_remains() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let total = page + OLDER;

    let none = lab.messages(&["--limit", "0"]);
    assert_eq!(ids(&none), Vec::<&str>::new(), "{none}");
    assert_eq!(stop(&none), (&Value::Null, &Value::from("limit")), "{none}");
    assert_eq!(lab.stored(), page, "a limit of 0 loads nothing");

    // exactly as many rows as the chat holds: the answer reaches its start, nothing is cut
    let whole = lab.messages(&["--limit", &total.to_string()]);
    assert_eq!(ids(&whole), lab.newest_first(total - 1, 0), "{whole}");
    assert_eq!(stop(&whole), (&Value::from("beginning"), &Value::Null), "{whole}");
    let one_short = lab.messages(&["--limit", &(total - 1).to_string()]);
    assert_eq!(ids(&one_short), lab.newest_first(total - 1, 1), "{one_short}");
    assert_eq!(stop(&one_short), (&Value::Null, &Value::from("limit")), "{one_short}");
}

#[test]
fn dates_keep_a_window_of_messages_through_the_history_on_the_service() {
    let lab = Lab::start();
    let page = usize::try_from(MAX_PAGE_SIZE).unwrap();
    let newest = page + OLDER - 1;

    // a date: since its start, through the history on the service too
    let today = lab.messages(&["--since", &lab.date_of(0, 0), "--limit", "1000"]);
    assert_eq!(ids(&today), lab.newest_first(newest, 0), "{today}");
    assert_eq!(stop(&today), (&Value::from("beginning"), &Value::Null), "{today}");
    let before = lab.messages(&["--until", &lab.date_of(0, -1)]);
    assert_eq!(ids(&before), Vec::<&str>::new(), "{before}");
    assert_eq!(stop(&before), (&Value::from("beginning"), &Value::Null), "{before}");
    let through = lab.messages(&["--until", &lab.date_of(newest, 0)]);
    assert_eq!(
        ids(&through),
        lab.newest_first(newest, newest - 49),
        "the date includes its day: {through}"
    );
    assert_eq!(stop(&through), (&Value::Null, &Value::from("limit")), "{through}");
}

#[test]
fn dates_and_times_keep_a_window_of_search_hits_in_the_running_app() {
    let lab = Lab::start();
    let newest = usize::try_from(MAX_PAGE_SIZE).unwrap() + OLDER - 1;

    // the mock's other chats hold messages that match too: only the long chat's hits count here
    let hits = |args: &[&str]| -> Vec<String> {
        let answer = lab.search(args);
        answer["ok"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["chat"] == lab.chat.as_str())
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let owned =
        |from: usize, to: usize| -> Vec<String> { lab.newest_first(from, to).into_iter().map(str::to_owned).collect() };
    assert_eq!(
        hits(&["Message", "--since", &lab.time_of(250), "--limit", "1000"]),
        owned(newest, 250)
    );
    assert_eq!(
        hits(&[
            "Message",
            "--since",
            &lab.time_of(100),
            "--until",
            &lab.time_of(105),
            "--limit",
            "1000"
        ]),
        owned(104, 100)
    );
    assert_eq!(hits(&["Message", "--until", &lab.date_of(0, -1)]), Vec::<String>::new());
    assert_eq!(
        hits(&["Message", "--since", &lab.date_of(newest, 1)]),
        Vec::<String>::new()
    );
    let window = [
        "Message",
        "--since",
        &lab.time_of(100),
        "--until",
        &lab.time_of(200),
        "--limit",
        "3",
    ];
    assert_eq!(lab.search(&window)["ok"]["messages"].as_array().unwrap().len(), 3);
    assert_eq!(
        hits(&window),
        owned(199, 197),
        "the limit counts the hits in the window"
    );
    let (exit, table, err) = lab.ctl(&["search", "Message", "--since", &lab.time_of(258)]);
    assert_eq!(exit, 0, "{err}");
    assert!(
        table.contains("Message 259") && table.contains("Message 258"),
        "{table}"
    );
    assert!(!table.contains("Message 257"), "{table}");
}
