//! The account's writes as a chat shows them (`teams_app::sending`): each outbox row's state, "send again", and the
//! rows that a newer write on the same thing makes out of date. Made-up rows only.

use teams_app::sending::{Again, Note, RowState, command_of, discardable, hidden_by, superseded};
use teams_core::{Command, Sent};
use teams_proto::chat::MessageText;
use teams_store::{OutboxEntry, OutboxKind, OutboxState};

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

fn post() -> Command {
    Command::Send {
        conversation: CHAT.to_owned(),
        text: MessageText::plain("made-up").unwrap_or_else(|_| unreachable!()),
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

fn link_removal(message: &str) -> Command {
    Command::RemoveLinkPreview {
        conversation: CHAT.to_owned(),
        message_id: message.to_owned(),
        url: "https://example.invalid/".to_owned(),
        links: serde_json::Value::Null,
    }
}

#[test]
fn a_row_says_where_it_stands_and_when_send_again_is_offered() {
    let mut waiting = row(1, &post(), OutboxState::Pending);
    waiting.not_before = Some(100);
    assert_eq!(RowState::of(&waiting, false, 50), RowState::Waiting);
    assert_eq!(RowState::of(&waiting, false, 150), RowState::Sending);
    assert_eq!(RowState::of(&waiting, true, 50), RowState::EarlierSession);
    assert_eq!(Again::of(&waiting, true), Again::Yes);
    assert_eq!(Again::of(&waiting, false), Again::No);
    let failed = row(2, &post(), OutboxState::Failed);
    assert_eq!(
        (RowState::of(&failed, false, 0), Again::of(&failed, false)),
        (RowState::Failed, Again::Yes)
    );
    let denied = row(3, &post(), OutboxState::Denied);
    assert_eq!(
        (RowState::of(&denied, true, 0), Again::of(&denied, true)),
        (RowState::Denied, Again::No)
    );
    assert_eq!(
        RowState::of(&row(4, &post(), OutboxState::Sent), false, 0),
        RowState::Sent
    );
    let mut seen = row(5, &post(), OutboxState::Failed);
    seen.unreadable_seen_at = Some(1);
    assert_eq!(
        (RowState::of(&seen, false, 0), Again::of(&seen, false)),
        (RowState::MayHaveArrived, Again::AfterWarning)
    );
    let edited = row(6, &edit("m"), OutboxState::Failed);
    assert_eq!(Again::of(&edited, false), Again::AfterWarning);
}

#[test]
fn delete_is_offered_on_a_row_given_up_on_and_never_on_one_going_out_or_sent() {
    let cases = [
        (OutboxState::Failed, false, true),
        (OutboxState::Denied, false, true),
        (OutboxState::Pending, true, true),
        (OutboxState::Sending, true, true),
        (OutboxState::Pending, false, false),
        (OutboxState::Sending, false, false),
        (OutboxState::Sent, false, false),
        (OutboxState::Sent, true, false),
    ];
    for (state, earlier, offered) in cases {
        let post = row(1, &post(), state);
        assert_eq!(discardable(&post, earlier), offered, "{state:?}, earlier {earlier}");
        assert_eq!(Note::of(&post, earlier, 0).discard, offered);
    }
    let mut seen = row(2, &edit("m"), OutboxState::Failed);
    seen.unreadable_seen_at = Some(1);
    assert!(
        Note::of(&seen, false, 0).discard,
        "a row that may have arrived is still given up on"
    );
}

#[test]
fn a_row_deleted_takes_the_older_changes_only_it_hid() {
    let older = row(1, &edit("m"), OutboxState::Failed);
    let newer = row(2, &edit("m"), OutboxState::Failed);
    let reaction = row(3, &react("m", "like", true), OutboxState::Failed);
    let elsewhere = row(4, &edit("n"), OutboxState::Failed);
    let rows = [&older, &newer, &reaction, &elsewhere];
    assert_eq!(hidden_by(&rows, 2), [1].into(), "the older edit of the same message");
    assert!(hidden_by(&rows, 1).is_empty(), "the oldest hides nothing");
    assert!(hidden_by(&rows, 3).is_empty(), "another kind of change");

    // a row a later delete hides too stays hidden: it isn't only the edit's
    let deleted = row(5, &delete("m"), OutboxState::Failed);
    assert!(hidden_by(&[&older, &newer, &deleted], 2).is_empty());
}

#[test]
fn each_state_has_its_words_and_its_trace_name() {
    let states = [
        (RowState::Sending, "Sending", "sending"),
        (RowState::Waiting, "Waiting to send", "waiting"),
        (RowState::Sent, "Sent", "sent"),
        (RowState::Denied, "Refused: not sent", "denied"),
        (RowState::Failed, "Failed to send", "failed"),
        (RowState::MayHaveArrived, "May have arrived", "may-have-arrived"),
        (
            RowState::EarlierSession,
            "Not sent (left by an earlier session)",
            "earlier-session",
        ),
    ];
    for (state, label, name) in states {
        assert_eq!((state.label(), state.name()), (label, name));
    }
}

#[test]
fn a_write_on_a_message_names_what_it_does() {
    let cases = [
        (post(), "Failed to send"),
        (edit("m"), "Edit: Failed to send"),
        (delete("m"), "Delete: Failed to send"),
        (react("m", "like", true), "Reaction: Failed to send"),
        (react("m", "like", false), "Taking a reaction back: Failed to send"),
        (link_removal("m"), "Removing a link preview: Failed to send"),
    ];
    for (command, text) in cases {
        let failed = row(1, &command, OutboxState::Failed);
        assert_eq!(Note::of(&failed, false, 0).text(), text);
        assert_eq!(failed.kind.acts_on_message(), failed.kind != OutboxKind::Send);
    }
    let mut unreadable = row(1, &edit("m"), OutboxState::Failed);
    unreadable.payload = "not json".to_owned();
    assert!(command_of(&unreadable).is_none());
}

#[test]
fn a_newer_write_on_the_same_thing_makes_an_older_one_out_of_date_in_any_state() {
    let rows = [
        row(1, &edit("m"), OutboxState::Failed),
        row(2, &react("m", "like", true), OutboxState::Failed),
        row(3, &react("m", "heart", true), OutboxState::Failed),
        row(4, &react("m", "like", false), OutboxState::Sent),
        row(5, &link_removal("m"), OutboxState::Failed),
        row(6, &edit("m"), OutboxState::Sent),
        row(7, &delete("n"), OutboxState::Failed),
        row(8, &react("n", "like", true), OutboxState::Failed),
        row(9, &post(), OutboxState::Failed),
    ];
    let mut out: Vec<i64> = superseded(&rows).into_iter().collect();
    out.sort_unstable();
    assert_eq!(out, [1, 2, 5]);
    let deleted = [
        row(1, &react("n", "like", true), OutboxState::Failed),
        row(2, &delete("n"), OutboxState::Sent),
    ];
    assert_eq!(superseded(&deleted).into_iter().collect::<Vec<_>>(), [1]);
}
