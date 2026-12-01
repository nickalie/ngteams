//! The items of a chat (`chat.rs`): day separators, the "New messages" divider, groups, events and the bodies that a
//! message shows. Made-up messages only.

use std::collections::HashMap;

use teams_app::chat_text::Clock;
use teams_store::Message;

use super::{ChatItem, ClockRecord, Context, MessageRow, arrange};
use crate::rich::{Block, Mark};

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
    let context = Context {
        conversation,
        me: ME,
        names: &names,
        clock: &clock,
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
    let shown = items(CHAT, &messages, (None, None));
    let shown = rows(&shown);
    let ids: Vec<&str> = shown.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, vec!["1", "2", "3", "4", "6", "10"]);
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
