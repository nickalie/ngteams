//! The chat admin writes, each through the addressed account's [`Core::write`] with the action of the window's own
//! control, so the outbox sends the row and applies its retries and its checks. Nothing here builds a request.
//!
//! - `rename_chat`: a group chat named, as "Name group chat" names it ([`Action::RenameChat`]): trimmed, and an empty
//!   name takes the name off.
//! - `add_people`: people added to a group chat, as "Add people" adds them ([`Action::AddMembers`]), each named as
//!   `person` names them ([`people::resolve`]). A person in the chat already, or the account itself, is refused.
//! - `mark_unread`: a chat marked unread, as the chat list's "Mark as unread" marks it ([`Action::MarkUnread`]), or from
//!   a message on, as the message's "Mark as unread" does. A chat that is unread already is `done`, as the row's menu
//!   offers "Mark as read" then. A channel is refused, as its row has no such menu.
//! - `activity_read`: an item of the activity feed marked read or unread, as its menu marks it
//!   ([`Action::ActivityRead`], one for each feed message the item stands for). `activity_all_read`: "Mark all as
//!   read" ([`Action::ActivityAllRead`]).
//!
//! Only a group chat takes a name or added people, as only its header offers them: a 1:1 chat, a meeting's chat or a
//! channel is [`ErrorCode::NotAGroupChat`]. An id that the feed has no item of is [`ErrorCode::UnknownActivity`]. The
//! read-only mode refuses each write ([`ErrorCode::RefusedReadOnly`]). The answer is the row as
//! `super::writes` gives it.

use gpui::AsyncApp;
use teams_core::{Action, ChatHistory};
use teams_ctl::protocol::{CtlError, ErrorCode, Request, Response, SharedHistory};
use teams_proto::Mri;
use teams_store::{Conversation, ConversationKind, OutboxEntry, OutboxState};
use teams_ui::Core;

use super::address::{self, Addressed, engine_error};
use super::people;
use super::writes::{row_of, settled, within_answer};

/// Whether `request` is a chat admin write (see the module docs).
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(
        request,
        Request::RenameChat { .. }
            | Request::AddPeople { .. }
            | Request::MarkUnread { .. }
            | Request::ActivityRead { .. }
            | Request::ActivityAllRead { .. }
    )
}

fn waits(request: &Request) -> bool {
    match request {
        Request::RenameChat { wait, .. }
        | Request::AddPeople { wait, .. }
        | Request::MarkUnread { wait, .. }
        | Request::ActivityRead { wait, .. }
        | Request::ActivityAllRead { wait } => *wait,
        _ => false,
    }
}

/// `request`, a chat admin write, answered for `account` (see the module docs).
///
/// # Errors
/// The read-only mode, the chat, person or activity item named isn't one, the chat isn't a group chat, the engine
/// refused or failed ([`engine_error`]), or the row didn't settle in time.
pub async fn answer(request: &Request, account: &Addressed, cx: &mut AsyncApp) -> Result<Response, CtlError> {
    let core = &*account.core;
    if core.read_only() {
        return Err(CtlError::new(
            ErrorCode::RefusedReadOnly,
            "the read-only app writes nothing",
        ));
    }
    let executor = cx.background_executor().clone();
    let entries = within_answer(written(core, request), &executor).await?;
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        rows.push(if waits(request) {
            settled(&account.chats, entry, cx).await?
        } else {
            entry
        });
    }
    Ok(answered(rows).map_or(Response::Done, |entry| Response::Outbox(row_of(&entry))))
}

/// The row that tells how the write went: the first one not sent (a write of several rows went only as far as its
/// worst row), else the last; none when nothing was written.
#[must_use]
pub fn answered(rows: Vec<OutboxEntry>) -> Option<OutboxEntry> {
    let unsent = rows.iter().position(|row| row.state != OutboxState::Sent);
    let mut rows = rows;
    match unsent {
        Some(at) => Some(rows.swap_remove(at)),
        None => rows.pop(),
    }
}

/// The rows `request` made; none for a chat that is unread already.
async fn written(core: &dyn Core, request: &Request) -> Result<Vec<OutboxEntry>, CtlError> {
    let actions = match request {
        Request::RenameChat { chat, name, .. } => vec![Action::RenameChat {
            conversation: group_chat(core, chat).await?.id,
            topic: name.clone(),
        }],
        Request::AddPeople {
            chat, people, history, ..
        } => vec![add_people(core, chat, people, *history).await?],
        Request::MarkUnread { chat, from, .. } => mark_unread(core, chat, from.as_deref()).await?.into_iter().collect(),
        Request::ActivityRead { item, unread, .. } => activity_items(core, item)
            .await?
            .into_iter()
            .map(|item| Action::ActivityRead { item, read: !unread })
            .collect(),
        Request::ActivityAllRead { .. } => vec![Action::ActivityAllRead],
        _ => return Err(CtlError::new(ErrorCode::BadRequest, "not a chat admin write")),
    };
    let mut rows = Vec::with_capacity(actions.len());
    for action in actions {
        rows.push(core.write(action).await.map_err(|error| engine_error(&error))?);
    }
    Ok(rows)
}

/// The group chat `wanted` names (see the module docs).
///
/// # Errors
/// As [`address::chat`]; [`ErrorCode::NotAGroupChat`] for any other chat.
async fn group_chat(core: &dyn Core, wanted: &str) -> Result<Conversation, CtlError> {
    let chat = address::chat(core, wanted).await?;
    if chat.kind != ConversationKind::Group || teams_proto::is_team_thread_id(&chat.id) {
        let what = match chat.kind {
            ConversationKind::OneToOne => "a 1:1 chat",
            ConversationKind::Meeting => "a meeting's chat",
            ConversationKind::Channel => "a channel",
            _ => "not a group chat",
        };
        return Err(CtlError::new(
            ErrorCode::NotAGroupChat,
            format!("{wanted} is {what}: only a group chat takes a name or added people"),
        ));
    }
    Ok(chat)
}

/// The people `people` names added to the group chat `chat` (see the module docs).
async fn add_people(
    core: &dyn Core,
    chat: &str,
    people: &[String],
    history: SharedHistory,
) -> Result<Action, CtlError> {
    let chat = group_chat(core, chat).await?;
    let named: Vec<&str> = people
        .iter()
        .map(|person| person.trim())
        .filter(|person| !person.is_empty())
        .collect();
    if named.is_empty() {
        return Err(CtlError::new(ErrorCode::BadRequest, "name the people to add"));
    }
    let present = core
        .members(chat.id.clone())
        .await
        .map_err(|error| engine_error(&error))?;
    let mut members: Vec<Mri> = Vec::with_capacity(named.len());
    for who in named {
        let mri = people::resolve(core, who).await?.mri;
        if mri == core.me() || present.iter().any(|member| member.mri == mri) {
            return Err(CtlError::new(
                ErrorCode::BadRequest,
                format!("{who} is in the chat already"),
            ));
        }
        if !members.iter().any(|known| known.as_str() == mri) {
            members.push(Mri::new(&mri));
        }
    }
    Ok(Action::AddMembers {
        conversation: chat.id,
        members,
        history: chat_history(history),
    })
}

/// The engine's choice of shared history for the wire's.
#[must_use]
pub fn chat_history(history: SharedHistory) -> ChatHistory {
    match history {
        SharedHistory::None => ChatHistory::None,
        SharedHistory::Days(days) => ChatHistory::Days(days.max(1)),
        SharedHistory::All => ChatHistory::All,
    }
}

/// The unread mark of `chat`, from `from` on or from its newest message; none for a chat unread already, without
/// `from` (see the module docs).
async fn mark_unread(core: &dyn Core, chat: &str, from: Option<&str>) -> Result<Option<Action>, CtlError> {
    let chat = address::chat(core, chat).await?;
    if chat.kind == ConversationKind::Channel || teams_proto::is_team_thread_id(&chat.id) {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            "a channel isn't marked unread from here, only a chat",
        ));
    }
    let from = from.map(str::trim).filter(|from| !from.is_empty());
    if let Some(from) = from {
        core.message(chat.id.clone(), from.to_owned())
            .await
            .map_err(|error| engine_error(&error))?
            .ok_or_else(|| CtlError::new(ErrorCode::BadRequest, format!("the chat holds no message {from}")))?;
    } else {
        let unread = core
            .unread_count(chat.id.clone())
            .await
            .map_err(|error| engine_error(&error))?;
        if unread > 0 {
            return Ok(None);
        }
    }
    let message_id = from.map(str::to_owned);
    Ok(Some(Action::MarkUnread {
        conversation: chat.id,
        message_id,
    }))
}

/// The feed messages the activity item `id` stands for, as the pane marks them.
///
/// # Errors
/// [`ErrorCode::UnknownActivity`] when the feed has no item of that id; the engine's.
async fn activity_items(core: &dyn Core, id: &str) -> Result<Vec<String>, CtlError> {
    let id = id.trim();
    let feed = core.activity().await.map_err(|error| engine_error(&error))?;
    feed.item(id).map(|item| item.ids.clone()).ok_or_else(|| {
        CtlError::new(
            ErrorCode::UnknownActivity,
            format!("the activity feed has no item {id}: `ngteamsctl activity` lists them"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i64, state: OutboxState) -> OutboxEntry {
        OutboxEntry {
            id,
            run_id: 1,
            client_message_id: id.to_string(),
            conversation_id: None,
            kind: teams_store::OutboxKind::ActivityRead,
            payload: String::new(),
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

    #[test]
    fn the_answer_is_the_first_row_not_sent_else_the_last() {
        assert!(answered(Vec::new()).is_none());
        let sent = answered(vec![entry(1, OutboxState::Sent), entry(2, OutboxState::Sent)]);
        assert_eq!(sent.map(|row| row.id), Some(2));
        let failed = answered(vec![
            entry(1, OutboxState::Sent),
            entry(2, OutboxState::Failed),
            entry(3, OutboxState::Pending),
        ]);
        assert_eq!(failed.map(|row| row.id), Some(2));
    }

    #[test]
    fn each_shared_history_is_the_engine_s_own() {
        assert_eq!(chat_history(SharedHistory::None), ChatHistory::None);
        assert_eq!(chat_history(SharedHistory::All), ChatHistory::All);
        assert_eq!(chat_history(SharedHistory::Days(7)), ChatHistory::Days(7));
        assert_eq!(chat_history(SharedHistory::Days(0)), ChatHistory::Days(1));
    }
}
