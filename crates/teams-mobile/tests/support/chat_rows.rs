//! The items of a chat (`chat.rs`): day separators, the "New messages" divider, groups, events and the bodies that a
//! message shows. Made-up messages only.

use std::collections::HashMap;

use teams_app::chat_text::Clock;
use teams_core::ChatListing;
use teams_store::Message;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::{
    ChatHeader, ChatItem, ClockRecord, Context, Extras, Failed, Held, MessageRow, Place, arrange, lock, settle_on,
    tell_when_read,
};
use crate::MobileError;
use crate::chats::{ChatKind, Face, Naming, Presence};
use crate::rich::{Block, Mark};
use crate::session::Change;

const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
const BEN: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
const CHAT: &str = "19:00000000000000000000000000000001@thread.v2";
const MEETING: &str = "19:meeting_bWFkZS11cA@thread.v2";
/// 2026-12-01 15:30 UTC.
const NOW: i64 = 1_796_139_000_000;
const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

fn clock() -> Clock {
    ClockRecord {
        now_ms: NOW,
        zone: "UTC".to_owned(),
        utc_offset_minutes: 0,
        twelve_hour: false,
    }
    .clock()
}

fn message(id: &str, sender: &str, at: i64, kind: &str, content: &str) -> Message {
    Message {
        conversation_id: CHAT.to_owned(),
        id: id.to_owned(),
        version: 1,
        client_message_id: Some(format!("c{id}")),
        sender: Some(sender.to_owned()),
        sender_name: None,
        message_type: kind.to_owned(),
        content: content.to_owned(),
        properties: None,
        arrival_time: at,
        compose_time: None,
        edit_time: None,
        delete_time: None,
    }
}

fn text(id: &str, sender: &str, at: i64) -> Message {
    message(id, sender, at, "RichText/Html", &format!("<p>text {id}</p>"))
}

fn items(conversation: &str, messages: &[Message], marked: (Option<i64>, Option<i64>)) -> Vec<ChatItem> {
    let names = HashMap::from([(BEN.to_owned(), "Ben Bee".to_owned())]);
    let clock = clock();
    let extras = Extras::default();
    let replies = HashMap::new();
    let context = Context {
        conversation,
        me: ME,
        names: &names,
        clock: &clock,
        extras: &extras,
        place: &crate::chat::Place::Chat,
        replies: &replies,
    };
    arrange(&context, messages, marked)
}

fn rows(items: &[ChatItem]) -> Vec<&MessageRow> {
    items
        .iter()
        .filter_map(|item| match item {
            ChatItem::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn first_text(row: &MessageRow) -> (&str, &[Mark]) {
    match row.blocks.first() {
        Some(Block::Text { spans, .. }) => (spans[0].text.as_str(), spans[0].marks.as_slice()),
        other => panic!("not a line: {other:?}"),
    }
}

#[test]
fn days_divide_and_one_sender_s_close_messages_group() {
    let messages = [
        text("1", BEN, NOW - DAY),
        text("2", BEN, NOW - 10 * MINUTE),
        text("3", BEN, NOW - 8 * MINUTE),
        text("4", ME, NOW - 7 * MINUTE),
        text("5", BEN, NOW),
    ];
    let shown = items(CHAT, &messages, (None, None));
    let days: Vec<&str> = shown
        .iter()
        .filter_map(|item| match item {
            ChatItem::Day { label } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(days, vec!["Yesterday", "Today"]);
    let headers: Vec<bool> = rows(&shown).iter().map(|row| row.header).collect();
    assert_eq!(headers, vec![true, true, false, true, true]);
    let own = rows(&shown)[3];
    assert!(own.own);
    assert_eq!(rows(&shown)[0].sender, "Ben Bee");
    assert_eq!(rows(&shown)[0].face.initials, "BB");
    // a sender without a name is never shown by MRI
    assert_eq!(own.sender, "Unknown user");
    assert_eq!(own.face.initials, "");
    assert_eq!(rows(&shown)[4].time, "15:30");
    assert!(!shown.iter().any(|item| matches!(item, ChatItem::NewMessages { .. })));
}

#[test]
fn the_divider_stands_before_the_first_unread_message_of_someone_else() {
    let messages = [
        text("1", BEN, NOW - 30 * MINUTE),
        text("2", ME, NOW - 20 * MINUTE),
        text("3", BEN, NOW - 19 * MINUTE),
        text("4", BEN, NOW - 18 * MINUTE),
    ];
    let shown = items(CHAT, &messages, (Some(NOW - 25 * MINUTE), None));
    let divider = shown
        .iter()
        .position(|item| matches!(item, ChatItem::NewMessages { label } if label == "New messages"))
        .unwrap();
    assert!(matches!(&shown[divider + 1], ChatItem::Message { message } if message.id == "3" && message.header));
    // a mark: from the first message after it, the account's own too
    let marked = items(CHAT, &messages, (Some(NOW), Some(NOW - 21 * MINUTE)));
    let divider = marked
        .iter()
        .position(|item| matches!(item, ChatItem::NewMessages { .. }))
        .unwrap();
    assert!(matches!(&marked[divider + 1], ChatItem::Message { message } if message.id == "2"));
}

#[test]
fn a_message_shows_its_text_or_what_it_is() {
    let mut deleted = text("1", BEN, NOW - 5 * MINUTE);
    deleted.delete_time = Some(NOW);
    let mut edited = text("2", BEN, NOW - 4 * MINUTE);
    edited.edit_time = Some(NOW);
    let mut withheld = message("6", BEN, NOW - MINUTE, "RichText/Html", "");
    withheld.properties = Some(r#"{"policyViolation":{"state":1,"violationType":"dlp"}}"#.to_owned());
    let messages = [
        deleted,
        edited,
        message("3", BEN, NOW - 3 * MINUTE, "Text", "plain <b>as typed</b>"),
        message("4", BEN, NOW - 2 * MINUTE, "RichText/Media_Card", "<URIObject/>"),
        message("5", BEN, NOW - 2 * MINUTE, "Control/Typing", ""),
        withheld,
        message("7", BEN, NOW, "RichText/Html", ""),
        message("8", BEN, NOW, "ThreadActivity/AddMember", "<addmember/>"),
        message("9", BEN, NOW, "RichText/Media_CallLogTranscript", r#"{"CallId":"c-1"}"#),
        message("10", BEN, NOW, "Poll/Made-up", "<poll/>"),
    ];
    let shown_items = items(CHAT, &messages, (None, None));
    let shown = rows(&shown_items);
    let ids: Vec<&str> = shown.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2", "3", "4", "6", "10"]);
    // a thread's event of a shape that no capture showed is a line that says so
    assert!(
        shown_items
            .iter()
            .any(|item| matches!(item, ChatItem::Event { id, text, .. } if id == "8" && text == "This message can't be shown here"))
    );
    assert_eq!(first_text(shown[5]).0, "This message can't be shown here");
    assert_eq!(first_text(shown[0]), ("This message was deleted", &[Mark::Italic][..]));
    assert!(!shown[0].edited && shown[1].edited);
    assert_eq!(first_text(shown[2]).0, "plain <b>as typed</b>");
    assert_eq!(first_text(shown[3]).0, "Sent a card");
    assert_eq!(
        first_text(shown[4]).0,
        "This message was blocked due to organization policy."
    );
}

#[test]
fn a_meeting_s_event_is_a_line_that_ends_a_group() {
    let started = "<partlist alt =\"\"></partlist><callEventType>callStarted</callEventType>";
    let mut event = message("2", BEN, NOW - MINUTE, "Event/Call", started);
    event.conversation_id = MEETING.to_owned();
    let messages = [
        text("1", BEN, NOW - 2 * MINUTE),
        event,
        text("3", BEN, NOW),
        message("4", BEN, NOW, "Event/Call", started),
    ];
    let shown = items(MEETING, &messages, (None, None));
    assert!(shown.iter().any(
        |item| matches!(item, ChatItem::Event { id, text, time } if id == "2" && text == "Meeting started" && time == "15:29")
    ));
    assert!(rows(&shown)[1].header);
    // a 1:1 or group call's event is not shown
    assert!(items(CHAT, &messages[3..], (None, None)).is_empty());
}

#[test]
fn a_thread_s_own_event_is_a_line_in_teams_words() {
    const CLEO: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
    let renamed = format!("<topicupdate><initiator>{BEN}</initiator><value>Lunch</value></topicupdate>");
    let added = format!("<addmember><initiator>{ME}</initiator><target>{CLEO}</target></addmember>");
    let left = format!("<deletemember><initiator>{BEN}</initiator><target>{BEN}</target></deletemember>");
    let bot = format!("<addmember><initiator>{BEN}</initiator><target>28:made-up-bot</target></addmember>");
    let messages = [
        text("1", BEN, NOW - 2 * MINUTE),
        message("2", CHAT, NOW - MINUTE, "ThreadActivity/TopicUpdate", &renamed),
        message("3", CHAT, NOW - MINUTE, "ThreadActivity/AddMember", &added),
        message("4", CHAT, NOW - MINUTE, "ThreadActivity/DeleteMember", &left),
        message("5", CHAT, NOW - MINUTE, "ThreadActivity/RoleUpdate", "<roleupdate/>"),
        message("6", CHAT, NOW - MINUTE, "ThreadActivity/AddMember", &bot),
        text("7", BEN, NOW),
    ];
    let shown = items(CHAT, &messages, (None, None));
    let lines: Vec<&str> = shown
        .iter()
        .filter_map(|item| match item {
            ChatItem::Event { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            "Ben Bee changed the group name to Lunch.",
            "You added Unknown user to the chat.",
            "Ben Bee left the chat.",
            "This message can't be shown here",
        ]
    );
    // an event ends a group
    assert!(rows(&shown)[1].header);
}

/// Runs [`tell_when_read`] with a horizon that each look moves on by one from `start`, waiting `wait`; how many looks
/// went and what was told.
fn told_after(start: i64, error: bool, wait: Duration) -> (usize, Vec<Change>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let looks = AtomicUsize::new(0);
    let (queue, mut told) = mpsc::unbounded_channel();
    let look = || {
        let at = looks.fetch_add(1, Ordering::SeqCst);
        async move {
            if error {
                Err(())
            } else {
                Ok(Some(start + i64::try_from(at).unwrap()))
            }
        }
    };
    runtime.block_on(tell_when_read(look, wait, CHAT.to_owned(), 10, queue.downgrade()));
    drop(queue);
    let mut changes = Vec::new();
    while let Ok(change) = told.try_recv() {
        changes.push(change);
    }
    (looks.load(Ordering::SeqCst), changes)
}

#[test]
fn a_read_receipt_tells_the_chat_changed_once_the_store_shows_its_horizon() {
    let chat = vec![Change::Conversation { id: CHAT.to_owned() }];
    // the horizon reaches 10 at the third look
    assert_eq!(told_after(8, false, Duration::from_secs(10)), (3, chat.clone()));
    // a horizon that never comes: told after the wait
    assert_eq!(told_after(-100, false, Duration::ZERO), (1, chat.clone()));
    // a look that fails: told at once
    assert_eq!(told_after(0, true, Duration::from_secs(10)), (1, chat));
}

#[test]
fn a_read_receipt_tells_nothing_once_the_queue_is_gone() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let (queue, _told) = mpsc::unbounded_channel::<Change>();
    let weak = queue.downgrade();
    drop(queue);
    runtime.block_on(tell_when_read(
        || async { Ok(Some(10)) },
        Duration::ZERO,
        CHAT.to_owned(),
        10,
        weak,
    ));
}

/// A view's state as a chat with an unread mark opened, its newest message from Ben at `at`.
fn opened_marked(at: i64) -> Held {
    Held {
        mark_to_end: true,
        read_upto: Some(0),
        window: vec![text("2", BEN, at), text("1", ME, at - 1)],
        ..Held::default()
    }
}

#[test]
fn a_failed_end_of_the_mark_or_receipt_is_due_again_at_the_next_read() {
    let mut held = opened_marked(10);
    let due = held.claim(ME, CHAT, true).unwrap();
    assert!(due.end_mark);
    assert_eq!(due.receipt, Some(("2".to_owned(), 10)));
    // nothing more is due while the writes go
    assert!(held.claim(ME, CHAT, true).is_none());
    // the mark failed: the receipt did not go either
    held.settle(&due, Some(Failed::Mark));
    assert!(held.mark_to_end);
    assert_eq!(held.read_upto, Some(0));
    let due = held.claim(ME, CHAT, true).unwrap();
    assert!(due.end_mark);
    // the mark ended, the receipt failed: only the receipt is due again
    held.settle(&due, Some(Failed::Receipt));
    assert!(!held.mark_to_end);
    let due = held.claim(ME, CHAT, true).unwrap();
    assert!(!due.end_mark);
    assert_eq!(due.receipt, Some(("2".to_owned(), 10)));
    held.settle(&due, None);
    assert!(held.claim(ME, CHAT, true).is_none());
    assert_eq!(held.read_upto, Some(10));
}

#[test]
fn a_failed_receipt_leaves_a_later_one_that_went() {
    let mut held = opened_marked(10);
    held.mark_to_end = false;
    let first = held.claim(ME, CHAT, true).unwrap();
    held.window.insert(0, text("3", BEN, 20));
    let later = held.claim(ME, CHAT, true).unwrap();
    assert_eq!(later.receipt, Some(("3".to_owned(), 20)));
    held.settle(&later, None);
    held.settle(&first, Some(Failed::Receipt));
    assert_eq!(held.read_upto, Some(20));
    // with read receipts off, only the mark is due
    let mut held = opened_marked(30);
    let due = held.claim(ME, CHAT, false).unwrap();
    assert!(due.end_mark && due.receipt.is_none());
    held.settle(&due, Some(Failed::Mark));
    assert_eq!(held.read_upto, Some(0));
}

#[test]
fn a_failed_write_is_due_again_also_when_the_read_was_left() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let held = Arc::new(Mutex::new(opened_marked(10)));
    let due = lock(&held).claim(ME, CHAT, true).unwrap();
    let (fail, failed) = tokio::sync::oneshot::channel::<()>();
    let writes = async move {
        let _ = failed.await;
        Err((Failed::Mark, MobileError::Stopped))
    };
    // `ChatView::read` spawns its writes through `settle_on`; the caller stops waiting while they go
    drop(settle_on(runtime.handle(), writes, due, Arc::clone(&held)));
    fail.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !lock(&held).mark_to_end && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut held = lock(&held);
    assert_eq!(held.read_upto, Some(0));
    let again = held.claim(ME, CHAT, true).unwrap();
    assert!(again.end_mark);
    assert_eq!(again.receipt, Some(("2".to_owned(), 10)));
}

#[test]
fn the_header_of_a_chat_on_the_listing_s_muted_list_shows_muted() {
    let naming = || Naming {
        name: "Quiet".to_owned(),
        faces: vec![Face::of("Quiet")],
        partner: Some(ME.to_owned()),
        people: Vec::new(),
        nameless: Vec::new(),
    };
    let listing = ChatListing {
        muted: vec!["quiet".to_owned()],
        ..ChatListing::default()
    };
    let header = |conversation: &str| ChatHeader::of(naming(), ChatKind::Group, Presence::Busy, &listing, conversation);
    let muted = header("quiet");
    assert!(muted.muted);
    assert_eq!(muted.name, "Quiet");
    assert_eq!(muted.presence, Presence::Busy);
    assert_eq!(muted.partner.as_deref(), Some(ME));
    assert!(!header("loud").muted);
}

#[test]
fn a_channel_shows_its_posts_and_a_thread_its_post_and_replies_but_no_event() {
    let post = text("1", BEN, NOW - DAY);
    let reply = text("2", ME, NOW - MINUTE);
    let added = message("3", BEN, NOW, "ThreadActivity/AddMember", "<addmember/>");
    let roots = HashMap::from([("2".to_owned(), "1".to_owned())]);
    let shown = |place: &Place| -> Vec<&str> {
        [&post, &reply, &added]
            .into_iter()
            .filter(|message| place.holds(message) && place.shows(message, &roots))
            .map(|message| message.id.as_str())
            .collect()
    };
    assert_eq!(shown(&Place::Chat), ["1", "2", "3"]);
    assert_eq!(shown(&Place::Channel), ["1"]);
    assert_eq!(shown(&Place::Thread { post: "1".to_owned() }), ["1", "2"]);
}

#[test]
fn a_post_s_replies_count_no_deleted_control_or_event_reply() {
    let mut deleted = text("3", ME, NOW - 3 * MINUTE);
    deleted.delete_time = Some(NOW - MINUTE);
    let replies = [
        text("2", BEN, NOW - 4 * MINUTE),
        deleted,
        message("4", ME, NOW - 2 * MINUTE, "Control/Typing", ""),
        message("5", ME, NOW - MINUTE, "ThreadActivity/AddMember", "<addmember/>"),
    ];
    let roots: HashMap<String, String> = ["2", "3", "4", "5"]
        .into_iter()
        .map(|id| (id.to_owned(), "1".to_owned()))
        .collect();
    let names = HashMap::from([(BEN.to_owned(), "Ben Bee".to_owned())]);
    let replies: Vec<Message> = replies
        .into_iter()
        .filter(|reply| Place::Channel.holds(reply))
        .collect();
    let summed = Place::Channel.replies(&replies, &roots, &names, &clock());
    let summary = summed.get("1").expect("the post's replies");
    assert_eq!((summary.count, summary.label.as_str()), (1, "1 reply"));
    assert_eq!(summary.faces.len(), 1);
    assert!(
        Place::Thread { post: "1".to_owned() }
            .replies(&replies, &roots, &names, &clock())
            .is_empty()
    );
}
