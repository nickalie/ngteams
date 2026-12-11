//! One open chat, as the desktop's chat view shows it (`teams_ui::chat_view`), read only: its messages from the
//! store, the newest at the bottom.
//!
//! - **From the store only.** [`ChatView::page`] reads the store's newest page, and later down to the oldest message
//!   that the view holds. The app asks again each time the account says that the chat changed.
//! - **Older history** ([`ChatView::older`]): the store's next page, and when the store has no older one, the
//!   service's next older page, read into the store first. The view is at the chat's beginning only when the store
//!   says that it holds the whole history.
//! - **Rows**: a day separator before a new day; a "New messages" divider before the first message from someone else
//!   after the account's read horizon as it was when the chat opened (or after the chat's unread mark); a sender's
//!   messages within 5 minutes of each other under one name and time. A message shows its sanitized rich text
//!   ([`crate::rich`]), "Edited" once edited, "This message was deleted" once deleted. A meeting's start or end, a
//!   recording's state and a transcript show as a line in Teams' words, and so do a thread's own events (members
//!   added, joined, left or removed, the chat renamed, a meeting chat's chat policy, an app added:
//!   `chat_text::thread_event`). A call's records and the events that Teams hides are not shown; any other type that
//!   this build does not show says so.
//! - **Read receipts** ([`ChatView::read`]): with the "send read receipts" switch on, the app calls it while the chat
//!   shows at its newest message. The account's read horizon moves to the newest message from someone else after it,
//!   one at a time. A chat that was marked unread when it opened loses its mark. Once the store shows the new horizon,
//!   the account tells the chat changed, so the list reads its unread count again.
//! - **Typing** ([`ChatView::typing_line`]): who is typing, by name.
//! - **A team's channel** ([`crate::AccountSession::open_channel`]) shows as the desktop's channel view
//!   (`teams_ui::channel_view`): its posts, each with its own header and its replies summed up under it ([`Replies`]:
//!   how many, who replied, when the last came), the newest at the bottom. A post's "Reply in thread" opens its thread
//!   ([`crate::AccountSession::open_thread`]): the post and its replies, written to the post's reply chain. Which post a message
//!   belongs to is the engine's (`reply_roots`); a message without one recorded is a post. When the channel shows at
//!   its newest message, its read horizon moves there ([`ChatView::read`]), whatever the switch of read receipts says,
//!   as Teams marks a channel read when it is opened; a thread moves no horizon. A channel sends no typing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use teams_app::chat_text::{
    self, Clock, DELETED, GROUP_MS, Naming as EventNaming, Preview, ThreadEvent, event_people, thread_event, unnamed,
};
use teams_core::engine::{Action, EngineRequests};
use teams_core::{ChatListing, NOTES};
use teams_proto::chat::{RichText, is_call_media, parse_html, with_everyone_shown};
use teams_proto::reply_chain_id;
use teams_store::{Message, PageCursor, counts_unread};
use tokio::runtime::Handle;
use tokio::sync::mpsc;

use crate::chats::{ChatKind, Face, Naming, Presence, Rows, name_of, notes_naming};
use crate::compose::{draft_of, rich_text_of};
use crate::error::MobileError;
use crate::reactions::ReactionChip;
use crate::rich::{Block, Mark, Span, blocks};
use crate::session::Change;
use crate::teams::{ChannelInfo, ChannelKind, channel_info};
use crate::writes::SendNote;

/// How many messages one page holds.
pub const PAGE: usize = 50;
/// How many of the newest senders the view watches the presence of.
pub const SENDERS_WATCHED: usize = 8;
/// The most repliers a post's summary shows, as the desktop's (`teams_ui::chat_view::channel::REPLIERS`).
pub const REPLIERS: usize = 3;
/// The prefix of the types of a thread's own events (`ThreadActivity/AddMember`, …).
const THREAD_EVENT: &str = "ThreadActivity/";
/// The title of a post's thread: the desktop's words.
pub const THREAD_TITLE: &str = "Thread";

/// Whether read receipts go now: the switch of the settings, read when one is due.
pub(crate) type Receipts = Arc<dyn Fn() -> bool + Send + Sync>;

/// How long a read receipt waits for the store to show the account's new read horizon.
const HORIZON_WAIT: Duration = Duration::from_secs(10);
/// How often it looks.
const HORIZON_LOOK: Duration = Duration::from_millis(100);

/// What a view needs of its session to read: the switch of read receipts, the queue of the changes, and the runtime
/// of the facade.
pub(crate) struct Teller {
    pub(crate) receipts: Receipts,
    /// Whether typing goes now: the switch of the settings.
    pub(crate) typing: Receipts,
    /// When each chat of the session last sent typing.
    pub(crate) typed: crate::chat_writes::Typed,
    pub(crate) told: mpsc::WeakUnboundedSender<Change>,
    pub(crate) runtime: Handle,
}

/// The clock that the app gives: its time now, its zone, and its hour cycle.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClockRecord {
    pub now_ms: i64,
    /// The IANA id of the zone ("Europe/Berlin"): each time takes its own offset in it.
    pub zone: String,
    /// The zone's offset from UTC now, for every time when this build does not know `zone`.
    pub utc_offset_minutes: i32,
    pub twelve_hour: bool,
}

impl ClockRecord {
    pub(crate) fn clock(&self) -> Clock {
        let cycle = if self.twelve_hour {
            chat_text::HourCycle::Twelve
        } else {
            chat_text::HourCycle::TwentyFour
        };
        Clock::in_zone(self.now_ms, &self.zone, self.utc_offset_minutes, cycle)
    }
}

/// The top of an open chat: its name and faces as its row names it, and a 1:1 chat's other one's presence (the
/// account's own on its notes).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChatHeader {
    pub name: String,
    pub kind: ChatKind,
    pub faces: Vec<Face>,
    pub partner: Option<String>,
    pub presence: Presence,
    /// The account muted it: its bell shows for its face, with no presence badge.
    pub muted: bool,
}

impl ChatHeader {
    /// The header of `conversation`, muted when the listing's muted list has it.
    fn of(naming: Naming, kind: ChatKind, presence: Presence, listing: &ChatListing, conversation: &str) -> Self {
        Self {
            name: naming.name,
            kind,
            faces: naming.faces,
            partner: naming.partner,
            presence,
            muted: listing.muted.iter().any(|id| id == conversation),
        }
    }
}

/// One message of the chat.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a record of the app: each flag is a separate fact it draws"
)]
pub struct MessageRow {
    pub id: String,
    /// The account's own: drawn on the right, with no name or face.
    pub own: bool,
    /// The first of its sender's group: its name, face and time show.
    pub header: bool,
    pub sender: String,
    pub face: Face,
    pub time: String,
    /// "Edited" shows by its time; a deleted message is not edited.
    pub edited: bool,
    /// What it shows: its text, or that it was deleted.
    pub blocks: Vec<Block>,
    /// Its reactions, in the order they were first set.
    pub reactions: Vec<ReactionChip>,
    /// What the account can do with it: each is offered only when it applies.
    pub actions: MessageActions,
    /// The state of the account's write on it while it goes out (its post, an edit, a delete, a reaction).
    pub note: Option<SendNote>,
    /// A post of the account that is not in the store yet: its id names its outbox row.
    pub pending: bool,
    /// A channel's post: its replies summed up under it; none without any, and none outside a channel's posts.
    pub replies: Option<Replies>,
}

/// A channel post's replies, summed up under it, in the desktop's words.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Replies {
    pub count: u32,
    /// "1 reply", "3 replies".
    pub label: String,
    /// "Last reply 10:42".
    pub last: String,
    /// The faces of the newest repliers, at most [`REPLIERS`], the newest first.
    pub faces: Vec<Face>,
}

/// Where a view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ViewPlace {
    Chat,
    /// A team's channel: its posts.
    Channel,
    /// A post's thread in a channel: the post and its replies.
    Thread,
}

/// The top of a channel's view, or of a post's thread.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChannelHeader {
    /// The channel's id.
    pub channel: String,
    /// The channel's name: what the box says it writes in.
    pub name: String,
    pub team: String,
    pub team_name: String,
    /// The team's face until its picture is read.
    pub team_initials: String,
    pub team_colour: u32,
    pub kind: ChannelKind,
    /// A thread's post.
    pub post: Option<String>,
}

/// What the account can do with a message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Record)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a record of the app: each action is offered on its own"
)]
pub struct MessageActions {
    pub reply: bool,
    pub react: bool,
    /// Its text can be loaded into the box: the account's own, not deleted, with only what the box holds.
    pub edit: bool,
    pub delete: bool,
}

/// One item of the chat's list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
#[expect(clippy::large_enum_variant, reason = "a UniFFI enum's variant cannot hold a Box")]
pub enum ChatItem {
    /// A day separator.
    Day {
        label: String,
    },
    /// The divider before the first unread message.
    NewMessages {
        label: String,
    },
    Message {
        message: MessageRow,
    },
    /// A system message in Teams' words, with its time.
    Event {
        id: String,
        text: String,
        time: String,
    },
}

impl ChatItem {
    /// The id of a message's or an event's row; `None` for a divider.
    fn id(&self) -> Option<String> {
        match self {
            ChatItem::Message { message } => Some(message.id.clone()),
            ChatItem::Event { id, .. } => Some(id.clone()),
            ChatItem::Day { .. } | ChatItem::NewMessages { .. } => None,
        }
    }
}

/// The chat as the view holds it now.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChatPage {
    pub header: ChatHeader,
    pub place: ViewPlace,
    /// A channel's or a thread's top: `None` in a chat, and while the stored teams do not name the channel.
    pub channel: Option<ChannelHeader>,
    /// Oldest first.
    pub items: Vec<ChatItem>,
    /// The view holds the chat's first message: nothing is older.
    pub beginning: bool,
    /// The id of the newest row in `items`: when it changes, a new row shows.
    pub newest: Option<String>,
    /// The id of the newest message, shown or not, that a read receipt can go for: when it changes, one can be due.
    pub newest_readable: Option<String>,
}

/// What [`ChatView::older`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Older {
    /// Older messages are held now.
    Loaded,
    /// Nothing older came this time: a later ask can bring some.
    Nothing,
    /// The view holds the chat's first message.
    Beginning,
}

/// What the view keeps between its reads.
#[derive(Default)]
struct Held {
    /// The oldest message held (arrival, id); `None`: the newest page.
    oldest: Option<(i64, String)>,
    /// Where the store's next older page starts; `None` when the window reaches the oldest stored message.
    next: Option<PageCursor>,
    /// The read horizon and the unread mark when the chat opened; `None` until the first read.
    marked: Option<(Option<i64>, Option<i64>)>,
    /// The arrival of the newest message that a receipt went for.
    read_upto: Option<i64>,
    /// The mark still to end, once the chat shows.
    mark_to_end: bool,
    beginning: bool,
    /// The newest messages of the window, newest first.
    window: Vec<Message>,
}

/// What one read writes, claimed in [`Held`] while its writes go.
#[derive(Clone)]
struct Due {
    end_mark: bool,
    /// The newest message from someone else (id, arrival) that a receipt goes for.
    receipt: Option<(String, i64)>,
    /// What `read_upto` was before the receipt was claimed.
    before: Option<i64>,
}

/// The write of a read that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failed {
    /// The end of the unread mark: the receipt did not go either.
    Mark,
    Receipt,
}

/// A read receipt can go for `message`: a counted, live message from someone else that the service can name.
fn readable(message: &Message, me: &str, conversation: &str) -> bool {
    message.sender.as_deref().is_some_and(|sender| sender != me)
        && counts_unread(conversation, &message.message_type)
        && message.delete_time.is_none()
        && message.client_message_id.is_some()
}

impl Held {
    /// Claims what a read writes now: the end of the mark when it is still to end, and a receipt (when `receipts` go)
    /// for the newest message from someone else after `read_upto`. `None` when nothing is due.
    fn claim(&mut self, me: &str, conversation: &str, receipts: bool) -> Option<Due> {
        let receipt = self
            .window
            .iter()
            .find(|message| readable(message, me, conversation))
            .filter(|newest| receipts && self.read_upto.is_none_or(|upto| newest.arrival_time > upto))
            .map(|newest| (newest.id.clone(), newest.arrival_time));
        if !self.mark_to_end && receipt.is_none() {
            return None;
        }
        let before = self.read_upto;
        if let Some((_, arrival)) = &receipt {
            self.read_upto = Some(*arrival);
        }
        Some(Due {
            end_mark: std::mem::take(&mut self.mark_to_end),
            receipt,
            before,
        })
    }

    /// Gives back what `failed` of `due` did not write, so the next read writes it again; a later receipt that went
    /// meanwhile stays.
    fn settle(&mut self, due: &Due, failed: Option<Failed>) {
        let Some(failed) = failed else { return };
        if failed == Failed::Mark && due.end_mark {
            self.mark_to_end = true;
        }
        if let Some((_, arrival)) = &due.receipt
            && self.read_upto == Some(*arrival)
        {
            self.read_upto = due.before;
        }
    }
}

/// One open chat (see the module docs).
#[derive(uniffi::Object)]
pub struct ChatView {
    pub(crate) requests: EngineRequests,
    pub(crate) conversation: String,
    pub(crate) teller: Teller,
    pub(crate) place: Place,
    /// A channel's team and name, once the stored teams named them.
    found: Mutex<Option<ChannelInfo>>,
    /// A standard channel's team roster, once a read gave one.
    pub(crate) roster: Arc<tokio::sync::OnceCell<Vec<crate::chat_writes::Offered>>>,
    held: Arc<Mutex<Held>>,
}

/// Where a view is (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Chat,
    Channel,
    Thread { post: String },
}

impl ChatView {
    pub(crate) fn open(requests: EngineRequests, conversation: String, teller: Teller, rows: &Rows) -> Self {
        rows.opened(&conversation);
        Self::open_in(requests, conversation, Place::Chat, teller)
    }

    /// The view of `conversation` in `place`: a chat, a team's channel, or a post's thread in one.
    pub(crate) fn open_in(requests: EngineRequests, conversation: String, place: Place, teller: Teller) -> Self {
        Self {
            requests,
            conversation,
            teller,
            place,
            found: Mutex::new(None),
            roster: Arc::default(),
            held: Arc::default(),
        }
    }

    /// Where its box writes: a thread's post's reply chain, else the conversation.
    pub(crate) fn writes_to(&self) -> String {
        match &self.place {
            Place::Thread { post } => {
                reply_chain_id(&self.conversation, post).unwrap_or_else(|| self.conversation.clone())
            }
            Place::Chat | Place::Channel => self.conversation.clone(),
        }
    }

    /// The channel's team and name, when the view is in a channel and the stored teams name it.
    pub(crate) async fn channel(&self) -> Result<Option<ChannelInfo>, MobileError> {
        if self.place == Place::Chat {
            return Ok(None);
        }
        if let Some(found) = self.found.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return Ok(Some(found));
        }
        let found = channel_info(&self.requests, &self.conversation).await?;
        found.clone_into(&mut self.found.lock().unwrap_or_else(PoisonError::into_inner));
        Ok(found)
    }

    /// The post each stored message of the channel belongs to, by message; empty in a chat.
    async fn roots(&self) -> Result<HashMap<String, String>, MobileError> {
        if self.place == Place::Chat {
            return Ok(HashMap::new());
        }
        Ok(self
            .requests
            .reply_roots(self.conversation.clone())
            .await?
            .into_iter()
            .collect())
    }

    /// The oldest message a thread's window reads back to: its post, when the store has it and it is older than
    /// `oldest`. Any other view's is `oldest`.
    async fn thread_oldest(&self, oldest: Option<(i64, String)>) -> Result<Option<(i64, String)>, MobileError> {
        let Place::Thread { post } = &self.place else {
            return Ok(oldest);
        };
        let Some(post) = self.requests.message(self.conversation.clone(), post.clone()).await? else {
            return Ok(oldest);
        };
        let at = (post.arrival_time, post.id);
        Ok(Some(oldest.map_or(at.clone(), |held| held.min(at))))
    }

    /// Whether the view holds its beginning, now that it read `messages`: a thread once it holds its post, any view
    /// once nothing older is stored and the store holds the whole history (`complete`).
    fn at_beginning(&self, messages: &[Message], complete: bool) -> bool {
        let mut held = self.held();
        let post_held = match &self.place {
            Place::Thread { post } => messages.iter().any(|message| message.id == *post),
            Place::Chat | Place::Channel => false,
        };
        held.beginning |= post_held || (held.next.is_none() && complete);
        held.beginning
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        lock(&self.held)
    }

    /// The store's messages from the newest down to `oldest` (one page when `None`), the newest first, and the cursor
    /// of the next older page.
    async fn read_window(
        &self,
        oldest: Option<&(i64, String)>,
    ) -> Result<(Vec<Message>, Option<PageCursor>), MobileError> {
        let mut read = Vec::new();
        let mut before = None;
        loop {
            let page = self.requests.messages(self.conversation.clone(), before, PAGE).await?;
            let reached = match (oldest, page.messages.last()) {
                (Some((at, id)), Some(last)) => (last.arrival_time, last.id.as_str()) <= (*at, id.as_str()),
                _ => true,
            };
            read.extend(page.messages);
            before = page.next;
            if reached || before.is_none() {
                return Ok((read, before));
            }
        }
    }

    /// The horizon and the mark as the chat opened, read once.
    async fn marked(&self) -> Result<(Option<i64>, Option<i64>), MobileError> {
        if let Some(marked) = self.held().marked {
            return Ok(marked);
        }
        let horizon = self
            .requests
            .read_horizon(self.conversation.clone())
            .await?
            .map(|horizon| horizon.last_read_arrival);
        let mark = self.requests.unread_mark(self.conversation.clone()).await?;
        let mut held = self.held();
        let marked = *held.marked.get_or_insert((horizon, mark));
        if held.read_upto.is_none() {
            held.read_upto = marked.0;
            held.mark_to_end = marked.1.is_some();
        }
        Ok(marked)
    }

    async fn header(&self) -> Result<ChatHeader, MobileError> {
        let (naming, kind) = self.naming().await?;
        let presence = match &naming.partner {
            Some(mri) => Presence::of(&self.requests.presence(mri.clone()).await?),
            None => Presence::Unknown,
        };
        // without the folders (a read that failed), the chat shows as not muted
        let listing = self.requests.chat_listing().await.unwrap_or_default();
        Ok(ChatHeader::of(naming, kind, presence, &listing, &self.conversation))
    }

    /// What the chat is called and its kind, as its row in the list names it.
    async fn naming(&self) -> Result<(Naming, ChatKind), MobileError> {
        if self.conversation == NOTES {
            return Ok((notes_naming(&self.requests).await, ChatKind::Notes));
        }
        let Some(conversation) = self.requests.conversation(self.conversation.clone()).await? else {
            let naming = Naming {
                name: "Chat".to_owned(),
                faces: vec![Face::named(None, "Chat")],
                partner: None,
                people: Vec::new(),
                nameless: Vec::new(),
            };
            return Ok((naming, ChatKind::Other));
        };
        let members = self
            .requests
            .members(self.conversation.clone())
            .await
            .unwrap_or_default();
        let window = self.held().window.clone();
        let naming = name_of(&self.requests, &conversation, &members, &window).await;
        Ok((naming, ChatKind::of_kind(&conversation.kind)))
    }

    /// The names of the senders of `messages` and of the people that their thread events name, each asked one time:
    /// the profile's, else the name a message of theirs gave; someone with neither is left out. The senders come
    /// first, so that the name a sender's message gave is not lost when an event names that sender too.
    async fn names(&self, messages: impl Iterator<Item = &Message> + Clone) -> HashMap<String, String> {
        let senders = messages.clone().filter_map(|message| {
            let carried = message.sender_name.clone().filter(|name| !name.trim().is_empty());
            message.sender.clone().map(|sender| (sender, carried))
        });
        let in_events = messages
            .flat_map(|message| event_people(&message.message_type, &message.content))
            .map(|mri| (mri, None));
        let mut names = HashMap::new();
        let mut asked = std::collections::HashSet::new();
        for (mri, carried) in senders.chain(in_events) {
            if !asked.insert(mri.clone()) {
                continue;
            }
            let name = self
                .requests
                .person(mri.clone())
                .await
                .ok()
                .and_then(|person| person.name)
                .or(carried);
            names.extend(name.map(|name| (mri, name)));
        }
        names
    }

    /// Asks the engine about the newest senders, so their presence is watched.
    async fn watch_senders(&self, messages: &[Message]) {
        let me = self.requests.me();
        let mut asked: Vec<&str> = Vec::new();
        for sender in messages.iter().filter_map(|message| message.sender.as_deref()) {
            if asked.len() == SENDERS_WATCHED {
                break;
            }
            if sender != me && teams_core::has_presence(sender) && !asked.contains(&sender) {
                asked.push(sender);
            }
        }
        for sender in asked {
            let _ = self.requests.presence(sender.to_owned()).await;
        }
    }
}

#[uniffi::export]
impl ChatView {
    /// The chat's id.
    #[must_use]
    pub fn id(&self) -> String {
        self.conversation.clone()
    }

    /// Asks the engine to read the chat's newest messages from the service now, before the background catch-up.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] with the sync's kind.
    pub async fn sync(&self) -> Result<(), MobileError> {
        self.requests.sync_conversation(self.conversation.clone()).await?;
        Ok(())
    }

    /// The chat as the view holds it now, its times on `clock` (see the module docs).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn page(&self, clock: ClockRecord) -> Result<ChatPage, MobileError> {
        let now_ms = clock.now_ms;
        let clock = clock.clock();
        let (horizon, mark) = self.marked().await?;
        let held_oldest = self.held().oldest.clone();
        let oldest = self.thread_oldest(held_oldest).await?;
        let (messages, next) = self.read_window(oldest.as_ref()).await?;
        let roots = self.roots().await?;
        {
            let mut held = self.held();
            held.next = next;
            held.window.clone_from(&messages);
            if held.oldest.is_none() {
                held.oldest = messages.last().map(|last| (last.arrival_time, last.id.clone()));
            }
        }
        let history_complete = self.requests.history_complete(self.conversation.clone()).await?;
        let beginning = self.at_beginning(&messages, history_complete == Some(true));
        let channel = self.channel().await?;
        let header = match &channel {
            Some(channel) => self.channel_header(channel),
            None => self.header().await?,
        };
        let me = self.requests.me().to_owned();
        let newest_readable = messages
            .iter()
            .find(|message| readable(message, &me, &self.conversation))
            .map(|message| message.id.clone());
        let (mut shown, mut others) = self.place.split(messages, &roots);
        // a channel's replies are not shown, but their senders name the summaries under the posts
        let names = self.names(shown.iter().chain(&others)).await;
        self.watch_senders(&shown).await;
        let extras = self.extras(&shown, now_ms).await?;
        shown.reverse();
        others.reverse();
        let replies = self.place.replies(&others, &roots, &names, &clock);
        let items = arrange(
            &Context {
                conversation: &self.conversation,
                me: &me,
                names: &names,
                clock: &clock,
                extras: &extras,
                place: &self.place,
                replies: &replies,
            },
            &shown,
            (horizon, mark),
        );
        let newest = items.iter().rev().find_map(ChatItem::id);
        Ok(ChatPage {
            header,
            place: match self.place {
                Place::Chat => ViewPlace::Chat,
                Place::Channel => ViewPlace::Channel,
                Place::Thread { .. } => ViewPlace::Thread,
            },
            channel: channel.map(|channel| self.channel_record(channel)),
            items,
            beginning,
            newest,
            newest_readable,
        })
    }

    /// Holds older messages: the store's next page, else the service's next older page (see the module docs).
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`].
    pub async fn older(&self) -> Result<Older, MobileError> {
        let (next, oldest) = {
            let held = self.held();
            if held.beginning {
                return Ok(Older::Beginning);
            }
            (held.next.clone(), held.oldest.clone())
        };
        let before = if let Some(next) = next {
            Some(next)
        } else {
            self.requests.load_older(self.conversation.clone()).await?;
            oldest.map(|(arrival_time, id)| PageCursor { arrival_time, id })
        };
        let page = self.requests.messages(self.conversation.clone(), before, PAGE).await?;
        if let Some(last) = page.messages.last() {
            let mut held = self.held();
            held.oldest = Some((last.arrival_time, last.id.clone()));
            held.next = page.next;
            return Ok(Older::Loaded);
        }
        let complete = self.requests.history_complete(self.conversation.clone()).await?;
        let mut held = self.held();
        if complete == Some(true) {
            held.beginning = true;
            return Ok(Older::Beginning);
        }
        Ok(Older::Nothing)
    }

    /// Moves the account's read horizon to the newest message from someone else, when one is due and read receipts
    /// go (in a channel, whatever the switch says; never in a thread); ends the chat's unread mark when it had one as
    /// it opened. Whether a write went.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the engine stopped, else [`MobileError::Failed`] with the write's kind.
    pub async fn read(&self) -> Result<bool, MobileError> {
        if self.requests.read_only() || matches!(self.place, Place::Thread { .. }) {
            return Ok(false);
        }
        let receipts = self.place == Place::Channel || (self.teller.receipts)();
        let Some(due) = self.held().claim(self.requests.me(), &self.conversation, receipts) else {
            return Ok(false);
        };
        let writes = settle_on(
            &self.teller.runtime,
            read_writes(
                self.requests.clone(),
                self.conversation.clone(),
                due.end_mark,
                due.receipt.clone(),
                self.teller.told.clone(),
            ),
            due.clone(),
            Arc::clone(&self.held),
        );
        let Ok(written) = writes.await else {
            self.held().settle(&due, Some(Failed::Mark));
            return Err(MobileError::Stopped);
        };
        written?;
        Ok(true)
    }

    /// The typing line for the people `who` (MRIs) who type now; the account itself left out. `None` when nobody
    /// else types.
    pub async fn typing_line(&self, who: Vec<String>) -> Option<String> {
        let me = self.requests.me().to_owned();
        let mut names = Vec::new();
        for mri in who.into_iter().filter(|mri| *mri != me) {
            let person = self
                .requests
                .person(mri.clone())
                .await
                .ok()
                .and_then(|person| person.name);
            names.push(person.unwrap_or_else(|| unnamed(&mri).to_owned()));
        }
        chat_text::typing_line(&names)
    }
}

impl Place {
    /// The read `messages` as the view takes them: the rows it shows, and in a channel the replies of its posts (else
    /// none). A channel and its threads take none of the channel's own events, because the web client reads a channel
    /// with `filterSystemMessage=true`.
    fn split(&self, messages: Vec<Message>, roots: &HashMap<String, String>) -> (Vec<Message>, Vec<Message>) {
        let (shown, mut others): (Vec<Message>, Vec<Message>) = messages
            .into_iter()
            .filter(|message| *self == Place::Chat || !message.message_type.starts_with(THREAD_EVENT))
            .partition(|message| self.shows(message, roots));
        if *self != Place::Channel {
            others.clear();
        }
        (shown, others)
    }

    /// Whether the view shows `message` that it takes: a chat every one; a channel its posts; a thread its post and
    /// its replies.
    fn shows(&self, message: &Message, roots: &HashMap<String, String>) -> bool {
        let root = roots.get(&message.id).map_or(message.id.as_str(), String::as_str);
        match self {
            Place::Chat => true,
            Place::Channel => root == message.id,
            Place::Thread { post } => root == post,
        }
    }

    /// The replies of the channel's posts among the held `messages` (the oldest first), by post: how many (not deleted
    /// and no control message), who replied, the newest first, and when the last came. None outside a channel's posts.
    fn replies(
        &self,
        messages: &[Message],
        roots: &HashMap<String, String>,
        names: &HashMap<String, String>,
        clock: &Clock,
    ) -> HashMap<String, Replies> {
        let mut replies: HashMap<String, (u32, Vec<Face>, i64)> = HashMap::new();
        if *self != Place::Channel {
            return HashMap::new();
        }
        let mut seen: HashSet<(&str, &str)> = HashSet::new();
        for message in messages.iter().rev() {
            let Some(post) = roots.get(&message.id).filter(|post| **post != message.id) else {
                continue;
            };
            if message.delete_time.is_some() || message.message_type.starts_with("Control/") {
                continue;
            }
            let summary = replies
                .entry(post.clone())
                .or_insert_with(|| (0, Vec::new(), message.arrival_time));
            summary.0 += 1;
            let sender = message.sender.as_deref().unwrap_or_default();
            if summary.1.len() < REPLIERS && seen.insert((post.as_str(), sender)) {
                let name = names.get(sender).map(String::as_str);
                summary.1.push(Face::named(name, unnamed(sender)));
            }
        }
        replies
            .into_iter()
            .map(|(post, (count, faces, last))| {
                let label = if count == 1 {
                    "1 reply".to_owned()
                } else {
                    format!("{count} replies")
                };
                let last = format!("Last reply {}", chat_text::message_time(last, clock));
                (
                    post,
                    Replies {
                        count,
                        label,
                        last,
                        faces,
                    },
                )
            })
            .collect()
    }
}

impl ChatView {
    /// The header of a channel's view, or of a post's thread in it.
    fn channel_header(&self, channel: &ChannelInfo) -> ChatHeader {
        let name = match &self.place {
            Place::Thread { .. } => THREAD_TITLE.to_owned(),
            Place::Chat | Place::Channel => channel.name.clone(),
        };
        ChatHeader {
            name,
            kind: ChatKind::Other,
            faces: Vec::new(),
            partner: None,
            presence: Presence::Unknown,
            muted: false,
        }
    }

    fn channel_record(&self, channel: ChannelInfo) -> ChannelHeader {
        ChannelHeader {
            team_initials: teams_app::chat_text::team_initials(&channel.team_name),
            team_colour: teams_app::chat_text::team_colour(&channel.team_name),
            channel: channel.channel,
            name: channel.name,
            team: channel.team,
            team_name: channel.team_name,
            kind: channel.kind,
            post: match &self.place {
                Place::Thread { post } => Some(post.clone()),
                Place::Chat | Place::Channel => None,
            },
        }
    }
}

fn lock(held: &Mutex<Held>) -> std::sync::MutexGuard<'_, Held> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Spawns [`settle_after`] on the facade's `runtime`: the writes, their settle and the change after them go also when
/// the app stops waiting (it leaves the chat) and drops the handle.
fn settle_on(
    runtime: &Handle,
    writes: impl Future<Output = Result<(), (Failed, MobileError)>> + Send + 'static,
    due: Due,
    held: Arc<Mutex<Held>>,
) -> tokio::task::JoinHandle<Result<(), MobileError>> {
    runtime.spawn(settle_after(writes, due, held))
}

/// Waits for the `writes` of what `due` claimed in `held` ([`read_writes`]), then gives back to `held` what did not go.
async fn settle_after(
    writes: impl Future<Output = Result<(), (Failed, MobileError)>>,
    due: Due,
    held: Arc<Mutex<Held>>,
) -> Result<(), MobileError> {
    let written = writes.await;
    lock(&held).settle(&due, written.as_ref().err().map(|(failed, _)| *failed));
    written.map_err(|(_, error)| error)
}

/// The writes of one read in `conversation`: the end of its unread mark when `end_mark`, then the `receipt` (a message's
/// id and arrival). The receipt does not go when the end of the mark failed.
async fn read_writes(
    requests: EngineRequests,
    conversation: String,
    end_mark: bool,
    receipt: Option<(String, i64)>,
    told: mpsc::WeakUnboundedSender<Change>,
) -> Result<(), (Failed, MobileError)> {
    if end_mark {
        requests
            .write(Action::EndUnreadMark {
                conversation: conversation.clone(),
            })
            .await
            .map_err(|error| (Failed::Mark, error.into()))?;
    }
    if let Some((message_id, arrival)) = receipt {
        read_and_tell(requests, conversation, message_id, arrival, told)
            .await
            .map_err(|error| (Failed::Receipt, error))?;
    }
    Ok(())
}

/// Moves the account's read horizon in `conversation` to `message_id` (which arrived at `arrival`), then tells the chat
/// changed once the store shows it ([`tell_when_read`]).
async fn read_and_tell(
    requests: EngineRequests,
    conversation: String,
    message_id: String,
    arrival: i64,
    told: mpsc::WeakUnboundedSender<Change>,
) -> Result<(), MobileError> {
    requests
        .write(Action::Read {
            conversation: conversation.clone(),
            message_id,
        })
        .await?;
    let look = || {
        let (requests, conversation) = (requests.clone(), conversation.clone());
        async move {
            requests
                .read_horizon(conversation)
                .await
                .map(|horizon| horizon.map(|horizon| horizon.last_read_arrival))
                .map_err(drop)
        }
    };
    tell_when_read(look, HORIZON_WAIT, conversation.clone(), arrival, told).await;
    Ok(())
}

/// Tells the chat changed once `look` shows the account's read horizon at `arrival` or later, or after `wait`: the
/// engine's own change of a horizon can come before the store shows it, and the list reads the chat's unread count
/// again then.
async fn tell_when_read<Look, Read>(
    mut look: Look,
    wait: Duration,
    conversation: String,
    arrival: i64,
    told: mpsc::WeakUnboundedSender<Change>,
) where
    Look: FnMut() -> Read,
    Read: Future<Output = Result<Option<i64>, ()>>,
{
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let horizon = look().await;
        let read = matches!(horizon, Ok(Some(at)) if at >= arrival);
        if read || horizon.is_err() || tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(HORIZON_LOOK).await;
    }
    if let Some(queue) = told.upgrade() {
        let _ = queue.send(Change::Conversation { id: conversation });
    }
}

/// What the rows need besides the messages.
struct Context<'a> {
    conversation: &'a str,
    me: &'a str,
    names: &'a HashMap<String, String>,
    clock: &'a Clock,
    extras: &'a Extras,
    place: &'a Place,
    /// A channel's posts' replies, by post.
    replies: &'a HashMap<String, Replies>,
}

/// What the page shows besides the stored messages: their reactions, the account's writes on them, and its posts that
/// are not in the store yet.
#[derive(Default)]
pub(crate) struct Extras {
    /// By message.
    pub(crate) reactions: HashMap<String, Vec<ReactionChip>>,
    /// By message: the state of the newest write on it that is not out of date.
    pub(crate) notes: HashMap<String, SendNote>,
    /// The account's posts that are not in the store yet, oldest first: the row's id, its text and its state.
    pub(crate) pending: Vec<(i64, i64, RichText, SendNote)>,
    /// The app writes nothing: no action is offered.
    pub(crate) read_only: bool,
}

impl Context<'_> {
    /// What the account can do with `message`, which shows its text.
    fn actions(&self, message: &Message) -> MessageActions {
        let live = !self.extras.read_only && message.delete_time.is_none();
        let own = message.sender.as_deref() == Some(self.me);
        // in a thread, what is written is a reply already
        let thread = matches!(self.place, Place::Thread { .. });
        MessageActions {
            reply: live && message.sender.is_some() && !thread,
            react: live,
            edit: live && own && editable(message),
            delete: live && own,
        }
    }

    /// The account's posts that are not in the store yet, as messages.
    fn pending(&self) -> impl Iterator<Item = ChatItem> + '_ {
        self.extras
            .pending
            .iter()
            .map(|(row, created, text, note)| ChatItem::Message {
                message: MessageRow {
                    id: format!("pending-{row}"),
                    own: true,
                    header: true,
                    sender: String::new(),
                    face: Face::named(None, self.me),
                    time: chat_text::message_time(*created, self.clock),
                    edited: false,
                    blocks: blocks(text, self.clock),
                    reactions: Vec::new(),
                    actions: MessageActions::default(),
                    note: Some(note.clone()),
                    pending: true,
                    replies: None,
                },
            })
    }
}

/// Whether the box can load `message`'s text for an edit: a text or rich text message, not a forward, with only what
/// a draft holds.
fn editable(message: &Message) -> bool {
    if message.message_type != "Text" && message.message_type != "RichText/Html" {
        return false;
    }
    let text = rich_text_of(message);
    let forward = text
        .nodes
        .iter()
        .any(|node| matches!(node, teams_proto::chat::Node::Quote(quote) if quote.forward));
    !forward && draft_of(&text, &crate::compose::mentioned(message.properties.as_deref())).is_some()
}

impl EventNaming for Context<'_> {
    fn is_me(&self, mri: &str) -> bool {
        mri == self.me
    }

    fn name(&self, mri: &str, carried: Option<&str>) -> String {
        self.names
            .get(mri)
            .map(String::as_str)
            .or(carried)
            .unwrap_or_else(|| unnamed(mri))
            .to_owned()
    }
}

/// The items of `messages` (oldest first): day separators, the "New messages" divider and the messages, each grouped
/// with the one before when it continues it (see the module docs).
fn arrange(context: &Context<'_>, messages: &[Message], (horizon, mark): (Option<i64>, Option<i64>)) -> Vec<ChatItem> {
    let mut items = Vec::new();
    let mut day = None;
    let mut placed = horizon.is_none() && mark.is_none();
    let mut before: Option<&Message> = None;
    for message in messages {
        let Some(body) = body(context, message) else { continue };
        let today = context.clock.day(message.arrival_time);
        let new_day = today.is_some() && today != day;
        if new_day {
            day = today;
            items.extend(today.map(|today| ChatItem::Day {
                label: chat_text::day_label(today, context.clock),
            }));
        }
        let own = message.sender.as_deref() == Some(context.me);
        let counts = counts_unread(context.conversation, &message.message_type) && message.delete_time.is_none();
        let unread = match mark {
            Some(at) => counts && message.arrival_time > at,
            None => !own && counts && horizon.is_some_and(|at| message.arrival_time > at),
        };
        let divider = !placed && unread;
        if divider {
            placed = true;
            items.push(ChatItem::NewMessages {
                label: chat_text::NEW_MESSAGES.to_owned(),
            });
        }
        let time = chat_text::message_time(message.arrival_time, context.clock);
        match body {
            Body::Event(text) => {
                before = None;
                items.push(ChatItem::Event {
                    id: message.id.clone(),
                    text,
                    time,
                });
            }
            Body::Blocks(blocks) => {
                let header = new_day
                    || divider
                    || *context.place == Place::Channel
                    || !before.is_some_and(|before| continues(before, message));
                before = Some(message);
                let name = message.sender.as_ref().and_then(|sender| context.names.get(sender));
                let sender = name
                    .cloned()
                    .unwrap_or_else(|| unnamed(message.sender.as_deref().unwrap_or_default()).to_owned());
                items.push(ChatItem::Message {
                    message: MessageRow {
                        id: message.id.clone(),
                        own,
                        header,
                        face: Face::named(name.map(String::as_str), &sender),
                        sender,
                        time,
                        edited: message.edit_time.is_some() && message.delete_time.is_none(),
                        blocks,
                        reactions: context.extras.reactions.get(&message.id).cloned().unwrap_or_default(),
                        actions: context.actions(message),
                        note: context.extras.notes.get(&message.id).cloned(),
                        pending: false,
                        replies: context.replies.get(&message.id).cloned(),
                    },
                });
            }
        }
    }
    items.extend(context.pending());
    items
}

/// Whether `message` continues `before`: the same sender, within [`GROUP_MS`].
fn continues(before: &Message, message: &Message) -> bool {
    before.sender.is_some()
        && before.sender == message.sender
        && (0..=GROUP_MS).contains(&(message.arrival_time - before.arrival_time))
}

/// What a message shows.
enum Body {
    Blocks(Vec<Block>),
    Event(String),
}

/// What `message` shows; `None` for one that this build does not show.
fn body(context: &Context<'_>, message: &Message) -> Option<Body> {
    if message.delete_time.is_some() {
        return Some(Body::Blocks(vec![line(Span {
            text: DELETED.to_owned(),
            marks: vec![Mark::Italic],
            ..Span::default()
        })]));
    }
    if message.message_type.starts_with("Control/") {
        return None;
    }
    if message.message_type == "Text" {
        return Some(Body::Blocks(blocks(&RichText::plain(&message.content), context.clock)));
    }
    if message.message_type == "RichText/Media_Card" {
        return Some(Body::Blocks(vec![line(Span {
            text: chat_text::SENT_A_CARD.to_owned(),
            marks: vec![Mark::Italic],
            ..Span::default()
        })]));
    }
    if message.message_type.starts_with(THREAD_EVENT) {
        return match thread_event(&message.message_type, &message.content, context.conversation, context) {
            Some(ThreadEvent::Line(text)) => Some(Body::Event(text)),
            Some(ThreadEvent::Hidden) => None,
            // the thread's own: a line, never a message from a sender
            None => Some(Body::Event(chat_text::UNSUPPORTED.to_owned())),
        };
    }
    match chat_text::system_preview(&message.message_type, &message.content, context.conversation) {
        Preview::Said(text) => Some(Body::Event(text)),
        // a call's record: the desktop draws it as a line of its own (a later part here)
        Preview::Skipped if message.message_type.starts_with("Event/") || is_call_media(&message.message_type) => None,
        Preview::Skipped => Some(unsupported()),
        Preview::Text => {
            let text = with_everyone_shown(parse_html(&message.content), message.properties.as_deref());
            let shown = blocks(&text, context.clock);
            if !shown.is_empty() {
                return Some(Body::Blocks(shown));
            }
            let own = message.sender.as_deref() == Some(context.me);
            let notice = chat_text::withheld(message.properties.as_deref())?;
            Some(Body::Blocks(vec![line(Span {
                text: chat_text::policy_words(notice, own).to_owned(),
                marks: vec![Mark::Italic],
                ..Span::default()
            })]))
        }
    }
}

/// The italic line of a message that this build does not show.
fn unsupported() -> Body {
    Body::Blocks(vec![line(Span {
        text: chat_text::UNSUPPORTED.to_owned(),
        marks: vec![Mark::Italic],
        ..Span::default()
    })])
}

/// One line of one span.
fn line(span: Span) -> Block {
    Block::Text {
        spans: vec![span],
        heading: 0,
        indent: 0,
        list: 0,
        mark: None,
        quote: 0,
    }
}

#[cfg(test)]
#[path = "../tests/support/chat_rows.rs"]
mod tests;
