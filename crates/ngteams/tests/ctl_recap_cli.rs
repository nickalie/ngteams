//! QA of task 1043: a person reads a meeting's recap and its transcripts with `ngteamsctl calendar recap`,
//! `calendar transcript`, `recap` and `transcript`, against the running app. Each `ngteamsctl` run is a process of its
//! own: this test binary started again, which runs `teams_ctl::cli` as the `ngteamsctl` binary does. The app runs in
//! this process, lab account a's engine on the mock's middle tier (`teams-mock`, loopback only), its MCPS and the
//! personal site of the transcripts answered by the test's own synthetic answers.
//!
//! - **a recap**: a meeting with a recording and its transcript, by its event and by its chat, as text and as `--json`;
//!   the AI summary kept on this computer for its recording; the files shared in the chat (not its links) and a
//!   recording still being saved.
//! - **a transcript**: the same meeting's transcript as timed lines with the speaker, all parts and `--part`.
//! - **none**: a meeting that left nothing answers no parts and no transcript, not an error.
//! - **errors**: an unknown event is `unknown_event`, an event with no Teams meeting `no_meeting`, an unknown chat
//!   `unknown_chat`, a part that isn't one `bad_request`.
//! - **a failed service**: a recap read that fails is `engine`. A transcript read that fails marks its part `unread`,
//!   and with `--part` it is an error that names the part. With captions saved on this computer, a recap read that
//!   fails still gives them (`teams_unread`), in the recap and in the transcript.
//! - **QA round 1** (task 1111): a meeting in two parts, Teams' transcript and captions saved on this computer, the same
//!   by its event and by its chat, all parts and each part, `--part 0` and a part that isn't one; a transcript of
//!   several speakers too large for the socket's line, cut, and its part alone whole; the exit codes of an unknown
//!   event, an unknown chat and no app, as the other reads give them; a meeting with no recap by its event; a slow
//!   read past the client's own wait and one past the app's bound; a group call's transcript that is `unavailable`.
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
use std::time::{Duration, Instant};

use clap::Parser as _;
use ctl_support::{WAIT, pump_until_done, quit};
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
use teams_core::{CallFloor, Outbox, TranscriptWrite};
use teams_ctl::cli::{self, Cli};
use teams_ctl::codec::MAX_LINE;
use teams_ctl::path::Env;
use teams_ctl::protocol::local_today;
use teams_ctl::render::{CUT, NO_FILES, NO_PARTS, NO_TRANSCRIPT, PART_UNREAD, SAVING, TEAMS_UNREAD, UNAVAILABLE};
use teams_mock::{CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, MIDDLE_TIER_BASE, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::{Store, TranscriptLine};
use teams_ui::bus::BusError;
use teams_ui::local_ai::{Backend, Model};
use teams_ui::recap_summary::{Made, Point, SUMMARY_DIR, Step, Summary, Topic, file_of};
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, ResponseTemplate};

/// The JSON array of arguments that makes this binary run as `ngteamsctl`.
const CHILD_ARGS: &str = "CTL_RECAP_CLI_ARGS";
/// The files the child writes its stdout and its stderr in.
const CHILD_OUT: &str = "CTL_RECAP_CLI_OUT";
const CHILD_ERR: &str = "CTL_RECAP_CLI_ERR";
/// The name of the test that is the child.
const CHILD_TEST: &str = "ngteamsctl_child";

const UPN: &str = "bot-a@lab.example.test";
const MCPS: &str = "https://teams.microsoft.com/api/mcps/amer";
/// "Product all hands": its event's meeting chat (the mock's calendar names it by the event's place in its week).
const ALL_HANDS: &str = "Product all hands";
const ALL_HANDS_CHAT: &str = "19:meeting_MadeUpMeeting02@thread.v2";
/// "Design crit": its chat is in the chat list too, by that title.
const CRIT: &str = "Design crit";
const CRIT_CHAT: &str = "19:meeting_MadeUpMeeting14@thread.v2";
const RECORDING: &str = "https://contoso-my.sharepoint.com/:v:/g/personal/made_up_user_contoso_test/MadeUpRecording01";
const TRANSCRIPT: &str = "https://contoso-my.sharepoint.com/personal/made_up_user_contoso_test/_api/v2.1/drives/b!madeup/items/ITEM1/versions/current/media/transcripts/t1/content";
const VTT_PATH: &str =
    "/personal/made_up_user_contoso_test/_api/v2.1/drives/b!madeup/items/ITEM1/media/transcripts/t1/streamContent";
/// The sharing link of the file shared in "Design crit".
const AGENDA: &str = "https://madeup-my.sharepoint.com/:b:/g/personal/lab_b/agenda";
/// 2026-11-20T10:00:00Z and 45 minutes later, as .NET ticks.
const START_TICKS: &str = "639307656000000000";
const END_TICKS: &str = "639307683000000000";
const VTT: &str = "WEBVTT\n\n\
    u1-0\n00:00:01.000 --> 00:00:03.500\n<v Avery Example>Made-up words to start.</v>\n\n\
    u2-0\n00:01:05.000 --> 00:01:07.000\n<v Riley Placeholder>A made-up answer.</v>\n";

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

    /// The error of a `--json` run that failed: its code and its message.
    fn error(&self) -> (String, String) {
        assert_eq!(self.code, 1, "{self:?}");
        let line: Value = serde_json::from_str(&self.stdout).unwrap_or_else(|error| panic!("{error}: {self:?}"));
        let error = &line["error"];
        (
            error["code"].as_str().unwrap_or_default().to_owned(),
            error["message"].as_str().unwrap_or_default().to_owned(),
        )
    }
}

/// An `ngteamsctl` process that runs, and the files it writes its output in.
struct Child {
    thread: std::thread::JoinHandle<std::process::Output>,
    logs: tempfile::TempDir,
}

/// Starts `ngteamsctl <args>` against `socket`.
fn spawn(socket: &Path, args: &[&str]) -> Child {
    let logs = tempfile::tempdir().unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD_TEST, "--ignored", "--test-threads=1", "--quiet"])
        .current_dir(logs.path())
        .env_clear()
        .envs(std::env::var_os("LLVM_PROFILE_FILE").map(|value| ("LLVM_PROFILE_FILE", value)))
        .env(CHILD_ARGS, serde_json::to_string(args).unwrap())
        .env(CHILD_OUT, logs.path().join("out"))
        .env(CHILD_ERR, logs.path().join("err"))
        .env("NGTEAMS_CTL_SOCKET", socket)
        .env("HOME", logs.path())
        .env("XDG_RUNTIME_DIR", logs.path())
        .env("TZ", "UTC");
    let thread = std::thread::spawn(move || command.output().unwrap());
    Child { thread, logs }
}

/// What `child`, which ran `args` and ended, printed and how it exited.
fn finish(child: Child, args: &[&str]) -> Run {
    let output = child.thread.join().unwrap();
    assert!(
        output.status.code() != Some(101),
        "ngteamsctl {args:?} panicked: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: std::fs::read_to_string(child.logs.path().join("out")).unwrap_or_default(),
        stderr: std::fs::read_to_string(child.logs.path().join("err")).unwrap_or_default(),
    }
}

fn echo(args: &[&str], run: &Run) {
    println!(
        "$ ngteamsctl {}\nexit {}\n{}{}",
        args.join(" "),
        run.code,
        run.stdout,
        run.stderr
    );
}

/// `ngteamsctl <args>` against `socket`, while the test thread steps the app.
fn ngteamsctl(cx: &TestAppContext, socket: &Path, args: &[&str]) -> Run {
    let child = spawn(socket, args);
    pump_until_done(cx, &child.thread);
    let run = finish(child, args);
    echo(args, &run);
    run
}

/// [`ngteamsctl`] for an answer too large to echo: only its size is echoed.
fn ngteamsctl_quiet(cx: &TestAppContext, socket: &Path, args: &[&str]) -> Run {
    let child = spawn(socket, args);
    pump_until_done(cx, &child.thread);
    let run = finish(child, args);
    println!(
        "$ ngteamsctl {}\nexit {}\n<{} bytes on stdout>\n{}",
        args.join(" "),
        run.code,
        run.stdout.len(),
        run.stderr
    );
    run
}

/// [`ngteamsctl`] while the app's clock goes `step` forward at each step, so that the app's own time bounds come.
fn ngteamsctl_advancing(cx: &TestAppContext, socket: &Path, args: &[&str], step: Duration) -> Run {
    let child = spawn(socket, args);
    let start = Instant::now();
    while !child.thread.is_finished() {
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        assert!(start.elapsed() < WAIT, "the client wasn't answered in time");
        std::thread::sleep(Duration::from_millis(2));
    }
    let run = finish(child, args);
    echo(args, &run);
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

/// a's engine on the mock without a push channel or calling: its calendar read from the mock's middle tier, its
/// recaps from MCPS on the mock's origin.
fn a_engine(mock: &ChatServiceMock, store: &Path) -> EngineHandle {
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let origin = mock.origin();
    let http = || {
        HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)
            .unwrap()
            .with_middle_tier(MIDDLE_TIER_BASE)
            .unwrap()
            .with_mcps(MCPS)
            .unwrap()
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

/// Keeps captions of a call in `chat` as saved on this computer, as the recorder keeps them: one line by Lab B.
async fn save_captions(handle: &EngineHandle, chat: &str) {
    let at = 1_795_000_000_000;
    let id = handle
        .transcript(TranscriptWrite::Open {
            conversation: chat.to_owned(),
            title: Some(CRIT.to_owned()),
            at,
            rejoin_ms: 0,
        })
        .await
        .unwrap();
    let line = TranscriptLine {
        utterance: "made-up-utterance".to_owned(),
        speaker: Some(LAB_B.to_owned()),
        speaker_name: Some("Lab Account B".to_owned()),
        started_at: at + 2_000,
        ended_at: at + 4_000,
        text: "Made-up saved words.".to_owned(),
    };
    handle
        .transcript(TranscriptWrite::Lines { id, lines: vec![line] })
        .await
        .unwrap();
}

/// a's app on the mock, serving its control socket.
struct Lab {
    mock: ChatServiceMock,
    socket: PathBuf,
    cx: TestAppContext,
    runtime: tokio::runtime::Runtime,
    dir: tempfile::TempDir,
}

impl Lab {
    fn start() -> Self {
        Self::start_with(false)
    }

    /// The app, synced, the chat of "Design crit" in its chat list, with captions saved of a call in it when `saved`.
    fn start_with(saved: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        assert!(mock.add_meeting_chat(CRIT_CHAT, CRIT, &[LAB_B, LAB_A]));
        let dir = tempfile::tempdir().unwrap();
        let handle = {
            let _entered = runtime.enter();
            a_engine(&mock, &dir.path().join("a.sqlite"))
        };
        if saved {
            runtime.block_on(save_captions(&handle, CRIT_CHAT));
        }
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
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
        cx.run_until_parked();
        let lab = Self {
            mock,
            socket,
            cx,
            runtime,
            dir,
        };
        let synced = lab.ctl(&["sync"]);
        assert_eq!(synced.code, 0, "{synced:?}");
        lab
    }

    fn ctl(&self, args: &[&str]) -> Run {
        ngteamsctl(&self.cx, &self.socket, args)
    }

    fn ctl_quiet(&self, args: &[&str]) -> Run {
        ngteamsctl_quiet(&self.cx, &self.socket, args)
    }

    fn ctl_advancing(&self, args: &[&str]) -> Run {
        ngteamsctl_advancing(&self.cx, &self.socket, args, Duration::from_secs(1))
    }

    /// The id of the first event of this week called `subject`.
    fn id_of(&self, subject: &str) -> String {
        let today = local_today();
        let last = (0..6).fold(today, |day, _| day.succ_opt().unwrap());
        let (from, to) = (
            today.format("%Y-%m-%d").to_string(),
            last.format("%Y-%m-%d").to_string(),
        );
        let answer = self.ctl(&["--json", "calendar", "--from", &from, "--to", &to]).json();
        let week = answer["events"]
            .as_array()
            .unwrap_or_else(|| panic!("no events: {answer}"));
        week.iter()
            .find(|event| event["subject"] == subject)
            .and_then(|event| event["id"].as_str())
            .unwrap_or_else(|| panic!("no {subject} this week: {week:?}"))
            .to_owned()
    }

    /// MCPS answers each read of `chat`'s contents with `response`.
    fn contents(&self, chat: &str, response: ResponseTemplate) {
        let mock = Mock::given(method("GET"))
            .and(path_regex("^/api/mcps/amer/contents/?$"))
            .and(query_param("threadId", chat))
            .respond_with(response)
            .with_priority(1);
        self.runtime.block_on(self.mock.mount(mock));
    }

    /// The personal site answers each read of the transcript's `WebVTT` with `response`.
    fn transcript(&self, response: ResponseTemplate) {
        let mock = Mock::given(method("GET"))
            .and(path(VTT_PATH))
            .respond_with(response)
            .with_priority(1);
        self.runtime.block_on(self.mock.mount(mock));
    }

    /// "Product all hands" left a recording and its transcript.
    fn recorded(&self) {
        self.recorded_in(ALL_HANDS_CHAT);
    }

    /// The meeting of `chat` left a recording and its transcript.
    fn recorded_in(&self, chat: &str) {
        let metadata = json!({"callId": "made-up-call", "driveId": "b!madeup", "driveItemId": "ITEM1",
            "startTime": START_TICKS, "endTime": END_TICKS});
        let answer = json!({"resources": [
            {"type": "Recording", "location": RECORDING, "metadata": metadata},
            {"type": "TranscriptV2", "location": TRANSCRIPT, "metadata": metadata},
        ]});
        self.contents(chat, ResponseTemplate::new(200).set_body_json(answer));
        self.transcript(ResponseTemplate::new(200).set_body_string(VTT));
    }

    /// How many reads of the transcript's `WebVTT` the mock took.
    fn transcript_reads(&self) -> usize {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.url.path() == VTT_PATH)
            .count()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// Keeps an AI summary of the part with recording `key` in the lab's settings folder, as the Recap tab keeps one.
fn keep_summary(lab: &Lab, key: &str) -> Made {
    let made = Made {
        summary: Summary {
            purpose: "A made-up purpose.".to_owned(),
            takeaways: vec!["A made-up takeaway.".to_owned()],
            topics: vec![Topic {
                title: "Made-up topic".to_owned(),
                points: vec![Point {
                    text: "A made-up point.".to_owned(),
                    at: Some(5),
                }],
            }],
            next_steps: vec![Step {
                owner: Some("Lab Account B".to_owned()),
                text: "A made-up step.".to_owned(),
                at: None,
            }],
            questions: Vec::new(),
        },
        tool: Backend::ALL[0].key().to_owned(),
        model: Model::default(),
        made_at: 1_795_172_000_000,
        sections: 1,
    };
    let dir = lab.dir.path().join(SUMMARY_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(file_of(&dir, key), serde_json::to_vec(&made).unwrap()).unwrap();
    made
}

/// A message of Lab B's in "Design crit" that shares a file, one that shares a link, and a recording that stopped and
/// is not saved yet.
fn share_and_record(lab: &Lab) {
    let file = json!([{"@type": "http://schema.skype.com/File", "version": 2, "id": "f1",
        "baseUrl": "https://madeup-my.sharepoint.com/personal/lab_b/", "type": "pdf", "title": "Agenda.pdf",
        "state": "active", "objectUrl": "https://madeup-my.sharepoint.com/personal/lab_b/Documents/Agenda.pdf",
        "itemid": "f1", "fileName": "Agenda.pdf", "fileType": "pdf",
        "fileInfo": {"fileUrl": "https://madeup-my.sharepoint.com/personal/lab_b/Documents/Agenda.pdf",
            "siteUrl": "https://madeup-my.sharepoint.com/personal/lab_b/", "serverRelativeUrl": "",
            "shareUrl": AGENDA, "shareId": "s1"},
        "permissionScope": "users"}]);
    let from = (LAB_B, "Lab Account B");
    let shared = lab
        .mock
        .add_message_with(CRIT_CHAT, from, "RichText/Html", "<p>The agenda</p>", |message| {
            message["properties"] = json!({"files": file.to_string()});
        });
    assert!(shared.is_some());
    let link = "<p>Notes are on <a href=\"https://example.com/notes\">the wiki</a></p>";
    assert!(lab.mock.add_message(CRIT_CHAT, from, "RichText/Html", link).is_some());
    let stopped = format!(
        "<URIObject type=\"Video.2/CallRecording.1\"><RecordingStatus status=\"ChunkFinished\" code=\"202\" />\
         <Title>{CRIT}</Title><RecordingContent contentTypes=\"Recording+Transcript\" duration=\"0:02:00.0\">\
         </RecordingContent></URIObject>"
    );
    assert!(
        lab.mock
            .add_message(CRIT_CHAT, from, "RichText/Media_CallRecording", &stopped)
            .is_some()
    );
    let synced = lab.ctl(&["sync"]);
    assert_eq!(synced.code, 0, "{synced:?}");
}

#[test]
fn a_person_reads_a_recorded_meeting_s_recap_by_its_event_and_by_its_chat() {
    let lab = Lab::start();
    lab.recorded();
    let id = lab.id_of(ALL_HANDS);

    let recap = lab.ctl(&["--json", "calendar", "recap", &id]).json();
    assert_eq!(recap["kind"], "recap", "{recap}");
    assert_eq!(recap["chat"], ALL_HANDS_CHAT, "{recap}");
    assert_eq!(recap["title"], ALL_HANDS, "{recap}");
    assert_eq!(
        recap["parts"],
        json!([{"part": 1, "start": 1_795_168_800_000_i64, "end": 1_795_171_500_000_i64, "recording": RECORDING,
            "link": RECORDING, "transcript": "teams"}]),
        "{recap}"
    );
    assert_eq!(recap["files"], json!([]), "{recap}");
    assert!(recap.get("teams_unread").is_none(), "{recap}");

    let text = lab.ctl(&["calendar", "recap", &id]);
    let text = text.text();
    assert!(
        text.starts_with(&format!("title: {ALL_HANDS}\nchat:  {ALL_HANDS_CHAT}\n\n")),
        "{text}"
    );
    assert!(
        text.contains("1     2026-11-20 10:00  2026-11-20 10:45  teams       "),
        "{text}"
    );
    assert!(text.contains(RECORDING), "{text}");
    assert!(text.ends_with(&format!("\n{NO_FILES}\n")), "{text}");

    the_kept_summary_follows(&lab, &id);

    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": [
            {"type": "Recording", "location": RECORDING, "metadata": {"driveItemId": "ITEM2"}},
        ]})),
    );
    for named in [CRIT, CRIT_CHAT, "design CRIT"] {
        let recap = lab.ctl(&["--json", "recap", named]).json();
        assert_eq!(
            (recap["chat"].clone(), recap["title"].clone()),
            (json!(CRIT_CHAT), json!(CRIT)),
            "{recap}"
        );
        assert_eq!(recap["parts"][0]["transcript"], "none", "{recap}");
        assert_eq!(recap["parts"][0]["recording"], RECORDING, "{recap}");
    }
}

/// The recap of the event `id` gives the summary kept for its part, and shows it after the tables.
fn the_kept_summary_follows(lab: &Lab, id: &str) {
    let made = keep_summary(lab, RECORDING);
    let recap = lab.ctl(&["--json", "calendar", "recap", id]).json();
    assert_eq!(
        recap["parts"][0]["summary"],
        json!({"purpose": "A made-up purpose.", "takeaways": ["A made-up takeaway."],
            "topics": [{"title": "Made-up topic", "points": ["A made-up point."]}],
            "next_steps": [{"owner": "Lab Account B", "text": "A made-up step."}],
            "made_with": made.made_with(), "made_at": 1_795_172_000_000_i64}),
        "{recap}"
    );
    let text = lab.ctl(&["calendar", "recap", id]);
    assert!(
        text.text().contains("\nMeeting purpose: A made-up purpose.\n"),
        "{text:?}"
    );
    assert!(text.text().contains("- Lab Account B: A made-up step.\n"), "{text:?}");
}

#[test]
fn a_recap_lists_the_files_shared_in_the_chat_and_a_recording_being_saved() {
    let lab = Lab::start();
    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": []})),
    );
    share_and_record(&lab);

    let recap = lab.ctl(&["--json", "recap", CRIT]).json();
    let files = recap["files"].as_array().unwrap_or_else(|| panic!("no files: {recap}"));
    assert_eq!(files.len(), 1, "only the file, not the link: {recap}");
    assert_eq!(
        (&files[0]["name"], &files[0]["url"], &files[0]["sender"]),
        (&json!("Agenda.pdf"), &json!(AGENDA), &json!("Lab Account B")),
        "{recap}"
    );
    assert!(files[0]["time"].as_i64().is_some_and(|time| time > 0), "{recap}");
    assert_eq!(recap["saving"], true, "{recap}");

    let text = lab.ctl(&["recap", CRIT]);
    assert!(text.text().contains(&format!("\n{SAVING}\n")), "{text:?}");
    assert!(
        text.text()
            .contains(&format!("  Lab Account B  Agenda.pdf  {AGENDA}\n")),
        "{text:?}"
    );
}

#[test]
fn a_person_reads_a_meeting_s_transcript_as_timed_lines_with_the_speaker() {
    let lab = Lab::start();
    lab.recorded();
    let id = lab.id_of(ALL_HANDS);

    let read = lab.ctl(&["--json", "calendar", "transcript", &id]).json();
    assert_eq!(read["kind"], "transcript", "{read}");
    assert_eq!(read["chat"], ALL_HANDS_CHAT, "{read}");
    assert_eq!(
        read["parts"],
        json!([{"part": 1, "start": 1_795_168_800_000_i64, "source": "teams", "lines": [
            {"at": 1_000, "end": 3_500, "speaker": "Avery Example", "text": "Made-up words to start."},
            {"at": 65_000, "end": 67_000, "speaker": "Riley Placeholder", "text": "A made-up answer."},
        ]}]),
        "{read}"
    );

    let run = lab.ctl(&["calendar", "transcript", &id, "--part", "1"]);
    assert_eq!(
        run.text(),
        format!(
            "title: {ALL_HANDS}\n\
             chat:  {ALL_HANDS_CHAT}\n\
             \n\
             part 1 (teams, 2026-11-20 10:00)\n\
             [00:00:01] Avery Example: Made-up words to start.\n\
             [00:01:05] Riley Placeholder: A made-up answer.\n"
        )
    );

    let (code, message) = lab
        .ctl(&["--json", "calendar", "transcript", &id, "--part", "2"])
        .error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("bad_request", "the recap has 1 part: it has no part 2")
    );
}

#[test]
fn a_meeting_that_left_nothing_answers_no_parts_and_no_transcript() {
    let lab = Lab::start();
    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": []})),
    );

    let recap = lab.ctl(&["--json", "recap", CRIT]).json();
    assert_eq!(
        recap,
        json!({"kind": "recap", "chat": CRIT_CHAT, "title": CRIT, "parts": [], "files": []})
    );
    let run = lab.ctl(&["recap", CRIT]);
    assert_eq!(
        run.text(),
        format!("title: {CRIT}\nchat:  {CRIT_CHAT}\n\n{NO_PARTS}\n\n{NO_FILES}\n")
    );

    let read = lab.ctl(&["--json", "transcript", CRIT]).json();
    assert_eq!(read["parts"], json!([]), "{read}");
    let run = lab.ctl(&["transcript", CRIT]);
    assert_eq!(
        run.text(),
        format!("title: {CRIT}\nchat:  {CRIT_CHAT}\n\n{NO_TRANSCRIPT}\n")
    );
    let (code, message) = lab.ctl(&["--json", "transcript", CRIT, "--part", "1"]).error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("bad_request", "the meeting left no recap: it has no part 1")
    );
}

#[test]
fn an_unknown_event_a_plain_event_and_an_unknown_chat_are_clear_errors() {
    let lab = Lab::start();

    for command in ["recap", "transcript"] {
        let (code, message) = lab.ctl(&["--json", "calendar", command, "AAMkNoSuchEvent"]).error();
        assert_eq!(
            (code.as_str(), message.as_str()),
            (
                "unknown_event",
                "no event AAMkNoSuchEvent in the calendar: `ngteamsctl calendar` lists them"
            )
        );
    }
    let run = lab.ctl(&["calendar", "recap", "AAMkNoSuchEvent"]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.starts_with("ngteamsctl: unknown_event: "), "{run:?}");

    let release = lab.id_of("Release day");
    let (code, message) = lab.ctl(&["--json", "calendar", "recap", &release]).error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("no_meeting", "Release day isn't a Teams meeting: it has no recap")
    );

    let (code, _) = lab.ctl(&["--json", "recap", "No such chat"]).error();
    assert_eq!(code, "unknown_chat");
}

#[test]
fn a_service_that_fails_is_an_engine_error_that_names_what_was_not_read() {
    let lab = Lab::start();
    lab.contents(CRIT_CHAT, ResponseTemplate::new(500));
    for command in ["recap", "transcript"] {
        let (code, message) = lab.ctl(&["--json", command, CRIT]).error();
        assert_eq!(
            (code, message),
            (
                "engine".to_owned(),
                format!("the recap of {CRIT_CHAT} couldn't be read: try again")
            )
        );
    }
    let run = lab.ctl(&["recap", CRIT]);
    assert_eq!(run.code, 1, "{run:?}");
    assert!(run.stderr.starts_with("ngteamsctl: engine: the recap of "), "{run:?}");

    let metadata = json!({"driveItemId": "ITEM1"});
    lab.contents(
        ALL_HANDS_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": [
            {"type": "TranscriptV2", "location": TRANSCRIPT, "metadata": metadata},
        ]})),
    );
    lab.transcript(ResponseTemplate::new(503));
    let id = lab.id_of(ALL_HANDS);
    let read = lab.ctl(&["--json", "calendar", "transcript", &id]).json();
    assert_eq!(
        read["parts"],
        json!([{"part": 1, "source": "teams", "lines": [], "unread": true}]),
        "{read}"
    );
    let run = lab.ctl(&["calendar", "transcript", &id]);
    assert!(
        run.text().ends_with(&format!("part 1 (teams)\n{PART_UNREAD}\n")),
        "{run:?}"
    );
    let (code, message) = lab
        .ctl(&["--json", "calendar", "transcript", &id, "--part", "1"])
        .error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("engine", "the transcript of part 1 couldn't be read: try again")
    );
    assert!(lab.transcript_reads() >= 1);

    let reads = lab.transcript_reads();
    let recap = lab.ctl(&["--json", "calendar", "recap", &id]).json();
    assert_eq!(recap["parts"][0]["transcript"], "teams", "{recap}");
    assert_eq!(lab.transcript_reads(), reads, "a recap reads no transcript");
}

#[test]
fn captions_saved_on_this_computer_stay_readable_when_teams_recap_fails() {
    let lab = Lab::start_with(true);
    lab.contents(CRIT_CHAT, ResponseTemplate::new(500));

    let recap = lab.ctl(&["--json", "recap", CRIT]).json();
    assert_eq!(recap["teams_unread"], true, "{recap}");
    assert_eq!(
        recap["parts"],
        json!([{"part": 1, "start": 1_795_000_000_000_i64, "end": 1_795_000_004_000_i64, "transcript": "saved"}]),
        "{recap}"
    );
    let run = lab.ctl(&["recap", CRIT]);
    assert!(run.text().contains(&format!("\n{TEAMS_UNREAD}\n")), "{run:?}");
    assert!(run.text().contains("  saved here  -\n"), "{run:?}");

    let read = lab.ctl(&["--json", "transcript", CRIT]).json();
    assert_eq!(read["teams_unread"], true, "{read}");
    assert_eq!(
        read["parts"],
        json!([{"part": 1, "start": 1_795_000_000_000_i64, "source": "saved", "lines": [
            {"at": 2_000, "end": 4_000, "speaker": "Lab Account B", "text": "Made-up saved words."},
        ]}]),
        "{read}"
    );
    let run = lab.ctl(&["transcript", CRIT, "--part", "1"]);
    assert!(run.text().contains(&format!("\n{TEAMS_UNREAD}\n")), "{run:?}");
    assert!(
        run.text()
            .ends_with("(saved here, 2026-11-18 11:06)\n[00:00:02] Lab Account B: Made-up saved words.\n"),
        "{run:?}"
    );
}

/// The speakers of the long transcripts, in turn.
const SPEAKERS: [&str; 3] = ["Avery Example", "Riley Placeholder", "Casey Madeup"];
/// The cues of each long transcript: each about 3 kB, so that one transcript stays under the service's body cap and
/// three are more than the socket's line.
const LONG_CUES: usize = 1_150;

/// `ms` into a part as a `WebVTT` time.
fn vtt_time(ms: usize) -> String {
    let seconds = ms / 1_000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3_600,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1_000
    )
}

/// The made-up words of cue `cue` of long transcript `item`.
fn long_words(item: usize, cue: usize) -> String {
    format!("Line {item}.{cue}: {}", "made-up ".repeat(370).trim_end())
}

/// Long transcript `item`: [`LONG_CUES`] cues 5 s apart, each of its own utterance, the speakers in turn.
fn long_vtt(item: usize) -> String {
    use std::fmt::Write as _;
    let mut vtt = String::from("WEBVTT\n\n");
    for cue in 0..LONG_CUES {
        let at = cue * 5_000;
        let _ = write!(
            vtt,
            "u{cue}-0\n{} --> {}\n<v {}>{}</v>\n\n",
            vtt_time(at),
            vtt_time(at + 4_000),
            SPEAKERS[cue % SPEAKERS.len()],
            long_words(item, cue)
        );
    }
    vtt
}

/// The address of transcript `item` on the personal site, and the path its `WebVTT` is read on.
fn long_transcript(item: usize) -> (String, String) {
    let site = "https://contoso-my.sharepoint.com/personal/made_up_user_contoso_test/_api/v2.1/drives/b!madeup/items";
    (
        format!("{site}/LONG{item}/versions/current/media/transcripts/t1/content"),
        format!(
            "/personal/made_up_user_contoso_test/_api/v2.1/drives/b!madeup/items/LONG{item}/media/transcripts/t1/streamContent"
        ),
    )
}

#[test]
fn a_meeting_in_two_parts_reads_the_same_by_its_event_and_by_its_chat() {
    let lab = Lab::start_with(true);
    lab.recorded_in(CRIT_CHAT);
    let id = lab.id_of(CRIT);

    let by_event = lab.ctl(&["--json", "calendar", "recap", &id]).json();
    let by_chat = lab.ctl(&["--json", "recap", CRIT]).json();
    assert_eq!(by_event, by_chat);
    assert_eq!(
        by_chat,
        json!({"kind": "recap", "chat": CRIT_CHAT, "title": CRIT, "files": [], "parts": [
            {"part": 1, "start": 1_795_000_000_000_i64, "end": 1_795_000_004_000_i64, "transcript": "saved"},
            {"part": 2, "start": 1_795_168_800_000_i64, "end": 1_795_171_500_000_i64, "recording": RECORDING,
                "link": RECORDING, "transcript": "teams"},
        ]})
    );
    the_two_parts_show_as_text(&lab, &id);
    the_transcripts_of_two_parts_follow(&lab, &id);
    a_part_that_is_not_one_is_refused(&lab, &id);
}

/// The recap of the two-part meeting `id` as text: the same by its event and by its chat, a row for each part.
fn the_two_parts_show_as_text(lab: &Lab, id: &str) {
    let text = lab.ctl(&["calendar", "recap", id]);
    assert_eq!(text.text(), lab.ctl(&["recap", CRIT]).text());
    assert!(
        text.text()
            .contains("\n1     2026-11-18 11:06  2026-11-18 11:06  saved here  -\n"),
        "{text:?}"
    );
    assert!(
        text.text().contains(&format!(
            "\n2     2026-11-20 10:00  2026-11-20 10:45  teams       {RECORDING}\n"
        )),
        "{text:?}"
    );
}

/// The transcripts of the two-part meeting `id`: all parts and each part, by its event and by its chat.
fn the_transcripts_of_two_parts_follow(lab: &Lab, id: &str) {
    let saved = json!({"part": 1, "start": 1_795_000_000_000_i64, "source": "saved", "lines": [
        {"at": 2_000, "end": 4_000, "speaker": "Lab Account B", "text": "Made-up saved words."},
    ]});
    let teams = json!({"part": 2, "start": 1_795_168_800_000_i64, "source": "teams", "lines": [
        {"at": 1_000, "end": 3_500, "speaker": "Avery Example", "text": "Made-up words to start."},
        {"at": 65_000, "end": 67_000, "speaker": "Riley Placeholder", "text": "A made-up answer."},
    ]});
    let all = lab.ctl(&["--json", "calendar", "transcript", id]).json();
    assert_eq!(all, lab.ctl(&["--json", "transcript", CRIT]).json());
    assert_eq!(all["parts"], json!([saved, teams]), "{all}");
    assert!(all.get("cut").is_none() && all.get("teams_unread").is_none(), "{all}");
    let second = lab.ctl(&["--json", "transcript", CRIT, "--part", "2"]).json();
    assert_eq!(second["parts"], json!([teams]), "{second}");
    let first = lab.ctl(&["--json", "calendar", "transcript", id, "--part", "1"]).json();
    assert_eq!(first["parts"], json!([saved]), "{first}");

    let heading = format!("title: {CRIT}\nchat:  {CRIT_CHAT}\n");
    let saved_text = "part 1 (saved here, 2026-11-18 11:06)\n[00:00:02] Lab Account B: Made-up saved words.\n";
    let teams_text = "part 2 (teams, 2026-11-20 10:00)\n\
                      [00:00:01] Avery Example: Made-up words to start.\n\
                      [00:01:05] Riley Placeholder: A made-up answer.\n";
    assert_eq!(
        lab.ctl(&["transcript", CRIT]).text(),
        format!("{heading}\n{saved_text}\n{teams_text}")
    );
    assert_eq!(
        lab.ctl(&["calendar", "transcript", id, "--part", "2"]).text(),
        format!("{heading}\n{teams_text}")
    );
}

/// `--part 3` of the two-part meeting `id` is `bad_request`, and `--part 0` a usage error.
fn a_part_that_is_not_one_is_refused(lab: &Lab, id: &str) {
    let (code, message) = lab.ctl(&["--json", "transcript", CRIT, "--part", "3"]).error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("bad_request", "the recap has 2 parts: it has no part 3")
    );
    for args in [
        &["transcript", CRIT, "--part", "0"][..],
        &["--json", "calendar", "transcript", id, "--part", "0"],
    ] {
        let run = lab.ctl(args);
        assert_eq!(run.code, 2, "a usage error: {run:?}");
        assert!(run.stdout.is_empty() && run.stderr.contains("--part"), "{run:?}");
    }
}

#[test]
fn a_transcript_too_large_for_the_socket_s_line_is_cut_and_one_part_reads_whole() {
    let lab = Lab::start();
    let starts = ["639307656000000000", "639307692000000000", "639307728000000000"];
    let resources: Vec<Value> = (1..=3)
        .map(|item| {
            let (location, vtt_path) = long_transcript(item);
            let body = long_vtt(item);
            assert!(body.len() < teams_proto::MAX_BODY, "{} bytes", body.len());
            let read = Mock::given(method("GET"))
                .and(path(vtt_path))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .with_priority(1);
            lab.runtime.block_on(lab.mock.mount(read));
            json!({"type": "TranscriptV2", "location": location,
                "metadata": {"driveItemId": format!("LONG{item}"), "startTime": starts[item - 1]}})
        })
        .collect();
    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": resources})),
    );

    the_whole_transcript_is_cut_to_the_line(&lab);
    the_text_is_cut_too(&lab);

    let last = LONG_CUES - 1;
    let alone = lab.ctl_quiet(&["--json", "transcript", CRIT, "--part", "3"]).json();
    assert!(alone.get("cut").is_none(), "one part fits");
    let part = &alone["parts"][0];
    assert_eq!(part["part"], 3);
    assert_eq!(part["lines"].as_array().unwrap().len(), LONG_CUES);
    assert_eq!(part["lines"][last]["text"], long_words(3, last));
}

/// All three long transcripts as `--json`: two whole, the third cut, all of it on one line.
fn the_whole_transcript_is_cut_to_the_line(lab: &Lab) {
    let run = lab.ctl_quiet(&["--json", "transcript", CRIT]);
    assert!(run.stdout.len() <= MAX_LINE + 1, "{} bytes", run.stdout.len());
    let read = run.json();
    assert_eq!(read["cut"], true);
    let parts = read["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 3, "the third part is cut, not left out");
    let counts: Vec<usize> = parts
        .iter()
        .map(|part| part["lines"].as_array().unwrap().len())
        .collect();
    assert_eq!(&counts[..2], &[LONG_CUES, LONG_CUES]);
    assert!(counts[2] > 0 && counts[2] < LONG_CUES, "{counts:?}");
    let first = &parts[0]["lines"];
    for cue in 0..3 {
        assert_eq!(
            first[cue]["speaker"], SPEAKERS[cue],
            "each speaker's turn is its own line"
        );
        assert_eq!(first[cue]["text"], long_words(1, cue), "a long line is whole");
    }
    let last = LONG_CUES - 1;
    assert_eq!(
        parts[1]["lines"][last],
        json!({"at": last * 5_000, "end": last * 5_000 + 4_000, "speaker": SPEAKERS[last % 3],
            "text": long_words(2, last)})
    );
}

/// All three long transcripts as text: the lines whole, the hours shown, the cut said at the end.
fn the_text_is_cut_too(lab: &Lab) {
    let last = LONG_CUES - 1;
    let run = lab.ctl_quiet(&["transcript", CRIT]);
    let text = run.text();
    assert!(
        text.ends_with(&format!("\n\n{CUT}\n")),
        "{}",
        &text[text.len().saturating_sub(300)..]
    );
    assert!(
        text.contains(&format!(
            "\n[01:35:45] {}: {}\n",
            SPEAKERS[last % 3],
            long_words(1, last)
        )),
        "the last line of part 1, past an hour"
    );
    assert!(text.contains("\npart 3 (teams, 2026-11-20 12:00)\n"));
    assert!(!text.contains(&long_words(3, last)));
}

#[test]
fn errors_and_their_exit_codes_are_those_of_the_other_reads() {
    let lab = Lab::start();
    let shown = lab.ctl(&["calendar", "show", "AAMkNoSuchEvent"]);
    for command in ["recap", "transcript"] {
        let run = lab.ctl(&["calendar", command, "AAMkNoSuchEvent"]);
        assert_eq!(
            (run.code, &run.stderr),
            (shown.code, &shown.stderr),
            "as `calendar show`"
        );
    }
    assert_eq!(shown.code, 1, "{shown:?}");

    let messages = lab.ctl(&["--json", "messages", "No such chat"]);
    let (code, _) = messages.error();
    assert_eq!(code, "unknown_chat");
    for command in ["recap", "transcript"] {
        let (theirs, _) = lab.ctl(&["--json", command, "No such chat"]).error();
        assert_eq!(theirs, code);
        let run = lab.ctl(&[command, "No such chat"]);
        assert_eq!(run.code, 1, "{run:?}");
        assert!(run.stderr.starts_with("ngteamsctl: unknown_chat: "), "{run:?}");
    }

    let release = lab.id_of("Release day");
    let (code, message) = lab.ctl(&["--json", "calendar", "transcript", &release]).error();
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("no_meeting", "Release day isn't a Teams meeting: it has no recap")
    );

    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200).set_body_json(json!({"resources": []})),
    );
    let crit = lab.id_of(CRIT);
    let recap = lab.ctl(&["--json", "calendar", "recap", &crit]).json();
    assert_eq!(recap["parts"], json!([]), "{recap}");
    assert!(
        lab.ctl(&["calendar", "recap", &crit])
            .text()
            .contains(&format!("\n{NO_PARTS}\n")),
    );
    assert!(
        lab.ctl(&["calendar", "transcript", &crit])
            .text()
            .ends_with(&format!("\n{NO_TRANSCRIPT}\n")),
    );

    let nowhere = lab.dir.path().join("no-app.sock");
    for args in [&["recap", CRIT][..], &["calendar", "transcript", &crit]] {
        let run = ngteamsctl(&lab.cx, &nowhere, args);
        assert_eq!(run.code, 2, "no app on the socket: {run:?}");
    }
}

#[test]
fn a_slow_read_is_waited_for_and_one_past_the_app_s_bound_is_a_timeout() {
    let lab = Lab::start();
    let slow = Duration::from_secs(12);
    lab.contents(
        CRIT_CHAT,
        ResponseTemplate::new(200)
            .set_body_json(json!({"resources": []}))
            .set_delay(slow),
    );
    let start = Instant::now();
    let recap = lab.ctl(&["--json", "recap", CRIT]).json();
    assert!(start.elapsed() >= slow, "past the client's default wait of 10 s");
    assert_eq!(recap["parts"], json!([]), "{recap}");

    lab.contents(
        ALL_HANDS_CHAT,
        ResponseTemplate::new(200)
            .set_body_json(json!({"resources": []}))
            .set_delay(Duration::from_secs(25)),
    );
    let id = lab.id_of(ALL_HANDS);
    for command in ["recap", "transcript"] {
        let run = lab.ctl_advancing(&["--json", "calendar", command, &id]);
        let (code, message) = run.error();
        assert_eq!(
            (code.as_str(), message.as_str()),
            ("timeout", "the recap wasn't read in 90s")
        );
    }
}

#[test]
fn a_group_call_s_transcript_that_teams_does_not_give_is_unavailable() {
    let lab = Lab::start();
    let group = lab.mock.add_group("Made-up trio", &[LAB_A, LAB_B]).unwrap();
    let synced = lab.ctl(&["sync"]);
    assert_eq!(synced.code, 0, "{synced:?}");
    let link = "https://contoso-my.sharepoint.com/:u:/g/personal/made_up_user_contoso_test/MadeUpGroupCall";
    lab.contents(
        &group,
        ResponseTemplate::new(200).set_body_json(json!({"resources": [], "invalidResources": [
            {"type": "TranscriptV2", "metadata": {"callId": "made-up-group-call", "driveItemId": "GROUP1",
                "startTime": START_TICKS, "endTime": END_TICKS, "webUrl": link}},
        ]})),
    );

    let recap = lab.ctl(&["--json", "recap", &group]).json();
    assert_eq!(recap["chat"], json!(group), "{recap}");
    assert_eq!(
        recap["parts"],
        json!([{"part": 1, "start": 1_795_168_800_000_i64, "end": 1_795_171_500_000_i64, "link": link,
            "transcript": "unavailable"}]),
        "{recap}"
    );
    let text = lab.ctl(&["recap", &group]);
    assert!(
        text.text().contains(&format!(
            "\n1     2026-11-20 10:00  2026-11-20 10:45  unavailable  {link}\n"
        )),
        "{text:?}"
    );

    let unavailable = json!([{"part": 1, "start": 1_795_168_800_000_i64, "source": "unavailable", "lines": []}]);
    for args in [
        &["--json", "transcript", &group][..],
        &["--json", "transcript", &group, "--part", "1"],
    ] {
        let read = lab.ctl(args).json();
        assert_eq!(read["parts"], unavailable, "{read}");
    }
    let run = lab.ctl(&["transcript", &group]);
    assert!(
        run.text()
            .ends_with(&format!("part 1 (unavailable, 2026-11-20 10:00)\n{UNAVAILABLE}\n")),
        "{run:?}"
    );
}
