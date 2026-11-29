//! `ngteamsctl`'s human-readable output for each answer and each event kind. Times are local, so the checks here leave
//! them out (`tests/cli.rs` runs the binary in UTC and checks them).

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use std::collections::BTreeSet;

use teams_ctl::protocol::{
    AccountRow, AttachmentKind, AttachmentRow, AttendeeRow, CalendarRow, CallRow, ChannelRow, ChatRow, Connection,
    CtlError, CtlEvent, Cut, EmailPerson, EmailRow, ErrorCode, EventAnswer, EventLine, EventRow, Hello, HistoryEnd,
    LinkRow, ManualStatus, MessageRow, MessageSource, OutboxRow, OutboxState, OwnStatus, PersonRow, ReactionRow,
    Response, SavedFile, SyncReport, TeamRow, UiState, View, WindowState,
};
use teams_ctl::render::{error, event, kinds, text};

fn s(text: &str) -> String {
    text.to_owned()
}

/// `line` without its leading time.
fn untimed(line: &str) -> &str {
    line.split_once(' ').unwrap().1
}

fn call_row(ringing: bool) -> CallRow {
    CallRow {
        id: s("call-1"),
        account: s("a@lab.invalid"),
        chat: Some(s("19:lab@thread.v2")),
        state: s("connected"),
        ringing,
        caller: ringing.then(|| s("Lab B")),
        muted: true,
        camera: true,
    }
}

fn calendar_row(online: bool) -> CalendarRow {
    CalendarRow {
        id: s("AAMk-synthetic"),
        subject: s("Standup"),
        start: 1_700_000_000_000,
        end: 1_700_001_800_000,
        all_day: false,
        cancelled: false,
        online,
        joinable: online,
        location: None,
        organizer: Some(s("Lab B")),
        ..CalendarRow::default()
    }
}

#[test]
fn the_answers_of_later_commands_read_plainly() {
    let outbox = OutboxRow {
        id: 3,
        write: s("send"),
        chat: Some(s("19:lab@thread.v2")),
        state: OutboxState::Sent,
        message: Some(s("17")),
        error: None,
    };
    assert_eq!(text(&Response::Outbox(outbox)), "#3 send 19:lab@thread.v2 sent 17\n");
    assert_eq!(
        text(&Response::OwnStatus(OwnStatus {
            reported: s("Busy"),
            manual: ManualStatus::Dnd,
        })),
        "reported: Busy\nmanual:   dnd\n"
    );
    let synced = text(&Response::Synced(SyncReport {
        conversations: 4,
        messages: 20,
        failed: 0,
        unreadable: 1,
        caught_up: true,
    }));
    assert!(
        synced.contains("conversations: 4\n") && synced.ends_with("caught up:     yes\n"),
        "{synced}"
    );
    assert_eq!(
        text(&Response::Calls {
            calls: vec![call_row(true)],
        }),
        "ID      ACCOUNT        CHAT              STATE\n\
         call-1  a@lab.invalid  19:lab@thread.v2  connected (ringing from Lab B) muted camera\n"
    );
    assert!(text(&Response::Call(call_row(false))).ends_with("connected muted camera\n"));
    let located = CalendarRow {
        location: Some(s("Room\u{1b} 4\neast")),
        ..calendar_row(true)
    };
    let unorganized = CalendarRow {
        organizer: None,
        ..calendar_row(false)
    };
    let calendar = text(&Response::Calendar {
        events: vec![located, unorganized],
    });
    let rows: Vec<&str> = calendar.lines().collect();
    assert!(
        rows[0].starts_with("ID") && rows[0].ends_with("FLAGS            ORGANIZER  SUBJECT  LOCATION"),
        "{calendar}"
    );
    assert!(
        rows[1].ends_with("online,joinable  Lab B      Standup  Room\\u{1b} 4 ↵ east"),
        "{calendar}"
    );
    assert!(rows[2].ends_with("-                -          Standup"), "{calendar}");
    let event = text(&Response::CalendarEvent(Box::new(calendar_row(true))));
    assert!(
        event.contains("subject:   Standup\n") && event.contains("location:  -\n"),
        "{event}"
    );
    assert!(event.ends_with("organizer: Lab B\n"), "{event}");
    assert_eq!(text(&Response::Done), "");
    assert_eq!(text(&Response::Subscribed), "");
}

#[test]
fn an_event_read_whole_lists_its_details_its_attendees_and_its_text() {
    let attendee = |name: Option<&str>, address: Option<&str>, optional, response| AttendeeRow {
        name: name.map(s),
        address: address.map(s),
        optional,
        response,
    };
    let event = CalendarRow {
        organizer_address: Some(s("b@lab.invalid")),
        response: Some(EventAnswer::Tentative),
        attendees: vec![
            attendee(Some("Lab C"), Some("c@lab.invalid"), false, Some(EventAnswer::Accepted)),
            attendee(None, Some("d@lab.invalid"), true, Some(EventAnswer::NotResponded)),
            attendee(
                Some("e@lab.invalid"),
                Some("e@lab.invalid"),
                false,
                Some(EventAnswer::Declined),
            ),
            attendee(Some("Lab F"), None, true, None),
            attendee(None, None, false, Some(EventAnswer::Organizer)),
        ],
        join_url: Some(s("https://teams.microsoft.com/l/meetup-join/synthetic")),
        series: Some(s("AAMk-series")),
        recurrence: Some(s("Occurs every Tuesday")),
        body: Some(s("Agenda\n\u{1b}[2J one\n")),
        ..calendar_row(true)
    };
    let shown = text(&Response::CalendarEvent(Box::new(event)));
    for line in [
        "organizer:  Lab B <b@lab.invalid>\n",
        "response:   tentative\n",
        "recurrence: Occurs every Tuesday\n",
        "series:     AAMk-series\n",
        "join:       https://teams.microsoft.com/l/meetup-join/synthetic\n",
        "attendee:   Lab C <c@lab.invalid> (accepted)\n",
        "attendee:   d@lab.invalid (optional, not responded)\n",
        "attendee:   e@lab.invalid (declined)\n",
        "attendee:   Lab F (optional)\n",
        "attendee:   - (organizer)\n",
    ] {
        assert!(shown.contains(line), "{line}: {shown}");
    }
    assert!(shown.ends_with("(organizer)\n\nAgenda\n\\u{1b}[2J one\n"), "{shown}");
    let address_only = CalendarRow {
        organizer: None,
        organizer_address: Some(s("b@lab.invalid")),
        body: Some(s("  ")),
        ..calendar_row(false)
    };
    assert!(text(&Response::CalendarEvent(Box::new(address_only))).ends_with("organizer: b@lab.invalid\n"));
}

#[test]
fn an_app_status_tells_the_call_up() {
    let status = text(&Response::Status(teams_ctl::protocol::AppStatus {
        app: s("9.9.9"),
        accounts: vec![],
        window: WindowState::Closed,
        call: Some(call_row(false)),
    }));
    assert_eq!(
        status,
        "ngteams 9.9.9  window: closed\n#  ACCOUNT  STATE  NAME\ncall: call-1 on a@lab.invalid in 19:lab@thread.v2 \
         connected muted camera\n"
    );
}

fn line(event: CtlEvent) -> EventLine {
    EventLine {
        account: Some(s("a@lab.invalid")),
        at: 1_700_000_000_000,
        event,
    }
}

fn person(mri: &str, name: Option<&str>) -> PersonRow {
    PersonRow {
        mri: s(mri),
        name: name.map(s),
    }
}

/// Each event kind with the line it reads as (its time left out).
fn samples() -> Vec<(CtlEvent, &'static str)> {
    let mut samples = message_samples();
    samples.extend(edit_samples());
    samples.extend(chat_samples());
    samples.extend(people_samples());
    samples.extend(call_samples());
    samples.extend(app_samples());
    samples
}

fn message_samples() -> Vec<(CtlEvent, &'static str)> {
    let chat = || s("19:x");
    vec![
        (
            CtlEvent::Message {
                chat: chat(),
                message: s("1"),
                sender: Some(s("8:orgid:b")),
                sender_name: None,
                text: s("a\nb\n"),
                from_me: true,
                mentions_me: true,
                source: MessageSource::CatchUp,
                parts: Box::default(),
                row: Box::default(),
            },
            "message 19:x 1 8:orgid:b: a ↵ b [me] [@me] [catch-up]",
        ),
        (
            CtlEvent::Message {
                chat: chat(),
                message: s("2"),
                sender: None,
                sender_name: None,
                text: s("again"),
                from_me: false,
                mentions_me: false,
                source: MessageSource::Replay,
                parts: Box::default(),
                row: Box::default(),
            },
            "message 19:x 2 ?: again [replay]",
        ),
        (
            CtlEvent::Message {
                chat: chat(),
                message: s("3"),
                sender: Some(s("28:bot")),
                sender_name: Some(s("Bot")),
                text: s("see the file"),
                from_me: false,
                mentions_me: false,
                source: MessageSource::Push,
                parts: Box::default(),
                row: Box::new(row_sample()),
            },
            "message 19:x (A team > A channel) 3 Bot (bot): (reply to 9) (card) (policy: Blocked.) (email from E) Plan ↵ \
             see the file [1: plan.pdf, pdf] <Doc https://example.invalid/doc>",
        ),
    ]
}

/// A row of a channel reply with every field an event's row has.
fn row_sample() -> EventRow {
    EventRow {
        chat_title: Some(s("A team > A channel")),
        card: true,
        system: false,
        bot: true,
        attachments: vec![AttachmentRow {
            index: 1,
            name: s("plan.pdf"),
            kind: AttachmentKind::File,
            file_type: Some(s("pdf")),
        }],
        post: Some(s("9")),
        subject: Some(s("Plan")),
        email: Some(EmailRow {
            from: Some(EmailPerson {
                name: Some(s("E")),
                address: None,
            }),
            recipients: 0,
            ..EmailRow::default()
        }),
        policy: Some(s("Blocked.")),
        links: vec![LinkRow {
            url: s("https://example.invalid/doc"),
            title: s("Doc"),
            description: None,
        }],
    }
}

fn edit_samples() -> Vec<(CtlEvent, &'static str)> {
    let chat = || s("19:x");
    vec![
        (
            CtlEvent::MessageEdited {
                chat: chat(),
                message: s("1"),
                sender: None,
                sender_name: None,
                text: None,
                from_me: false,
                mentions_me: false,
                parts: Box::default(),
                row: Box::default(),
            },
            "message_edited 19:x 1",
        ),
        (
            CtlEvent::MessageEdited {
                chat: chat(),
                message: s("2"),
                sender: Some(s("8:orgid:b")),
                sender_name: Some(s("Lab B")),
                text: Some(s("new\nwords")),
                from_me: false,
                mentions_me: true,
                parts: Box::default(),
                row: Box::new(EventRow {
                    chat_title: Some(s("Project")),
                    system: true,
                    ..EventRow::default()
                }),
            },
            "message_edited 19:x (Project) 2 Lab B: (system) new ↵ words [@me]",
        ),
        (
            CtlEvent::MessageEdited {
                chat: chat(),
                message: s("3"),
                sender: Some(s("28:helper")),
                sender_name: Some(s("Helper")),
                text: Some(s("x")),
                from_me: true,
                mentions_me: false,
                parts: Box::default(),
                row: Box::new(EventRow {
                    bot: true,
                    ..EventRow::default()
                }),
            },
            "message_edited 19:x 3 Helper (bot): x [me]",
        ),
    ]
}

fn chat_samples() -> Vec<(CtlEvent, &'static str)> {
    let chat = || s("19:x");
    vec![
        (
            CtlEvent::MessageDeleted {
                chat: chat(),
                message: s("1"),
            },
            "message_deleted 19:x 1",
        ),
        (
            CtlEvent::Reaction {
                chat: chat(),
                message: s("1"),
                reactions: Some(vec![
                    ReactionRow {
                        reaction: s("like"),
                        count: 2,
                        mine: true,
                    },
                    ReactionRow {
                        reaction: s("heart"),
                        count: 1,
                        mine: false,
                    },
                ]),
            },
            "reaction 19:x 1 likex2* heartx1",
        ),
        (
            CtlEvent::Reaction {
                chat: chat(),
                message: s("1"),
                reactions: None,
            },
            "reaction 19:x 1",
        ),
        (
            CtlEvent::Typing {
                chat: chat(),
                who: None,
                on: false,
            },
            "typing 19:x ? off",
        ),
        (CtlEvent::Read { chat: chat() }, "read 19:x"),
        (CtlEvent::ChatChanged { chat: chat() }, "chat_changed 19:x"),
        (CtlEvent::TeamsChanged, "teams_changed"),
        (
            CtlEvent::Unread {
                chat: Some(chat()),
                count: 2,
                total: 5,
            },
            "unread 19:x count=2 total=5",
        ),
        (
            CtlEvent::Unread {
                chat: None,
                count: 0,
                total: 0,
            },
            "unread - count=0 total=0",
        ),
    ]
}

fn people_samples() -> Vec<(CtlEvent, &'static str)> {
    vec![
        (
            CtlEvent::Presence {
                mri: s("8:orgid:b"),
                availability: s("Busy"),
            },
            "presence 8:orgid:b Busy",
        ),
        (
            CtlEvent::OwnStatus {
                availability: s("away"),
            },
            "own_status away",
        ),
        (
            CtlEvent::Outbox(OutboxRow {
                id: 4,
                write: s("edit"),
                chat: None,
                state: OutboxState::Unknown,
                message: None,
                error: Some(s("timed out")),
            }),
            "outbox #4 edit - unknown (timed out)",
        ),
    ]
}

fn call_samples() -> Vec<(CtlEvent, &'static str)> {
    let chat = || s("19:x");
    vec![
        (
            CtlEvent::IncomingCall {
                call: s("c1"),
                caller: s("8:orgid:b"),
                caller_name: Some(s("Lab B")),
                chat: Some(chat()),
            },
            "incoming_call c1 from Lab B in 19:x",
        ),
        (
            CtlEvent::IncomingCall {
                call: s("c1"),
                caller: s("8:orgid:b"),
                caller_name: None,
                chat: None,
            },
            "incoming_call c1 from 8:orgid:b",
        ),
        (
            CtlEvent::RingEnded {
                call: s("c1"),
                how: s("declined"),
            },
            "ring_ended c1 declined",
        ),
        (
            CtlEvent::Call {
                call: s("c1"),
                state: s("ended"),
                reason: Some(s("hung up")),
            },
            "call c1 ended (hung up)",
        ),
        (
            CtlEvent::Call {
                call: s("c1"),
                state: s("connected"),
                reason: None,
            },
            "call c1 connected",
        ),
        (
            CtlEvent::CallParticipants {
                call: s("c1"),
                joined: vec![person("8:orgid:b", None), person("8:orgid:c", Some("Lab C"))],
                left: vec![person("8:orgid:d", None)],
            },
            "call_participants c1 joined: 8:orgid:b, Lab C left: 8:orgid:d",
        ),
        (
            CtlEvent::Lobby {
                call: s("c1"),
                waiting: vec![person("8:orgid:c", Some("Lab C"))],
            },
            "lobby c1 waiting: Lab C",
        ),
        (CtlEvent::Voicemail { call: s("c1") }, "voicemail c1"),
        (CtlEvent::CallWindow { open: false }, "call_window closed"),
        (
            CtlEvent::MeetingStarting {
                id: s("m1"),
                subject: s("Standup"),
                start: 0,
                minutes: 5,
                joinable: true,
            },
            "meeting_starting Standup in 5 min (m1) [joinable]",
        ),
    ]
}

fn app_samples() -> Vec<(CtlEvent, &'static str)> {
    let chat = || s("19:x");
    let ui = UiState {
        shown: Some(s("a@lab.invalid")),
        view: View::Calendar,
        chat: None,
        chat_title: None,
        window: WindowState::Shown,
        call_window: true,
        activity: false,
    };
    vec![
        (
            CtlEvent::Connection {
                state: Connection::Disconnected,
            },
            "connection disconnected",
        ),
        (CtlEvent::CaughtUp, "caught_up"),
        (
            CtlEvent::CatchUpFailed { error: s("offline") },
            "catch_up_failed offline",
        ),
        (
            CtlEvent::EngineFailed {
                during: s("sync"),
                error: s("refused"),
            },
            "engine_failed sync: refused",
        ),
        (CtlEvent::SignedOut, "signed_out"),
        (CtlEvent::AccountAdded, "account_added"),
        (CtlEvent::AccountRemoved, "account_removed"),
        (
            CtlEvent::Notification {
                title: s("Lab B"),
                chat: Some(chat()),
            },
            "notification Lab B (19:x)",
        ),
        (
            CtlEvent::Notification {
                title: s("Lab B"),
                chat: None,
            },
            "notification Lab B",
        ),
        (
            CtlEvent::Ui { state: ui },
            "ui a@lab.invalid calendar - window=shown call-window",
        ),
        (CtlEvent::Lagged, "lagged events were dropped: the stream ends"),
    ]
}

#[test]
fn each_event_kind_reads_as_one_line() {
    let mut seen = BTreeSet::new();
    for (sample, expected) in samples() {
        seen.insert(sample.kind());
        let shown = event(&line(sample));
        assert_eq!(untimed(&shown), format!("a@lab.invalid {expected}"));
        assert!(!shown.contains('\n'), "{shown}");
    }
    assert_eq!(
        seen,
        CtlEvent::KINDS.iter().copied().collect(),
        "an event kind without a sample"
    );
    let own = event(&EventLine {
        account: None,
        at: 0,
        event: CtlEvent::Lagged,
    });
    assert!(untimed(&own).starts_with("- lagged"), "{own}");
}

#[test]
fn kinds_lists_the_kinds_a_subscriber_may_ask_for() {
    let mut out = Vec::new();
    kinds(&mut out).unwrap();
    let listed = String::from_utf8(out).unwrap();
    assert_eq!(listed.lines().count(), CtlEvent::KINDS.len() - 1);
    assert!(!listed.lines().any(|kind| kind == "lagged"));
}

#[test]
fn hello_and_an_error_read_plainly() {
    assert_eq!(
        text(&Response::Hello(Hello {
            protocol: 1,
            app: s("9.9.9"),
        })),
        "ngteams 9.9.9 (protocol 1)\n"
    );
    let mut err = Vec::new();
    error(&mut err, &CtlError::new(ErrorCode::NoWindow, "the window is closed")).unwrap();
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "ngteamsctl: no_window: the window is closed\n"
    );
}

#[test]
fn control_characters_from_the_app_are_shown_escaped() {
    let message = MessageRow {
        id: s("7"),
        chat: s("19:lab@thread.v2"),
        sender: Some(s("8:orgid:b")),
        sender_name: Some(s("Lab\u{1b}]0;x\u{7}B")),
        at: 1_700_000_000_000,
        text: s("one\u{1b}[2J\ttwo\u{9b}\nthree"),
        card: false,
        edited: false,
        deleted: false,
        from_me: false,
        mentions_me: false,
        attachments: Vec::new(),
        ..MessageRow::default()
    };
    let table = text(&Response::Messages {
        messages: vec![message],
        synced: None,
        end: None,
        cut: None,
    });
    let row = table.lines().nth(1).unwrap();
    assert!(
        row.ends_with("Lab\\u{1b}]0;x\\u{7}B  one\\u{1b}[2J\\ttwo\\u{9b} ↵ three"),
        "{table}"
    );
    // the columns are measured on what is shown
    assert_eq!(table.lines().next().unwrap().find("TEXT"), row.find("one"));
    assert!(!table.chars().any(|c| c.is_control() && c != '\n'), "{table:?}");

    let said = event(&line(CtlEvent::Message {
        chat: s("19:x\r\n@thread.v2"),
        message: s("1"),
        sender: None,
        sender_name: Some(s("B")),
        text: s("hi\u{1b}[2J"),
        from_me: false,
        mentions_me: false,
        source: MessageSource::Push,
        parts: Box::default(),
        row: Box::default(),
    }));
    assert_eq!(
        untimed(&said),
        "a@lab.invalid message 19:x\\r\\n@thread.v2 1 B: hi\\u{1b}[2J"
    );

    let state = text(&Response::UiState(UiState {
        shown: None,
        view: View::Chat,
        chat: None,
        chat_title: Some(s("x\u{1b}[31mred")),
        window: WindowState::Shown,
        call_window: false,
        activity: false,
    }));
    assert!(state.contains("title:       x\\u{1b}[31mred\n"), "{state}");

    let hello = text(&Response::Hello(Hello {
        protocol: 1,
        app: s("9\u{1b}[2J"),
    }));
    assert_eq!(hello, "ngteams 9\\u{1b}[2J (protocol 1)\n");

    let mut err = Vec::new();
    let refused = CtlError {
        candidates: vec![teams_ctl::protocol::ChatRef {
            id: s("19:a\u{1b}@thread.v2"),
            title: s("L\u{1b}[2Jab"),
        }],
        ..CtlError::new(ErrorCode::AmbiguousChat, "chats called L\u{1b}[2Jab")
    };
    error(&mut err, &refused).unwrap();
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "ngteamsctl: ambiguous_chat: chats called L\\u{1b}[2Jab\n  19:a\\u{1b}@thread.v2  L\\u{1b}[2Jab\n"
    );
}

/// A `messages` answer of `messages` alone, with no note under them.
fn only_rows(messages: Vec<MessageRow>) -> Response {
    Response::Messages {
        messages,
        synced: None,
        end: None,
        cut: None,
    }
}

#[test]
fn rows_without_their_optional_values_read_plainly() {
    let accounts = text(&Response::Accounts {
        accounts: vec![AccountRow {
            index: 1,
            upn: s("b@lab.invalid"),
            server: None,
            mri: s("8:orgid:b"),
            name: None,
            shown: false,
            state: s("down"),
        }],
    });
    assert!(accounts.ends_with("\n1  b@lab.invalid  down\n"), "{accounts}");
    // an own server's account names its server in a column the Microsoft 365 accounts fill too
    let mixed = text(&Response::Accounts {
        accounts: vec![
            AccountRow {
                index: 0,
                upn: s("a@lab.invalid"),
                server: None,
                mri: s("8:orgid:a"),
                name: None,
                shown: true,
                state: s("connected"),
            },
            AccountRow {
                index: 1,
                upn: s("a@lab.invalid"),
                server: Some(s("https://chat.lab.invalid")),
                mri: s("8:orgid:b"),
                name: Some(s("A")),
                shown: false,
                state: s("connected"),
            },
        ],
    });
    assert!(mixed.contains("SERVER"), "{mixed}");
    assert!(
        mixed.contains("Microsoft 365") && mixed.contains("https://chat.lab.invalid"),
        "{mixed}"
    );
    let chats = text(&Response::Chats {
        chats: vec![ChatRow {
            id: s("19:x"),
            title: s("X"),
            chat_type: s("one_on_one"),
            unread: 0,
            last_activity: None,
            preview: None,
        }],
    });
    assert!(chats.ends_with("\n19:x  0       -     one_on_one  X\n"), "{chats}");
    // a time out of the calendar's range reads as its number
    let mine = MessageRow {
        id: s("1"),
        chat: s("19:x"),
        sender: None,
        sender_name: None,
        at: i64::MAX,
        text: s("gone"),
        card: false,
        edited: false,
        deleted: true,
        from_me: true,
        mentions_me: false,
        attachments: Vec::new(),
        ..MessageRow::default()
    };
    let messages = text(&only_rows(vec![mine]));
    assert!(
        messages.ends_with(&format!("\n1   {}  - (me)  (deleted) gone\n", i64::MAX)),
        "{messages}"
    );
    let far = event(&EventLine {
        account: None,
        at: i64::MIN,
        event: CtlEvent::TeamsChanged,
    });
    assert_eq!(far, format!("{} - teams_changed", i64::MIN));
}

#[test]
fn rarer_answers_read_plainly() {
    for (state, word) in [(OutboxState::Queued, "queued"), (OutboxState::Failed, "failed")] {
        let row = OutboxRow {
            id: 1,
            write: s("react"),
            chat: None,
            state,
            message: None,
            error: None,
        };
        assert_eq!(text(&Response::Outbox(row)), format!("#1 react - {word}\n"));
    }
    let report = SyncReport {
        conversations: 0,
        messages: 0,
        failed: 2,
        unreadable: 0,
        caught_up: false,
    };
    assert!(text(&Response::Synced(report)).ends_with("caught up:     no\n"));
    let quiet = CallRow {
        chat: None,
        muted: false,
        camera: false,
        ..call_row(false)
    };
    assert!(text(&Response::Call(quiet)).ends_with("\ncall-1  a@lab.invalid  -     connected\n"));
    let placed = CalendarRow {
        location: Some(s("Room 1")),
        organizer: None,
        ..calendar_row(false)
    };
    let placed = text(&Response::CalendarEvent(Box::new(placed)));
    assert!(placed.contains("location:  Room 1\norganizer: -\n"), "{placed}");
    let calling = UiState {
        shown: None,
        view: View::Other,
        chat: None,
        chat_title: None,
        window: WindowState::Closed,
        call_window: true,
        activity: false,
    };
    let calling = text(&Response::UiState(calling));
    assert!(
        calling.ends_with("window:      closed\ncall window: open\n"),
        "{calling}"
    );
}

#[test]
fn each_view_and_window_reads_as_its_word() {
    for (view, word) in [
        (View::Chat, "chat"),
        (View::Channel, "channel"),
        (View::Calendar, "calendar"),
        (View::Settings, "settings"),
        (View::Teams, "teams"),
        (View::Search, "search"),
        (View::Other, "other"),
    ] {
        let state = UiState {
            shown: None,
            view,
            chat: None,
            chat_title: None,
            window: WindowState::Tray,
            call_window: false,
            activity: false,
        };
        assert_eq!(
            text(&Response::UiState(state.clone())),
            format!(
                "account:     -\nview:        {word}\nlist:        chats\nchat:        -\ntitle:       -\nwindow:      tray\ncall window: closed\n"
            )
        );
        assert_eq!(
            untimed(&event(&line(CtlEvent::Ui { state: state.clone() }))),
            format!("a@lab.invalid ui - {word} - window=tray")
        );
        let activity = UiState {
            activity: true,
            ..state
        };
        assert!(text(&Response::UiState(activity)).contains("list:        activity\n"));
    }
}

#[test]
fn rarer_event_values_read_plainly() {
    let meeting = CtlEvent::MeetingStarting {
        id: s("m1"),
        subject: s("Review"),
        start: 0,
        minutes: 0,
        joinable: false,
    };
    let joined = CtlEvent::CallParticipants {
        call: s("c1"),
        joined: vec![person("8:orgid:b", None)],
        left: vec![],
    };
    let none = CtlEvent::CallParticipants {
        call: s("c1"),
        joined: vec![],
        left: vec![],
    };
    for (sample, expected) in [
        (CtlEvent::CallWindow { open: true }, "call_window open"),
        (meeting, "meeting_starting Review in 0 min (m1)"),
        (none, "call_participants c1"),
        (joined, "call_participants c1 joined: 8:orgid:b"),
    ] {
        assert_eq!(untimed(&event(&line(sample))), format!("a@lab.invalid {expected}"));
    }
}

#[test]
fn a_message_lists_its_attachments_after_its_text_and_a_download_its_saved_files() {
    let attachment = |index, name: &str, kind, file_type: Option<&str>| AttachmentRow {
        index,
        name: s(name),
        kind,
        file_type: file_type.map(s),
    };
    let message = MessageRow {
        id: s("7"),
        chat: s("19:lab@thread.v2"),
        sender: None,
        sender_name: Some(s("Lab B")),
        at: 1_700_000_000_000,
        text: s("see\u{1b} these\nfacts: two"),
        card: true,
        edited: false,
        deleted: false,
        from_me: false,
        mentions_me: false,
        attachments: vec![
            attachment(1, "report\n.pdf", AttachmentKind::File, Some("pdf")),
            attachment(2, "picture\u{7}-2.png", AttachmentKind::Picture, None),
        ],
        ..MessageRow::default()
    };
    let table = text(&Response::Messages {
        messages: vec![message],
        synced: None,
        end: None,
        cut: None,
    });
    let row = table.lines().nth(1).unwrap();
    assert!(
        row.ends_with("(card) see\\u{1b} these ↵ facts: two [1: report ↵ .pdf, pdf] [2: picture\\u{7}-2.png, picture]"),
        "{table}"
    );

    let saved = text(&Response::Downloaded {
        files: vec![
            SavedFile {
                index: 1,
                name: s("report.pdf"),
                path: s("/tmp/out/report.pdf"),
                size: 18,
            },
            SavedFile {
                index: 2,
                name: s("picture-2.png"),
                path: s("/tmp/out/picture\u{1b}-2.png"),
                size: 2048,
            },
        ],
    });
    assert_eq!(
        saved,
        "saved /tmp/out/report.pdf (18 bytes)\nsaved /tmp/out/picture\\u{1b}-2.png (2048 bytes)\n"
    );
}

#[test]
fn a_channel_s_rows_tell_posts_replies_subjects_and_emails_and_the_notes_under_them() {
    let person = |name: Option<&str>, address: Option<&str>| EmailPerson {
        name: name.map(s),
        address: address.map(s),
    };
    let row = |id: &str, text: &str| MessageRow {
        id: s(id),
        chat: s("19:c@thread.tacv2"),
        sender_name: Some(s("Lab B")),
        at: 1_700_000_000_000,
        text: s(text),
        ..MessageRow::default()
    };
    let email = MessageRow {
        subject: Some(s("Weekly\nreport")),
        replies: Some(2),
        email: Some(EmailRow {
            from: Some(person(Some("Someone"), Some("someone@lab.invalid"))),
            sender: None,
            to: vec![person(Some("Team"), None)],
            cc: vec![person(None, Some("other@lab.invalid")), person(None, None)],
            recipients: 5,
        }),
        ..row("1", "the text")
    };
    let empty = MessageRow {
        replies: Some(0),
        email: Some(EmailRow::default()),
        ..row("2", "no recipients")
    };
    let table = text(&Response::Messages {
        messages: vec![email, empty],
        synced: Some(false),
        end: Some(HistoryEnd::Store),
        cut: None,
    });
    let lines: Vec<&str> = table.lines().collect();
    assert!(
        lines[1].ends_with(
            "(email from Someone <someone@lab.invalid> to Team, other@lab.invalid, - and 2 more) Weekly ↵ report ↵ \
             the text (2 replies)"
        ),
        "{table}"
    );
    assert!(lines[2].ends_with("(email) no recipients"), "{table}");
    assert_eq!(
        lines[3..],
        [
            "(the channel was not synced: these are the messages the store held)",
            "(the store holds no older message: the service can hold more)",
        ]
    );

    let teams = text(&Response::Teams {
        teams: vec![TeamRow {
            id: s("19:o@thread.tacv2"),
            name: s("Old"),
            archived: true,
            channels: vec![ChannelRow {
                id: s("19:p@thread.tacv2"),
                name: s("Plans"),
                title: s("Old > Plans"),
                general: false,
                channel_type: s("private"),
                hidden: true,
                archived: true,
            }],
        }],
    });
    assert_eq!(
        teams,
        "ID                 TYPE                       NAME\n19:o@thread.tacv2  team, archived             Old\n\
         19:p@thread.tacv2  private, hidden, archived    Old > Plans\n"
    );
}

#[test]
fn the_notes_tell_why_an_answer_stopped() {
    let notes = |end: Option<HistoryEnd>, cut: Option<Cut>| {
        let table = text(&Response::Messages {
            messages: Vec::new(),
            synced: None,
            end,
            cut,
        });
        table.lines().skip(1).map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(
        notes(Some(HistoryEnd::Since), None),
        ["(older messages arrived before --since)"]
    );
    assert_eq!(
        notes(None, Some(Cut::Limit)),
        ["(the limit cut the answer: --before <last id> gives older messages)"]
    );
    assert_eq!(
        notes(None, Some(Cut::Line)),
        ["(the line was full: --before <last id> gives older messages)"]
    );
    assert!(notes(None, None).is_empty());
}

#[test]
fn a_chat_s_table_ends_with_its_preview() {
    let previewed = text(&Response::Chats {
        chats: vec![ChatRow {
            id: s("19:x"),
            title: s("X"),
            chat_type: s("group"),
            unread: 2,
            last_activity: None,
            preview: Some(s("B: see\nyou\u{7}")),
        }],
    });
    assert!(
        previewed.starts_with("ID    UNREAD  LAST  TYPE   TITLE  PREVIEW\n"),
        "{previewed}"
    );
    assert!(
        previewed.ends_with("\n19:x  2       -     group  X      B: see ↵ you\\u{7}\n"),
        "{previewed}"
    );
}

#[test]
fn a_message_shows_its_sender_kind_system_mark_policy_links_and_reactions() {
    let row = |sender_name: &str, text: &str| MessageRow {
        id: s("7"),
        chat: s("19:lab@thread.v2"),
        sender: Some(s("28:synthetic-bot")),
        sender_name: Some(s(sender_name)),
        at: 1_700_000_000_000,
        text: s(text),
        ..MessageRow::default()
    };
    let reaction = |key: &str, count, mine| ReactionRow {
        reaction: s(key),
        count,
        mine,
    };
    let rows = vec![
        MessageRow {
            bot: true,
            reactions: vec![reaction("like", 2, true), reaction("heart", 1, false)],
            ..row("Alerts", "disk full")
        },
        MessageRow {
            bot: true,
            app: true,
            ..row("Build bot", "passed")
        },
        MessageRow {
            system: true,
            ..row("Lab B", "Lab B added Lab C to the chat.")
        },
        MessageRow {
            from_me: true,
            policy: Some(s("This message was blocked.")),
            ..row("Lab A", "secret")
        },
        MessageRow {
            links: vec![LinkRow {
                url: s("https://example.invalid/page"),
                title: s("A made-up\npage"),
                description: Some(s("not shown")),
            }],
            ..row("Lab B", "see")
        },
    ];
    let table = text(&Response::Messages {
        messages: rows,
        synced: None,
        end: None,
        cut: None,
    });
    let lines: Vec<&str> = table.lines().skip(1).collect();
    assert!(
        lines[0].ends_with("Alerts (bot)     disk full {likex2* heartx1}"),
        "{table}"
    );
    assert!(lines[1].ends_with("Build bot (app)  passed"), "{table}");
    assert!(
        lines[2].ends_with("Lab B            (system) Lab B added Lab C to the chat."),
        "{table}"
    );
    assert!(
        lines[3].ends_with("Lab A (me)       (policy: This message was blocked.) secret"),
        "{table}"
    );
    assert!(
        lines[4].ends_with("Lab B            see <A made-up ↵ page https://example.invalid/page>"),
        "{table}"
    );
}
