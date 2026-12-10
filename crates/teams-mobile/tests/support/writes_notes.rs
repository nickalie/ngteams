//! The unit tests of `writes.rs`: each outbox row's state and "Send again" as a chat shows them, the message a row
//! acts on, and the rows that a newer one makes out of date. Made-up rows only.

use teams_core::Sent;
use teams_store::Message;

use super::*;

const CHAT: &str = "19:made-up@thread.v2";

fn row(id: i64, command: &Command, state: OutboxState) -> OutboxEntry {
    OutboxEntry {
        id,
        run_id: 1,
        client_message_id: format!("cm{id}"),
        conversation_id: Some(CHAT.to_owned()),
        kind: command.kind(),
        payload: serde_json::to_string(command).unwrap_or_default(),
        state,
        attempts: 1,
        attempts_at_resend: 0,
        failed_checks: 0,
        not_before: None,
        last_error: None,
        message_id: None,
        created_at: 1,
        updated_at: 1,
        unreadable_seen_at: None,
    }
}

fn post(text: &str) -> Command {
    Command::Send {
        conversation: CHAT.to_owned(),
        text: MessageText::plain(text).unwrap_or_else(|_| unreachable!()),
    }
}

fn edit(message: &str) -> Command {
    Command::Edit {
        conversation: CHAT.to_owned(),
        message_id: message.to_owned(),
        text: MessageText::plain("new").unwrap_or_else(|_| unreachable!()),
        original: Sent {
            client_message_id: "cm0".to_owned(),
            compose_time_ms: 1,
            arrival_time_ms: 1,
            attachment_properties: None,
        },
    }
}

fn delete(message: &str) -> Command {
    Command::Delete {
        conversation: CHAT.to_owned(),
        message_id: message.to_owned(),
    }
}

fn react(message: &str, key: &str, on: bool) -> Command {
    Command::React {
        conversation: CHAT.to_owned(),
        message_id: message.to_owned(),
        key: key.to_owned(),
        on,
    }
}

#[test]
fn a_post_says_where_it_stands_and_offers_send_again_when_it_did_not_go() {
    let sending = row(1, &post("a"), OutboxState::Sending);
    let note = SendNote::of(&sending, false, 0);
    assert_eq!(
        (note.text.as_str(), note.problem, note.again),
        ("Sending", false, Again::No)
    );
    let mut waiting = row(2, &post("a"), OutboxState::Pending);
    waiting.not_before = Some(100);
    assert_eq!(SendNote::of(&waiting, false, 50).text, "Waiting to send");
    assert_eq!(SendNote::of(&waiting, false, 150).text, "Sending");
    let left = SendNote::of(&waiting, true, 50);
    assert_eq!(
        (left.text.as_str(), left.problem, left.again),
        ("Not sent (left by an earlier session)", true, Again::Yes)
    );
    let failed = SendNote::of(&row(3, &post("a"), OutboxState::Failed), false, 0);
    assert_eq!((failed.text.as_str(), failed.again), ("Failed to send", Again::Yes));
    let denied = SendNote::of(&row(4, &post("a"), OutboxState::Denied), true, 0);
    assert_eq!((denied.text.as_str(), denied.again), ("Refused: not sent", Again::No));
    let sent = SendNote::of(&row(5, &post("a"), OutboxState::Sent), false, 0);
    assert_eq!((sent.text.as_str(), sent.problem), ("Sent", false));
    let mut seen = row(6, &post("a"), OutboxState::Failed);
    seen.unreadable_seen_at = Some(1);
    let seen = SendNote::of(&seen, false, 0);
    assert_eq!(
        (seen.text.as_str(), seen.again),
        ("May have arrived", Again::AfterWarning)
    );
    assert_eq!(seen.warning.as_deref(), Some(MAY_HAVE_ARRIVED));
    assert_eq!(failed.warning, None);
}

#[test]
fn a_write_on_a_message_names_what_it_does_and_warns_before_it_goes_again() {
    let cases = [
        (edit("m"), "Edit: Failed to send"),
        (delete("m"), "Delete: Failed to send"),
        (react("m", "like", true), "Reaction: Failed to send"),
        (react("m", "like", false), "Taking a reaction back: Failed to send"),
    ];
    for (command, text) in cases {
        let failed = row(1, &command, OutboxState::Failed);
        let note = SendNote::of(&failed, false, 0);
        assert_eq!((note.text.as_str(), note.again), (text, Again::AfterWarning));
        assert_eq!(note.warning.as_deref(), Some(MAY_BE_OUT_OF_DATE));
        assert_eq!(message_of(&failed).as_deref(), Some("m"));
    }
    assert_eq!(message_of(&row(1, &post("a"), OutboxState::Failed)), None);
    let mut unreadable = row(1, &edit("m"), OutboxState::Failed);
    unreadable.payload = "not json".to_owned();
    assert_eq!(message_of(&unreadable), None);
}

#[test]
fn a_post_s_text_reads_back_from_its_row() {
    let text = posted_text(&row(1, &post("made-up"), OutboxState::Pending)).unwrap_or_else(|| unreachable!());
    assert_eq!(text.rich_text().plain_text().trim_end(), "made-up");
    assert!(posted_text(&row(2, &delete("m"), OutboxState::Pending)).is_none());
}

fn stored(id: &str, client_message_id: &str) -> Message {
    Message {
        conversation_id: CHAT.to_owned(),
        id: id.to_owned(),
        version: 1,
        client_message_id: Some(client_message_id.to_owned()),
        sender: None,
        sender_name: None,
        message_type: "Text".to_owned(),
        content: String::new(),
        properties: None,
        arrival_time: 1,
        compose_time: None,
        edit_time: None,
        delete_time: None,
    }
}

#[test]
fn a_newer_write_that_went_out_hides_an_older_failed_one_on_the_same_thing() {
    let rows = [
        row(1, &edit("m"), OutboxState::Failed),
        row(2, &react("m", "like", true), OutboxState::Failed),
        row(3, &react("m", "heart", true), OutboxState::Failed),
        row(4, &edit("m"), OutboxState::Sent),
        row(5, &react("m", "like", false), OutboxState::Sent),
    ];
    let notes = notes_of(&rows, &HashSet::new(), &[], 0);
    assert_eq!(notes.on_messages.len(), 1);
    assert_eq!(notes.on_messages.get("m").map(|note| note.row), Some(3));
    assert!(notes.pending.is_empty());
}

#[test]
fn a_post_shows_as_pending_until_its_message_is_stored() {
    let rows = [
        row(1, &post("a"), OutboxState::Failed),
        row(2, &post("b"), OutboxState::Pending),
        row(3, &post("c"), OutboxState::Sent),
        row(4, &delete("m"), OutboxState::Pending),
    ];
    let earlier = HashSet::from([2]);
    let notes = notes_of(&rows, &earlier, &[stored("x", "cm1")], 0);
    let pending: Vec<(i64, &str)> = notes
        .pending
        .iter()
        .map(|(row, _, _, note)| (*row, note.text.as_str()))
        .collect();
    assert_eq!(pending, [(2, "Not sent (left by an earlier session)")]);
    assert_eq!(
        notes.on_messages.get("m").map(|note| note.text.as_str()),
        Some("Delete: Sending")
    );
}
