//! The account's writes as a chat shows them while they go out (M2 Task 13): each outbox row's state, from the row
//! the engine told or the store holds, and whether "send again" is offered.
//!
//! - **States, send again, delete, out of date**: the rules the phone shares ([`teams_app::sending`]), re-exported here.
//! - **Where**: a message post shows as a pending message of its own until its message is in the store; an edit, a
//!   delete, a reaction or a link preview's removal shows on the message it acts on. Read receipts and a new chat's creation aren't shown.
//! - **Waiting on one** ([`settled_row`]): a view that needs a write's outcome (a new chat made, people added) watches
//!   its row until the outbox settles it, never writing it again; a watch no view owns ends once the engine stopped.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::BackgroundExecutor;
pub use teams_app::sending::{Again, Note, RowState, command_of, discardable, hidden_by, superseded};
use teams_core::{Command, EngineError, Reply};
use teams_store::{OutboxEntry, OutboxKind, OutboxState};

use crate::bridge::Core;

/// How often a write's row is looked at while it is still going out.
const SETTLE_EVERY: Duration = Duration::from_millis(500);

/// A write's outbox row once the outbox settled it (sent, failed, denied...), none when the write was refused or its
/// row went with its forgotten chat. A throttled or uncertain write already owns its row: it is watched, never written
/// again.
pub(crate) async fn settled_row(
    core: &dyn Core,
    reply: Reply<OutboxEntry>,
    executor: &BackgroundExecutor,
) -> Option<OutboxEntry> {
    settle(core, reply, executor, false).await
}

/// [`settled_row`] for a watch no view owns (a profile card's quick message, which outlives its card), or one whose
/// view can't close until it ends (a group chat's rename, a leave dialog): it ends, with none, once the engine
/// stopped, rather than watching a row nobody settles any more.
pub(crate) async fn settled_row_unowned(
    core: &dyn Core,
    reply: Reply<OutboxEntry>,
    executor: &BackgroundExecutor,
) -> Option<OutboxEntry> {
    settle(core, reply, executor, true).await
}

async fn settle(
    core: &dyn Core,
    reply: Reply<OutboxEntry>,
    executor: &BackgroundExecutor,
    until_stopped: bool,
) -> Option<OutboxEntry> {
    let mut row = reply.await.ok()?;
    while matches!(row.state, OutboxState::Pending | OutboxState::Sending) {
        executor.timer(SETTLE_EVERY).await;
        match core.outbox_entry(row.id).await {
            Ok(Some(updated)) => row = updated,
            Ok(None) => return None,
            Err(EngineError::Stopped) if until_stopped => return None,
            Err(_) => {}
        }
    }
    Some(row)
}

/// The chat id from a completed chat creation.
pub(crate) fn chat_id(row: OutboxEntry) -> Option<String> {
    row.message_id.filter(|_| row.state == OutboxState::Sent)
}

/// Per message, the links whose preview a removal in `rows` takes off that the store may not show yet: the removal is
/// on its way, sent, or failed with an unknown outcome. A refused one changed nothing. A failed one of unknown outcome
/// that did not arrive stays here, so the store shows its preview on until an edit of the message sends it off.
#[must_use]
pub fn removals_on_their_way<'a>(rows: impl IntoIterator<Item = &'a OutboxEntry>) -> HashMap<String, HashSet<String>> {
    let mut removals: HashMap<String, HashSet<String>> = HashMap::new();
    let on_their_way = rows.into_iter().filter(|row| {
        row.kind == OutboxKind::RemoveLinkPreview
            && match row.state {
                OutboxState::Pending | OutboxState::Sending | OutboxState::Sent => true,
                OutboxState::Failed => teams_core::outcome_unknown(row),
                OutboxState::Denied => false,
            }
    });
    for command in on_their_way.filter_map(command_of) {
        if let Command::RemoveLinkPreview { message_id, url, .. } = command {
            removals.entry(message_id).or_default().insert(url);
        }
    }
    removals
}
