//! New message, as the desktop's (`teams_ui::new_chat`): people picked on a "To:" line, an optional group name, and a
//! first message that makes the chat.
//!
//! - **Who is offered** ([`AccountSession::find_people`]): the partners of the account's 1:1 chats whose name holds
//!   what was typed, then the people that the directory finds (the service's suggestions), each once and never the
//!   account; with nothing typed, the partners of the latest 1:1 chats.
//! - **The chat it is** ([`AccountSession::start_chat`]): one person's 1:1 chat when the account has one, or the
//!   unnamed group chat of exactly those people, unless a group name is given. A named chat is always a new group chat
//!   and needs at least two other people, as Teams sends none with one.
//! - **The first message** of a new chat makes it through the outbox ([`Action::CreateChat`]), waits until the outbox
//!   settled that row, then sends the message to the chat made. Both run on the facade's runtime, so the app may leave
//!   the screen meanwhile: the message still goes. A chat that could not be made gives the draft back with what went
//!   wrong.

use std::time::Duration;

use teams_core::SearchScope;
use teams_core::engine::{Action, EngineRequests};
use teams_proto::Mri;
use teams_store::OutboxState;

use crate::chat::ClockRecord;
use crate::chat_writes::first_message;
use crate::chats::{ChatKind, Face, Presence};
use crate::compose::Draft;
use crate::error::MobileError;
use crate::session::AccountSession;

/// The most people the "To:" line offers.
pub const PEOPLE_MAX: usize = 8;
/// How often the row of a new chat is looked at while it goes out.
const SETTLE_EVERY: Duration = Duration::from_millis(300);

/// Someone the "To:" line offers.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PersonChoice {
    pub mri: String,
    pub name: String,
    /// What the directory says of them (a job title, else an address); none for a chat's partner.
    pub detail: Option<String>,
    pub face: Face,
    pub presence: Presence,
}

fn refused(reason: &str) -> MobileError {
    MobileError::Refused {
        reason: reason.to_owned(),
    }
}

#[uniffi::export]
impl AccountSession {
    /// Who the "To:" line offers for `query` (see the module docs); `clock` names the list's times.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] (the list could not be read).
    pub async fn find_people(&self, query: String, clock: ClockRecord) -> Result<Vec<PersonChoice>, MobileError> {
        let query = query.trim().to_owned();
        let lower = query.to_lowercase();
        let me = self.requests().me().to_owned();
        let list = self.chats(clock).await?;
        let mut found: Vec<PersonChoice> = list
            .chats
            .iter()
            .filter(|row| row.kind == ChatKind::OneToOne && row.name.to_lowercase().contains(&lower))
            .filter_map(|row| {
                Some(PersonChoice {
                    mri: row.partner.clone().filter(|mri| *mri != me)?,
                    name: row.name.clone(),
                    detail: None,
                    face: row.faces.first().cloned().unwrap_or_else(|| Face::of(&row.name)),
                    presence: row.presence,
                })
            })
            .take(PEOPLE_MAX)
            .collect();
        if query.is_empty() {
            return Ok(found);
        }
        // a directory that does not answer leaves the chats' partners
        let answer = self
            .requests()
            .search_service(query, SearchScope::Suggestions)
            .await
            .unwrap_or_default();
        for person in answer.people {
            if found.len() == PEOPLE_MAX {
                break;
            }
            let Some(mri) = person.mri.filter(|mri| mri.starts_with("8:orgid:") && *mri != me) else {
                continue;
            };
            if found.iter().any(|known| known.mri == mri) {
                continue;
            }
            found.push(PersonChoice {
                face: Face::of(&person.name),
                detail: person.job_title.or(person.email),
                name: person.name,
                presence: Presence::Unknown,
                mri,
            });
        }
        Ok(found)
    }

    /// Sends `draft` as the first message to `people` (MRIs), in a group chat named `topic` when one is given (see the
    /// module docs); the id of the chat it went to.
    ///
    /// # Errors
    /// [`MobileError::Refused`] for a draft that cannot be sent, a named chat with fewer than two other people, or a
    /// chat that could not be made; [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn start_chat(
        &self,
        people: Vec<String>,
        topic: Option<String>,
        draft: Draft,
        clock: ClockRecord,
    ) -> Result<String, MobileError> {
        let topic = topic
            .map(|topic| topic.trim().to_owned())
            .filter(|topic| !topic.is_empty());
        if people.is_empty() {
            return Err(refused("Add someone to send this message to."));
        }
        if topic.is_some() && people.len() < 2 {
            return Err(refused("A group name needs at least two other people."));
        }
        let text = first_message(&draft)?;
        let known = self.chat_with(people.clone(), topic.clone(), clock).await?;
        let requests = self.requests().clone();
        let started = self.runtime().spawn(async move {
            let chat = match known {
                Some(chat) => chat,
                None => make_chat(&requests, people, topic).await?,
            };
            requests
                .write(Action::Send {
                    conversation: chat.clone(),
                    text,
                })
                .await?;
            Ok(chat)
        });
        started.await.map_err(|_| MobileError::Stopped)?
    }
}

impl AccountSession {
    /// The chat that the first message of New message goes to for `people` (MRIs) and `topic`: one person's 1:1 chat, or the unnamed group
    /// chat of exactly them; `None` when the first message makes a new one.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn chat_with(
        &self,
        people: Vec<String>,
        topic: Option<String>,
        clock: ClockRecord,
    ) -> Result<Option<String>, MobileError> {
        if topic.as_deref().is_some_and(|topic| !topic.trim().is_empty()) || people.is_empty() {
            return Ok(None);
        }
        if let [one] = people.as_slice() {
            let list = self.chats(clock).await?;
            return Ok(list
                .chats
                .iter()
                .find(|row| row.kind == ChatKind::OneToOne && row.partner.as_deref() == Some(one.as_str()))
                .map(|row| row.id.clone()));
        }
        let mut members = people;
        members.push(self.requests().me().to_owned());
        Ok(self.requests().group_chat_with(members).await?)
    }
}

/// Makes the chat of `people` named `topic` through the outbox, and waits until the outbox settled its row; its id.
async fn make_chat(
    requests: &EngineRequests,
    people: Vec<String>,
    topic: Option<String>,
) -> Result<String, MobileError> {
    let others = people.into_iter().map(Mri::new).collect();
    let mut row = requests.write(Action::CreateChat { others, topic }).await?;
    while matches!(row.state, OutboxState::Pending | OutboxState::Sending) {
        tokio::time::sleep(SETTLE_EVERY).await;
        row = requests.outbox_entry(row.id).await?.ok_or(MobileError::Stopped)?;
    }
    row.message_id
        .filter(|_| row.state == OutboxState::Sent)
        .ok_or_else(|| refused("The chat couldn't be made. Check your connection and try again."))
}
