//! What an open chat writes, as the desktop's box and message actions write it (`teams_ui::compose`,
//! `teams_ui::chat_view`). Every write goes out through the engine's outbox ([`EngineRequests::write`]), its only write
//! path; nothing here builds a request or sends one again on its own.
//!
//! - **Send** ([`ChatView::send`]): the box's draft ([`crate::compose`]), with a reply's quote of the message it
//!   answers. A draft that `teams-proto` refuses comes back as [`MobileError::Refused`], and the box keeps it.
//! - **Edit** ([`ChatView::edit_draft`], [`ChatView::edit`]): the message's text loaded into the box, and sent back
//!   with the quote it keeps. **Delete** ([`ChatView::delete`]): the account's own message, soft-deleted.
//! - **React** ([`ChatView::react`]): sets the account's reaction, or takes it back when the account set it already.
//! - **Mentions** ([`ChatView::mention_candidates`]): the chat's members (the account left out) whose name holds what
//!   was typed after `@`, at most [`PICKER_MAX`], each with their presence, then Everyone in a group chat of at most
//!   [`EVERYONE_MAX_MEMBERS`] people, as the web client's picker lists them.
//! - **Typing** ([`ChatView::typing`]): a transient write, never a stored row, at most once per [`TYPING_EVERY`] per
//!   chat, and only with the "send typing" switch on.
//! - **Send again** ([`ChatView::resend`]): the engine's explicit resend of a failed row or of a row that an earlier
//!   session left, which the app asks for only after the user chose it ([`crate::writes`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use teams_core::Transient;
use teams_core::engine::{Action, EngineRequests};
use teams_proto::chat::{ComposeError, EVERYONE_MENTION_NAME, MessageText};
use teams_proto::is_group_chat_id;
use teams_store::{Message, OutboxEntry, OutboxState};

use crate::chat::{ChatView, Extras};
use crate::chats::{Face, Presence};
use crate::compose::{Draft, draft_of, mentioned, message_of, preview_of, quote_of, rich_text_of};
use crate::error::MobileError;
use crate::reactions::{ReactionChoice, chips, quick_reactions};
use crate::writes::{SendNote, message_of as acted_on, posted_text, superseded};

/// How long the picker waits for a member's name that the engine looks up (`teams_ui::compose::NAME_WAIT`).
const NAME_WAIT: Duration = Duration::from_secs(3);
const NAME_POLL: Duration = Duration::from_millis(200);
/// How long a reaction's row may take to go out before the chat is read again without it.
const SETTLE_WAIT: Duration = Duration::from_secs(60);

/// The most people the mention picker lists.
pub const PICKER_MAX: usize = 8;
/// The most members a chat may have for the picker to offer Everyone, as the web client's.
pub const EVERYONE_MAX_MEMBERS: usize = 1000;
/// What the picker's Everyone says under its name, as the web client's does.
pub const EVERYONE_LABEL: &str = "Notify everyone in the chat";
/// The shortest gap between two typing signals in one chat: the web client's throttle.
pub const TYPING_EVERY: Duration = Duration::from_secs(6);

/// When each chat of a session last sent typing.
pub(crate) type Typed = Arc<Mutex<HashMap<String, Instant>>>;

/// Someone the mention picker offers: a member of the chat by MRI, or everyone in a group chat (by the chat's id).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Candidate {
    pub mri: String,
    pub name: String,
    /// What shows under the name: Everyone's label.
    pub detail: Option<String>,
    pub face: Face,
    pub presence: Presence,
    pub everyone: bool,
}

/// What the box shows over its text while it writes a reply.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Replying {
    pub message_id: String,
    pub sender: String,
    /// The quoted text on one line.
    pub preview: String,
}

/// Why a draft cannot be sent, in the words that the box shows.
fn refused(error: &ComposeError) -> MobileError {
    let reason = match error {
        ComposeError::TooLong | ComposeError::TooDeep => "This message is too long to send.",
        ComposeError::LinkScheme => "A link must start with http, https or mailto.",
        ComposeError::NotAPerson(_) | ComposeError::UnknownMention(_) | ComposeError::UnusedMention(_) => {
            "A mention in this message can't be sent. Remove it and try again."
        }
        _ => "This message can't be sent.",
    };
    MobileError::Refused {
        reason: reason.to_owned(),
    }
}

fn empty() -> MobileError {
    MobileError::Refused {
        reason: "Type a message first.".to_owned(),
    }
}

impl ChatView {
    /// The stored message `id` of this chat.
    async fn stored(&self, id: &str) -> Result<Message, MobileError> {
        self.requests
            .message(self.conversation.clone(), id.to_owned())
            .await?
            .ok_or(MobileError::NotFound)
    }

    /// The name shown for `mri`: the profile's, else the name that `carried` gives, else "Unknown user".
    async fn name_of(&self, mri: &str, carried: Option<&str>) -> String {
        self.requests
            .person(mri.to_owned())
            .await
            .ok()
            .and_then(|person| person.name)
            .or_else(|| carried.filter(|name| !name.trim().is_empty()).map(str::to_owned))
            .unwrap_or_else(|| teams_app::chat_text::unnamed(mri).to_owned())
    }

    /// The names of `people`, each lookup that runs waited for [`NAME_WAIT`] at most, as the desktop's picker.
    async fn member_names(&self, people: &[&str]) -> Vec<String> {
        let requests = self.requests.clone();
        let people: Vec<String> = people.iter().map(|mri| (*mri).to_owned()).collect();
        let looked = self.teller.runtime.spawn(async move {
            let deadline = tokio::time::Instant::now() + NAME_WAIT;
            loop {
                let mut names = Vec::with_capacity(people.len());
                let mut waits = false;
                for mri in &people {
                    let person = requests.person(mri.clone()).await.ok();
                    waits |= person
                        .as_ref()
                        .is_some_and(|person| person.looking && person.name.is_none());
                    names.push(person.and_then(|person| person.name));
                }
                if !waits || tokio::time::Instant::now() >= deadline {
                    return names;
                }
                tokio::time::sleep(NAME_POLL).await;
            }
        });
        let names = looked.await.unwrap_or_default();
        names
            .into_iter()
            .map(|name| name.unwrap_or_else(|| teams_app::chat_text::unnamed("").to_owned()))
            .collect()
    }

    async fn write(&self, action: Action) -> Result<(), MobileError> {
        self.requests.write(action).await?;
        Ok(())
    }

    /// The reactions of `messages`, the account's writes on them and its posts not in the store yet
    /// ([`crate::writes`]); `now_ms` is the time now.
    pub(crate) async fn extras(&self, messages: &[Message], now_ms: i64) -> Result<Extras, MobileError> {
        let me = self.requests.me().to_owned();
        let mut extras = Extras {
            read_only: self.requests.read_only(),
            ..Extras::default()
        };
        for message in messages
            .iter()
            .filter(|message| message.delete_time.is_none() && !message.message_type.starts_with("ThreadActivity/"))
        {
            let reactions = self
                .requests
                .reactions(self.conversation.clone(), message.id.clone())
                .await?;
            if !reactions.is_empty() {
                extras.reactions.insert(message.id.clone(), chips(&reactions, &me));
            }
        }
        let rows = self.requests.outbox_unsettled(self.conversation.clone()).await?;
        let earlier: HashSet<i64> = self
            .requests
            .left_by_earlier_runs()
            .await?
            .iter()
            .map(|row| row.id)
            .collect();
        let stale = superseded(&rows);
        for row in rows.iter().filter(|row| !stale.contains(&row.id)) {
            let note = SendNote::of(row, earlier.contains(&row.id), now_ms);
            if let Some(message) = acted_on(row) {
                extras.notes.insert(message, note);
                continue;
            }
            let Some(text) = posted_text(row) else { continue };
            let arrived = messages.iter().any(|message| {
                row.message_id.as_deref() == Some(message.id.as_str())
                    || message.client_message_id.as_deref() == Some(row.client_message_id.as_str())
            });
            if !arrived {
                extras
                    .pending
                    .push((row.id, row.created_at, text.rich_text().clone(), note));
            }
        }
        Ok(extras)
    }
}

#[uniffi::export]
impl ChatView {
    /// Sends `draft` as a new message, a reply to the message `reply_to` when one is given (see the module docs). It
    /// shows at once as the account's pending post.
    ///
    /// # Errors
    /// [`MobileError::Refused`] for a draft that cannot be sent (the box keeps it), [`MobileError::NotFound`] when the
    /// replied message is gone, [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn send(&self, draft: Draft, reply_to: Option<String>) -> Result<(), MobileError> {
        let quotes = match reply_to {
            Some(id) => {
                let message = self.stored(&id).await?;
                let sender = message.sender.clone().unwrap_or_default();
                let name = self.name_of(&sender, message.sender_name.as_deref()).await;
                quote_of(&message, &name).into_iter().collect()
            }
            None => Vec::new(),
        };
        let text = message_of(&draft, &quotes)
            .map_err(|error| refused(&error))?
            .ok_or_else(empty)?;
        self.write(Action::Send {
            conversation: self.conversation.clone(),
            text,
        })
        .await
    }

    /// What the box shows over its text for a reply to `message_id`: its sender's name and its text on one line.
    ///
    /// # Errors
    /// [`MobileError::NotFound`] when the message is gone, [`MobileError::Stopped`] when the engine stopped.
    pub async fn replying(&self, message_id: String) -> Result<Replying, MobileError> {
        let message = self.stored(&message_id).await?;
        let sender = message.sender.clone().unwrap_or_default();
        Ok(Replying {
            sender: self.name_of(&sender, message.sender_name.as_deref()).await,
            preview: preview_of(&rich_text_of(&message)),
            message_id,
        })
    }

    /// The account's message `message_id` as a draft for an edit; `None` when its text has more than the box holds.
    ///
    /// # Errors
    /// [`MobileError::NotFound`] when the message is gone, [`MobileError::Stopped`] when the engine stopped.
    pub async fn edit_draft(&self, message_id: String) -> Result<Option<Draft>, MobileError> {
        let message = self.stored(&message_id).await?;
        Ok(draft_of(&rich_text_of(&message), &mentioned(message.properties.as_deref())).map(|(draft, _)| draft))
    }

    /// Sends `draft` as the new text of the account's message `message_id`, with the quote that it keeps.
    ///
    /// # Errors
    /// As [`ChatView::send`]; [`MobileError::Refused`] also when the message's text cannot be loaded any more.
    pub async fn edit(&self, message_id: String, draft: Draft) -> Result<(), MobileError> {
        let message = self.stored(&message_id).await?;
        let (_, quotes) =
            draft_of(&rich_text_of(&message), &mentioned(message.properties.as_deref())).ok_or_else(|| {
                MobileError::Refused {
                    reason: "This message can't be edited here.".to_owned(),
                }
            })?;
        let text = message_of(&draft, &quotes)
            .map_err(|error| refused(&error))?
            .ok_or_else(empty)?;
        self.write(Action::Edit {
            conversation: self.conversation.clone(),
            message_id,
            text,
        })
        .await
    }

    /// Soft-deletes the account's message `message_id` (the app asks first).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn delete(&self, message_id: String) -> Result<(), MobileError> {
        self.write(Action::Delete {
            conversation: self.conversation.clone(),
            message_id,
        })
        .await
    }

    /// Sets the account's reaction `key` on `message_id`, or takes it back when the account set it already.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn react(&self, message_id: String, key: String) -> Result<(), MobileError> {
        let me = self.requests.me().to_owned();
        let set = self
            .requests
            .reactions(self.conversation.clone(), message_id.clone())
            .await?
            .iter()
            .any(|reaction| reaction.key == key && reaction.user == me);
        let conversation = self.conversation.clone();
        let row = self
            .requests
            .write(if set {
                Action::Unreact {
                    conversation,
                    message_id,
                    key,
                }
            } else {
                Action::React {
                    conversation,
                    message_id,
                    key,
                }
            })
            .await?;
        let (requests, conversation) = (self.requests.clone(), self.conversation.clone());
        self.teller.runtime.spawn(read_when_sent(requests, conversation, row));
        Ok(())
    }

    /// The quick reactions of a message's long press: the account's most used, then Teams' own.
    pub async fn quick_reactions(&self) -> Vec<ReactionChoice> {
        let frequent = self
            .requests
            .frequent_reactions(crate::reactions::QUICK)
            .await
            .unwrap_or_default();
        quick_reactions(&frequent)
    }

    /// Who the mention picker offers for `query`, what follows the `@` (see the module docs).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn mention_candidates(&self, query: String) -> Result<Vec<Candidate>, MobileError> {
        let me = self.requests.me().to_owned();
        let query = query.to_lowercase();
        let members = self.requests.members(self.conversation.clone()).await?;
        let people: Vec<&str> = members
            .iter()
            .map(|member| member.mri.as_str())
            .filter(|mri| *mri != me && mri.starts_with("8:"))
            .collect();
        let names = self.member_names(&people).await;
        let mut found = Vec::new();
        for (mri, name) in people.iter().zip(names) {
            if found.len() == PICKER_MAX {
                break;
            }
            if !name.to_lowercase().contains(&query) {
                continue;
            }
            let presence = match self.requests.presence((*mri).to_owned()).await {
                Ok(presence) => Presence::of(&presence),
                Err(_) => Presence::Unknown,
            };
            found.push(Candidate {
                mri: (*mri).to_owned(),
                face: Face::of(&name),
                name,
                detail: None,
                presence,
                everyone: false,
            });
        }
        let everyone = is_group_chat_id(&self.conversation)
            && people.len() < EVERYONE_MAX_MEMBERS
            && EVERYONE_MENTION_NAME.to_lowercase().contains(&query);
        if everyone {
            found.push(Candidate {
                mri: self.conversation.clone(),
                name: EVERYONE_MENTION_NAME.to_owned(),
                detail: Some(EVERYONE_LABEL.to_owned()),
                face: Face::of(EVERYONE_MENTION_NAME),
                presence: Presence::Unknown,
                everyone: true,
            });
        }
        Ok(found)
    }

    /// Tells the chat that the account types, at most once per [`TYPING_EVERY`], only while the "send typing" switch
    /// is on; a signal that fails is dropped. Whether one went.
    pub async fn typing(&self) -> bool {
        if self.requests.read_only() || !(self.teller.typing)() {
            return false;
        }
        {
            let mut typed = self.teller.typed.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            let recent = typed
                .get(&self.conversation)
                .is_some_and(|last| now.saturating_duration_since(*last) < TYPING_EVERY);
            if recent {
                return false;
            }
            typed.insert(self.conversation.clone(), now);
        }
        self.requests
            .transient(Transient::Typing {
                conversation: self.conversation.clone(),
            })
            .await
            .is_ok()
    }

    /// Sends the outbox row `row` again: the engine's explicit resend, which looks first for a post that had an
    /// attempt (see the module docs).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] (a row that is still going out
    /// is refused).
    pub async fn resend(&self, row: i64) -> Result<(), MobileError> {
        self.requests.resend(row).await?;
        Ok(())
    }
}

/// Reads the chat again once the reaction `row` went out: the account's store has its own reaction only from a read
/// or a delivery of the message, and a delivery may not come.
async fn read_when_sent(requests: EngineRequests, conversation: String, mut row: OutboxEntry) {
    let deadline = tokio::time::Instant::now() + SETTLE_WAIT;
    while matches!(row.state, OutboxState::Pending | OutboxState::Sending) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(NAME_POLL).await;
        match requests.outbox_entry(row.id).await {
            Ok(Some(now)) => row = now,
            _ => return,
        }
    }
    if row.state == OutboxState::Sent {
        let _ = requests.sync_conversation(conversation).await;
    }
}

/// The text of a message post's draft for a new chat ([`crate::new_chat`]).
pub(crate) fn first_message(draft: &Draft) -> Result<MessageText, MobileError> {
    message_of(draft, &[])
        .map_err(|error| refused(&error))?
        .ok_or_else(empty)
}
