//! The account's writes as a chat shows them while they go out, by the rules that the desktop shares
//! (`teams_app::sending`): each outbox row's state and whether "Send again" is offered. The outbox is the only write path: this module only reads
//! its rows.
//!
//! - **States**: sending, waiting (a `Retry-After`), refused before sending, failed, may have arrived (a read met an
//!   entry that it could not read with the row's `clientmessageid`), and left by an earlier session (pending or in
//!   flight when that run ended, as after the process was killed).
//! - **Send again** ([`Again`]) is offered on a failed row and on an earlier session's row. It goes out only by the
//!   engine's explicit `resend`, which first looks for a post that had an attempt, so a message that arrived is not
//!   sent twice. For a row that may have arrived, and for an edit, a delete or a reaction (a later change to the
//!   message may have gone out since), the app warns first. A refused row is not offered.
//! - **Out of date** ([`notes_of`]): a write on a message that a newer one on the same thing follows, also a sent one,
//!   is not shown, so it is never sent again over the newer one.
//! - **Where**: a message post shows as a pending message of its own until its message is in the store; an edit, a
//!   delete or a reaction shows on the message it acts on. Read receipts and the other writes do not show.

use std::collections::{HashMap, HashSet};

use teams_app::sending::{self, Note, RowState, command_of};
use teams_core::Command;
use teams_proto::chat::MessageText;
use teams_store::{Message, OutboxEntry, OutboxKind, OutboxState};

/// Whether "Send again" is offered on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Again {
    No,
    Yes,
    /// After a warning that its message may have arrived, or that it may undo a later change.
    AfterWarning,
}

/// An outbox row as a chat shows it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SendNote {
    /// The row's id: what "Send again" names.
    pub row: i64,
    /// What it says ("Sending", "Edit: Failed to send").
    pub text: String,
    /// It did not go and will not go on its own: the app shows it as a problem.
    pub problem: bool,
    pub again: Again,
    /// What the app asks before it sends the row again ([`Again::AfterWarning`]).
    pub warning: Option<String>,
}

/// What "Send again" warns of on a post whose message may have arrived.
pub const MAY_HAVE_ARRIVED: &str = "This message may have arrived already. Send it again anyway?";
/// What "Send again" warns of on an edit, a delete or a reaction: sent again, it would undo a later change.
pub const MAY_BE_OUT_OF_DATE: &str =
    "A later change to this message may have gone out since. Send this one again anyway?";

impl From<sending::Again> for Again {
    fn from(again: sending::Again) -> Self {
        match again {
            sending::Again::No => Self::No,
            sending::Again::Yes => Self::Yes,
            sending::Again::AfterWarning => Self::AfterWarning,
        }
    }
}

impl SendNote {
    /// `row` as the chat shows it; `earlier`: an earlier session left it.
    #[must_use]
    pub fn of(row: &OutboxEntry, earlier: bool, now_ms: i64) -> Self {
        let note = Note::of(row, earlier, now_ms);
        let again = Again::from(note.again);
        let warning = (again == Again::AfterWarning).then(|| {
            if row.kind == OutboxKind::Send {
                MAY_HAVE_ARRIVED
            } else {
                MAY_BE_OUT_OF_DATE
            }
        });
        Self {
            row: row.id,
            text: note.text(),
            problem: !matches!(note.state, RowState::Sending | RowState::Waiting | RowState::Sent),
            again,
            warning: warning.map(str::to_owned),
        }
    }
}

/// The text of a message post's row; `None` for another row.
#[must_use]
pub fn posted_text(row: &OutboxEntry) -> Option<MessageText> {
    match command_of(row)? {
        Command::Send { text, .. } => Some(text),
        _ => None,
    }
}

/// The message a write acts on, for a row that shows on its message.
#[must_use]
pub fn message_of(row: &OutboxEntry) -> Option<String> {
    if !sending::shown_on_message(row.kind) {
        return None;
    }
    command_of(row)?.message_id().map(str::to_owned)
}

/// What the chat shows of the account's writes.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Notes {
    /// By message: the newest of the writes on it that is neither sent nor out of date.
    pub(crate) on_messages: HashMap<String, SendNote>,
    /// The posts whose message is not in `messages` yet, oldest first: the row's id, when it was made, its text.
    pub(crate) pending: Vec<(i64, i64, MessageText, SendNote)>,
}

/// The notes of `rows` (a conversation's rows that are not sent and the later sent writes on its messages, oldest
/// first): a newer row, also a sent one, makes an older one on the same thing out of date. `earlier`: the rows that
/// an earlier session left.
pub(crate) fn notes_of(rows: &[OutboxEntry], earlier: &HashSet<i64>, messages: &[Message], now_ms: i64) -> Notes {
    let stale = sending::superseded(rows);
    let mut notes = Notes::default();
    let shown = rows
        .iter()
        .filter(|row| row.state != OutboxState::Sent && !stale.contains(&row.id));
    for row in shown {
        let note = SendNote::of(row, earlier.contains(&row.id), now_ms);
        if let Some(message) = message_of(row) {
            notes.on_messages.insert(message, note);
            continue;
        }
        let Some(text) = posted_text(row) else { continue };
        let arrived = messages.iter().any(|message| {
            row.message_id.as_deref() == Some(message.id.as_str())
                || message.client_message_id.as_deref() == Some(row.client_message_id.as_str())
        });
        if !arrived {
            notes.pending.push((row.id, row.created_at, text, note));
        }
    }
    notes
}

#[cfg(test)]
#[path = "../tests/support/writes_notes.rs"]
mod tests;
