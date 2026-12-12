//! One running account: its engine's requests, and its events by pull.
//!
//! A pump task on the facade's runtime owns the engine's handle. It turns each event into a coarse [`Change`] (or
//! drops it) and queues it, and it adds [`Change::SignedOut`] once the account's session signs out. The app pulls the
//! queue with [`AccountSession::next_events`] in one coroutine per account, so no callback ever enters Rust again and
//! a slow app holds back nothing but its own queue. A pull and a request wait on queues only, so they run on the
//! app's executor, and a cancelled pull loses no change. When the session stops, the pump stops the engine and waits for
//! its thread; a pull then gets [`MobileError::Stopped`] once the queue is empty.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use teams_auth::session::SignedOut;
use teams_core::engine::{EngineHandle, EngineRequests, Event};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::chat::{ChatView, ClockRecord, Place, Receipts, Teller};
use crate::chats::{self, ChatList, Rows};
use crate::error::MobileError;
use crate::mobile::AccountInfo;
use crate::teams::{self, TeamList};

/// What changed in an account: the app asks the account again for what it shows.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Change {
    /// The conversation list changed (a catch-up ran).
    Conversations,
    /// A catch-up that the engine ran on its own failed: the chat service did not answer. It is tried again.
    CatchUpFailed,
    /// A conversation's properties, read state or last message changed.
    Conversation { id: String },
    /// A conversation's messages changed (a new one, an edit, the account's own send as it settled).
    Messages { conversation: String },
    /// Someone started (`on`) or stopped typing in a conversation.
    Typing {
        conversation: String,
        who: Option<String>,
        on: bool,
    },
    /// The push channel's state.
    Connection { state: ConnectionState },
    /// The account's teams changed.
    Teams,
    /// Someone's presence changed.
    Presence { mri: String },
    /// Someone's stored name or picture changed.
    Person { mri: String },
    /// The account's session signed out: it must sign in again.
    SignedOut,
}

/// The push channel's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    Connected,
    /// Down for now: it connects again, and a catch-up follows.
    Disconnected,
    /// Stopped for good.
    Stopped,
}

/// The change that `event` makes, if the app shows any.
pub(crate) fn change_of(event: &Event) -> Option<Change> {
    let connection = |state| Some(Change::Connection { state });
    match event {
        Event::Connected { .. } => connection(ConnectionState::Connected),
        Event::Disconnected { .. } => connection(ConnectionState::Disconnected),
        Event::PushStopped(_) => connection(ConnectionState::Stopped),
        Event::CaughtUp { .. } => Some(Change::Conversations),
        Event::CatchUpFailed { .. } => Some(Change::CatchUpFailed),
        Event::Message { conversation, .. } => Some(Change::Messages {
            conversation: conversation.clone(),
        }),
        Event::Queued(entry) | Event::Outbox(entry) | Event::Discarded(entry) => entry
            .conversation_id
            .clone()
            .map(|conversation| Change::Messages { conversation }),
        Event::Typing {
            conversation,
            from,
            typing,
        } => Some(Change::Typing {
            conversation: conversation.clone(),
            who: from.clone(),
            on: *typing,
        }),
        Event::ReadHorizon { conversation } | Event::ConversationChanged { conversation } => {
            Some(Change::Conversation {
                id: conversation.clone(),
            })
        }
        Event::Teams => Some(Change::Teams),
        Event::Failed { during, .. } if *during == teams_core::READING_TEAMS => Some(Change::Teams),
        Event::Presence { mri, .. } => Some(Change::Presence { mri: mri.clone() }),
        Event::Profile { mri } => Some(Change::Person { mri: mri.clone() }),
        _ => None,
    }
}

/// One running account (see the module docs).
#[derive(uniffi::Object)]
pub struct AccountSession {
    info: AccountInfo,
    requests: EngineRequests,
    changes: tokio::sync::Mutex<mpsc::UnboundedReceiver<Change>>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    pump: Mutex<Option<JoinHandle<()>>>,
    signed_out: Option<watch::Receiver<Option<SignedOut>>>,
    rows: Arc<Rows>,
    receipts: Receipts,
    typing: Receipts,
    typed: crate::chat_writes::Typed,
    /// The queue of the changes, for a change that the facade tells itself; weak, so the queue ends with the pump.
    told: mpsc::WeakUnboundedSender<Change>,
    runtime: Handle,
    /// The last read of the teams failed: set by the pump, cleared when the teams changed.
    teams_failed: Arc<AtomicBool>,
}

/// A message's picture, as the engine's download path read it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Picture {
    pub bytes: Vec<u8>,
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
    pub mime: String,
}

impl AccountSession {
    /// The session of `info`'s running `engine`, its pump on `runtime`; `signed_out` is its session's state.
    pub(crate) fn over(
        info: AccountInfo,
        engine: EngineHandle,
        signed_out: Option<watch::Receiver<Option<SignedOut>>>,
        runtime: &Handle,
    ) -> Self {
        let (queue, changes) = mpsc::unbounded_channel();
        let queue_handle = queue.downgrade();
        let (stop, stopped) = oneshot::channel();
        let requests = engine.requests();
        let state = signed_out.clone();
        let rows = Arc::new(Rows::default());
        let teams_failed = Arc::new(AtomicBool::new(false));
        let watched = Watched {
            rows: Arc::clone(&rows),
            teams_failed: Arc::clone(&teams_failed),
        };
        let pump = runtime.spawn(pump(engine, signed_out, queue, stopped, watched));
        Self {
            info: AccountInfo { running: true, ..info },
            requests,
            changes: tokio::sync::Mutex::new(changes),
            stop: Mutex::new(Some(stop)),
            pump: Mutex::new(Some(pump)),
            signed_out: state,
            rows,
            receipts: Arc::new(|| false),
            typing: Arc::new(|| false),
            typed: Arc::default(),
            told: queue_handle,
            runtime: runtime.clone(),
            teams_failed,
        }
    }

    fn teller(&self) -> Teller {
        Teller {
            receipts: Arc::clone(&self.receipts),
            typing: Arc::clone(&self.typing),
            typed: Arc::clone(&self.typed),
            told: self.told.clone(),
            runtime: self.runtime.clone(),
        }
    }

    /// The session, its read receipts going while `receipts` says so.
    #[must_use]
    pub(crate) fn with_receipts(mut self, receipts: Receipts) -> Self {
        self.receipts = receipts;
        self
    }

    /// The session, typing going while `typing` says so.
    #[must_use]
    pub(crate) fn with_typing(mut self, typing: Receipts) -> Self {
        self.typing = typing;
        self
    }

    pub(crate) const fn requests(&self) -> &EngineRequests {
        &self.requests
    }

    pub(crate) const fn runtime(&self) -> &Handle {
        &self.runtime
    }

    /// Whether its session signed out: its one [`Change::SignedOut`] can already be pulled, so a new run needs this.
    pub(crate) fn signed_out(&self) -> bool {
        self.signed_out.as_ref().is_some_and(|state| state.borrow().is_some())
    }

    /// Whether its engine stopped, by [`AccountSession::stop`] or on its own.
    pub(crate) fn ended(&self) -> bool {
        self.pump
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    /// Stops the engine and waits until its thread ended.
    pub(crate) async fn stop(&self) {
        let stop = self.stop.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        let pump = self.pump.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(pump) = pump {
            let _ = pump.await;
        }
    }
}

#[uniffi::export]
impl AccountSession {
    /// The account as it was when its engine started.
    #[must_use]
    pub fn info(&self) -> AccountInfo {
        self.info.clone()
    }

    /// Waits for at least one change and gives up to `max` of them, each one once (a typing change each time, and a
    /// connection change only as the last state that the batch saw).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] once the engine stopped and every change was pulled.
    pub async fn next_events(&self, max: u32) -> Result<Vec<Change>, MobileError> {
        pull(&self.changes, max).await
    }

    /// Catches the account up with its service now.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] with the catch-up's kind.
    pub async fn sync(&self) -> Result<(), MobileError> {
        self.requests.sync().await?;
        Ok(())
    }

    /// The chat list, its times on `clock` ([`crate::chats`]).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] with the read's kind.
    pub async fn chats(&self, clock: ClockRecord) -> Result<ChatList, MobileError> {
        chats::list(&self.requests, &self.rows, &clock.clock()).await
    }

    /// Opens the chat `id` ([`crate::chat`]).
    #[must_use]
    pub fn open_chat(&self, id: String) -> Arc<ChatView> {
        Arc::new(ChatView::open(self.requests.clone(), id, self.teller(), &self.rows))
    }

    /// The teams list ([`crate::teams`]).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] with the read's kind.
    pub async fn teams(&self) -> Result<TeamList, MobileError> {
        teams::list(&self.requests, self.teams_failed.load(Ordering::SeqCst)).await
    }

    /// Opens the team's channel `id`: its posts, as a [`ChatView`] in a channel ([`crate::chat`]).
    #[must_use]
    pub fn open_channel(&self, id: String) -> Arc<ChatView> {
        Arc::new(ChatView::open_in(
            self.requests.clone(),
            id,
            Place::Channel,
            self.teller(),
        ))
    }

    /// Opens the thread of the post `post` in the team's channel `channel`: the post and its replies, its box writing to
    /// the post's reply chain ([`crate::chat`]).
    #[must_use]
    pub fn open_thread(&self, channel: String, post: String) -> Arc<ChatView> {
        Arc::new(ChatView::open_in(
            self.requests.clone(),
            channel,
            Place::Thread { post },
            self.teller(),
        ))
    }

    /// The picture of the team `team`, read through the engine (the service makes one for a team that set none);
    /// `None` for a team that the stored teams do not name or that has none.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] (the next ask reads again).
    pub async fn team_picture(&self, team: String) -> Result<Option<Picture>, MobileError> {
        let Some(ask) = teams::picture_ask(&self.requests, &team).await? else {
            return Ok(None);
        };
        let picture = self.requests.team_picture(ask).await?;
        Ok(picture.map(|picture| Picture {
            bytes: picture.bytes.clone(),
            mime: format!("image/{}", picture.format.extension().replace("jpg", "jpeg")),
        }))
    }

    /// The picture of a message's image `src`, read through the engine's download path (kept for the run and cached
    /// on disk); `None` when the service has none or `src` names no picture that the engine reads.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] (a read that failed on the way:
    /// the next ask reads again).
    pub async fn picture(&self, src: String) -> Result<Option<Picture>, MobileError> {
        let picture = self.requests.message_picture(src).await?;
        Ok(picture.map(|picture| Picture {
            bytes: picture.bytes.clone(),
            mime: format!("image/{}", picture.format.extension().replace("jpg", "jpeg")),
        }))
    }
}

/// Waits for the first change of `changes`, then takes the queued ones up to `max` (at least one), each one once, every
/// typing change, and of the connection changes only the last.
async fn pull(
    changes: &tokio::sync::Mutex<mpsc::UnboundedReceiver<Change>>,
    max: u32,
) -> Result<Vec<Change>, MobileError> {
    let max = usize::try_from(max).unwrap_or(usize::MAX).max(1);
    let mut changes = changes.lock().await;
    let first = changes.recv().await.ok_or(MobileError::Stopped)?;
    let mut pulled = vec![first];
    while pulled.len() < max {
        let Ok(change) = changes.try_recv() else { break };
        if matches!(change, Change::Connection { .. }) {
            pulled.retain(|pulled| !matches!(pulled, Change::Connection { .. }));
            pulled.push(change);
        } else if matches!(change, Change::Typing { .. }) || !pulled.contains(&change) {
            pulled.push(change);
        }
    }
    Ok(pulled)
}

/// Runs `engine` until `stopped`, or until the engine ends; see the module docs.
async fn pump(
    mut engine: EngineHandle,
    mut signed_out: Option<watch::Receiver<Option<SignedOut>>>,
    queue: mpsc::UnboundedSender<Change>,
    mut stopped: oneshot::Receiver<()>,
    watched: Watched,
) {
    loop {
        tokio::select! {
            biased;
            _ = &mut stopped => break,
            out = signed_out_of(&mut signed_out), if signed_out.is_some() => {
                signed_out = None;
                if out && queue.send(Change::SignedOut).is_err() {
                    break;
                }
            }
            event = engine.next_event() => {
                let Some(event) = event else { break };
                if let Some(change) = change_of(&event) {
                    watched.note(&event, &change);
                    if queue.send(change).is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = tokio::task::spawn_blocking(move || engine.shutdown()).await;
}

/// What the pump keeps up to date besides the queue: the chat list's rows, and whether the teams could not be read.
struct Watched {
    rows: Arc<Rows>,
    teams_failed: Arc<AtomicBool>,
}

impl Watched {
    fn note(&self, event: &Event, change: &Change) {
        self.rows.note(change);
        match event {
            Event::Teams => self.teams_failed.store(false, Ordering::SeqCst),
            Event::Failed { .. } if *change == Change::Teams => self.teams_failed.store(true, Ordering::SeqCst),
            _ => {}
        }
    }
}

/// Whether the session signed out: `false` when its state can no longer change.
async fn signed_out_of(signed_out: &mut Option<watch::Receiver<Option<SignedOut>>>) -> bool {
    match signed_out {
        Some(state) => state.wait_for(Option::is_some).await.is_ok(),
        None => std::future::pending().await,
    }
}

#[cfg(test)]
#[path = "../tests/support/session_mock.rs"]
mod tests;
