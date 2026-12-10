//! The account's writes as a chat shows them while they go out, as the desktop shows them (`teams_ui::sending`): each
//! outbox row's state and whether "Send again" is offered. The outbox is the only write path: this module only reads
//! its rows.
//!
//! - **States**: sending, waiting (a `Retry-After`), refused before sending, failed, may have arrived (a read met an
//!   entry that it could not read with the row's `clientmessageid`), and left by an earlier session (pending or in
//!   flight when that run ended, as after the process was killed).
//! - **Send again** ([`Again`]) is offered on a failed row and on an earlier session's row. It goes out only by the
//!   engine's explicit `resend`, which first looks for a post that had an attempt, so a message that arrived is not
//!   sent twice. For a row that may have arrived, and for an edit, a delete or a reaction (a later change to the
//!   message may have gone out since), the app warns first. A refused row is not offered.
//! - **Out of date** ([`superseded`]): a write on a message that a newer one on the same thing follows is not shown,
//!   so it is never sent again over the newer one.
//! - **Where**: a message post shows as a pending message of its own until its message is in the store; an edit, a
//!   delete or a reaction shows on the message it acts on. Read receipts and the other writes do not show.

use std::cmp::Reverse;
use std::collections::HashSet;

use teams_core::Command;
use teams_proto::chat::MessageText;
use teams_store::{OutboxEntry, OutboxKind, OutboxState};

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

/// Where a row stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowState {
    Sending,
    Waiting,
    Sent,
    Denied,
    Failed,
    MayHaveArrived,
    EarlierSession,
}

impl RowState {
    fn of(row: &OutboxEntry, earlier: bool, now_ms: i64) -> Self {
        if row.may_have_arrived() {
            return Self::MayHaveArrived;
        }
        match row.state {
            OutboxState::Sent => Self::Sent,
            OutboxState::Denied => Self::Denied,
            OutboxState::Failed => Self::Failed,
            OutboxState::Pending | OutboxState::Sending if earlier => Self::EarlierSession,
            OutboxState::Pending if row.not_before.is_some_and(|at| at > now_ms) => Self::Waiting,
            OutboxState::Pending | OutboxState::Sending => Self::Sending,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Sending => "Sending",
            Self::Waiting => "Waiting to send",
            Self::Sent => "Sent",
            Self::Denied => "Refused: not sent",
            Self::Failed => "Failed to send",
            Self::MayHaveArrived => "May have arrived",
            Self::EarlierSession => "Not sent (left by an earlier session)",
        }
    }

    const fn problem(self) -> bool {
        !matches!(self, Self::Sending | Self::Waiting | Self::Sent)
    }
}

impl Again {
    fn of(row: &OutboxEntry, earlier: bool) -> Self {
        let left = earlier && matches!(row.state, OutboxState::Pending | OutboxState::Sending);
        let warn = row.may_have_arrived() || row.kind != OutboxKind::Send;
        match (row.state == OutboxState::Failed || left, warn) {
            (false, _) => Self::No,
            (true, true) => Self::AfterWarning,
            (true, false) => Self::Yes,
        }
    }
}

impl SendNote {
    /// `row` as the chat shows it; `earlier`: an earlier session left it.
    #[must_use]
    pub fn of(row: &OutboxEntry, earlier: bool, now_ms: i64) -> Self {
        let state = RowState::of(row, earlier, now_ms);
        let what = match row.kind {
            OutboxKind::Edit => Some("Edit"),
            OutboxKind::Delete => Some("Delete"),
            OutboxKind::AddReaction => Some("Reaction"),
            OutboxKind::RemoveReaction => Some("Taking a reaction back"),
            OutboxKind::RemoveLinkPreview => Some("Removing a link preview"),
            _ => None,
        };
        let again = Again::of(row, earlier);
        let warning = (again == Again::AfterWarning).then(|| {
            if row.kind == OutboxKind::Send {
                MAY_HAVE_ARRIVED
            } else {
                MAY_BE_OUT_OF_DATE
            }
        });
        Self {
            row: row.id,
            text: what.map_or_else(|| state.label().to_owned(), |what| format!("{what}: {}", state.label())),
            problem: state.problem(),
            again,
            warning: warning.map(str::to_owned),
        }
    }
}

/// The command a row carries, read back from its payload; `None` when it cannot be read.
#[must_use]
pub fn command_of(row: &OutboxEntry) -> Option<Command> {
    serde_json::from_str(&row.payload).ok()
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
    let shown = matches!(
        row.kind,
        OutboxKind::Edit
            | OutboxKind::Delete
            | OutboxKind::AddReaction
            | OutboxKind::RemoveReaction
            | OutboxKind::RemoveLinkPreview
    );
    if !shown {
        return None;
    }
    match command_of(row)? {
        Command::Edit { message_id, .. }
        | Command::Delete { message_id, .. }
        | Command::React { message_id, .. }
        | Command::RemoveLinkPreview { message_id, .. } => Some(message_id),
        _ => None,
    }
}

/// What a write on a message changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Changes {
    Content,
    Reaction(String),
    Links,
}

fn changes(command: &Command) -> Option<(&str, Changes)> {
    match command {
        Command::Edit { message_id, .. } | Command::Delete { message_id, .. } => Some((message_id, Changes::Content)),
        Command::React { message_id, key, .. } => Some((message_id, Changes::Reaction(key.clone()))),
        Command::RemoveLinkPreview { message_id, .. } => Some((message_id, Changes::Links)),
        _ => None,
    }
}

/// The ids of the rows of `rows` that a newer row (a larger id) on the same message makes out of date, in any state:
/// an edit or a delete after an edit or a delete, a delete after a reaction, the same reaction key set or taken back
/// after it was set or taken back, a link preview's removal before an edit or another removal.
#[must_use]
pub fn superseded<'a>(rows: impl IntoIterator<Item = &'a OutboxEntry>) -> HashSet<i64> {
    let mut commands: Vec<(i64, Command)> = rows
        .into_iter()
        .filter_map(|row| Some((row.id, command_of(row)?)))
        .collect();
    commands.sort_by_key(|(id, _)| Reverse(*id));
    let mut later: HashSet<(String, Changes)> = HashSet::new();
    let mut deleted: HashSet<String> = HashSet::new();
    let mut out = HashSet::new();
    for (id, command) in &commands {
        let Some((message, change)) = changes(command) else {
            continue;
        };
        let key = (message.to_owned(), change);
        if deleted.contains(message) || later.contains(&key) {
            out.insert(*id);
        }
        match command {
            Command::Delete { .. } => {
                deleted.insert(message.to_owned());
            }
            Command::Edit { .. } => {
                later.insert((message.to_owned(), Changes::Links));
            }
            _ => {}
        }
        later.insert(key);
    }
    out
}

#[cfg(test)]
#[path = "../tests/support/writes_notes.rs"]
mod tests;
