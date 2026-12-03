//! The `ngteamsctl` binary against an in-test fake server on a temporary socket: each subcommand's request and output,
//! `--json`, the socket each mode chooses, the exit codes, and `events` / `wait`.
//!
//! Every run of the binary names its socket (`$NGTEAMS_CTL_SOCKET`) in a temporary directory, with its runtime and
//! state dirs and `HOME` there too, so no run can reach an app of the user's.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use std::ffi::OsString;
use std::io::{BufReader, Read, Write as _};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
#[cfg(windows)]
use teams_ctl::transport::Listener as UnixListener;

use clap::Parser as _;
use serde_json::json;
use teams_ctl::ClientError;
use teams_ctl::cli::{Cli, Exit, ShellArg, TimeArg, answer_time, ask_failed, completions, run, socket};
use teams_ctl::client::Timeouts;
use teams_ctl::codec::{LineReader, decode_request};
use teams_ctl::path::Env;
use teams_ctl::protocol::{
    AccountRow, ActivityRow, AppStatus, CALENDAR_ANSWER, CALL_ANSWER, CHANNEL_SYNC, CalendarRow, CallRow, CameraStats,
    ChannelRow, ChatRef, ChatRow, CtlError, CtlEvent, Cut, DOWNLOAD_ANSWER, EVENT_WRITE_ANSWER, ErrorCode, EventAction,
    EventFilter, EventLine, EventWritten, FileRow, HISTORY_LOAD, Hello, HistoryEnd, HitSource, ManualStatus, MemberRow,
    Mention, MessageRow, MessageSource, NewEvent, OpenTarget, OutboxRow, OutboxState, Outcome, OwnStatus,
    PEOPLE_ANSWER, PRESENCE_WAIT, PROTOCOL_VERSION, PeopleRow, PersonCard, PresenceRow, RECAP_ANSWER, Recap,
    RecapPartRow, RepeatChoice, Request, RequestLine, Response, ResponseLine, RsvpChoice, SYNC_ANSWER, SavedFile,
    SearchTab, ServiceGap, SharedHistory, StageRow, StatusChoice, SyncReport, TEAMS_ANSWER, TeamRow, ThreadCpuRow,
    Toggle, TranscriptLineRow, TranscriptPartRow, TranscriptSource, Transcripts, UNANSWERED_EVENT_WRITE,
    UNANSWERED_WRITE, UiState, Unread, UnreadRow, View, WRITE_ANSWER, WRITE_WAIT, WindowOp, WindowState,
};

fn accept(listener: &UnixListener) -> teams_ctl::transport::Stream {
    #[cfg(unix)]
    {
        listener.accept().unwrap().0
    }
    #[cfg(windows)]
    loop {
        match listener.accept() {
            Ok(stream) => return stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
            Err(error) => panic!("accept: {error}"),
        }
    }
}

/// Windows uses the system time zone even with TZ=UTC; compute the expected local display of our one fixture time.
fn expected_clock(text: &str) -> String {
    #[cfg(windows)]
    {
        let time = chrono::DateTime::from_timestamp_millis(1_700_000_000_000)
            .unwrap()
            .with_timezone(&chrono::Local);
        text.replace("2023-11-14 22:13", &time.format("%Y-%m-%d %H:%M").to_string())
            .replace("22:13:20", &time.format("%H:%M:%S").to_string())
    }
    #[cfg(unix)]
    {
        text.to_owned()
    }
}

/// What the fake server does with a request after the `hello`: lines to send back, then whether to read on.
type Handler = dyn FnMut(&RequestLine) -> (Vec<String>, bool) + Send;

fn ok(id: u64, response: Response) -> String {
    serde_json::to_string(&ResponseLine {
        id,
        outcome: Outcome::Ok(response),
    })
    .unwrap()
}

fn event(event: CtlEvent) -> String {
    serde_json::to_string(&EventLine {
        account: Some("a@lab.invalid".to_owned()),
        at: 1_700_000_000_000,
        event,
    })
    .unwrap()
}

/// A fake app on a socket in a fresh directory: one connection, its `hello` answered, then `handler`.
struct Server {
    dir: tempfile::TempDir,
    path: PathBuf,
    thread: Option<JoinHandle<Vec<RequestLine>>>,
}

impl Server {
    fn new(mut handler: Box<Handler>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ctl.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let thread = thread::spawn(move || serve(&listener, &mut handler));
        Self {
            dir,
            path,
            thread: Some(thread),
        }
    }

    /// A server answering the one request after `hello` with `response`.
    fn answering(response: Response) -> Self {
        Self::new(Box::new(move |request| (vec![ok(request.id, response.clone())], false)))
    }

    /// The requests the server read, the `hello` left out.
    fn requests(mut self) -> Vec<RequestLine> {
        let seen = self.thread.take().unwrap().join().unwrap();
        assert!(matches!(
            seen.first().map(|line| &line.request),
            Some(Request::Hello { .. })
        ));
        seen.into_iter().skip(1).collect()
    }
}

/// Answer one connection on `listener`: its `hello`, then `handler`; the requests read.
fn serve(listener: &UnixListener, handler: &mut Handler) -> Vec<RequestLine> {
    let stream = accept(listener);
    let mut writer = stream.try_clone().unwrap();
    let mut lines = LineReader::new(BufReader::new(stream));
    let mut seen = Vec::new();
    while let Ok(Some(line)) = lines.read_line() {
        let request = decode_request(&line).unwrap();
        let (answers, go_on) = match request.request {
            Request::Hello { .. } => (vec![hello(request.id)], true),
            _ => handler(&request),
        };
        seen.push(request);
        let text = answers.iter().fold(String::new(), |text, answer| text + answer + "\n");
        // the client may be gone already (a wait that matched)
        if writer.write_all(text.as_bytes()).is_err() || !go_on {
            break;
        }
    }
    seen
}

fn hello(id: u64) -> String {
    ok(
        id,
        Response::Hello(Hello {
            protocol: PROTOCOL_VERSION,
            app: "9.9.9".to_owned(),
        }),
    )
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Run `ngteamsctl args` against the socket at `socket`, everything else of its environment in `home`; killed past
/// ten seconds.
fn ctl(home: &Path, socket: &Path, args: &[&str]) -> Run {
    ctl_fed(home, socket, args, None)
}

/// [`ctl`], `input` (when given) on its stdin.
fn ctl_fed(home: &Path, socket: &Path, args: &[&str], input: Option<&[u8]>) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ngteamsctl"))
        .env_clear()
        // a coverage run counts the binary's runs too
        .envs(std::env::var_os("LLVM_PROFILE_FILE").map(|value| ("LLVM_PROFILE_FILE", value)))
        .env("NGTEAMS_CTL_SOCKET", socket)
        .env("XDG_RUNTIME_DIR", home)
        .env("XDG_STATE_HOME", home)
        .env("HOME", home)
        .env("TZ", "UTC")
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        // dropped once written: its end of file
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    // read as it comes, so an output past the pipe's buffer (a completion script) doesn't hold the binary up
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("ngteamsctl {args:?} didn't end");
        }
        thread::sleep(Duration::from_millis(10));
    };
    Run {
        code: status.code().unwrap(),
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

/// Read `pipe` to its end on a thread of its own.
fn drain(mut pipe: impl Read + Send + 'static) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        pipe.read_to_string(&mut text).unwrap();
        text
    })
}

/// Run `args` against `server` and hand back the run and the one request it asked.
fn run_one(server: Server, args: &[&str]) -> (Run, RequestLine) {
    let run = ctl(server.dir.path(), &server.path, args);
    let mut requests = server.requests();
    assert_eq!(requests.len(), 1, "{args:?}: {requests:?}");
    (run, requests.remove(0))
}

fn message(id: &str, text: &str) -> MessageRow {
    MessageRow {
        id: id.to_owned(),
        chat: "19:lab@thread.v2".to_owned(),
        sender: Some("8:orgid:b".to_owned()),
        sender_name: Some("Lab B".to_owned()),
        at: 1_700_000_000_000,
        text: text.to_owned(),
        card: false,
        edited: true,
        deleted: false,
        from_me: false,
        mentions_me: true,
        attachments: Vec::new(),
        ..MessageRow::default()
    }
}

/// One case of the table below: the arguments, the request they ask, the answer, and lines the output shows.
struct Case {
    args: &'static [&'static str],
    account: Option<&'static str>,
    request: Request,
    response: Response,
    shows: &'static [&'static str],
}

fn s(text: &str) -> String {
    text.to_owned()
}

fn read_cases() -> Vec<Case> {
    let accounts = vec![AccountRow {
        index: 0,
        upn: s("a@lab.invalid"),
        server: None,
        mri: s("8:orgid:a"),
        name: Some(s("Lab A")),
        shown: true,
        state: s("connected"),
    }];
    vec![
        Case {
            args: &["status"],
            account: None,
            request: Request::Status,
            response: Response::Status(AppStatus {
                app: s("9.9.9"),
                accounts: accounts.clone(),
                window: WindowState::Tray,
                call: None,
            }),
            shows: &["ngteams 9.9.9  window: tray", "0*  a@lab.invalid  connected  Lab A"],
        },
        Case {
            args: &["accounts"],
            account: None,
            request: Request::Accounts,
            response: Response::Accounts { accounts },
            shows: &[
                "#   ACCOUNT        STATE      NAME",
                "0*  a@lab.invalid  connected  Lab A",
            ],
        },
        Case {
            args: &["--account", "1", "chats", "--unread", "--limit", "5"],
            account: Some("1"),
            request: Request::Chats {
                unread_only: true,
                limit: Some(5),
            },
            response: Response::Chats {
                chats: vec![ChatRow {
                    id: s("19:lab@thread.v2"),
                    title: s("Lab chat"),
                    chat_type: s("group"),
                    unread: 3,
                    last_activity: Some(1_700_000_000_000),
                    preview: Some(s("hi")),
                }],
            },
            shows: &[
                "ID                UNREAD  LAST              TYPE   TITLE     PREVIEW",
                "19:lab@thread.v2  3       2023-11-14 22:13  group  Lab chat  hi",
            ],
        },
        Case {
            args: &["messages", "Lab chat", "--limit", "2", "--before", "9"],
            account: None,
            request: Request::Messages {
                chat: s("Lab chat"),
                limit: Some(2),
                before: Some(s("9")),
                since: None,
                until: None,
            },
            response: Response::Messages {
                messages: vec![message("7", "two\nlines")],
                synced: None,
                end: None,
                cut: None,
            },
            shows: &[
                "ID  TIME              FROM   TEXT",
                "7   2023-11-14 22:13  Lab B  (edited) (@me) two ↵ lines",
            ],
        },
    ]
}

fn history_cases() -> Vec<Case> {
    vec![
        Case {
            args: &[
                "messages",
                "Lab chat",
                "--since",
                "2023-11-14T00:00:00Z",
                "--until",
                "2023-11-15T03:00:00+03:00",
            ],
            account: None,
            request: Request::Messages {
                chat: s("Lab chat"),
                limit: None,
                before: None,
                since: Some(1_699_920_000_000),
                until: Some(1_700_006_400_000),
            },
            response: Response::Messages {
                messages: vec![message("7", "in the window")],
                synced: None,
                end: Some(HistoryEnd::Since),
                cut: None,
            },
            shows: &["(older messages arrived before --since)"],
        },
        Case {
            args: &["messages", "Lab chat", "--limit", "1"],
            account: None,
            request: Request::Messages {
                chat: s("Lab chat"),
                limit: Some(1),
                before: None,
                since: None,
                until: None,
            },
            response: Response::Messages {
                messages: vec![message("7", "the newest")],
                synced: None,
                end: None,
                cut: Some(Cut::Limit),
            },
            shows: &["(the limit cut the answer: --before <last id> gives older messages)"],
        },
    ]
}

fn channel_cases() -> Vec<Case> {
    let reply = MessageRow {
        post: Some(s("6")),
        ..message("7", "a reply")
    };
    let post = MessageRow {
        replies: Some(1),
        subject: Some(s("Plans")),
        ..message("6", "a post")
    };
    vec![
        Case {
            args: &["teams"],
            account: None,
            request: Request::Teams,
            response: Response::Teams {
                teams: vec![TeamRow {
                    id: s("19:t@thread.tacv2"),
                    name: s("Team"),
                    archived: false,
                    channels: vec![ChannelRow {
                        id: s("19:t@thread.tacv2"),
                        name: s("General"),
                        title: s("Team > General"),
                        general: true,
                        channel_type: s("standard"),
                        hidden: false,
                        archived: false,
                    }],
                }],
            },
            shows: &[
                "ID                 TYPE               NAME",
                "19:t@thread.tacv2  team               Team",
                "19:t@thread.tacv2  standard, general    Team > General",
            ],
        },
        Case {
            args: &["thread", "Team > General", "6", "--limit", "3", "--before", "8"],
            account: None,
            request: Request::Thread {
                channel: s("Team > General"),
                post: s("6"),
                limit: Some(3),
                before: Some(s("8")),
            },
            response: Response::Messages {
                messages: vec![reply, post],
                synced: Some(true),
                end: Some(HistoryEnd::Beginning),
                cut: None,
            },
            shows: &[
                "7   2023-11-14 22:13  Lab B  (reply to 6) (edited) (@me) a reply",
                "6   2023-11-14 22:13  Lab B  (edited) (@me) Plans ↵ a post (1 reply)",
                "(the first message: there is nothing older)",
            ],
        },
    ]
}

fn list_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["unread"],
            account: None,
            request: Request::Unread,
            response: Response::Unread(Unread {
                total: 3,
                chats: vec![UnreadRow {
                    chat: s("19:lab@thread.v2"),
                    title: s("Lab chat"),
                    count: 3,
                }],
            }),
            shows: &["total: 3", "3      19:lab@thread.v2  Lab chat"],
        },
        Case {
            args: &["search", "budget", "report", "--limit", "1"],
            account: None,
            request: Request::Search {
                query: s("budget report"),
                limit: Some(1),
                since: None,
                until: None,
                tab: SearchTab::Messages,
            },
            response: Response::Search {
                messages: vec![MessageRow {
                    source: Some(HitSource::Store),
                    place: Some(s("Lab chat")),
                    ..message("7", "the budget report")
                }],
                people: Vec::new(),
                files: Vec::new(),
                tab: SearchTab::Messages,
                service: None,
            },
            shows: &[
                "ID  CHAT              PLACE     SOURCE  TIME              FROM   TEXT",
                "7   19:lab@thread.v2  Lab chat  store   2023-11-14 22:13  Lab B  (edited) (@me) the budget report",
            ],
        },
        Case {
            args: &["members", "19:lab@thread.v2"],
            account: None,
            request: Request::Members {
                chat: s("19:lab@thread.v2"),
            },
            response: Response::Members {
                members: vec![MemberRow {
                    mri: s("8:orgid:b"),
                    name: Some(s("Lab B")),
                    role: Some(s("Admin")),
                }],
            },
            shows: &["MRI        ROLE   NAME", "8:orgid:b  Admin  Lab B"],
        },
    ]
}

fn search_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["search", "--kind", "people", "lab"],
            account: None,
            request: Request::Search {
                query: s("lab"),
                limit: None,
                since: None,
                until: None,
                tab: SearchTab::People,
            },
            response: Response::Search {
                messages: Vec::new(),
                people: vec![PeopleRow {
                    mri: Some(s("8:orgid:b")),
                    name: s("Lab B"),
                    email: Some(s("b@lab.example.test")),
                    job_title: None,
                    department: None,
                    presence: Some(s("busy")),
                }],
                files: Vec::new(),
                tab: SearchTab::People,
                service: None,
            },
            shows: &[
                "MRI        PRESENCE  NAME   EMAIL               TITLE  DEPARTMENT",
                "8:orgid:b  busy      Lab B  b@lab.example.test",
            ],
        },
        Case {
            args: &["search", "plan", "--kind", "files", "--since", "2023-11-14T00:00:00Z"],
            account: None,
            request: Request::Search {
                query: s("plan"),
                limit: None,
                since: Some(1_699_920_000_000),
                until: None,
                tab: SearchTab::Files,
            },
            response: Response::Search {
                messages: Vec::new(),
                people: Vec::new(),
                files: vec![FileRow {
                    name: s("Plan.docx"),
                    url: s("https://lab.example.test/Plan.docx"),
                    kind: Some(s("docx")),
                    location: Some(s("Lab site")),
                    modified_by: Some(s("Lab B")),
                    modified_at: Some(1_700_000_000_000),
                    snippet: s("the plan"),
                }],
                tab: SearchTab::Files,
                service: None,
            },
            shows: &[
                "NAME       TYPE  CHANGED           BY     LOCATION  URL",
                "Plan.docx  docx  2023-11-14 22:13  Lab B  Lab site  https://lab.example.test/Plan.docx",
            ],
        },
    ]
}

fn search_hit_cases() -> Vec<Case> {
    vec![Case {
        args: &["search", "budget"],
        account: None,
        request: Request::Search {
            query: s("budget"),
            limit: None,
            since: None,
            until: None,
            tab: SearchTab::Messages,
        },
        response: Response::Search {
            messages: vec![MessageRow {
                source: Some(HitSource::Service),
                place: Some(s("Lab team > General")),
                post: Some(s("5")),
                ..message("8", "the budget")
            }],
            people: Vec::new(),
            files: Vec::new(),
            tab: SearchTab::Messages,
            service: Some(ServiceGap::Timeout),
        },
        shows: &[
            "ID  CHAT              PLACE               SOURCE   TIME              FROM   TEXT",
            "8   19:lab@thread.v2  Lab team > General  service  2023-11-14 22:13  Lab B  (reply to 5) (edited) (@me) the budget",
            "(the service's search did not answer in time: its results are missing)",
        ],
    }]
}

fn activity_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["activity", "--filter", "unread", "--search", "lab b", "--limit", "4"],
            account: None,
            request: Request::Activity {
                filter: Some(s("unread")),
                search: Some(s("lab b")),
                limit: Some(4),
                since: None,
                until: None,
            },
            response: Response::Activity {
                items: vec![
                    ActivityRow {
                        id: s("7"),
                        kind: s("reaction"),
                        title: s("Lab B +1 reacted to your message"),
                        preview: Some(s("two\nlines")),
                        place: Some(s("In chat with you")),
                        chat: Some(s("19:lab@unq.gbl.spaces")),
                        message: Some(s("6")),
                        at: 1_700_000_000_000,
                        read: false,
                    },
                    ActivityRow {
                        id: s("5"),
                        kind: s("missed-call"),
                        title: s("Missed call from Lab B"),
                        preview: None,
                        place: None,
                        chat: None,
                        message: None,
                        at: 1_700_000_000_000,
                        read: true,
                    },
                ],
            },
            shows: &[
                "ID  STATE   TIME              KIND         TITLE                             PLACE             PREVIEW",
                "7   unread  2023-11-14 22:13  reaction     Lab B +1 reacted to your message  In chat with you  two ↵ lines",
                "5           2023-11-14 22:13  missed-call  Missed call from Lab B",
            ],
        },
        Case {
            args: &["activity"],
            account: None,
            request: Request::Activity {
                filter: None,
                search: None,
                limit: None,
                since: None,
                until: None,
            },
            response: Response::Activity { items: Vec::new() },
            shows: &["ID  STATE  TIME  KIND  TITLE  PLACE  PREVIEW"],
        },
        Case {
            args: &["ui", "state"],
            account: None,
            request: Request::UiState,
            response: Response::UiState(UiState {
                shown: Some(s("a@lab.invalid")),
                view: View::Chat,
                chat: Some(s("19:lab@thread.v2")),
                chat_title: Some(s("Lab chat")),
                window: WindowState::Shown,
                call_window: false,
                activity: true,
            }),
            shows: &[
                "account:     a@lab.invalid",
                "view:        chat",
                "list:        activity",
                "chat:        19:lab@thread.v2",
                "title:       Lab chat",
                "window:      shown",
                "call window: closed",
            ],
        },
    ]
}

fn ui_cases() -> Vec<Case> {
    let open = |target| Request::Open { target };
    let done = |args, request| Case {
        args,
        account: None,
        request,
        response: Response::Done,
        shows: &[],
    };
    vec![
        done(&["window", "hide"], Request::Window { op: WindowOp::Hide }),
        done(&["window", "show"], Request::Window { op: WindowOp::Show }),
        done(&["window", "toggle"], Request::Window { op: WindowOp::Toggle }),
        done(&["window", "focus"], Request::Window { op: WindowOp::Focus }),
        done(
            &["open", "chat", "Lab chat"],
            open(OpenTarget::Chat { chat: s("Lab chat") }),
        ),
        done(
            &["open", "channel", "General"],
            open(OpenTarget::Channel { channel: s("General") }),
        ),
        done(&["open", "calendar"], open(OpenTarget::Calendar)),
        done(&["open", "activity"], open(OpenTarget::Activity)),
        done(&["open", "settings"], open(OpenTarget::Settings { page: None })),
        done(
            &["open", "settings", "appearance"],
            open(OpenTarget::Settings {
                page: Some(s("appearance")),
            }),
        ),
        done(
            &["open", "search", "q1", "q2"],
            open(OpenTarget::Search { query: s("q1 q2") }),
        ),
        done(
            &["account", "switch", "b@lab.invalid"],
            Request::SwitchAccount { to: s("b@lab.invalid") },
        ),
        done(&["activate"], Request::Activate),
        done(&["open-link", LINK], Request::OpenLink { url: s(LINK) }),
        Case {
            args: &["action", "list"],
            account: None,
            request: Request::ActionList,
            response: Response::Actions {
                actions: vec![s("teams_ui::ShowCalendar"), s("teams_ui::FocusSearch")],
            },
            shows: &["teams_ui::ShowCalendar", "teams_ui::FocusSearch"],
        },
        Case {
            args: &["action", "ShowCalendar"],
            account: None,
            request: Request::Action {
                name: s("ShowCalendar"),
            },
            response: Response::Dispatched {
                action: s("teams_ui::ShowCalendar"),
            },
            shows: &["dispatched teams_ui::ShowCalendar"],
        },
    ]
}

const LAB_CHAT: &str = "19:lab@thread.v2";

fn outbox(id: i64, write: &str, state: OutboxState) -> Response {
    Response::Outbox(OutboxRow {
        id,
        write: s(write),
        chat: Some(s(LAB_CHAT)),
        state,
        message: Some(s("1700000000000")),
        error: None,
    })
}

fn message_write_cases() -> Vec<Case> {
    let chat = || s("Lab chat");
    let message = || s("1700000000000");
    vec![
        Case {
            args: &["send", "Lab chat", "one\ntwo"],
            account: None,
            request: Request::Send {
                chat: chat(),
                text: s("one\ntwo"),
                markdown: false,
                mentions: Vec::new(),
                reply_to: None,
                wait: false,
            },
            response: outbox(3, "send", OutboxState::Sent),
            shows: &["#3 send 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["--account", "1", "edit", "Lab chat", "1700000000000", "fixed", "--wait"],
            account: Some("1"),
            request: Request::Edit {
                chat: chat(),
                message: message(),
                text: s("fixed"),
                markdown: false,
                mentions: Vec::new(),
                wait: true,
            },
            response: outbox(4, "edit", OutboxState::Sent),
            shows: &["#4 edit 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["delete", "Lab chat", "1700000000000"],
            account: None,
            request: Request::Delete {
                chat: chat(),
                message: message(),
                wait: false,
            },
            response: outbox(5, "delete", OutboxState::Queued),
            shows: &["#5 delete 19:lab@thread.v2 queued 1700000000000"],
        },
        Case {
            args: &["react", "Lab chat", "1700000000000", "like"],
            account: None,
            request: Request::React {
                chat: chat(),
                message: message(),
                reaction: s("like"),
                wait: false,
            },
            response: outbox(6, "add_reaction", OutboxState::Unknown),
            shows: &["#6 add_reaction 19:lab@thread.v2 unknown 1700000000000"],
        },
        Case {
            args: &["unreact", "Lab chat", "1700000000000", "like", "--wait"],
            account: None,
            request: Request::Unreact {
                chat: chat(),
                message: message(),
                reaction: s("like"),
                wait: true,
            },
            response: outbox(7, "remove_reaction", OutboxState::Sent),
            shows: &["#7 remove_reaction 19:lab@thread.v2 sent 1700000000000"],
        },
    ]
}

fn rich_write_cases() -> Vec<Case> {
    vec![
        Case {
            args: &[
                "send",
                "Lab chat",
                "**hi** @Lab B and @Everyone",
                "--markdown",
                "--mention",
                "8:orgid:b",
                "--mention=everyone=Everyone",
            ],
            account: None,
            request: Request::Send {
                chat: s("Lab chat"),
                text: s("**hi** @Lab B and @Everyone"),
                markdown: true,
                mentions: vec![
                    Mention {
                        who: s("8:orgid:b"),
                        name: None,
                    },
                    Mention {
                        who: s("everyone"),
                        name: Some(s("Everyone")),
                    },
                ],
                reply_to: None,
                wait: false,
            },
            response: outbox(3, "send", OutboxState::Sent),
            shows: &["#3 send 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &[
                "edit",
                "Lab chat",
                "1700000000000",
                "*one* @Bea",
                "--markdown",
                "--mention",
                " b@lab.invalid = Bea ",
            ],
            account: None,
            request: Request::Edit {
                chat: s("Lab chat"),
                message: s("1700000000000"),
                text: s("*one* @Bea"),
                markdown: true,
                mentions: vec![Mention {
                    who: s("b@lab.invalid"),
                    name: Some(s("Bea")),
                }],
                wait: false,
            },
            response: outbox(4, "edit", OutboxState::Sent),
            shows: &["#4 edit 19:lab@thread.v2 sent 1700000000000"],
        },
    ]
}

fn chat_write_cases() -> Vec<Case> {
    vec![
        Case {
            args: &[
                "send",
                "Team > General",
                "in the thread",
                "--reply-to",
                "1700000000000",
                "--wait",
            ],
            account: None,
            request: Request::Send {
                chat: s("Team > General"),
                text: s("in the thread"),
                markdown: false,
                mentions: Vec::new(),
                reply_to: Some(s("1700000000000")),
                wait: true,
            },
            response: outbox(3, "send", OutboxState::Sent),
            shows: &["#3 send 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["read", "Lab chat"],
            account: None,
            request: Request::MarkRead {
                chat: s("Lab chat"),
                wait: false,
            },
            response: Response::Done,
            shows: &[],
        },
        Case {
            args: &["new-chat", "b@lab.invalid", "8:orgid:c"],
            account: None,
            request: Request::NewChat {
                people: vec![s("b@lab.invalid"), s("8:orgid:c")],
                topic: None,
                wait: false,
            },
            response: outbox(8, "create_chat", OutboxState::Sent),
            shows: &["#8 create_chat 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["new-chat", "8:orgid:b", "8:orgid:c", "--topic", "Lab plans", "--wait"],
            account: None,
            request: Request::NewChat {
                people: vec![s("8:orgid:b"), s("8:orgid:c")],
                topic: Some(s("Lab plans")),
                wait: true,
            },
            response: outbox(9, "create_chat", OutboxState::Sent),
            shows: &["#9 create_chat 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["resend", "8", "--wait"],
            account: None,
            request: Request::Resend { row: 8, wait: true },
            response: outbox(8, "send", OutboxState::Sent),
            shows: &["#8 send 19:lab@thread.v2 sent 1700000000000"],
        },
    ]
}

fn chat_admin_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["rename", "Lab chat", "Lab plans", "--wait"],
            account: None,
            request: Request::RenameChat {
                chat: s("Lab chat"),
                name: s("Lab plans"),
                wait: true,
            },
            response: outbox(10, "rename_chat", OutboxState::Sent),
            shows: &["#10 rename_chat 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["--account", "1", "rename", "Lab plans", ""],
            account: Some("1"),
            request: Request::RenameChat {
                chat: s("Lab plans"),
                name: String::new(),
                wait: false,
            },
            response: outbox(11, "rename_chat", OutboxState::Queued),
            shows: &["#11 rename_chat 19:lab@thread.v2 queued 1700000000000"],
        },
        Case {
            args: &["add-people", "Lab chat", "8:orgid:d", "Lab E"],
            account: None,
            request: Request::AddPeople {
                chat: s("Lab chat"),
                people: vec![s("8:orgid:d"), s("Lab E")],
                history: SharedHistory::None,
                wait: false,
            },
            response: outbox(12, "add_members", OutboxState::Sent),
            shows: &["#12 add_members 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["add-people", "Lab chat", "d@lab.invalid", "--history", "all", "--wait"],
            account: None,
            request: Request::AddPeople {
                chat: s("Lab chat"),
                people: vec![s("d@lab.invalid")],
                history: SharedHistory::All,
                wait: true,
            },
            response: outbox(13, "add_members", OutboxState::Sent),
            shows: &["#13 add_members 19:lab@thread.v2 sent 1700000000000"],
        },
    ]
}

fn chat_admin_more_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["add-people", "Lab chat", "d@lab.invalid", "--history", "7"],
            account: None,
            request: Request::AddPeople {
                chat: s("Lab chat"),
                people: vec![s("d@lab.invalid")],
                history: SharedHistory::Days(7),
                wait: false,
            },
            response: outbox(14, "add_members", OutboxState::Sent),
            shows: &["#14 add_members 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["add-people", "Lab chat", "d@lab.invalid", "--history", "none"],
            account: None,
            request: Request::AddPeople {
                chat: s("Lab chat"),
                people: vec![s("d@lab.invalid")],
                history: SharedHistory::None,
                wait: false,
            },
            response: outbox(15, "add_members", OutboxState::Sent),
            shows: &["#15 add_members 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["mark-unread", "Lab chat"],
            account: None,
            request: Request::MarkUnread {
                chat: s("Lab chat"),
                from: None,
                wait: false,
            },
            response: Response::Done,
            shows: &[],
        },
        Case {
            args: &["mark-unread", "Lab chat", "--from", "1700000000000", "--wait"],
            account: None,
            request: Request::MarkUnread {
                chat: s("Lab chat"),
                from: Some(s("1700000000000")),
                wait: true,
            },
            response: outbox(16, "unread_mark", OutboxState::Sent),
            shows: &["#16 unread_mark 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["activity", "read", "1700000000001"],
            account: None,
            request: Request::ActivityRead {
                item: s("1700000000001"),
                unread: false,
                wait: false,
            },
            response: outbox(17, "activity_read", OutboxState::Sent),
            shows: &["#17 activity_read 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["activity", "unread", "1700000000001", "--wait"],
            account: None,
            request: Request::ActivityRead {
                item: s("1700000000001"),
                unread: true,
                wait: true,
            },
            response: outbox(18, "activity_read", OutboxState::Sent),
            shows: &["#18 activity_read 19:lab@thread.v2 sent 1700000000000"],
        },
        Case {
            args: &["activity", "read", "--all", "--wait"],
            account: None,
            request: Request::ActivityAllRead { wait: true },
            response: outbox(19, "feed_read", OutboxState::Sent),
            shows: &["#19 feed_read 19:lab@thread.v2 sent 1700000000000"],
        },
    ]
}

fn own_status(reported: &str, manual: ManualStatus) -> Response {
    Response::OwnStatus(OwnStatus {
        reported: s(reported),
        manual,
    })
}

fn status_cases() -> Vec<Case> {
    let set = |status| Request::SetStatus { status };
    vec![
        Case {
            args: &["status", "get"],
            account: None,
            request: Request::GetStatus,
            response: own_status("available", ManualStatus::Automatic),
            shows: &["reported: available", "manual:   automatic"],
        },
        Case {
            args: &["status", "set", "available"],
            account: None,
            request: set(StatusChoice::Available),
            response: own_status("available", ManualStatus::Available),
            shows: &["manual:   available"],
        },
        Case {
            args: &["status", "set", "busy"],
            account: None,
            request: set(StatusChoice::Busy),
            response: own_status("busy", ManualStatus::Busy),
            shows: &["reported: busy"],
        },
        Case {
            args: &["--account", "b@lab.invalid", "status", "set", "dnd"],
            account: Some("b@lab.invalid"),
            request: set(StatusChoice::Dnd),
            response: own_status("do-not-disturb", ManualStatus::Dnd),
            shows: &["reported: do-not-disturb", "manual:   dnd"],
        },
        Case {
            args: &["status", "set", "away"],
            account: None,
            request: set(StatusChoice::Away),
            response: own_status("away", ManualStatus::Away),
            shows: &["reported: away"],
        },
        Case {
            args: &["status", "set", "reset"],
            account: None,
            request: set(StatusChoice::Reset),
            response: own_status("available", ManualStatus::Automatic),
            shows: &["manual:   automatic"],
        },
        Case {
            args: &["sync"],
            account: None,
            request: Request::Sync,
            response: Response::Synced(SyncReport {
                conversations: 3,
                messages: 12,
                failed: 0,
                unreadable: 0,
                caught_up: true,
            }),
            shows: &["conversations: 3", "messages:      12", "caught up:     yes"],
        },
    ]
}

fn call_row(state: &str, ringing: bool, muted: bool, camera: bool) -> CallRow {
    CallRow {
        id: s("7"),
        account: s("a@lab.invalid"),
        chat: Some(s(LAB_CHAT)),
        state: s(state),
        ringing,
        caller: ringing.then(|| s("8:orgid:b")),
        muted,
        camera,
    }
}

fn call_cases() -> Vec<Case> {
    let call = |state, muted, camera| Response::Call(call_row(state, false, muted, camera));
    vec![
        Case {
            args: &["calls"],
            account: None,
            request: Request::Calls,
            response: Response::Calls {
                calls: vec![call_row("ringing", true, false, false)],
            },
            shows: &["7   a@lab.invalid  19:lab@thread.v2  ringing (ringing from 8:orgid:b)"],
        },
        Case {
            args: &["call", "Lab chat"],
            account: None,
            request: Request::Call { chat: s("Lab chat") },
            response: call("placing", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  placing"],
        },
        Case {
            args: &["--account", "1", "answer"],
            account: Some("1"),
            request: Request::Answer,
            response: call("connecting", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connecting"],
        },
        Case {
            args: &["decline"],
            account: None,
            request: Request::Decline,
            response: call("ended", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  ended"],
        },
        Case {
            args: &["hangup"],
            account: None,
            request: Request::HangUp,
            response: Response::Done,
            shows: &[],
        },
        Case {
            args: &["join", "Lab group"],
            account: None,
            request: Request::Join { chat: s("Lab group") },
            response: call("joining", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  joining"],
        },
        Case {
            args: &["mute", "on"],
            account: None,
            request: Request::Mute { op: Toggle::On },
            response: call("connected", true, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connected muted"],
        },
        Case {
            args: &["mute", "toggle"],
            account: None,
            request: Request::Mute { op: Toggle::Toggle },
            response: call("connected", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connected"],
        },
        Case {
            args: &["camera", "off"],
            account: None,
            request: Request::Camera { op: Toggle::Off },
            response: call("connected", false, false),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connected"],
        },
        Case {
            args: &["camera", "on"],
            account: None,
            request: Request::Camera { op: Toggle::On },
            response: call("connected", false, true),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connected camera"],
        },
    ]
}

fn camera_stats_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["camera-stats"],
            account: None,
            request: Request::CameraStats,
            response: Response::CameraStats {
                stats: Some(camera_stats()),
            },
            shows: &[
                "window 10.0 s, 2.5 s ago: 300 frames, 1 dropped, 99 adapted",
                "STAGE   COUNT  MEAN MS  P95 MS  MAX MS",
                "refine  300    4.25     6.00    9.00",
                "THREADS  CPU",
                "camera   74%",
            ],
        },
        Case {
            args: &["camera-stats"],
            account: None,
            request: Request::CameraStats,
            response: Response::CameraStats { stats: None },
            shows: &["no camera timings yet: they come 10 s after the camera is on in a call"],
        },
    ]
}

fn camera_stats() -> CameraStats {
    CameraStats {
        window_ms: 10_000,
        age_ms: 2_500,
        frames: 300,
        dropped: 1,
        adapted: 99,
        stages: vec![StageRow {
            stage: s("refine"),
            count: 300,
            mean_us: 4_250,
            p95_us: 6_000,
            max_us: 9_000,
        }],
        cpu: vec![ThreadCpuRow {
            threads: s("camera"),
            percent: 74,
        }],
    }
}

fn calendar_row(id: &str, subject: &str, joinable: bool) -> CalendarRow {
    CalendarRow {
        id: s(id),
        subject: s(subject),
        start: 1_793_000_000_000,
        end: 1_793_001_800_000,
        all_day: false,
        cancelled: false,
        online: joinable,
        joinable,
        location: joinable.then(|| s("Microsoft Teams Meeting")),
        organizer: Some(s("Avery Example")),
        ..CalendarRow::default()
    }
}

/// The calendar commands: each one's request, and what its answer shows (its lines hold these).
fn calendar_cases() -> Vec<Case> {
    let listed = || Response::Calendar {
        events: vec![
            calendar_row("AAMk-sync", "Weekly sync", true),
            calendar_row("AAMk-day", "Release day", false),
        ],
    };
    let today = Request::Calendar { from: None, to: None };
    let week = Request::Calendar {
        from: Some(s("2026-11-02")),
        to: Some(s("2026-11-08")),
    };
    vec![
        Case {
            args: &["calendar"],
            account: None,
            request: today.clone(),
            response: listed(),
            shows: &[
                "AAMk-sync",
                "online,joinable  Avery Example  Weekly sync  Microsoft Teams Meeting",
                "Release day",
            ],
        },
        Case {
            args: &["calendar", "--today"],
            account: None,
            request: today,
            response: listed(),
            shows: &["Weekly sync"],
        },
        Case {
            args: &[
                "--account",
                "1",
                "calendar",
                "--from",
                "2026-11-02",
                "--to",
                "2026-11-08",
            ],
            account: Some("1"),
            request: week,
            response: listed(),
            shows: &["Release day"],
        },
        Case {
            args: &["calendar", "--from", "2026-11-02"],
            account: None,
            request: Request::Calendar {
                from: Some(s("2026-11-02")),
                to: None,
            },
            response: Response::Calendar { events: vec![] },
            shows: &["ID", "START"],
        },
        Case {
            args: &["calendar", "show", "AAMk-sync"],
            account: None,
            request: Request::CalendarEvent { event: s("AAMk-sync") },
            response: Response::CalendarEvent(Box::new(calendar_row("AAMk-sync", "Weekly sync", true))),
            shows: &[
                "subject:   Weekly sync",
                "location:  Microsoft Teams Meeting",
                "organizer: Avery Example",
            ],
        },
    ]
}

fn written(action: EventAction, id: &str) -> Response {
    Response::EventWritten(EventWritten {
        action,
        id: Some(s(id)),
        event: None,
    })
}

/// The calendar writes: each one's request, and what its answer shows.
fn calendar_write_cases() -> Vec<Case> {
    calendar_respond_cases()
        .into_iter()
        .chain(calendar_create_cases())
        .chain(calendar_cancel_cases())
        .chain(calendar_alert_cases())
        .collect()
}

/// `calendar respond`, each answer, with a note, for the series and unsent.
fn calendar_respond_cases() -> Vec<Case> {
    let respond = |answer, note: Option<&str>, no_send, series| Request::RespondEvent {
        event: s("AAMk-sync"),
        answer,
        note: note.map(s),
        no_send,
        series,
    };
    vec![
        Case {
            args: &["calendar", "respond", "AAMk-sync", "accept"],
            account: None,
            request: respond(RsvpChoice::Accept, None, false, false),
            response: written(EventAction::Accepted, "AAMk-sync"),
            shows: &["accepted AAMk-sync"],
        },
        Case {
            args: &[
                "calendar",
                "respond",
                "AAMk-sync",
                "tentative",
                "--note",
                "Maybe",
                "--series",
            ],
            account: None,
            request: respond(RsvpChoice::Tentative, Some("Maybe"), false, true),
            response: written(EventAction::Tentative, "AAMk-series"),
            shows: &["tentative AAMk-series"],
        },
        Case {
            args: &[
                "--account",
                "1",
                "calendar",
                "respond",
                "AAMk-sync",
                "decline",
                "--no-send",
            ],
            account: Some("1"),
            request: respond(RsvpChoice::Decline, None, true, false),
            response: written(EventAction::Declined, "AAMk-sync"),
            shows: &["declined AAMk-sync"],
        },
    ]
}

/// A new event with each field of the form.
fn planning() -> NewEvent {
    NewEvent {
        subject: s("Planning"),
        start: s("2026-11-02T10:00"),
        end: Some(s("2026-11-02T11:00")),
        attendees: vec![s("avery@example.com"), s("riley@example.com")],
        optional: vec![s("casey@example.com")],
        location: Some(s("Room 1")),
        body: Some(s("Agenda")),
        online: true,
        repeat: Some(RepeatChoice::Weekly),
        until: Some(s("2026-11-30")),
        ..NewEvent::default()
    }
}

/// `calendar create`, with each field, all day, and with a length.
fn calendar_create_cases() -> Vec<Case> {
    vec![
        Case {
            args: &[
                "calendar",
                "create",
                "--title",
                "Planning",
                "--start",
                "2026-11-02T10:00",
                "--end",
                "2026-11-02T11:00",
                "--attendee",
                "avery@example.com,riley@example.com",
                "--optional",
                "casey@example.com",
                "--location",
                "Room 1",
                "--body",
                "Agenda",
                "--teams-meeting",
                "--repeat",
                "weekly",
                "--until",
                "2026-11-30",
            ],
            account: None,
            request: Request::CreateEvent(Box::new(planning())),
            response: Response::EventWritten(EventWritten {
                action: EventAction::Created,
                id: Some(s("AAMk-new")),
                event: Some(Box::new(calendar_row("AAMk-new", "Planning", true))),
            }),
            shows: &[
                "created AAMk-new",
                "subject:   Planning",
                "location:  Microsoft Teams Meeting",
            ],
        },
        Case {
            args: &[
                "calendar",
                "create",
                "--start",
                "2026-11-02",
                "--all-day",
                "--location",
                " ",
            ],
            account: None,
            request: Request::CreateEvent(Box::new(NewEvent {
                start: s("2026-11-02"),
                all_day: true,
                ..NewEvent::default()
            })),
            response: Response::EventWritten(EventWritten {
                action: EventAction::Created,
                id: None,
                event: None,
            }),
            shows: &["created"],
        },
        Case {
            args: &["calendar", "create", "--start", "2026-11-02T10:00", "--duration", "45"],
            account: None,
            request: Request::CreateEvent(Box::new(NewEvent {
                start: s("2026-11-02T10:00"),
                minutes: Some(45),
                ..NewEvent::default()
            })),
            response: written(EventAction::Created, "AAMk-new"),
            shows: &["created AAMk-new"],
        },
    ]
}

/// `calendar cancel`, of a series with a note, and of an event for nobody.
fn calendar_cancel_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["calendar", "cancel", "AAMk-review", "--note", "Moved", "--series"],
            account: None,
            request: Request::CancelEvent {
                event: s("AAMk-review"),
                note: Some(s("Moved")),
                series: true,
            },
            response: written(EventAction::Cancelled, "AAMk-series"),
            shows: &["cancelled AAMk-series"],
        },
        Case {
            args: &["calendar", "cancel", "AAMk-quiet"],
            account: None,
            request: Request::CancelEvent {
                event: s("AAMk-quiet"),
                note: None,
                series: false,
            },
            response: written(EventAction::Deleted, "AAMk-quiet"),
            shows: &["deleted AAMk-quiet"],
        },
    ]
}

/// `calendar reminder` and `calendar meeting-started`.
fn calendar_alert_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["calendar", "reminder", "AAMk-weekly", "off", "--series"],
            account: None,
            request: Request::SetEventAlert {
                event: s("AAMk-weekly"),
                alert: teams_ctl::protocol::EventAlert::Reminder,
                op: teams_ctl::protocol::Toggle::Off,
                series: true,
            },
            response: written(EventAction::ReminderOff, "AAMk-weekly"),
            shows: &["reminder off AAMk-weekly"],
        },
        Case {
            args: &["calendar", "meeting-started", "AAMk-sync", "toggle"],
            account: None,
            request: Request::SetEventAlert {
                event: s("AAMk-sync"),
                alert: teams_ctl::protocol::EventAlert::MeetingStarted,
                op: teams_ctl::protocol::Toggle::Toggle,
                series: false,
            },
            response: written(EventAction::MeetingStartedOn, "AAMk-sync"),
            shows: &["meeting started notification on AAMk-sync"],
        },
    ]
}

/// `join meeting`, with and without `--now`.
fn join_meeting_cases() -> Vec<Case> {
    let join = |now| Request::JoinMeeting {
        event: s("AAMk-sync"),
        now,
    };
    vec![
        Case {
            args: &["join", "meeting", "AAMk-sync"],
            account: None,
            request: join(false),
            response: Response::Done,
            shows: &[],
        },
        Case {
            args: &["--account", "a@lab.invalid", "join", "meeting", "AAMk-sync", "--now"],
            account: Some("a@lab.invalid"),
            request: join(true),
            response: Response::Call(call_row("connecting", false, false, false)),
            shows: &["7   a@lab.invalid  19:lab@thread.v2  connecting"],
        },
    ]
}

/// The request `download` asks with `dir` and the selection given.
fn download(dir: &Path, name: Option<&str>, index: Option<u32>, all: bool, force: bool) -> Request {
    Request::Download {
        chat: s("Lab chat"),
        message: s("1700000000000"),
        name: name.map(s),
        index,
        all,
        dir: dir.to_str().unwrap().to_owned(),
        force,
    }
}

fn saved_file(index: u32, name: &str, dir: &Path, size: u64) -> SavedFile {
    SavedFile {
        index,
        name: s(name),
        path: dir.join(name).to_str().unwrap().to_owned(),
        size,
    }
}

#[test]
fn download_asks_for_the_selected_attachments_in_an_absolute_folder_and_prints_where_they_are() {
    let out = tempfile::tempdir().unwrap();
    let out = out.path();
    let here = std::env::current_dir().unwrap();
    let out_arg = out.to_str().unwrap();
    let cases: Vec<(Vec<&str>, Request, Vec<SavedFile>)> = vec![
        (
            vec!["download", "Lab chat", "1700000000000", "--out", out_arg],
            download(out, None, None, false, false),
            vec![saved_file(1, "report.pdf", out, 18)],
        ),
        (
            vec![
                "download",
                "Lab chat",
                "1700000000000",
                "--name",
                "report.pdf",
                "--out",
                out_arg,
                "--force",
            ],
            download(out, Some("report.pdf"), None, false, true),
            vec![saved_file(1, "report.pdf", out, 18)],
        ),
        (
            vec![
                "download",
                "Lab chat",
                "1700000000000",
                "--index",
                "2",
                "--out",
                out_arg,
            ],
            download(out, None, Some(2), false, false),
            vec![saved_file(2, "picture-2.png", out, 4)],
        ),
        (
            vec!["download", "Lab chat", "1700000000000", "--all", "--out", "saved/here"],
            download(&here.join("saved").join("here"), None, None, true, false),
            vec![
                saved_file(1, "report.pdf", out, 18),
                saved_file(2, "picture-2.png", out, 4),
            ],
        ),
        (
            vec!["download", "Lab chat", "1700000000000", "--all"],
            download(&here, None, None, true, false),
            vec![saved_file(1, "report.pdf", out, 18)],
        ),
    ];
    for (args, asked, files) in cases {
        let shows: Vec<String> = files
            .iter()
            .map(|file| format!("saved {} ({} bytes)", file.path, file.size))
            .collect();
        let (run, request) = run_one(Server::answering(Response::Downloaded { files }), &args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(request.request, asked, "{args:?}");
        assert_eq!(run.stdout, shows.join("\n") + "\n", "{args:?}");
    }
}

#[test]
fn download_with_two_selections_is_a_usage_error_and_a_refusal_exits_1() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["download", "Lab chat", "1", "--name", "a.pdf", "--all"][..],
        &["download", "Lab chat", "1", "--index", "1", "--name", "a.pdf"],
        &["download", "Lab chat", "1", "--index", "1", "--all"],
        &["download", "Lab chat"],
    ] {
        let run = ctl(home.path(), &home.path().join("nobody.sock"), args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
    let server = Server::new(Box::new(|request: &RequestLine| {
        (
            vec![error_line(
                request.id,
                ErrorCode::FileExists,
                "report.pdf is in the folder already: --force replaces it",
            )],
            true,
        )
    }));
    let run = ctl(
        server.dir.path(),
        &server.path,
        &["download", "Lab chat", "1", "--out", "/tmp"],
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("file_exists: report.pdf"), "{}", run.stderr);
}

#[cfg(unix)]
fn not_utf_8_folder() -> OsString {
    use std::os::unix::ffi::OsStringExt as _;
    OsString::from_vec(b"/tmp/not-\xffutf-8".to_vec())
}

#[cfg(windows)]
fn not_utf_8_folder() -> OsString {
    use std::os::windows::ffi::OsStringExt as _;
    let unpaired_surrogate = 0xD800;
    let mut wide: Vec<u16> = r"C:\not-".encode_utf16().collect();
    wide.push(unpaired_surrogate);
    wide.extend("utf-8".encode_utf16());
    OsString::from_wide(&wide)
}

#[test]
fn a_download_folder_that_is_not_utf_8_exits_2_before_connecting() {
    let out = not_utf_8_folder();
    let cli = Cli::try_parse_from([
        OsString::from("ngteamsctl"),
        OsString::from("download"),
        OsString::from("Lab chat"),
        OsString::from("1"),
        OsString::from("--out"),
        out,
    ])
    .unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run(&cli, &Env::default(), &mut out, &mut err), Exit::NoApp);
    assert!(out.is_empty());
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "ngteamsctl: the command couldn't be read: the folder's path isn't UTF-8\n"
    );
}

#[test]
fn a_channel_read_is_waited_for_past_its_sync_and_teams_past_their_first_read() {
    let slack = Timeouts::default().read;
    for args in [
        &["ngteamsctl", "messages", "Team > General"][..],
        &["ngteamsctl", "thread", "Team > General", "1"],
    ] {
        let parsed = Cli::try_parse_from(args).unwrap();
        let history = if args[1] == "messages" {
            HISTORY_LOAD
        } else {
            Duration::ZERO
        };
        assert_eq!(answer_time(&parsed.command), CHANNEL_SYNC + history + slack, "{args:?}");
    }
    let parsed = Cli::try_parse_from(["ngteamsctl", "teams"]).unwrap();
    assert_eq!(answer_time(&parsed.command), TEAMS_ANSWER + slack);
}

#[test]
fn a_download_is_waited_for_past_the_app_s_own_bound_on_it() {
    let parsed = Cli::try_parse_from(["ngteamsctl", "download", "Lab chat", "1", "--all"]).unwrap();
    assert_eq!(answer_time(&parsed.command), DOWNLOAD_ANSWER + Timeouts::default().read);
}

#[test]
fn each_calendar_command_asks_its_request_and_prints_its_answer() {
    for case in calendar_cases()
        .into_iter()
        .chain(calendar_write_cases())
        .chain(join_meeting_cases())
    {
        let args = case.args;
        let (run, request) = run_one(Server::answering(case.response), args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(request.request, case.request, "{args:?}");
        assert_eq!(request.account.as_deref(), case.account, "{args:?}");
        for shown in case.shows {
            assert!(
                run.stdout.contains(&expected_clock(shown)),
                "{args:?}: {shown:?} not in\n{}",
                run.stdout
            );
        }
        if case.shows.is_empty() {
            assert_eq!(run.stdout, "", "{args:?}");
        }
    }
}

#[test]
fn a_calendar_date_that_does_not_read_or_a_join_without_a_chat_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["calendar", "--from", "2026-13-01"][..],
        &["calendar", "--to", "tomorrow"],
        &["calendar", "--today", "--from", "2026-11-02"],
        &["calendar", "show"],
        &["join"],
        &["join", "meeting"],
        &["calendar", "respond", "AAMk"],
        &["calendar", "respond", "AAMk", "maybe"],
        &["calendar", "respond", "AAMk", "accept", "--note", "x", "--no-send"],
        &["calendar", "create", "--title", "No start"],
        &[
            "calendar",
            "create",
            "--start",
            "2026-11-02",
            "--all-day",
            "--duration",
            "30",
        ],
        &[
            "calendar",
            "create",
            "--start",
            "2026-11-02T10:00",
            "--end",
            "2026-11-02T11:00",
            "--duration",
            "30",
        ],
        &[
            "calendar",
            "create",
            "--start",
            "2026-11-02T10:00",
            "--until",
            "2026-11-30",
        ],
        &[
            "calendar",
            "create",
            "--start",
            "2026-11-02T10:00",
            "--repeat",
            "hourly",
        ],
        &[
            "calendar",
            "create",
            "--start",
            "2026-11-02T10:00",
            "--repeat",
            "daily",
            "--until",
            "soon",
        ],
        &["calendar", "cancel"],
    ] {
        let run = ctl(home.path(), &home.path().join("nobody.sock"), args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn a_new_event_s_bad_times_are_a_usage_error_told_before_any_app_is_asked() {
    let home = tempfile::tempdir().unwrap();
    for (times, why) in [
        (
            &["--start", "tomorrow"][..],
            r#""tomorrow" isn't a local time (YYYY-MM-DDTHH:MM)"#,
        ),
        (
            &["--start", "2026-11-02T10:00", "--end", "2026-11-02T09:30"],
            "the event's end (2026-11-02T09:30) isn't after its start (2026-11-02T10:00)",
        ),
        (
            &["--start", "2026-11-02T10:00", "--end", "2026-11-02T25:00"],
            r#""2026-11-02T25:00" isn't a local time (YYYY-MM-DDTHH:MM)"#,
        ),
        (
            &["--start", "2026-11-02T10:00", "--duration", "0"],
            "the event's end (2026-11-02T10:00) isn't after its start (2026-11-02T10:00)",
        ),
        (
            &["--all-day", "--start", "2026-11-02T10:00"],
            r#""2026-11-02T10:00" isn't a date (YYYY-MM-DD)"#,
        ),
        (
            &["--all-day", "--start", "2026-11-05", "--end", "2026-11-04"],
            "the last day (2026-11-04) is before the first day (2026-11-05)",
        ),
        (
            &[
                "--start",
                "2026-11-02T10:00",
                "--repeat",
                "daily",
                "--until",
                "2026-11-01",
            ],
            "the series' last day (2026-11-01) is before its start (2026-11-02)",
        ),
    ] {
        let args: Vec<&str> = ["calendar", "create"]
            .into_iter()
            .chain(times.iter().copied())
            .collect();
        // no app runs on this socket: the error is the time's, not the missing app's
        let run = ctl(home.path(), &home.path().join("nobody.sock"), &args);
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (2, format!("ngteamsctl: {why}\n").as_str()),
            "{times:?}"
        );
    }
}

#[test]
fn a_mention_without_its_name_in_the_text_or_without_whom_it_names_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    for (args, why) in [
        (
            &["send", "Lab chat", "hi Bea", "--mention", "8:orgid:b=Bea"][..],
            "the text holds no @Bea: write it where the mention goes",
        ),
        (
            &[
                "edit",
                "Lab chat",
                "1700000000000",
                "hi @Be",
                "--mention",
                "8:orgid:b=Bea",
            ],
            "the text holds no @Bea: write it where the mention goes",
        ),
        (
            &["send", "Lab chat", "hi", "--mention", " =Bea"],
            "name whom to mention: an MRI, a UPN or `everyone`",
        ),
        (
            &["send", "Lab chat", "hi", "--mention", "8:orgid:b= "],
            "the mention of 8:orgid:b has an empty name after `=`",
        ),
    ] {
        // no app runs on this socket: the error is the mention's, not the missing app's
        let run = ctl(home.path(), &home.path().join("nobody.sock"), args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert!(run.stderr.contains(why), "{args:?}: {}", run.stderr);
    }
}

#[test]
fn a_meeting_s_join_is_waited_for_as_a_call_command_and_a_calendar_read_past_its_read() {
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat()).unwrap();
    let default = Timeouts::default().read;
    for args in [&["join", "meeting", "AAMk"][..], &["join", "meeting", "AAMk", "--now"]] {
        assert_eq!(answer_time(&parsed(args).command), CALL_ANSWER + default, "{args:?}");
    }
    assert_eq!(answer_time(&parsed(&["camera-stats"]).command), default);
    for args in [&["calendar"][..], &["calendar", "show", "AAMk"]] {
        assert_eq!(
            answer_time(&parsed(args).command),
            CALENDAR_ANSWER + default,
            "{args:?}"
        );
    }
    for args in [
        &["calendar", "respond", "AAMk", "accept"][..],
        &["calendar", "create", "--start", "2026-11-02T10:00"],
        &["calendar", "cancel", "AAMk"],
    ] {
        assert_eq!(
            answer_time(&parsed(args).command),
            EVENT_WRITE_ANSWER + default,
            "{args:?}"
        );
    }
}

#[test]
fn an_event_without_a_meeting_exits_1_with_its_code() {
    let server = Server::new(Box::new(|request: &RequestLine| {
        (
            vec![error_line(
                request.id,
                ErrorCode::NoMeeting,
                "Release day isn't a Teams meeting the app can join",
            )],
            true,
        )
    }));
    let run = ctl(
        server.dir.path(),
        &server.path,
        &["join", "meeting", "AAMk-day", "--now"],
    );
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("no_meeting: Release day"), "{}", run.stderr);
}

const LINK: &str = "https://teams.cloud.microsoft/l/chat/19%3Alab%40thread.v2/conversations";

#[test]
fn open_link_exits_as_the_hand_off_launch_and_is_waited_for_past_a_meeting_s_read() {
    let refused = Server::new(Box::new(|request: &RequestLine| {
        (
            vec![error_line(
                request.id,
                ErrorCode::UnknownChat,
                "We can't take you to that message because it's in a chat you're not in.",
            )],
            true,
        )
    }));
    let run = ctl(refused.dir.path(), &refused.path, &["open-link", LINK]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("unknown_chat: We can't take you"), "{}", run.stderr);

    let shown = Response::UiState(UiState {
        shown: Some(s("a@lab.invalid")),
        view: View::Chat,
        chat: None,
        chat_title: None,
        window: WindowState::Shown,
        call_window: false,
        activity: false,
    });
    let (run, request) = run_one(Server::answering(shown), &["open-link", "https://example.invalid/x"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        request.request,
        Request::OpenLink {
            url: s("https://example.invalid/x")
        }
    );
    assert_eq!(run.stdout, "");
    assert!(
        run.stderr.contains(teams_ctl::protocol::LINK_NOT_OPENED),
        "{}",
        run.stderr
    );

    let parsed = Cli::try_parse_from(["ngteamsctl", "open-link", LINK]).unwrap();
    assert_eq!(answer_time(&parsed.command), CALENDAR_ANSWER + Timeouts::default().read);
}

#[test]
fn a_switch_other_than_on_off_or_toggle_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    for args in [&["mute", "loud"][..], &["camera"]] {
        let run = ctl(home.path(), &home.path().join("nobody.sock"), args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn a_call_command_s_answer_is_waited_for_past_the_app_s_own_bound_on_it() {
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat()).unwrap();
    let default = Timeouts::default().read;
    for args in [
        &["call", "Lab chat"][..],
        &["answer"],
        &["decline"],
        &["hangup"],
        &["join", "Lab group"],
        &["mute", "on"],
        &["camera", "toggle"],
    ] {
        assert_eq!(answer_time(&parsed(args).command), CALL_ANSWER + default, "{args:?}");
    }
    assert_eq!(answer_time(&parsed(&["calls"]).command), default);
}

#[test]
fn a_refused_call_command_exits_1_with_its_code() {
    let server = Server::new(Box::new(|request: &RequestLine| {
        (
            vec![error_line(request.id, ErrorCode::NotRinging, "no call rings")],
            true,
        )
    }));
    let run = ctl(server.dir.path(), &server.path, &["answer"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("not_ringing: no call rings"), "{}", run.stderr);
}

#[test]
fn a_status_choice_the_menu_doesn_t_have_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    let run = ctl(
        home.path(),
        &home.path().join("nobody.sock"),
        &["status", "set", "offline"],
    );
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("offline"), "{}", run.stderr);
}

#[test]
fn send_reads_its_text_from_stdin_with_a_dash() {
    let server = Server::answering(outbox(3, "send", OutboxState::Sent));
    let run = ctl_fed(
        server.dir.path(),
        &server.path,
        &["send", "Lab chat", "-"],
        Some(b"piped\nlines\n"),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let requests = server.requests();
    assert_eq!(
        requests.iter().map(|line| &line.request).collect::<Vec<_>>(),
        [&Request::Send {
            chat: s("Lab chat"),
            text: s("piped\nlines\n"),
            markdown: false,
            mentions: Vec::new(),
            reply_to: None,
            wait: false,
        }]
    );
}

#[test]
fn a_write_whose_stdin_is_not_utf_8_exits_2_before_connecting() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["send", "Lab chat", "-"][..],
        &["edit", "Lab chat", "1700000000000", "-"],
    ] {
        let socket = home.path().join("nobody.sock");
        let run = ctl_fed(home.path(), &socket, args, Some(b"not \xff utf-8"));
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
        assert!(
            run.stderr
                .starts_with("ngteamsctl: the command couldn't be read: stdin couldn't be read: "),
            "{args:?}: {}",
            run.stderr
        );
    }
}

#[test]
fn a_write_whose_row_failed_or_waited_unsent_exits_1() {
    for (args, state, code) in [
        (&["send", "Lab chat", "hi"][..], OutboxState::Failed, 1),
        (&["send", "Lab chat", "hi", "--json"][..], OutboxState::Failed, 1),
        (&["send", "Lab chat", "hi"][..], OutboxState::Queued, 0),
        (&["send", "Lab chat", "hi", "--wait"][..], OutboxState::Unknown, 1),
        (
            &["send", "Lab chat", "hi", "--wait", "--json"][..],
            OutboxState::Unknown,
            1,
        ),
        (&["send", "Lab chat", "hi", "--wait"][..], OutboxState::Sent, 0),
    ] {
        let (run, _) = run_one(Server::answering(outbox(3, "send", state)), args);
        assert_eq!(run.code, code, "{args:?} {state:?}: {}", run.stderr);
        assert!(run.stdout.contains("send"), "the row is printed: {}", run.stdout);
    }
}

#[test]
fn a_write_s_answer_is_waited_for_past_the_app_s_own_bound_on_it() {
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat()).unwrap();
    let default = Timeouts::default().read;
    for args in [
        &["send", "Lab chat", "hi"][..],
        &["edit", "Lab chat", "1", "hi"],
        &["read", "Lab chat"],
        &["new-chat", "8:orgid:b"],
        &["resend", "3"],
        &["rename", "Lab chat", "Lab plans"],
        &["add-people", "Lab chat", "8:orgid:d"],
        &["mark-unread", "Lab chat"],
        &["activity", "read", "1"],
        &["activity", "read", "--all"],
        &["activity", "unread", "1"],
    ] {
        let waited = answer_time(&parsed(args).command);
        assert!(waited > WRITE_ANSWER, "{args:?}: {waited:?}");
        assert!(waited <= WRITE_ANSWER + default, "{args:?}: {waited:?}");
        let with_wait = answer_time(&parsed(&[args, &["--wait"]].concat()).command);
        assert!(with_wait > WRITE_ANSWER + WRITE_WAIT, "{args:?}: {with_wait:?}");
    }
    assert_eq!(answer_time(&parsed(&["chats"]).command), default);
    assert_eq!(answer_time(&parsed(&["status", "set", "busy"]).command), default);
    assert_eq!(answer_time(&parsed(&["sync"]).command), SYNC_ANSWER + default);
}

#[test]
fn a_write_left_unanswered_says_it_may_still_go_out_and_where_to_look() {
    let told = |error: &ClientError, unanswered: Option<&str>| {
        let mut err = Vec::new();
        let exit = ask_failed(&mut err, error, unanswered);
        (exit, String::from_utf8(err).unwrap())
    };
    let (exit, write) = told(&ClientError::Timeout, Some(UNANSWERED_WRITE));
    assert_eq!(exit, Exit::Error);
    assert!(write.contains("may still go out"), "{write}");
    assert!(write.contains("--kind outbox"), "{write}");
    let (exit, event) = told(&ClientError::Timeout, Some(UNANSWERED_EVENT_WRITE));
    assert_eq!(exit, Exit::Error);
    assert!(event.contains("may still go out"), "{event}");
    assert!(event.contains("`ngteamsctl calendar show <id>`"), "{event}");
    // a read that timed out wrote nothing; a write the app closed on or refused is told as any other
    for (error, write) in [
        (ClientError::Timeout, None),
        (ClientError::Closed, Some(UNANSWERED_WRITE)),
        (
            ClientError::Server(CtlError::new(ErrorCode::Engine, "the engine stopped")),
            Some(UNANSWERED_WRITE),
        ),
    ] {
        let (exit, said) = told(&error, write);
        assert_eq!(exit, Exit::Error);
        assert!(said.contains(&error.to_string()), "{said}");
        assert!(!said.contains("may still go out"), "{said}");
    }
}

#[test]
fn each_command_asks_its_request_and_prints_its_answer() {
    for case in read_cases()
        .into_iter()
        .chain(list_cases())
        .chain(search_cases())
        .chain(search_hit_cases())
        .chain(history_cases())
        .chain(channel_cases())
        .chain(activity_cases())
        .chain(ui_cases())
        .chain(message_write_cases())
        .chain(chat_write_cases())
        .chain(rich_write_cases())
        .chain(chat_admin_cases())
        .chain(chat_admin_more_cases())
        .chain(status_cases())
        .chain(call_cases())
        .chain(camera_stats_cases())
    {
        let (run, request) = run_one(Server::answering(case.response), case.args);
        assert_eq!(run.code, 0, "{:?}: {}", case.args, run.stderr);
        assert_eq!(request.request, case.request, "{:?}", case.args);
        assert_eq!(request.account.as_deref(), case.account, "{:?}", case.args);
        let lines: Vec<&str> = run.stdout.lines().collect();
        for shown in case.shows {
            assert!(
                lines.contains(&expected_clock(shown).as_str()),
                "{:?}: {shown:?} not in\n{}",
                case.args,
                run.stdout
            );
        }
        if case.shows.is_empty() {
            assert_eq!(run.stdout, "", "{:?}", case.args);
        }
    }
}

#[test]
fn json_prints_the_answer_line_as_it_came() {
    let response = Response::Unread(Unread {
        total: 1,
        chats: vec![UnreadRow {
            chat: s("19:lab@thread.v2"),
            title: s("Lab chat"),
            count: 1,
        }],
    });
    let (run, request) = run_one(Server::answering(response.clone()), &["unread", "--json"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, format!("{}\n", ok(request.id, response)));

    let error = Server::new(Box::new(|request| {
        let line = ResponseLine {
            id: request.id,
            outcome: Outcome::Error(CtlError::new(ErrorCode::NoTray, "no tray item")),
        };
        (vec![serde_json::to_string(&line).unwrap()], false)
    }));
    let (run, _) = run_one(error, &["--json", "window", "hide"]);
    assert_eq!(run.code, 1);
    let line: serde_json::Value = serde_json::from_str(run.stdout.trim()).unwrap();
    assert_eq!(line["error"], json!({"code": "no_tray", "message": "no tray item"}));
}

#[test]
fn an_error_answer_exits_1_and_tells_the_candidates() {
    let server = Server::new(Box::new(|request| {
        let error = CtlError {
            candidates: vec![
                ChatRef {
                    id: s("19:a@thread.v2"),
                    title: s("Lab"),
                },
                ChatRef {
                    id: s("19:b@thread.v2"),
                    title: s("Lab"),
                },
            ],
            ..CtlError::new(ErrorCode::AmbiguousChat, "2 chats are called Lab")
        };
        let line = ResponseLine {
            id: request.id,
            outcome: Outcome::Error(error),
        };
        (vec![serde_json::to_string(&line).unwrap()], false)
    }));
    let (run, _) = run_one(server, &["messages", "Lab"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "ngteamsctl: ambiguous_chat: 2 chats are called Lab\n  19:a@thread.v2  Lab\n  19:b@thread.v2  Lab\n"
    );
}

#[test]
fn no_app_exits_2() {
    let home = tempfile::tempdir().unwrap();
    let run = ctl(home.path(), &home.path().join("nobody.sock"), &["status"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("no ngteams is running on"), "{}", run.stderr);
}

#[test]
fn a_usage_error_exits_2() {
    let home = tempfile::tempdir().unwrap();
    let nobody = home.path().join("nobody.sock");
    for args in [
        &["frobnicate"][..],
        &["window", "sideways"],
        &["action"],
        &["--lab", "a", "--read-only", "status"],
        &["activity", "read"],
        &["activity", "read", "1", "--all"],
        &["add-people", "Lab chat"],
        &["add-people", "Lab chat", "8:orgid:d", "--history", "0"],
        &["add-people", "Lab chat", "8:orgid:d", "--history", "some"],
    ] {
        let run = ctl(home.path(), &nobody, args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(run.stderr.starts_with("error:"), "{args:?}: {}", run.stderr);
    }
    let run = ctl(home.path(), &nobody, &["--help"]);
    assert_eq!(run.code, 0);
    assert!(run.stdout.contains("events"));
}

#[test]
fn events_kinds_lists_every_kind_without_asking_the_app() {
    let home = tempfile::tempdir().unwrap();
    let run = ctl(home.path(), &home.path().join("nobody.sock"), &["events", "kinds"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let kinds: Vec<&str> = run.stdout.lines().collect();
    let expected: Vec<&str> = CtlEvent::KINDS
        .iter()
        .copied()
        .filter(|kind| *kind != "lagged")
        .collect();
    assert_eq!(kinds, expected);
}

#[test]
fn completions_print_each_shell_s_script_naming_the_subcommands_without_asking_the_app() {
    let home = tempfile::tempdir().unwrap();
    let nobody = home.path().join("nobody.sock");
    for (shell, marker) in [
        ("bash", "complete -F _ngteamsctl"),
        ("fish", "complete -c ngteamsctl"),
        ("zsh", "#compdef ngteamsctl"),
    ] {
        let run = ctl(home.path(), &nobody, &["completions", shell]);
        assert_eq!(run.code, 0, "{shell}: {}", run.stderr);
        assert!(run.stdout.contains(marker), "{shell}: {}", run.stdout);
        for subcommand in [
            "status",
            "chats",
            "messages",
            "send",
            "new-chat",
            "call",
            "hangup",
            "calendar",
            "events",
            "wait",
            "completions",
        ] {
            assert!(run.stdout.contains(subcommand), "{shell} lacks {subcommand}");
        }
    }
    assert!(!nobody.exists());
    let run = ctl(home.path(), &nobody, &["completions", "tcsh"]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.starts_with("error:"), "{}", run.stderr);
}

#[test]
fn completions_into_a_writer_that_fails_is_an_error() {
    struct Broken;
    impl std::io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("full"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert!(completions(ShellArg::Zsh, &mut Broken).is_err());
    let mut script = Vec::new();
    completions(ShellArg::Fish, &mut script).unwrap();
    assert!(String::from_utf8(script).unwrap().contains("complete -c ngteamsctl"));
}

fn typing(on: bool) -> CtlEvent {
    CtlEvent::Typing {
        chat: s("19:lab@thread.v2"),
        who: Some(s("8:orgid:b")),
        on,
    }
}

/// A server answering the subscribe with `events` and then closing the stream, or holding it open (`hold`).
fn streaming(events: Vec<String>, hold: bool) -> Server {
    Server::new(Box::new(move |request| {
        let mut lines = vec![ok(request.id, Response::Subscribed)];
        lines.extend(events.iter().cloned());
        (lines, hold)
    }))
}

#[test]
fn events_follow_prints_each_event_until_the_app_closes_the_stream() {
    let server = streaming(
        vec![event(typing(true)), event(typing(false)), event(CtlEvent::CaughtUp)],
        false,
    );
    let args = [
        "events",
        "--follow",
        "--account",
        "a@lab.invalid",
        "--kind",
        "typing,caught_up",
        "--kind",
        "message*",
        "--chat",
        "Lab chat",
        "--from",
        "Lab B",
        "--mentions",
        "--detail",
        "--lead",
        "10",
        "--lead",
        "0",
    ];
    let (run, request) = run_one(server, &args);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        expected_clock(
            "22:13:20 a@lab.invalid typing 19:lab@thread.v2 8:orgid:b on\n\
         22:13:20 a@lab.invalid typing 19:lab@thread.v2 8:orgid:b off\n\
         22:13:20 a@lab.invalid caught_up\n"
        )
    );
    assert_eq!(request.account.as_deref(), Some("a@lab.invalid"));
    assert_eq!(
        request.request,
        Request::Subscribe {
            filter: EventFilter {
                kinds: vec![s("typing"), s("caught_up"), s("message*")],
                account: None,
                chat: Some(s("Lab chat")),
                from: Some(s("Lab B")),
                mentions_me: true,
                detail: true,
                leads: vec![10, 0],
            }
        }
    );
}

#[test]
fn events_without_follow_prints_the_first_event_and_json_its_line() {
    let first = event(typing(true));
    let (run, request) = run_one(
        streaming(vec![first.clone(), event(typing(false))], true),
        &["events", "--json"],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, format!("{first}\n"));
    assert_eq!(
        request.request,
        Request::Subscribe {
            filter: EventFilter::default()
        }
    );
}

#[test]
fn a_lagged_stream_exits_1() {
    let lagged = serde_json::to_string(&EventLine {
        account: None,
        at: 1_700_000_000_000,
        event: CtlEvent::Lagged,
    })
    .unwrap();
    let (run, _) = run_one(
        streaming(vec![event(typing(true)), lagged], true),
        &["events", "--follow"],
    );
    assert_eq!(run.code, 1);
    assert!(
        run.stdout.ends_with("- lagged events were dropped: the stream ends\n"),
        "{}",
        run.stdout
    );
    assert!(run.stderr.contains("fell behind"), "{}", run.stderr);
}

fn said(text: &str) -> CtlEvent {
    CtlEvent::Message {
        chat: s("19:lab@thread.v2"),
        message: s("1"),
        sender: Some(s("8:orgid:b")),
        sender_name: Some(s("Lab B")),
        text: s(text),
        from_me: false,
        mentions_me: false,
        source: MessageSource::Push,
        parts: Box::default(),
        row: Box::default(),
    }
}

#[test]
fn wait_prints_the_first_event_that_matches() {
    let server = streaming(
        vec![event(said("not yet")), event(said("deploy done")), event(said("later"))],
        true,
    );
    let (run, request) = run_one(
        server,
        &["wait", "message", "--match", "deploy (done|failed)", "--timeout", "5"],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        expected_clock("22:13:20 a@lab.invalid message 19:lab@thread.v2 1 Lab B: deploy done\n")
    );
    let Request::Subscribe { filter } = request.request else {
        panic!("{request:?}");
    };
    assert_eq!(filter.kinds, vec![s("message")]);
}

#[test]
fn wait_times_out_with_exit_3() {
    let server = streaming(vec![event(said("not yet"))], true);
    let started = Instant::now();
    let (run, _) = run_one(server, &["wait", "message", "--match", "never", "--timeout", "0.3"]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert_eq!(run.stdout, "");
    assert!(run.stderr.contains("no matching event came in time"), "{}", run.stderr);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn wait_on_a_stream_the_app_closes_exits_1() {
    let (run, _) = run_one(streaming(vec![], false), &["wait", "call"]);
    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("the app closed the stream"), "{}", run.stderr);
}

#[test]
fn a_bad_timeout_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    let run = ctl(
        home.path(),
        &home.path().join("nobody.sock"),
        &["wait", "call", "--timeout", "soon"],
    );
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("isn't a number of seconds"), "{}", run.stderr);
    let run = ctl(
        home.path(),
        &home.path().join("nobody.sock"),
        &["wait", "call", "--timeout=-1"],
    );
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("isn't a number of seconds"), "{}", run.stderr);
}

#[test]
fn an_app_that_closes_before_answering_exits_1() {
    let server = Server::new(Box::new(|_| (vec![], false)));
    let (run, _) = run_one(server, &["status"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stderr, "ngteamsctl: the app closed the connection\n");
}

fn error_line(id: u64, code: ErrorCode, message: &str) -> String {
    serde_json::to_string(&ResponseLine {
        id,
        outcome: Outcome::Error(CtlError::new(code, message)),
    })
    .unwrap()
}

#[test]
fn a_refused_subscription_exits_1() {
    let server = Server::new(Box::new(|request| {
        (
            vec![error_line(request.id, ErrorCode::UnknownChat, "no chat is Nope")],
            false,
        )
    }));
    let (run, _) = run_one(server, &["events", "--chat", "Nope"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stderr, "ngteamsctl: unknown_chat: no chat is Nope\n");
}

#[test]
fn a_refused_subscription_prints_its_error_line_with_json() {
    let server = Server::new(Box::new(|request| {
        (
            vec![error_line(request.id, ErrorCode::UnknownAccount, "no account is Nope")],
            false,
        )
    }));
    let (run, request) = run_one(server, &["wait", "message", "--json", "--account", "Nope"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stderr, "");
    assert_eq!(
        run.stdout,
        format!(
            "{}\n",
            error_line(request.id, ErrorCode::UnknownAccount, "no account is Nope")
        )
    );
}

#[test]
fn an_unknown_event_kind_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    let nobody = home.path().join("nobody.sock");
    for args in [
        &["wait", "mesage"][..],
        &["wait", "lagged"],
        &["events", "--kind", "typing,typng"],
        &["events", "--follow", "--kind", "nothing*"],
    ] {
        let run = ctl(home.path(), &nobody, args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(run.stderr.contains("isn't an event kind"), "{args:?}: {}", run.stderr);
    }
    // a known kind or prefix gets as far as the socket
    for args in [&["wait", "call*"][..], &["events", "--kind", "*,ui"]] {
        let run = ctl(home.path(), &nobody, args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(
            run.stderr.contains("no ngteams is running on"),
            "{args:?}: {}",
            run.stderr
        );
    }
}

/// A fake app that takes the connection and never answers.
fn silent() -> (tempfile::TempDir, PathBuf, JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ctl.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let thread = thread::spawn(move || {
        let mut stream = accept(&listener);
        // read until the client hangs up
        let _ = std::io::copy(&mut stream, &mut std::io::sink());
    });
    (dir, path, thread)
}

#[test]
fn wait_timeout_bounds_a_hello_the_app_never_answers() {
    let (dir, path, thread) = silent();
    let started = Instant::now();
    let run = ctl(dir.path(), &path, &["wait", "message", "--timeout", "0.3"]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(run.stderr.contains("no matching event came in time"), "{}", run.stderr);
    assert!(started.elapsed() < Duration::from_secs(5));
    thread.join().unwrap();
}

#[test]
fn wait_timeout_bounds_a_subscribe_the_app_never_answers() {
    let server = Server::new(Box::new(|_| (vec![], true)));
    let started = Instant::now();
    let (run, request) = run_one(server, &["wait", "message", "--timeout", "0.3"]);
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(run.stderr.contains("no matching event came in time"), "{}", run.stderr);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(matches!(request.request, Request::Subscribe { .. }));
}

#[test]
fn wait_with_no_time_left_times_out_before_connecting() {
    let home = tempfile::tempdir().unwrap();
    let run = ctl(
        home.path(),
        &home.path().join("nobody.sock"),
        &["wait", "message", "--timeout", "0"],
    );
    assert_eq!(run.code, 3, "{}", run.stderr);
    assert!(run.stderr.contains("no matching event came in time"), "{}", run.stderr);
}

#[test]
fn a_stream_line_that_is_not_an_event_exits_1() {
    let (run, _) = run_one(
        streaming(vec![s("{\"not\":\"an event\"}")], true),
        &["events", "--follow"],
    );
    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("isn't the JSON expected"), "{}", run.stderr);
}

/// A writer whose every write fails as `kind`.
struct Failing(std::io::ErrorKind);

impl std::io::Write for Failing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(self.0.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(self.0.into())
    }
}

/// `args` run in this process against `server`, printing into `out`.
fn run_into(server: Server, args: &[&str], out: &mut dyn std::io::Write) -> Exit {
    let cli = Cli::try_parse_from(std::iter::once("ngteamsctl").chain(args.iter().copied())).unwrap();
    let env = Env {
        socket: Some(server.path.clone().into_os_string()),
        ..Env::default()
    };
    let exit = run(&cli, &env, out, &mut Vec::new());
    server.requests();
    exit
}

#[test]
fn a_reader_gone_ends_quietly_and_another_write_error_is_an_error() {
    use std::io::ErrorKind::{BrokenPipe, PermissionDenied};
    let events = || streaming(vec![event(typing(true))], true);
    assert_eq!(
        run_into(events(), &["events", "--follow"], &mut Failing(BrokenPipe)),
        Exit::Ok
    );
    assert_eq!(
        run_into(events(), &["events", "--json"], &mut Failing(PermissionDenied)),
        Exit::Error
    );
    let status = || Server::answering(Response::Actions { actions: vec![s("x")] });
    assert_eq!(
        run_into(status(), &["action", "list"], &mut Failing(BrokenPipe)),
        Exit::Ok
    );
    assert_eq!(
        run_into(status(), &["action", "list", "--json"], &mut Failing(PermissionDenied)),
        Exit::Error
    );
}

fn env(socket: Option<&str>) -> Env {
    Env {
        socket: socket.map(OsString::from),
        runtime_dir: Some(std::env::temp_dir().join("synthetic/runtime").into_os_string()),
        state_home: Some(std::env::temp_dir().join("synthetic/state").into_os_string()),
        home: Some(std::env::temp_dir().join("synthetic/home").into_os_string()),
    }
}

fn chosen(args: &[&str], env: &Env) -> PathBuf {
    let cli = Cli::try_parse_from(std::iter::once("ngteamsctl").chain(args.iter().copied())).unwrap();
    socket(&cli, env).unwrap()
}

#[test]
fn the_socket_is_the_flag_then_the_variable_then_the_mode() {
    let plain = env(None);
    assert_eq!(
        chosen(&["status"], &plain),
        PathBuf::from(plain.runtime_dir.as_ref().unwrap()).join("ngteams/ctl.sock")
    );
    assert_eq!(
        chosen(&["--lab", "a", "status"], &plain),
        PathBuf::from(plain.state_home.as_ref().unwrap()).join("ngteams-lab/a/ctl.sock")
    );
    assert_eq!(
        chosen(&["status", "--read-only"], &plain),
        PathBuf::from(plain.state_home.as_ref().unwrap()).join("ngteams-read-only/run/ctl.sock")
    );
    let overridden = env(Some("/tmp/x/ctl.sock"));
    assert_eq!(
        chosen(&["--lab", "a", "status"], &overridden),
        Path::new("/tmp/x/ctl.sock")
    );
    assert_eq!(
        chosen(&["--socket", "/tmp/y.sock", "--lab", "a", "status"], &overridden),
        Path::new("/tmp/y.sock")
    );
    let cli = Cli::try_parse_from(["ngteamsctl", "--lab", "../x", "status"]).unwrap();
    assert!(socket(&cli, &plain).is_err());
}

#[test]
fn a_mode_without_a_path_exits_2_before_connecting() {
    let cli = Cli::try_parse_from(["ngteamsctl", "status"]).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run(&cli, &Env::default(), &mut out, &mut err), Exit::NoApp);
    assert!(out.is_empty());
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "ngteamsctl: no socket to talk to: XDG_RUNTIME_DIR isn't set to an absolute path\n"
    );
}

#[test]
fn regex_wait_matches_the_second_buffered_event_in_process() {
    let server = streaming(
        vec![event(said("not yet")), event(said("deploy done")), event(said("later"))],
        true,
    );
    let mut out = Vec::new();
    assert_eq!(
        run_into(
            server,
            &["wait", "message", "--match", "deploy (done|failed)", "--timeout", "5"],
            &mut out
        ),
        Exit::Ok
    );
    assert!(String::from_utf8(out).unwrap().contains("deploy done"));
}

#[test]
fn buffered_message_events_keep_their_text_across_native_pipe_writes() {
    let server = streaming(
        vec![event(said("not yet")), event(said("deploy done")), event(said("later"))],
        true,
    );
    let client = teams_ctl::Client::connect(&server.path, Timeouts::default()).unwrap();
    let mut events = client.subscribe(None, EventFilter::default()).unwrap();
    events.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    for expected in ["not yet", "deploy done", "later"] {
        let actual = events.next_event().unwrap().unwrap();
        let CtlEvent::Message { text, .. } = actual.event else {
            panic!("not a message");
        };
        assert_eq!(text, expected);
    }
    drop(events);
    server.requests();
}

fn people_cases() -> Vec<Case> {
    vec![
        Case {
            args: &["people", "lab", "b", "--limit", "2"],
            account: None,
            request: Request::People {
                query: s("lab b"),
                limit: Some(2),
            },
            response: Response::People {
                people: vec![PeopleRow {
                    mri: Some(s("8:orgid:b")),
                    name: s("Lab B"),
                    email: Some(s("b@lab.invalid")),
                    job_title: Some(s("Tester")),
                    department: None,
                    presence: Some(s("busy")),
                }],
            },
            shows: &["8:orgid:b  busy      Lab B  b@lab.invalid  Tester"],
        },
        Case {
            args: &["person", "b@lab.invalid", "--account", "1"],
            account: Some("1"),
            request: Request::Person {
                who: s("b@lab.invalid"),
            },
            response: Response::Person(Box::new(PersonCard {
                mri: s("8:orgid:b"),
                name: Some(s("Lab B")),
                presence: Some(s("away")),
                ..PersonCard::default()
            })),
            shows: &["mri:      8:orgid:b", "name:     Lab B", "presence: away"],
        },
        Case {
            args: &["presence", "8:orgid:b", "Lab C"],
            account: None,
            request: Request::Presence {
                people: vec![s("8:orgid:b"), s("Lab C")],
            },
            response: Response::Presence {
                people: vec![PresenceRow {
                    mri: s("8:orgid:b"),
                    name: None,
                    availability: s("offline"),
                }],
            },
            shows: &["8:orgid:b  offline"],
        },
    ]
}

#[test]
fn each_people_read_asks_its_request_and_prints_its_answer() {
    for case in people_cases() {
        let args = case.args;
        let (run, request) = run_one(Server::answering(case.response), args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(request.request, case.request, "{args:?}");
        assert_eq!(request.account.as_deref(), case.account, "{args:?}");
        for shown in case.shows {
            assert!(run.stdout.contains(shown), "{args:?}: {shown:?} not in\n{}", run.stdout);
        }
    }
}

#[test]
fn a_people_read_is_waited_for_past_the_app_s_bound_and_names_someone_to_read() {
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat());
    let default = Timeouts::default().read;
    assert_eq!(
        answer_time(&parsed(&["people", "lab"]).unwrap().command),
        PEOPLE_ANSWER + default
    );
    for args in [&["person", "Lab B"][..], &["presence", "Lab B"]] {
        assert_eq!(
            answer_time(&parsed(args).unwrap().command),
            PEOPLE_ANSWER + PRESENCE_WAIT + default,
            "{args:?}"
        );
    }
    let many: Vec<String> = (0..21).map(|index| format!("8:orgid:{index}")).collect();
    let many: Vec<&str> = [&["presence"][..], &many.iter().map(String::as_str).collect::<Vec<_>>()].concat();
    for args in [&["people"][..], &["person"], &["presence"], &many] {
        assert!(parsed(args).is_err(), "{args:?}");
    }
}

#[test]
fn an_ambiguous_person_exits_1_with_the_candidates() {
    let server = Server::new(Box::new(|request: &RequestLine| {
        let error = CtlError {
            candidates: vec![ChatRef {
                id: s("8:orgid:b1"),
                title: s("Lab B <b1@lab.invalid>"),
            }],
            ..CtlError::new(ErrorCode::AmbiguousPerson, "2 people are called Lab B")
        };
        let line = ResponseLine {
            id: request.id,
            outcome: Outcome::Error(error),
        };
        (vec![serde_json::to_string(&line).unwrap()], true)
    }));
    let run = ctl(server.dir.path(), &server.path, &["person", "Lab B"]);
    assert_eq!(run.code, 1, "{}", run.stderr);
    assert!(run.stderr.contains("ambiguous_person: 2 people"), "{}", run.stderr);
    assert!(
        run.stderr.contains("8:orgid:b1  Lab B <b1@lab.invalid>"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_time_reads_as_rfc_3339_or_a_local_date_and_a_date_ends_after_its_day() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    let next = day.succ_opt().unwrap();
    let date = TimeArg::parse(" 2026-11-20 ").unwrap();
    assert_eq!(date, TimeArg::Day(day));
    assert_eq!(date.start(), teams_ctl::protocol::midnight_in(&chrono::Local, day));
    assert_eq!(date.end(), teams_ctl::protocol::midnight_in(&chrono::Local, next));
    let at = TimeArg::parse("2026-11-20T09:00:00+02:00").unwrap();
    assert_eq!(at, TimeArg::At(1_795_158_000_000));
    assert_eq!((at.start(), at.end()), (1_795_158_000_000, 1_795_158_000_000));
    assert_eq!(TimeArg::Day(chrono::NaiveDate::MAX).end(), i64::MAX);
    let refused = TimeArg::parse("yesterday").unwrap_err();
    assert!(refused.contains("RFC 3339"), "{refused}");
}

/// The first instant of `day` in the binary's time zone: UTC on Unix (its `TZ`), the local one on Windows.
fn midnight(day: chrono::NaiveDate) -> i64 {
    #[cfg(windows)]
    {
        teams_ctl::protocol::midnight_in(&chrono::Local, day)
    }
    #[cfg(unix)]
    {
        teams_ctl::protocol::midnight_in(&chrono::Utc, day)
    }
}

#[test]
fn search_fails_when_the_app_answers_another_tab_than_the_kind_asked() {
    let messages = || Response::Search {
        messages: vec![message("8", "the budget")],
        people: Vec::new(),
        files: Vec::new(),
        tab: SearchTab::Messages,
        service: None,
    };
    for args in [
        &["search", "--kind", "people", "lab"][..],
        &["search", "--kind", "files", "lab", "--json"],
    ] {
        let (run, _) = run_one(Server::answering(messages()), args);
        assert_eq!(run.code, 1, "{args:?}: {}", run.stdout);
        assert_eq!(run.stdout, "", "{args:?}");
        assert!(
            run.stderr.contains("does not know `search --kind`: restart it"),
            "{args:?}: {}",
            run.stderr
        );
    }
    let (run, _) = run_one(Server::answering(messages()), &["search", "--kind", "messages", "lab"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
}

#[test]
fn search_and_activity_keep_a_window_by_dates_and_a_time_that_does_not_read_is_a_usage_error() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    let (run, request) = run_one(
        Server::answering(Response::Search {
            messages: Vec::new(),
            people: Vec::new(),
            files: Vec::new(),
            tab: SearchTab::Messages,
            service: None,
        }),
        &["search", "budget", "--since", "2026-11-20"],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        request.request,
        Request::Search {
            query: s("budget"),
            limit: None,
            since: Some(midnight(day)),
            until: None,
            tab: SearchTab::Messages,
        }
    );
    let (run, request) = run_one(
        Server::answering(Response::Activity { items: Vec::new() }),
        &["activity", "--until", "2026-11-20"],
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        request.request,
        Request::Activity {
            filter: None,
            search: None,
            limit: None,
            since: None,
            until: Some(midnight(day.succ_opt().unwrap())),
        }
    );
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["messages", "Lab chat", "--since", "yesterday"][..],
        &["search", "budget", "--until", "2026-13-01"],
        &["activity", "--since", "9:00"],
    ] {
        let run = ctl(home.path(), &home.path().join("nobody.sock"), args);
        assert_eq!(run.code, 2, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn a_time_window_on_the_people_tab_is_a_usage_error_told_before_any_app_is_asked() {
    let home = tempfile::tempdir().unwrap();
    for window in [
        &["--since", "2021-01-01T00:00:00Z"][..],
        &["--until", "2021-02-01T00:00:00Z"],
        &["--since", "2021-01-01T00:00:00Z", "--until", "2021-02-01T00:00:00Z"],
    ] {
        let args = [&["search", "--kind", "people", "bee"][..], window].concat();
        // no app runs on this socket: the error is the window's, not the missing app's
        let run = ctl(home.path(), &home.path().join("nobody.sock"), &args);
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (
                2,
                "ngteamsctl: --since and --until keep messages and files, not people\n"
            ),
            "{args:?}"
        );
    }
}

fn recap_cases() -> Vec<Case> {
    let recap = Response::Recap(Box::new(Recap {
        chat: s("19:meeting_x@thread.v2"),
        title: Some(s("Review")),
        parts: vec![RecapPartRow {
            part: 1,
            recording: Some(s("https://lab.invalid/r")),
            transcript: TranscriptSource::Teams,
            ..RecapPartRow::default()
        }],
        ..Recap::default()
    }));
    let transcripts = Response::Transcript(Box::new(Transcripts {
        chat: s("19:meeting_x@thread.v2"),
        title: None,
        parts: vec![TranscriptPartRow {
            part: 2,
            start: None,
            source: TranscriptSource::Saved,
            lines: vec![TranscriptLineRow {
                at: 61_000,
                end: 62_000,
                speaker: Some(s("Lab B")),
                text: s("Made-up words."),
            }],
            unread: false,
        }],
        ..Transcripts::default()
    }));
    vec![
        Case {
            args: &["calendar", "recap", "AAMk-synthetic"],
            account: None,
            request: Request::Recap {
                event: Some(s("AAMk-synthetic")),
                chat: None,
            },
            response: recap.clone(),
            shows: &["title: Review", "1     -      -    teams       https://lab.invalid/r"],
        },
        Case {
            args: &["recap", "Lab plans", "--account", "1"],
            account: Some("1"),
            request: Request::Recap {
                event: None,
                chat: Some(s("Lab plans")),
            },
            response: recap,
            shows: &["chat:  19:meeting_x@thread.v2", "No files were shared."],
        },
        Case {
            args: &["calendar", "transcript", "AAMk-synthetic", "--part", "2"],
            account: None,
            request: Request::Transcript {
                event: Some(s("AAMk-synthetic")),
                chat: None,
                part: Some(2),
            },
            response: transcripts.clone(),
            shows: &["part 2 (saved here)", "[00:01:01] Lab B: Made-up words."],
        },
        Case {
            args: &["transcript", "19:meeting_x@thread.v2"],
            account: None,
            request: Request::Transcript {
                event: None,
                chat: Some(s("19:meeting_x@thread.v2")),
                part: None,
            },
            response: transcripts,
            shows: &["chat: 19:meeting_x@thread.v2"],
        },
    ]
}

#[test]
fn each_recap_read_asks_its_request_and_prints_its_answer() {
    for case in recap_cases() {
        let args = case.args;
        let (run, request) = run_one(Server::answering(case.response), args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(request.request, case.request, "{args:?}");
        assert_eq!(request.account.as_deref(), case.account, "{args:?}");
        for shown in case.shows {
            assert!(run.stdout.contains(shown), "{args:?}: {shown:?} not in\n{}", run.stdout);
        }
    }
}

#[test]
fn a_recap_read_is_waited_for_past_the_app_s_bound_and_takes_a_part_from_1() {
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat());
    let default = Timeouts::default().read;
    for args in [
        &["recap", "Lab plans"][..],
        &["transcript", "Lab plans"],
        &["calendar", "recap", "AAMk"],
        &["calendar", "transcript", "AAMk", "--part", "1"],
    ] {
        assert_eq!(
            answer_time(&parsed(args).unwrap().command),
            RECAP_ANSWER + default,
            "{args:?}"
        );
    }
    assert_eq!(
        answer_time(&parsed(&["calendar", "show", "AAMk"]).unwrap().command),
        CALENDAR_ANSWER + default
    );
    for args in [
        &["recap"][..],
        &["transcript"],
        &["calendar", "recap"],
        &["transcript", "Lab plans", "--part", "0"],
        &["calendar", "transcript", "AAMk", "--part", "x"],
    ] {
        assert!(parsed(args).is_err(), "{args:?}");
    }
}

#[test]
fn shared_and_files_ask_the_tab_s_items_and_print_them() {
    use teams_ctl::protocol::{Shared, SharedKind, SharedPick, SharedRow};
    let answer = Response::Shared(Box::new(Shared {
        chat: s("19:x@thread.v2"),
        title: Some(s("Lab plans")),
        items: vec![SharedRow {
            kind: SharedKind::File,
            name: s("report.pdf"),
            url: s("https://lab.invalid/f"),
            file_type: Some(s("pdf")),
            time: 0,
            sender: Some(s("8:orgid:b")),
            sender_name: Some(s("Lab B")),
            message: s("1700000000000"),
            index: Some(1),
        }],
        cut: None,
        until: None,
    }));
    let cases: [(&[&str], Request); 2] = [
        (
            &["shared", "Lab plans"],
            Request::Shared {
                chat: s("Lab plans"),
                pick: SharedPick::All,
                search: None,
                limit: None,
                since: None,
                until: None,
            },
        ),
        (
            &[
                "files",
                "Lab plans",
                "--kind",
                "links",
                "--search",
                "wiki",
                "--limit",
                "3",
                "--since",
                "2026-11-20T09:00:00Z",
                "--until",
                "2026-11-21T09:00:00Z",
            ],
            Request::Shared {
                chat: s("Lab plans"),
                pick: SharedPick::Links,
                search: Some(s("wiki")),
                limit: Some(3),
                since: Some(1_795_165_200_000),
                until: Some(1_795_251_600_000),
            },
        ),
    ];
    for (args, wanted) in cases {
        let (run, request) = run_one(Server::answering(answer.clone()), args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(request.request, wanted, "{args:?}");
        for shown in [
            "title: Lab plans",
            "Lab B",
            "pdf",
            "report.pdf",
            "1700000000000",
            "https://lab.invalid/f",
        ] {
            assert!(run.stdout.contains(shown), "{args:?}: {shown:?} not in\n{}", run.stdout);
        }
    }
    let (run, request) = run_one(Server::answering(answer), &["shared", "Lab plans", "--kind", "files"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(matches!(
        request.request,
        Request::Shared {
            pick: SharedPick::Files,
            ..
        }
    ));
}

#[test]
fn shared_is_waited_for_past_the_app_s_bound_and_needs_a_chat_and_a_known_kind() {
    use teams_ctl::protocol::SHARED_ANSWER;
    let parsed = |args: &[&str]| Cli::try_parse_from([&["ngteamsctl"][..], args].concat());
    assert_eq!(
        answer_time(&parsed(&["shared", "Lab plans"]).unwrap().command),
        SHARED_ANSWER + Timeouts::default().read
    );
    assert!(parsed(&["shared"]).is_err());
    assert!(parsed(&["shared", "Lab plans", "--kind", "pictures"]).is_err());
}
