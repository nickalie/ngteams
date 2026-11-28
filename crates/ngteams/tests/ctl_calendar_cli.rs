//! QA of task 1037: a person reads one event of the calendar with `ngteamsctl calendar show`, against the running
//! app. Each `ngteamsctl` run is a process of its own: this test binary started again, which runs `teams_ctl::cli` as
//! the `ngteamsctl` binary does (its arguments, its environment, its stdout, its stderr and its exit code). The app
//! runs in this process, lab account a's engine on the mock's middle tier (`teams-mock`, loopback only).
//!
//! - **show**: the own series occurrence "Code review" (text, organizer, attendees and their answers, join link,
//!   location, recurrence), its series master, the attendee's copy of a series occurrence "Weekly sync" (no answers
//!   of others), an event with no text, no attendees and no join link, and an occurrence whose series cannot be read
//!   ("Part of a series"). As text and as `--json`.
//! - **calendar**: the list rows have no field of `calendar show`.
//! - **errors**: an unknown event id, and a blank id.
//!
//! QA of task 1040: a person answers, creates and cancels events with `ngteamsctl calendar respond`, `create` and
//! `cancel`, against the same app; the requests the mock took show what went out.
//!
//! - **respond**: each answer to the attendee's copy of "Weekly sync", with and without a note, without telling the
//!   organizer, for the occurrence and for its series; an answer to an own meeting refused.
//! - **create**: an event with attendees, an optional one and a Teams meeting, then read with `calendar show`.
//! - **cancel**: the own "Code review" with a note, its whole series, an own event with no attendees (deleted) and
//!   its `--series` refused, the refusal for another organizer's event, and another organizer's series removed by its
//!   master's state only (or not at all when the master doesn't read).
//! - **refusals**: the read-only app refuses each write and sends nothing; an unknown event id is `unknown_event`.
//!
//! QA round 1 of task 1040 adds what a person reads after a write (the mock keeps each answer, cancellation, deletion
//! and creation for later reads):
//!
//! - **respond**: a later `calendar show` gives each new answer, for the occurrence and for the series; an answer to a
//!   cancelled event, to a channel's meeting and to the series of a single event is refused.
//! - **create**: with `--end`, all day over several days and as a weekly series with `--until`, then found in
//!   `calendar` and `calendar show`; bad times are a usage error (exit 2) before the app is asked, and send nothing.
//! - **cancel**: a cancelled series and a deleted event are gone from the organizer's calendar.
//! - **unknown outcome**: an answer, a creation and a cancellation whose answer cannot be read give `outcome_unknown`,
//!   and each goes out once only.
//!
//! Every id, name, address, link and text is made up.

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
use teams_mock::{CHAT_BASE, ChatServiceMock, LAB_A, MIDDLE_TIER_BASE, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_CALENDAR_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_CALENDAR_CLI_OUT";
const CHILD_ERR: &str = "CTL_CALENDAR_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const REVIEW_SERIES: &str = "AAMkMadeUpSeriesreview";
const BARE: &str = "AAMkMadeUpBareEvent";
/// The fields of `calendar show` that a list row does not have.
const DETAILS: [&str; 7] = [
    "organizer_address",
    "response",
    "attendees",
    "join_url",
    "series",
    "recurrence",
    "body",
];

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
        assert_eq!(self.code, 0, "{self:?}");
        let line: Value = serde_json::from_str(&self.stdout).unwrap_or_else(|error| panic!("{error}: {self:?}"));
        line["ok"].clone()
    }

    fn text(&self) -> &str {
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
    let run = Run {
        code: output.status.code().unwrap_or(-1),
        stdout: std::fs::read_to_string(&out).unwrap_or_default(),
        stderr: std::fs::read_to_string(&err).unwrap_or_default(),
    };
    println!(
        "$ ngteamsctl {}\nexit {}\n{}{}",
        args.join(" "),
        run.code,
        run.stdout,
        run.stderr
    );
    run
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

/// a's engine on the mock without a push channel or calling, its calendar read from the mock's middle tier; its
/// transports read-only when `read_only`, as `ngteams --read-only` runs.
fn a_engine(mock: &ChatServiceMock, store: &Path, read_only: bool) -> EngineHandle {
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let origin = mock.origin();
    let http = || {
        let http = HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)
            .unwrap()
            .with_middle_tier(MIDDLE_TIER_BASE)
            .unwrap();
        if read_only { http.read_only() } else { http }
    };
    engine::start(Parts {
        calls: None,
        store: Store::open(store).unwrap(),
        client: Arc::new(Client::new(http())),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
        push: None,
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })
    .unwrap()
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
    mock: ChatServiceMock,
    socket: PathBuf,
    cx: TestAppContext,
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl Lab {
    fn start() -> Self {
        Self::start_with(false)
    }

    /// The app, read-only when `read_only`.
    fn start_with(read_only: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let handle = {
            let _entered = runtime.enter();
            a_engine(&mock, &dir.path().join("a.sqlite"), read_only)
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
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
        cx.run_until_parked();
        Self {
            mock,
            socket,
            cx,
            runtime,
            _dir: dir,
        }
    }

    fn ctl(&self, args: &[&str]) -> Run {
        ngteamsctl(&self.cx, &self.socket, args)
    }

    /// The `--json` rows of `calendar` for this week (seven days from today).
    fn week(&self) -> Vec<Value> {
        let today = local_today();
        let last = (0..6).fold(today, |day, _| day.succ_opt().unwrap());
        let (from, to) = (
            today.format("%Y-%m-%d").to_string(),
            last.format("%Y-%m-%d").to_string(),
        );
        let answer = self.ctl(&["--json", "calendar", "--from", &from, "--to", &to]).json();
        answer["events"]
            .as_array()
            .unwrap_or_else(|| panic!("no events: {answer}"))
            .clone()
    }

    /// The bodies of the calendar requests of `method` whose path ends with `end`, in the order the mock took them.
    fn sent(&self, method: &str, end: &str) -> Vec<Value> {
        self.runtime
            .block_on(self.mock.received_requests())
            .into_iter()
            .filter(|request| request.method.as_str() == method && request.url.path().ends_with(end))
            .map(|request| serde_json::from_slice(&request.body).unwrap_or(Value::Null))
            .collect()
    }

    /// The calendar writes the mock took: each `PUT`, `POST` or `DELETE` under the middle tier's events.
    fn calendar_writes(&self) -> usize {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() != "GET" && request.url.path().contains("/calendars/"))
            .filter(|request| {
                !request.url.path().ends_with("/schedules") && !request.url.path().ends_with("/findMeetingTimes")
            })
            .count()
    }

    /// The id of the first event of this week called `subject`.
    fn id_of(&self, subject: &str) -> String {
        let week = self.week();
        week.iter()
            .find(|event| event["subject"] == subject)
            .and_then(|event| event["id"].as_str())
            .unwrap_or_else(|| panic!("no {subject} this week: {week:?}"))
            .to_owned()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// The lines of a `calendar show` text answer that start with `key:`, their values trimmed.
fn values<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let key = format!("{key}:");
    text.lines()
        .filter_map(|line| line.strip_prefix(key.as_str()))
        .map(str::trim)
        .collect()
}

#[test]
fn a_person_reads_their_own_series_occurrence_as_text_and_as_json() {
    let lab = Lab::start();
    let id = lab.id_of("Code review");

    let event = &lab.ctl(&["--json", "calendar", "show", &id]).json();
    for (key, value) in [
        ("kind", "calendar_event"),
        ("id", id.as_str()),
        ("subject", "Code review"),
        ("organizer", "Lab Account A"),
        ("organizer_address", "someone@example.com"),
        ("location", "Microsoft Teams Meeting"),
        ("response", "organizer"),
        ("series", REVIEW_SERIES),
        ("body", "Made-up notes"),
    ] {
        assert_eq!(event[key], value, "{key}: {event}");
    }
    let recurrence = event["recurrence"].as_str().unwrap_or_default();
    assert!(recurrence.starts_with("Occurs every Wednesday starting "), "{event}");
    let join = event["join_url"].as_str().unwrap_or_default();
    assert!(
        join.starts_with("https://teams.microsoft.com/l/meetup-join/19%3ameeting_MadeUpMeeting05"),
        "{event}"
    );
    assert_eq!(
        event["attendees"],
        json!([
            {"name": "Avery Example", "address": "avery@example.com", "optional": false, "response": "accepted"},
            {"name": "Lab Account A", "address": "a@example.com", "optional": false, "response": "accepted"},
            {"name": "Riley Placeholder", "address": "riley@example.com", "optional": false, "response": "tentative"},
            {"name": "Casey Madeup", "address": "casey@example.com", "optional": true, "response": "not_responded"},
        ])
    );

    let run = lab.ctl(&["calendar", "show", &id]);
    let text = run.text();
    for (key, value) in [
        ("id", id.as_str()),
        ("organizer", "Lab Account A <someone@example.com>"),
        ("location", "Microsoft Teams Meeting"),
        ("response", "organizer"),
        ("recurrence", recurrence),
        ("series", REVIEW_SERIES),
        ("join", join),
    ] {
        assert_eq!(values(text, key), [value], "{key}: {text}");
    }
    assert_eq!(
        values(text, "attendee"),
        [
            "Avery Example <avery@example.com> (accepted)",
            "Lab Account A <a@example.com> (accepted)",
            "Riley Placeholder <riley@example.com> (tentative)",
            "Casey Madeup <casey@example.com> (optional, not responded)",
        ],
        "{text}"
    );
    assert!(text.ends_with("(optional, not responded)\n\nMade-up notes\n"), "{text}");
}

#[test]
fn a_person_reads_the_series_master_with_its_own_recurrence() {
    let lab = Lab::start();
    let event = lab.ctl(&["--json", "calendar", "show", REVIEW_SERIES]).json();
    assert_eq!(event["id"], REVIEW_SERIES, "{event}");
    assert_eq!(event["subject"], "Code review");
    assert_eq!(event["body"], "Made-up notes of the series");
    assert_eq!(event["response"], "organizer");
    assert!(
        event.get("series").is_none(),
        "a master is no part of a series: {event}"
    );
    let recurrence = event["recurrence"].as_str().unwrap_or_default();
    assert!(recurrence.starts_with("Occurs every Wednesday starting "), "{event}");

    let run = lab.ctl(&["calendar", "show", REVIEW_SERIES]);
    let text = run.text();
    assert_eq!(values(text, "recurrence"), [recurrence], "{text}");
    assert!(values(text, "series").is_empty(), "{text}");
    assert!(text.ends_with("\n\nMade-up notes of the series\n"), "{text}");
}

#[test]
fn a_person_reads_an_attendee_s_copy_without_the_answers_of_others() {
    let lab = Lab::start();
    let id = lab.id_of("Weekly sync");

    let event = lab.ctl(&["--json", "calendar", "show", &id]).json();
    assert_eq!(event["response"], "tentative", "{event}");
    assert_eq!(event["organizer"], "Avery Example");
    assert_eq!(event["series"], "AAMkMadeUpSeriessync");
    assert!(
        event["recurrence"]
            .as_str()
            .is_some_and(|recurrence| recurrence.starts_with("Occurs every ")),
        "{event}"
    );
    let attendees = event["attendees"].as_array().unwrap_or_else(|| panic!("{event}"));
    assert_eq!(attendees.len(), 4, "{event}");
    assert!(
        attendees.iter().all(|attendee| attendee.get("response").is_none()),
        "{event}"
    );

    let run = lab.ctl(&["calendar", "show", &id]);
    let text = run.text();
    assert_eq!(values(text, "response"), ["tentative"], "{text}");
    assert_eq!(
        values(text, "attendee"),
        [
            "Avery Example <avery@example.com>",
            "Lab Account A <a@example.com>",
            "Riley Placeholder <riley@example.com>",
            "Casey Madeup <casey@example.com> (optional)",
        ],
        "{text}"
    );
}

#[test]
fn a_person_reads_an_event_with_no_text_no_attendees_and_no_join_link() {
    let lab = Lab::start();
    let bare = json!({
        "objectId": BARE,
        "subject": "Quiet time",
        "startTime": "2026-11-02T10:00:00.0000000Z",
        "endTime": "2026-11-02T11:00:00.0000000Z",
        "isAllDayEvent": false,
        "eventType": "Single",
        "isCancelled": false,
        "isOnlineMeeting": false,
        "isOrganizer": true,
        "myResponseType": "Organizer",
        "organizerName": "Lab Account A",
        "organizerAddress": "a@example.com",
        "location": "",
        "attendees": [{"name": "Lab Account A", "address": "a@example.com", "status": {"response": "Organizer"}}],
    });
    let path = format!("/events/{BARE}");
    lab.runtime.block_on(lab.mock.answer_next("GET", &path, 200, &bare));
    let event = lab.ctl(&["--json", "calendar", "show", BARE]).json();
    assert_eq!(event["subject"], "Quiet time", "{event}");
    assert_eq!(event["response"], "organizer", "{event}");
    for absent in ["attendees", "join_url", "series", "recurrence", "body", "location"] {
        assert!(event.get(absent).is_none(), "{absent}: {event}");
    }

    lab.runtime.block_on(lab.mock.answer_next("GET", &path, 200, &bare));
    let run = lab.ctl(&["calendar", "show", BARE]);
    let text = run.text();
    for absent in ["attendee", "join", "series", "recurrence"] {
        assert!(values(text, absent).is_empty(), "{absent}: {text}");
    }
    assert_eq!(values(text, "location"), ["-"], "{text}");
    assert!(!text.contains("\n\n"), "no text below the fields: {text}");
    assert_eq!(values(text, "response"), ["organizer"], "{text}");
    assert!(text.ends_with("organizer\n"), "{text}");
}

#[test]
fn an_occurrence_whose_series_cannot_be_read_is_part_of_a_series() {
    let lab = Lab::start();
    let id = lab.id_of("Code review");
    let path = format!("/events/{REVIEW_SERIES}");

    lab.runtime.block_on(lab.mock.refuse_next("GET", &path, 404));
    let event = lab.ctl(&["--json", "calendar", "show", &id]).json();
    assert_eq!(event["recurrence"], "Part of a series", "{event}");
    assert_eq!(event["series"], REVIEW_SERIES);
    assert_eq!(event["body"], "Made-up notes");
    assert_eq!(event["attendees"].as_array().map(Vec::len), Some(4), "{event}");

    lab.runtime.block_on(lab.mock.refuse_next("GET", &path, 500));
    let run = lab.ctl(&["calendar", "show", &id]);
    assert_eq!(values(run.text(), "recurrence"), ["Part of a series"], "{run:?}");
}

#[test]
fn the_calendar_list_keeps_its_rows_and_an_unknown_event_is_a_clear_error() {
    let lab = Lab::start();
    let week = lab.week();
    assert_eq!(week.len(), 15, "{week:?}");
    for row in &week {
        for detail in DETAILS {
            assert!(row.get(detail).is_none(), "{detail}: {row}");
        }
    }

    let run = lab.ctl(&["calendar", "--from", "2026-11-02", "--to", "2026-11-08"]);
    let table = run.text();
    let mut lines = table.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split_whitespace().collect();
    assert_eq!(
        header,
        ["ID", "START", "END", "FLAGS", "ORGANIZER", "SUBJECT", "LOCATION"],
        "{table}"
    );
    assert_eq!(lines.count(), 15, "{table}");
    for detail in [
        "attendee",
        "someone@example.com",
        "meetup-join",
        "Occurs every",
        "Made-up notes",
    ] {
        assert!(!table.contains(detail), "{detail}: {table}");
    }

    let unknown = lab.ctl(&["calendar", "show", "AAMkNoSuchEvent"]);
    assert_eq!(unknown.code, 1, "{unknown:?}");
    assert!(unknown.stdout.is_empty(), "{unknown:?}");
    assert_eq!(
        unknown.stderr,
        "ngteamsctl: unknown_event: no event AAMkNoSuchEvent in the calendar: `ngteamsctl calendar` lists them\n",
        "{unknown:?}"
    );

    let unknown = lab.ctl(&["--json", "calendar", "show", "AAMkNoSuchEvent"]);
    assert_eq!(unknown.code, 1, "{unknown:?}");
    let line: Value = serde_json::from_str(&unknown.stdout).unwrap_or_else(|error| panic!("{error}: {unknown:?}"));
    assert_eq!(line["error"]["code"], "unknown_event", "{line}");
    assert_eq!(
        line["error"]["message"], "no event AAMkNoSuchEvent in the calendar: `ngteamsctl calendar` lists them",
        "{line}"
    );
}

#[test]
fn a_blank_event_id_is_an_unknown_event() {
    let lab = Lab::start();
    for blank in ["", " "] {
        let run = lab.ctl(&["--json", "calendar", "show", blank]);
        assert_eq!(run.code, 1, "{run:?}");
        let line: Value = serde_json::from_str(&run.stdout).unwrap_or_else(|error| panic!("{error}: {run:?}"));
        assert_eq!(line["error"]["code"], "unknown_event", "{line}");
    }
}

/// The error line of a `--json` run that failed.
fn refused(run: &Run) -> Value {
    assert_eq!(run.code, 1, "{run:?}");
    let line: Value = serde_json::from_str(&run.stdout).unwrap_or_else(|error| panic!("{error}: {run:?}"));
    line["error"].clone()
}

#[test]
fn a_person_answers_an_invitation_each_way_for_the_occurrence_and_the_series() {
    let lab = Lab::start();
    let id = lab.id_of("Weekly sync");
    let respond = format!("/events/{id}/respond");

    let accepted = lab.ctl(&["--json", "calendar", "respond", &id, "accept"]).json();
    assert_eq!(
        accepted,
        json!({"kind": "event_written", "action": "accepted", "id": id})
    );
    let run = lab.ctl(&["calendar", "respond", &id, "tentative", "--note", "Running late"]);
    assert_eq!(run.text(), format!("tentative {id}\n"));
    let declined = lab
        .ctl(&["--json", "calendar", "respond", &id, "decline", "--no-send"])
        .json();
    assert_eq!(declined["action"], "declined", "{declined}");
    let declined = lab
        .ctl(&[
            "--json",
            "calendar",
            "respond",
            &id,
            "decline",
            "--note",
            "Away that day",
        ])
        .json();
    assert_eq!(declined["id"], id.as_str(), "{declined}");
    assert_eq!(
        lab.sent("PUT", &respond),
        [
            json!({"responseType": "Accept", "sendResponse": true}),
            json!({"responseType": "TentativelyAccept", "sendResponse": true, "comment": "Running late"}),
            json!({"responseType": "Decline", "sendResponse": false}),
            json!({"responseType": "Decline", "sendResponse": true, "comment": "Away that day"}),
        ]
    );

    let series = lab
        .ctl(&[
            "--json",
            "calendar",
            "respond",
            &id,
            "accept",
            "--series",
            "--note",
            "Every week",
        ])
        .json();
    assert_eq!(series["id"], "AAMkMadeUpSeriessync", "{series}");
    assert_eq!(
        lab.sent("PUT", "/events/AAMkMadeUpSeriessync/respond"),
        [json!({"responseType": "Accept", "sendResponse": true, "comment": "Every week"})]
    );

    let own = lab.id_of("Code review");
    let error = refused(&lab.ctl(&["--json", "calendar", "respond", &own, "accept"]));
    assert_eq!(error["code"], "not_offered", "{error}");
    assert_eq!(
        error["message"],
        "you organize Code review: only its attendees answer it"
    );
    assert!(lab.sent("PUT", &format!("/events/{own}/respond")).is_empty());
}

/// The one creation the mock took: the fields of "Planning", its attendees and its online meeting.
fn the_creation_went_out(lab: &Lab) {
    let posted = lab.sent("POST", "/calendars/default/events");
    assert_eq!(posted.len(), 1, "{posted:?}");
    let event = &posted[0]["calendarEvent"];
    assert_eq!(event["subject"], "Planning", "{event}");
    assert_eq!(event["location"], "Room 1", "{event}");
    assert_eq!(event["bodyContent"], "<div>Agenda</div><div>Notes</div>", "{event}");
    // local times, in the zone of the app (this process)
    let at = |key: &str| {
        event[key]
            .as_str()
            .unwrap_or_default()
            .get(..19)
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(at("startTime"), "2026-11-02T10:00:00", "{event}");
    assert_eq!(at("endTime"), "2026-11-02T10:45:00", "{event}");
    assert!(
        posted[0]["schedulingServiceEvent"]["links"]["join"].is_string(),
        "{posted:?}"
    );
    let invited: Vec<(&str, &str)> = event["attendees"]
        .as_array()
        .unwrap_or_else(|| panic!("{event}"))
        .iter()
        .filter(|attendee| attendee["type"] != "Organizer")
        .map(|attendee| {
            (
                attendee["address"].as_str().unwrap_or_default(),
                attendee["type"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        invited,
        [
            ("avery@example.com", "Required"),
            ("riley@example.com", "Required"),
            ("casey@example.com", "Optional"),
        ]
    );
}

/// "Planning" as `calendar show` reads it back.
fn it_reads_back(lab: &Lab) {
    let shown = lab.ctl(&["--json", "calendar", "show", "AAMkMadeUpCreated"]).json();
    assert_eq!(shown["subject"], "Planning", "{shown}");
    assert_eq!(shown["response"], "organizer", "{shown}");
    assert_eq!(shown["body"], "Agenda\nNotes", "{shown}");
    assert!(
        shown["join_url"]
            .as_str()
            .is_some_and(|link| link.starts_with("https://teams.microsoft.com/l/meetup-join/")),
        "{shown}"
    );
    let addresses: Vec<(&str, bool)> = shown["attendees"]
        .as_array()
        .unwrap_or_else(|| panic!("{shown}"))
        .iter()
        .map(|attendee| {
            (
                attendee["address"].as_str().unwrap_or_default(),
                attendee["optional"].as_bool().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        addresses,
        [
            ("avery@example.com", false),
            ("riley@example.com", false),
            ("casey@example.com", true),
        ],
        "{shown}"
    );
}

#[test]
fn a_person_creates_a_teams_meeting_with_attendees_and_reads_it_back() {
    let lab = Lab::start();
    let created = lab
        .ctl(&[
            "--json",
            "calendar",
            "create",
            "--title",
            "Planning",
            "--start",
            "2026-11-02T10:00",
            "--duration",
            "45",
            "--attendee",
            "avery@example.com,riley@example.com",
            "--optional",
            "casey@example.com",
            "--location",
            "Room 1",
            "--body",
            "Agenda\nNotes",
            "--teams-meeting",
        ])
        .json();
    assert_eq!(created["action"], "created", "{created}");
    assert_eq!(created["id"], "AAMkMadeUpCreated", "{created}");
    assert_eq!(created["event"]["subject"], "Planning", "{created}");
    assert_eq!(created["event"]["online"], true, "{created}");

    the_creation_went_out(&lab);
    it_reads_back(&lab);

    let error = refused(&lab.ctl(&[
        "--json",
        "calendar",
        "create",
        "--start",
        "2026-11-02T10:00",
        "--attendee",
        "avery",
    ]));
    assert_eq!(error["code"], "bad_request", "{error}");
    assert_eq!(
        lab.sent("POST", "/calendars/default/events").len(),
        1,
        "nothing more went out"
    );
}

#[test]
fn a_person_cancels_an_own_meeting_its_series_and_deletes_an_event_for_nobody() {
    let lab = Lab::start();
    let id = lab.id_of("Code review");

    let cancelled = lab
        .ctl(&["--json", "calendar", "cancel", &id, "--note", "Moved to Friday"])
        .json();
    assert_eq!(
        cancelled,
        json!({"kind": "event_written", "action": "cancelled", "id": id})
    );
    assert_eq!(
        lab.sent("PUT", &format!("/events/{id}/cancel")),
        [json!({"conversationId": "19:meeting_MadeUpMeeting05@thread.v2", "cancellationMessage": "Moved to Friday"})]
    );
    let gone = refused(&lab.ctl(&["--json", "calendar", "show", &id]));
    assert_eq!(gone["code"], "unknown_event", "{gone}");
    assert!(!lab.ids_of("Code review").contains(&id));
    let later = lab.later_id_of("Code review");
    let run = lab.ctl(&["calendar", "cancel", &later, "--series"]);
    assert_eq!(run.text(), format!("cancelled {REVIEW_SERIES}\n"));
    assert_eq!(
        lab.sent("PUT", &format!("/events/{REVIEW_SERIES}/cancel")),
        [json!({"conversationId": "19:meeting_MadeUpMeeting05@thread.v2"})]
    );

    let bare = json!({
        "objectId": BARE, "subject": "Quiet time", "startTime": "2026-11-02T10:00:00.0000000Z",
        "endTime": "2026-11-02T11:00:00.0000000Z", "eventType": "Single", "isOrganizer": true,
        "myResponseType": "Organizer", "organizerName": "Lab Account A", "organizerAddress": "a@example.com",
        "attendees": [],
    });
    lab.runtime
        .block_on(lab.mock.answer_next("GET", &format!("/events/{BARE}"), 200, &bare));
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", BARE, "--series"]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (&json!("not_offered"), &json!("Quiet time is no part of a series"))
    );
    assert_eq!(lab.calendar_writes(), 2);
    lab.runtime
        .block_on(lab.mock.answer_next("GET", &format!("/events/{BARE}"), 200, &bare));
    let deleted = lab.ctl(&["--json", "calendar", "cancel", BARE]).json();
    assert_eq!(deleted["action"], "deleted", "{deleted}");
    assert_eq!(lab.sent("DELETE", &format!("/events/{BARE}")).len(), 1);
}

#[test]
fn a_cancel_of_another_organizer_s_meeting_is_refused_and_sends_nothing() {
    let lab = Lab::start();
    let id = lab.id_of("Weekly sync");
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", &id, "--note", "No"]));
    assert_eq!(error["code"], "not_offered", "{error}");
    assert_eq!(
        error["message"],
        format!(
            "Avery Example organizes Weekly sync: only the organizer cancels it. `ngteamsctl calendar respond {id} \
             decline` declines it"
        )
    );
    let run = lab.ctl(&["calendar", "cancel", &id]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(
        run.stderr
            .starts_with("ngteamsctl: not_offered: Avery Example organizes Weekly sync"),
        "{run:?}"
    );
    assert_eq!(lab.calendar_writes(), 0);
}

/// A made-up event of Jordan Sample's series, with `kind`, `id` and whether it is cancelled.
fn standup(kind: &str, id: &str, cancelled: bool) -> Value {
    let mut event = json!({
        "objectId": id, "subject": "Team standup", "startTime": "2026-11-02T10:00:00.0000000Z",
        "endTime": "2026-11-02T10:15:00.0000000Z", "eventType": kind, "isCancelled": cancelled,
        "isOrganizer": false, "myResponseType": "Accepted", "organizerName": "Jordan Sample",
        "organizerAddress": "someone@example.com",
        "attendees": [{"name": "Jordan Sample", "address": "someone@example.com"},
                      {"name": "Lab Account A", "address": "a@example.com"}],
    });
    if kind == "Occurrence" {
        event["seriesMasterId"] = json!(STANDUP_SERIES);
    }
    event
}

const STANDUP: &str = "AAMkMadeUpStandupOccurrence";
const STANDUP_SERIES: &str = "AAMkMadeUpSeriesgone";

#[test]
fn a_series_of_another_organizer_is_removed_by_its_master_s_state_only() {
    let lab = Lab::start();
    let answer = |id: &str, event: &Value| {
        lab.runtime
            .block_on(lab.mock.answer_next("GET", &format!("/events/{id}"), 200, event));
    };

    answer(STANDUP, &standup("Occurrence", STANDUP, true));
    answer(STANDUP_SERIES, &standup("RecurringMaster", STANDUP_SERIES, false));
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", STANDUP, "--series"]));
    assert_eq!(error["code"], "not_offered", "{error}");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("Jordan Sample organizes Team standup")),
        "{error}"
    );
    assert_eq!(lab.calendar_writes(), 0);

    answer(STANDUP, &standup("Occurrence", STANDUP, false));
    answer(STANDUP_SERIES, &standup("RecurringMaster", STANDUP_SERIES, true));
    let deleted = lab.ctl(&["--json", "calendar", "cancel", STANDUP, "--series"]).json();
    assert_eq!(
        deleted,
        json!({"kind": "event_written", "action": "deleted", "id": STANDUP_SERIES})
    );
    assert_eq!(lab.sent("DELETE", &format!("/events/{STANDUP_SERIES}")).len(), 1);
    assert_eq!(lab.calendar_writes(), 1);

    answer(STANDUP, &standup("Occurrence", STANDUP, true));
    lab.runtime
        .block_on(lab.mock.refuse_next("GET", &format!("/events/{STANDUP_SERIES}"), 404));
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", STANDUP, "--series"]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (
            &json!("unknown_event"),
            &json!(format!(
                "the series of {STANDUP} couldn't be read (the calendar has no such event)"
            ))
        )
    );
    assert_eq!(lab.calendar_writes(), 1);
}

#[test]
fn an_unknown_event_is_neither_answered_nor_cancelled() {
    let lab = Lab::start();
    for args in [
        &["--json", "calendar", "respond", "AAMkNoSuchEvent", "accept"][..],
        &["--json", "calendar", "cancel", "AAMkNoSuchEvent"],
        &["--json", "calendar", "respond", " ", "decline"],
    ] {
        let error = refused(&lab.ctl(args));
        assert_eq!(error["code"], "unknown_event", "{args:?}: {error}");
    }
    assert_eq!(lab.calendar_writes(), 0);
}

#[test]
fn the_read_only_app_refuses_each_calendar_write_and_sends_nothing() {
    let lab = Lab::start_with(true);
    for args in [
        &["--json", "calendar", "respond", "AAMkMadeUpAny", "accept"][..],
        &[
            "--json",
            "calendar",
            "create",
            "--title",
            "Planning",
            "--start",
            "2026-11-02T10:00",
        ],
        &["--json", "calendar", "cancel", "AAMkMadeUpAny", "--note", "No"],
    ] {
        let error = refused(&lab.ctl(args));
        assert_eq!(error["code"], "refused_read_only", "{args:?}: {error}");
        assert_eq!(error["message"], "the read-only app writes nothing", "{args:?}");
    }
    assert_eq!(lab.calendar_writes(), 0);
}

impl Lab {
    /// The ids of this week's events called `subject`, in the order the calendar lists them.
    fn ids_of(&self, subject: &str) -> Vec<String> {
        self.week()
            .iter()
            .filter(|event| event["subject"] == subject)
            .filter_map(|event| event["id"].as_str().map(str::to_owned))
            .collect()
    }

    /// The id of `subject` in the week after this one.
    fn later_id_of(&self, subject: &str) -> String {
        let from = (0..7).fold(local_today(), |day, _| day.succ_opt().unwrap());
        let to = (0..6).fold(from, |day, _| day.succ_opt().unwrap());
        let rows = self.days(&from.format("%Y-%m-%d").to_string(), &to.format("%Y-%m-%d").to_string());
        rows.iter()
            .find(|row| row["subject"] == subject)
            .and_then(|row| row["id"].as_str())
            .unwrap_or_else(|| panic!("no {subject} next week: {rows:?}"))
            .to_owned()
    }

    /// The `--json` rows of `calendar` from `from` to `to`.
    fn days(&self, from: &str, to: &str) -> Vec<Value> {
        let answer = self.ctl(&["--json", "calendar", "--from", from, "--to", to]).json();
        answer["events"]
            .as_array()
            .unwrap_or_else(|| panic!("no events: {answer}"))
            .clone()
    }

    /// The `--json` answer of `calendar show <id>`.
    fn show(&self, id: &str) -> Value {
        self.ctl(&["--json", "calendar", "show", id]).json()
    }

    /// The next answer to `method` of a path that ends with `end`: a body too large to read, so the outcome of a
    /// write is not known.
    fn too_large_next(&self, method: &str, end: &str) {
        self.runtime.block_on(
            self.mock.mount(
                wiremock::Mock::given(wiremock::matchers::method(method))
                    .and(wiremock::matchers::path_regex(format!("{}$", regex_escape(end))))
                    .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(vec![b' '; 5 * 1024 * 1024]))
                    .up_to_n_times(1)
                    .with_priority(1),
            ),
        );
    }
}

fn regex_escape(text: &str) -> String {
    text.chars()
        .flat_map(|letter| {
            let special = !letter.is_ascii_alphanumeric() && letter != '/';
            special.then_some('\\').into_iter().chain(std::iter::once(letter))
        })
        .collect()
}

#[test]
fn a_later_show_gives_each_new_answer_for_the_occurrence_and_the_series() {
    let lab = Lab::start();
    let syncs = lab.ids_of("Weekly sync");
    assert!(syncs.len() >= 2, "{syncs:?}");
    let (first, other) = (syncs[0].as_str(), syncs[1].as_str());
    assert_eq!(lab.show(first)["response"], "tentative");

    for (answer, shown) in [
        ("accept", "accepted"),
        ("decline", "declined"),
        ("tentative", "tentative"),
    ] {
        let run = lab.ctl(&["calendar", "respond", first, answer, "--note", "Made-up note"]);
        assert_eq!(run.text(), format!("{shown} {first}\n"));
        assert_eq!(lab.show(first)["response"], shown, "after {answer}");
    }
    let quiet = lab
        .ctl(&["--json", "calendar", "respond", first, "decline", "--no-send"])
        .json();
    assert_eq!(quiet["action"], "declined", "{quiet}");
    let run = lab.ctl(&["calendar", "show", first]);
    assert_eq!(values(run.text(), "response"), ["declined"]);

    let series = lab
        .ctl(&["--json", "calendar", "respond", other, "accept", "--series"])
        .json();
    assert_eq!(
        series,
        json!({"kind": "event_written", "action": "accepted", "id": "AAMkMadeUpSeriessync"})
    );
    assert_eq!(lab.show("AAMkMadeUpSeriessync")["response"], "accepted");
    assert_eq!(lab.show(other)["response"], "accepted");
}

/// A channel's meeting that the account scheduled, made up.
fn channel_meeting() -> Value {
    json!({
        "objectId": CHANNEL_MEETING, "subject": "Channel review", "startTime": "2026-11-02T10:00:00.0000000Z",
        "endTime": "2026-11-02T10:30:00.0000000Z", "eventType": "Single", "isOrganizer": false,
        "myResponseType": "NotResponded", "iCalUID": "040000008200E00074C5B7101A82E008",
        "skypeTeamsData": json!({"cid": "19:MadeUpChannel@thread.tacv2", "uid": LAB_A}).to_string(),
    })
}

const CHANNEL_MEETING: &str = "AAMkMadeUpChannelMeeting";

#[test]
fn an_answer_to_a_cancelled_event_a_channel_meeting_or_a_single_event_s_series_is_refused() {
    let lab = Lab::start();
    let lookback = lab.id_of("Canceled: Engineering lookback");
    let error = refused(&lab.ctl(&["--json", "calendar", "respond", &lookback, "accept"]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (
            &json!("not_offered"),
            &json!("Canceled: Engineering lookback is cancelled: it takes no answer")
        )
    );
    let run = lab.ctl(&["calendar", "respond", &lookback, "decline", "--no-send"]);
    assert_eq!(run.code, 1, "{run:?}");
    assert_eq!(
        run.stderr,
        "ngteamsctl: not_offered: Canceled: Engineering lookback is cancelled: it takes no answer\n"
    );

    let answer = || {
        lab.runtime.block_on(lab.mock.answer_next(
            "GET",
            &format!("/events/{CHANNEL_MEETING}"),
            200,
            &channel_meeting(),
        ));
    };
    answer();
    let error = refused(&lab.ctl(&["--json", "calendar", "respond", CHANNEL_MEETING, "tentative"]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (
            &json!("not_offered"),
            &json!("you organize Channel review: only its attendees answer it")
        )
    );
    answer();
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", CHANNEL_MEETING]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (
            &json!("not_offered"),
            &json!("Channel review is a channel's meeting: cancel it in the app, from its channel's calendar")
        )
    );

    let all_hands = lab.id_of("Product all hands");
    let error = refused(&lab.ctl(&["--json", "calendar", "respond", &all_hands, "accept", "--series"]));
    assert_eq!(
        (&error["code"], &error["message"]),
        (
            &json!("not_offered"),
            &json!("Product all hands is no part of a series")
        )
    );
    assert_eq!(lab.calendar_writes(), 0);
}

/// The local time (`YYYY-MM-DDTHH:MM:SS`) of `key` in `event`, as the form wrote it.
fn local(event: &Value, key: &str) -> String {
    event[key]
        .as_str()
        .unwrap_or_default()
        .get(..19)
        .unwrap_or_default()
        .to_owned()
}

/// The ids of `rows`.
fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().filter_map(|row| row["id"].as_str()).collect()
}

/// "Retro" made with `--end`, then found in `calendar`.
fn creates_with_an_end(lab: &Lab) {
    let posted = |index: usize| lab.sent("POST", "/calendars/default/events")[index]["calendarEvent"].clone();
    let run = lab.ctl(&[
        "calendar",
        "create",
        "--title",
        "Retro",
        "--start",
        "2026-11-03T15:00",
        "--end",
        "2026-11-03T16:30",
    ]);
    let text = run.text();
    assert!(text.starts_with("created AAMkMadeUpCreated\n"), "{text}");
    assert_eq!(values(text, "subject"), ["Retro"]);
    let event = posted(0);
    assert_eq!(
        (local(&event, "startTime"), local(&event, "endTime")),
        ("2026-11-03T15:00:00".to_owned(), "2026-11-03T16:30:00".to_owned()),
        "{event}"
    );
    let rows = lab.days("2026-11-03", "2026-11-03");
    let retro = rows
        .iter()
        .find(|row| row["id"] == "AAMkMadeUpCreated")
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!(retro["subject"], "Retro", "{retro}");
    assert_eq!(
        retro["end"].as_i64().unwrap_or_default() - retro["start"].as_i64().unwrap_or_default(),
        90 * 60_000,
        "{retro}"
    );
}

/// "Offsite" made all day over three days, then found in `calendar` and `calendar show`.
fn creates_all_day_over_days(lab: &Lab) {
    let posted = |index: usize| lab.sent("POST", "/calendars/default/events")[index]["calendarEvent"].clone();
    let offsite = lab
        .ctl(&[
            "--json",
            "calendar",
            "create",
            "--title",
            "Offsite",
            "--all-day",
            "--start",
            "2026-11-09",
            "--end",
            "2026-11-11",
        ])
        .json();
    assert_eq!(offsite["id"], "AAMkMadeUpCreated2", "{offsite}");
    assert_eq!(offsite["event"]["all_day"], true, "{offsite}");
    let event = posted(1);
    assert_eq!(event["isAllDayEvent"], true, "{event}");
    assert_eq!(
        (local(&event, "startTime"), local(&event, "endTime")),
        ("2026-11-09T00:00:00".to_owned(), "2026-11-12T00:00:00".to_owned()),
        "{event}"
    );
    let shown = lab.show("AAMkMadeUpCreated2");
    assert_eq!(
        (&shown["subject"], &shown["all_day"]),
        (&json!("Offsite"), &json!(true))
    );
    assert!(ids(&lab.days("2026-11-09", "2026-11-11")).contains(&"AAMkMadeUpCreated2"));
}

/// "Book club" made as a weekly series with `--until`, then read with `calendar show`.
fn creates_a_series_until(lab: &Lab) {
    let posted = |index: usize| lab.sent("POST", "/calendars/default/events")[index]["calendarEvent"].clone();
    let club = lab
        .ctl(&[
            "--json",
            "calendar",
            "create",
            "--title",
            "Book club",
            "--start",
            "2026-11-04T12:00",
            "--repeat",
            "weekly",
            "--until",
            "2026-12-30",
        ])
        .json();
    assert_eq!(club["id"], "AAMkMadeUpCreated3", "{club}");
    let event = posted(2);
    assert_eq!(event["eventType"], "RecurringMaster", "{event}");
    assert_eq!(
        event["eventRecurrencePattern"],
        json!({"patternType": 2, "weekly": {"interval": 1, "daysOfTheWeek": [3]}})
    );
    assert_eq!(
        local(&event["eventRecurrenceRange"], "endDate"),
        "2026-12-30T00:00:00",
        "{event}"
    );
    let shown = lab.show("AAMkMadeUpCreated3");
    assert_eq!(
        (&shown["subject"], &shown["recurrence"]),
        (
            &json!("Book club"),
            &json!("Occurs every Wednesday starting 11/4/2026 until 12/30/2026")
        )
    );
}

#[test]
fn a_person_creates_events_with_an_end_over_several_days_and_as_a_series_and_finds_them() {
    let lab = Lab::start();
    creates_with_an_end(&lab);
    creates_all_day_over_days(&lab);
    creates_a_series_until(&lab);
}

#[test]
fn bad_times_are_refused_and_nothing_goes_out() {
    let lab = Lab::start();
    for times in [
        &["--start", "tomorrow"][..],
        &["--start", "2026-11-02 10:00"],
        &["--start", "2026-11-02T10:00", "--end", "2026-11-02T09:30"],
        &["--start", "2026-11-02T10:00", "--end", "2026-11-02T10:00"],
        &["--start", "2026-11-02T10:00", "--end", "2026-11-02T25:00"],
        &["--start", "2026-11-02T10:00", "--duration", "0"],
        &["--all-day", "--start", "2026-11-02T10:00"],
        &["--all-day", "--start", "2026-11-05", "--end", "2026-11-04"],
        &[
            "--start",
            "2026-11-02T10:00",
            "--repeat",
            "daily",
            "--until",
            "2026-11-01",
        ],
    ] {
        let args: Vec<&str> = ["calendar", "create", "--title", "Bad"]
            .into_iter()
            .chain(times.iter().copied())
            .collect();
        let run = lab.ctl(&args);
        assert_eq!(run.code, 2, "a usage error: {times:?}: {run:?}");
        assert!(run.stderr.starts_with("ngteamsctl: "), "{times:?}: {run:?}");
        assert!(
            !run.stderr.contains("bad_request"),
            "told before the app: {times:?}: {run:?}"
        );
        let alone = ngteamsctl(&lab.cx, &lab.socket.with_file_name("nobody.sock"), &args);
        assert_eq!(
            (alone.code, &alone.stderr),
            (2, &run.stderr),
            "no app needed: {times:?}"
        );
    }
    assert_eq!(lab.calendar_writes(), 0);
}

#[test]
fn an_unknown_outcome_is_told_and_never_sent_again() {
    let lab = Lab::start();
    let id = lab.id_of("Weekly sync");
    let respond = format!("/events/{id}/respond");
    lab.too_large_next("PUT", &respond);
    let error = refused(&lab.ctl(&["--json", "calendar", "respond", &id, "accept"]));
    assert_eq!(error["code"], "outcome_unknown", "{error}");
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("may have been saved"), "{error}");
    assert!(message.contains("calendar show"), "{error}");

    lab.too_large_next("POST", "/calendars/default/events");
    let run = lab.ctl(&[
        "calendar",
        "create",
        "--title",
        "Planning",
        "--start",
        "2026-11-02T10:00",
    ]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.starts_with("ngteamsctl: outcome_unknown: "), "{run:?}");

    let review = lab.id_of("Code review");
    let cancel = format!("/events/{review}/cancel");
    lab.too_large_next("PUT", &cancel);
    let error = refused(&lab.ctl(&["--json", "calendar", "cancel", &review, "--note", "Moved"]));
    assert_eq!(error["code"], "outcome_unknown", "{error}");

    for _ in 0..3 {
        assert_eq!(lab.show(&id)["id"], id.as_str());
        lab.cx.run_until_parked();
    }
    assert_eq!(lab.sent("PUT", &respond).len(), 1, "the answer went once");
    assert_eq!(
        lab.sent("POST", "/calendars/default/events").len(),
        1,
        "the creation went once"
    );
    assert_eq!(lab.sent("PUT", &cancel).len(), 1, "the cancellation went once");
}

#[test]
fn a_cancelled_series_and_a_deleted_event_are_gone() {
    let lab = Lab::start();
    let review = lab.id_of("Code review");
    let run = lab.ctl(&["calendar", "cancel", &review, "--series", "--note", "No more reviews"]);
    assert_eq!(run.text(), format!("cancelled {REVIEW_SERIES}\n"));
    for id in [review.as_str(), REVIEW_SERIES] {
        let error = refused(&lab.ctl(&["--json", "calendar", "show", id]));
        assert_eq!(error["code"], "unknown_event", "{id}: {error}");
    }
    let week = lab.week();
    assert!(week.iter().all(|row| row["subject"] != "Code review"), "{week:?}");

    let focus = lab
        .ctl(&[
            "--json",
            "calendar",
            "create",
            "--title",
            "Focus",
            "--start",
            "2026-11-05T09:00",
        ])
        .json();
    assert_eq!(focus["id"], "AAMkMadeUpCreated", "{focus}");
    let run = lab.ctl(&["calendar", "cancel", "AAMkMadeUpCreated"]);
    assert_eq!(run.text(), "deleted AAMkMadeUpCreated\n");
    let error = refused(&lab.ctl(&["--json", "calendar", "show", "AAMkMadeUpCreated"]));
    assert_eq!(error["code"], "unknown_event", "{error}");
    assert!(!ids(&lab.days("2026-11-05", "2026-11-05")).contains(&"AAMkMadeUpCreated"));
}
