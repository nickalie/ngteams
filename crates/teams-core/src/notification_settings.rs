//! The account's notification settings and its status follows (`docs/protocol/notification-settings.md`).
//!
//! - **The settings** ([`NotificationSettings`]) come from one own-properties read. The engine keeps a copy
//!   ([`NotificationCache`]). An ask gets the copy, or a read now when there is none. After the first ask, the engine
//!   reads again at each catch-up, after each settings write settles and when a `CustomUserProperties` push names a
//!   setting; an engine that nobody asked sends no settings read. A read
//!   that changes the copy is told as [`Event::NotificationSettings`]. A read that started earlier never replaces the
//!   copy of a read that started later.
//! - **The status follows** ([`StatusFollow`]) come from the account's contact list on the middle tier, read for each
//!   ask. A person's name comes from the profile lookups, not from the contact.
//!
//! The writes go through the outbox ([`crate::outbox::Command::NotificationSetting`],
//! [`crate::outbox::Command::StatusFollow`], [`crate::outbox::Command::StatusUnfollow`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use teams_proto::{
    Client, Credentials, HttpError, HttpTransport, NotificationSettings, StatusContact, StatusContactsRead,
    UserGraphSettingsRead,
};
use tokio::sync::mpsc;

use crate::engine::{EngineError, Event, Responder};

/// A person whose status changes the account follows: Teams' "Manage status notifications" list.
#[derive(Clone, PartialEq, Eq)]
pub struct StatusFollow {
    /// The person's MRI.
    pub mri: String,
    /// The contact's id on the middle tier, which the unfollow names.
    pub contact: String,
    /// The contact's email address, which the unfollow sends back.
    pub email: Option<String>,
}

impl std::fmt::Debug for StatusFollow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusFollow")
            .field("mri", &self.mri)
            .field("contact", &self.contact)
            .finish_non_exhaustive()
    }
}

impl StatusFollow {
    /// The follow that a contact is: `None` for a contact that is not tagged or names no MRI.
    #[must_use]
    pub fn of(contact: &StatusContact) -> Option<Self> {
        if !contact.followed {
            return None;
        }
        Some(Self {
            mri: contact.mri.clone()?,
            contact: contact.id.clone(),
            email: contact.default_email().map(str::to_owned),
        })
    }
}

/// The engine's copy of the settings (see the module docs).
#[derive(Debug, Default)]
pub(crate) struct NotificationCache {
    held: Mutex<Held>,
    started: AtomicU64,
    asked: AtomicBool,
}

#[derive(Debug, Default)]
struct Held {
    settings: Option<NotificationSettings>,
    /// The number of the read that gave `settings`.
    read: u64,
}

impl NotificationCache {
    /// The copy, when a read gave one.
    pub(crate) fn held(&self) -> Option<NotificationSettings> {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .settings
            .clone()
    }

    fn start(&self) -> u64 {
        self.started.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Keeps what read `read` gave, unless a later read gave a copy already; whether the copy changed.
    fn keep(&self, read: u64, settings: &NotificationSettings) -> bool {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if read < held.read {
            return false;
        }
        held.read = read;
        let changed = held.settings.as_ref() != Some(settings);
        held.settings = Some(settings.clone());
        changed
    }
}

/// Reads the settings now and keeps them in `cache`.
async fn read_into<C: Credentials + 'static>(
    client: &Client<HttpTransport<C>>,
    cache: &NotificationCache,
) -> Result<(NotificationSettings, bool), EngineError> {
    let number = cache.start();
    let settings = read(client).await?;
    let changed = cache.keep(number, &settings);
    Ok((settings, changed))
}

/// The settings, read now.
async fn read<C: Credentials + 'static>(
    client: &Client<HttpTransport<C>>,
) -> Result<NotificationSettings, EngineError> {
    let answer = match client.read(&UserGraphSettingsRead).await {
        Ok(answer) => answer,
        Err(HttpError::Status(answer)) => *answer,
        Err(error) => {
            log::info!("the notification settings' read failed: {error}");
            return Err(EngineError::NotificationSettingsUnread);
        }
    };
    NotificationSettings::from_answer(answer.status(), answer.body()).map_err(|_| {
        log::info!("the notification settings' read failed: HTTP {}", answer.status());
        EngineError::NotificationSettingsUnread
    })
}

/// Answers an ask for the settings: the copy, or a read now when there is none.
pub(crate) fn answer<C: Credentials + 'static>(
    client: &Arc<Client<HttpTransport<C>>>,
    cache: &Arc<NotificationCache>,
    reply: Responder<NotificationSettings>,
) {
    cache.asked.store(true, Ordering::Relaxed);
    if let Some(settings) = cache.held() {
        let _ = reply.send(Ok(settings));
        return;
    }
    let client = Arc::clone(client);
    let cache = Arc::clone(cache);
    tokio::task::spawn_local(async move {
        let _ = reply.send(read_into(&client, &cache).await.map(|(settings, _)| settings));
    });
}

/// Reads the settings again beside the engine's loop; a copy that changed is told to `events`.
pub(crate) fn refresh<C: Credentials + 'static>(
    client: &Arc<Client<HttpTransport<C>>>,
    cache: &Arc<NotificationCache>,
    events: &mpsc::UnboundedSender<Event>,
) {
    if !cache.asked.load(Ordering::Relaxed) {
        return;
    }
    let client = Arc::clone(client);
    let cache = Arc::clone(cache);
    let events = events.clone();
    tokio::task::spawn_local(async move {
        if let Ok((settings, true)) = read_into(&client, &cache).await {
            let _ = events.send(Event::NotificationSettings(Box::new(settings)));
        }
    });
}

/// Answers an ask for the status follows with a read now.
pub(crate) fn status_follows<C: Credentials + 'static>(
    client: &Arc<Client<HttpTransport<C>>>,
    reply: Responder<Vec<StatusFollow>>,
) {
    let client = Arc::clone(client);
    tokio::task::spawn_local(async move {
        let _ = reply.send(read_follows(&client).await);
    });
}

async fn read_follows<C: Credentials + 'static>(
    client: &Client<HttpTransport<C>>,
) -> Result<Vec<StatusFollow>, EngineError> {
    let answer = match client.read(&StatusContactsRead).await {
        Ok(answer) if (200..300).contains(&answer.status()) => answer,
        Ok(answer) => {
            log::info!("the status follows' read failed: HTTP {}", answer.status());
            return Err(EngineError::StatusFollowsUnread);
        }
        Err(error) => {
            log::info!("the status follows' read failed: {error}");
            return Err(EngineError::StatusFollowsUnread);
        }
    };
    let contacts = StatusContact::list_answer(answer.body()).map_err(|_| EngineError::StatusFollowsUnread)?;
    Ok(contacts.iter().filter_map(StatusFollow::of).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_that_ends_after_a_later_read_does_not_replace_its_copy() {
        let cache = NotificationCache::default();
        let (first, second) = (cache.start(), cache.start());
        let muted = NotificationSettings {
            mute_all: true,
            ..NotificationSettings::default()
        };
        assert!(cache.keep(second, &muted));
        assert!(!cache.keep(first, &NotificationSettings::default()), "stale");
        assert_eq!(cache.held(), Some(muted.clone()));
        assert!(!cache.keep(second, &muted), "the same copy");
        assert!(cache.keep(cache.start(), &NotificationSettings::default()));
        assert_eq!(cache.held(), Some(NotificationSettings::default()));
    }
}
