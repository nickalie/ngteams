//! The read commands, each through the addressed account's [`Core`] as the views read, mapped to the wire's rows.
//!
//! - `chats`: the chats the chat list lists, the latest activity first, each named, previewed and counted as its row
//!   is ([`chat_list::build_row`]); `unread_only` keeps those with anything unread.
//! - `messages`: a chat's or a channel's messages, the newest first, as plain text: the text messages, and the lines
//!   Teams says in a chat (a call's start and end, a missed call, people added, left or removed, a new chat name, …)
//!   as the chat view draws them ([`system_message::shown`]), each marked `system`; a card's text is the text on it,
//!   one line for each text, fact or button (`teams_proto::chat::card::card_message_text`); the rest (what the view
//!   draws nothing for, a channel's own events) left out. `before` pages back from a message; `since` and `until`
//!   keep a time window. When the store holds too few, the older pages come from the service
//!   ([`Core::load_older`]), as the chat view loads them on a scroll back, within [`HISTORY_LOAD`] and
//!   [`OLDER_PAGES`]; a read starts no sync of a chat never synced. The answer stops before a message that would take
//!   its line over the wire's cap ([`MAX_LINE`]): fewer than asked, the client pages on from the last one. The answer
//!   says why it stopped: `cut` at the limit or the cap, else `end`: the beginning only once the service said nothing
//!   is older, `since` at the window's start, else `store`. Each row lists the message's attachments as `download`
//!   names them ([`super::download`]), its reactions ([`chat_view::count_reactions`]), the notice of a tenant's policy
//!   ([`policy_notice`]) and its links' previews ([`link_preview::previews_of`]), as the chat view shows them.
//! - **A channel** ([`address::conversation`]): synced first, as the channel view syncs it when it opens
//!   ([`Core::sync_conversation`]; a channel other than a team's general one is in no conversation list, so no
//!   catch-up reads it), within [`CHANNEL_SYNC`]; a sync that fails or takes longer leaves the store's rows, with
//!   `synced` false. Its rows name a reply's post, and count a post's stored replies ([`Core::reply_roots`]), and carry
//!   a post's subject and email as the chat view draws them. `thread` reads one post's thread from the store, the post
//!   last; `before` pages back in it, without a sync.
//! - `teams`: the account's teams and their channels, as the Teams list shows them ([`Core::teams`]). Before their
//!   first read the answer waits for it, up to [`TEAMS_ANSWER`]; after a failed read it says so at once, as the Teams
//!   list does.
//! - `search` is [`super::search`]'s, which takes this module's rows.
//! - `members`: a chat's stored members with their names.
//! - `activity`: the account's activity feed as the Activity pane lists it (the newest first, reactions to one message
//!   folded), each item with its kind, title, preview, place and read state; `filter` keeps what one of the pane's
//!   chips keeps, `search` what its search box finds, `since` and `until` a time window.
//! - `unread`: the badge's own counts, from the account's [`teams_ui::Tray`]: each unread chat's count of unread
//!   messages, and the total of unread chats the badge shows. Before the badge's first count (a moment after the tile
//!   is built) there is nothing to tell yet: the answer waits for it, up to [`FIRST_COUNT`], then says `timeout`
//!   rather than 0.
//!
//! A sender's name is the engine's ([`Core::person`]), else the one the message carried; a bot's is its app's, when
//! the engine finds one ([`bot_face::store_app`]). A bot's row is marked `bot`, and `app` where the chat view marks its
//! name with "App" ([`NameMark::of`]). In a channel, its team's outgoing webhooks are read before its first bot is looked up, as the
//! chat view reads them. All of one answer's such reads wait up to [`BOT_READ`] together, from the start of the first;
//! once that time is spent, the rows of the bots not yet found stay plain.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use gpui::{AsyncApp, BackgroundExecutor, Entity};
use teams_core::activity::{ActivityFilter, ActivityItem, ActivityKind};
use teams_ctl::codec::{self, MAX_LINE};
use teams_ctl::protocol::{
    ActivityRow, CHANNEL_SYNC, ChannelRow, ChatRow, CtlError, Cut, EmailPerson, EmailRow, ErrorCode, EventRow,
    HISTORY_LOAD, HistoryEnd, LinkRow, MemberRow, MessageRow, Outcome, ReactionRow, Request, Response, ResponseLine,
    TEAMS_ANSWER, TeamRow, TextParts, Unread, UnreadRow,
};
use teams_proto::StoreApp;
use teams_proto::chat::card::{CARD_TYPE, message_cards_text};
use teams_proto::chat::{ChatEvent, chat_event};
use teams_proto::chat::{EmailDetails, EmailUser};
use teams_store::{ChannelKind, Message, PageCursor, Reaction, Team};
use teams_ui::activity_view;
use teams_ui::bot_face;
use teams_ui::card_view::SENT_A_CARD;
use teams_ui::chat_list;
use teams_ui::chat_view::{self, NameMark, channel::THREAD_EVENT};
use teams_ui::link_preview;
use teams_ui::meeting_recap::{self, RecapCard};
use teams_ui::policy_notice;
use teams_ui::rich_text::Mentions;
use teams_ui::system_message::{self, Naming, Preview, Shown};
use teams_ui::{Chats, Core, Tray};

use super::address::{self, Addressed, Target, engine_error};
use super::text::{self, Marked};

/// How many messages `messages` gives without a limit.
pub const MESSAGES: usize = 50;
/// The most messages one `messages` gives.
pub const MAX_MESSAGES: usize = 1000;
/// The most pages of older history one `messages` loads from the service.
pub const OLDER_PAGES: usize = 20;
/// How long `unread` waits for the badge's first count: well past its delay, inside a client's read timeout.
pub const FIRST_COUNT: Duration = Duration::from_secs(5);
/// How long one answer waits for its bots' apps and a channel's outgoing webhooks, all its reads together from the start
/// of the first; after that, the next bots' rows stay plain.
pub const BOT_READ: Duration = Duration::from_secs(5);

/// `request`, a read, answered for `account`.
///
/// # Errors
/// The chat named wasn't found, the request isn't a read, or the engine failed ([`engine_error`]).
pub async fn answer(request: &Request, account: &Addressed, cx: &mut AsyncApp) -> Result<Response, CtlError> {
    let core = &*account.core;
    match request {
        Request::Chats { unread_only, limit } => chats(core, *unread_only, *limit).await,
        Request::Messages {
            chat,
            limit,
            before,
            since,
            until,
        } => {
            let window = Window::new(*since, *until);
            messages(core, chat, *limit, before.as_deref(), window, cx).await
        }
        Request::Thread {
            channel,
            post,
            limit,
            before,
        } => thread(core, channel, post, *limit, before.as_deref(), cx).await,
        Request::Teams => teams(account, cx).await,
        Request::Members { chat } => members(core, chat, cx).await,
        Request::Unread => unread(account, cx).await,
        Request::Activity {
            filter,
            search,
            limit,
            since,
            until,
        } => {
            let window = Window::new(*since, *until);
            activity(core, filter.as_deref(), search.as_deref(), *limit, window).await
        }
        _ => Err(CtlError::new(ErrorCode::BadRequest, "not a read")),
    }
}

/// A request's time window, in ms since the epoch: from `since` on, before `until`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Window {
    pub(super) since: Option<i64>,
    pub(super) until: Option<i64>,
}

impl Window {
    pub(super) fn new(since: Option<i64>, until: Option<i64>) -> Self {
        Self { since, until }
    }

    pub(super) fn holds(self, at: i64) -> bool {
        self.since.is_none_or(|since| at >= since) && self.until.is_none_or(|until| at < until)
    }

    pub(super) fn any(self) -> bool {
        self.since.is_some() || self.until.is_some()
    }
}

/// A count from the wire, as a `usize`.
pub(super) fn count(limit: Option<u32>, default: usize, max: usize) -> usize {
    limit
        .map_or(default, |limit| usize::try_from(limit).unwrap_or(max))
        .min(max)
}

async fn chats(core: &dyn Core, unread_only: bool, limit: Option<u32>) -> Result<Response, CtlError> {
    let limit = count(limit, usize::MAX, usize::MAX);
    let mut chats = Vec::new();
    for conversation in address::listed(core).await? {
        if chats.len() >= limit {
            break;
        }
        let row = chat_list::build_row(core, &conversation).await;
        if unread_only && row.unread == 0 {
            continue;
        }
        chats.push(ChatRow {
            id: row.id,
            title: row.name.to_string(),
            chat_type: row.kind.name().to_owned(),
            unread: row.unread,
            last_activity: row.last_activity,
            preview: Some(row.preview.to_string()).filter(|preview| !preview.is_empty()),
        });
    }
    Ok(Response::Chats { chats })
}

async fn messages(
    core: &dyn Core,
    chat: &str,
    limit: Option<u32>,
    before: Option<&str>,
    window: Window,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let target = address::conversation(core, chat).await?;
    let limit = count(limit, MESSAGES, MAX_MESSAGES);
    let cursor = match before {
        Some(before) => Some(cursor_at(core, &target.id, before).await?),
        None => None,
    };
    let cursor = until_cursor(cursor, window.until);
    let synced = if target.channel && before.is_none() {
        Some(synced(core, &target.id, cx).await)
    } else {
        None
    };
    let posts = Posts::of(core, &target).await?;
    let mut older = Older::new(core, &target.id, cx);
    let since = window.since;
    let mut names = Names::new(cx, Some(&target.id));
    let read = read_back(
        core,
        &mut names,
        &target.id,
        Span {
            cursor,
            limit,
            posts: posts.as_ref(),
        },
        Some(&mut older),
        |message| {
            if since.is_some_and(|since| message.arrival_time < since) {
                Keep::Stop
            } else {
                Keep::Row
            }
        },
    )
    .await?;
    let (end, cut) = match read.stop {
        Stop::Limit => (None, Some(Cut::Limit)),
        Stop::Line => (None, Some(Cut::Line)),
        Stop::Kept => (Some(HistoryEnd::Since), None),
        Stop::Store | Stop::Last => (
            Some(match core.history_complete(target.id.clone()).await {
                Ok(Some(true)) => HistoryEnd::Beginning,
                _ => HistoryEnd::Store,
            }),
            None,
        ),
    };
    Ok(Response::Messages {
        messages: read.rows,
        synced,
        end,
        cut,
    })
}

/// The earlier of `cursor` and the start of the page before `until`.
fn until_cursor(cursor: Option<PageCursor>, until: Option<i64>) -> Option<PageCursor> {
    let Some(until) = until else {
        return cursor;
    };
    // an empty id sorts first: the page holds only what arrived before `until`
    let at_until = PageCursor {
        arrival_time: until,
        id: String::new(),
    };
    match cursor {
        Some(cursor) if (cursor.arrival_time, cursor.id.as_str()) < (until, "") => Some(cursor),
        _ => Some(at_until),
    }
}

/// The older history of a conversation, loaded from the service page by page as the chat view loads it on a scroll
/// back, within [`HISTORY_LOAD`] and [`OLDER_PAGES`].
struct Older<'a> {
    core: &'a dyn Core,
    conversation: &'a str,
    executor: gpui::BackgroundExecutor,
    deadline: Instant,
    pages: usize,
}

impl<'a> Older<'a> {
    fn new(core: &'a dyn Core, conversation: &'a str, cx: &AsyncApp) -> Self {
        Self {
            core,
            conversation,
            executor: cx.background_executor().clone(),
            deadline: cx.background_executor().now() + HISTORY_LOAD,
            pages: 0,
        }
    }

    /// Whether a page of the service was read into the store. A conversation never synced has none to read: its
    /// next catch-up syncs it.
    async fn load(&mut self) -> bool {
        if self.pages == OLDER_PAGES {
            return false;
        }
        let core = self.core;
        let conversation = self.conversation.to_owned();
        let page = self
            .within(async move {
                core.load_older(conversation)
                    .await
                    .map_err(|error| engine_error(&error))
            })
            .await;
        let loaded = matches!(page, Ok(Some(_)));
        self.pages += usize::from(loaded);
        loaded
    }

    /// `work`'s answer, unless the load's time is over first.
    async fn within<T>(&self, work: impl Future<Output = Result<T, CtlError>>) -> Result<T, CtlError> {
        let left = self.deadline.saturating_duration_since(self.executor.now());
        super::writes::within(left, "", work, &self.executor).await
    }
}

/// `thread`: the post `post` names (its own id, or a reply's) and its replies, the newest first, after a sync of the
/// channel as for `messages`; `before` pages back from one of its messages, from the store.
async fn thread(
    core: &dyn Core,
    channel: &str,
    post: &str,
    limit: Option<u32>,
    before: Option<&str>,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let target = address::conversation(core, channel).await?;
    if !target.channel {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("{channel} is a chat: a thread is a channel's"),
        ));
    }
    let synced = match before {
        Some(_) => None,
        None => Some(synced(core, &target.id, cx).await),
    };
    let posts = Posts::of(core, &target).await?.unwrap_or_default();
    let post = posts.post_of(post.trim()).to_owned();
    let posted = cursor_at(core, &target.id, &post).await?.arrival_time;
    let cursor = match before {
        Some(before) => Some(cursor_at(core, &target.id, before).await?),
        None => None,
    };
    if cursor.as_ref().is_some_and(|cursor| cursor.arrival_time <= posted) {
        return Ok(Response::Messages {
            messages: Vec::new(),
            synced,
            end: Some(HistoryEnd::Beginning),
            cut: None,
        });
    }
    let limit = count(limit, MESSAGES, MAX_MESSAGES);
    // replies come after their post: read back from the newest, the post is the last row
    let mut names = Names::new(cx, Some(&target.id));
    let newest = read_back(
        core,
        &mut names,
        &target.id,
        Span {
            cursor,
            limit,
            posts: Some(&posts),
        },
        None,
        |message| {
            if message.id == post {
                Keep::Last
            } else if posts.post_of(&message.id) == post {
                Keep::Row
            } else if message.arrival_time < posted {
                Keep::Stop
            } else {
                Keep::Skip
            }
        },
    )
    .await?;
    let (end, cut) = match newest.stop {
        Stop::Last => (Some(HistoryEnd::Beginning), None),
        Stop::Limit => (None, Some(Cut::Limit)),
        Stop::Line => (None, Some(Cut::Line)),
        Stop::Store | Stop::Kept => (None, None),
    };
    Ok(Response::Messages {
        end,
        cut,
        messages: newest.rows,
        synced,
    })
}

/// Whether the sync of `channel` worked within [`CHANNEL_SYNC`]; one that takes longer goes on in the engine.
async fn synced(core: &dyn Core, channel: &str, cx: &mut AsyncApp) -> bool {
    let executor = cx.background_executor().clone();
    let sync = async {
        core.sync_conversation(channel.to_owned())
            .await
            .map_err(|error| engine_error(&error))
    };
    super::writes::within(CHANNEL_SYNC, "", sync, &executor).await.is_ok()
}

/// What [`read_back`] does with a stored message.
enum Keep {
    /// A row, when it has a text.
    Row,
    /// Not a row: the read goes on.
    Skip,
    /// The last row: the read reached what it looked for.
    Last,
    /// Not a row, and nothing older is looked at.
    Stop,
}

/// Why a read stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// It holds `limit` rows, and an older message remains.
    Limit,
    /// The next row does not fit on the line.
    Line,
    /// Neither the store nor the service gave an older message.
    Store,
    /// It reached a [`Keep::Last`] message.
    Last,
    /// A [`Keep::Stop`] message.
    Kept,
}

/// The rows of a read and why it stopped.
struct ReadBack {
    rows: Vec<MessageRow>,
    stop: Stop,
}

/// Where a read starts (before `cursor`, the newest without it), the most rows it takes, and a channel's `posts`,
/// which name each row's post or replies.
struct Span<'p> {
    cursor: Option<PageCursor>,
    limit: usize,
    posts: Option<&'p Posts>,
}

/// The stored messages of `conversation` before `cursor` (the newest without it), the newest first, kept as `keep`
/// says, up to `limit` rows and while they fit on the answer's line; when the store holds no older one, `older` loads
/// more from the service.
async fn read_back(
    core: &dyn Core,
    names: &mut Names,
    conversation: &str,
    span: Span<'_>,
    mut older: Option<&mut Older<'_>>,
    keep: impl Fn(&Message) -> Keep,
) -> Result<ReadBack, CtlError> {
    let Span {
        cursor: start,
        limit,
        posts,
    } = span;
    // a loaded page brings its replies' posts: the rows after it name them
    let mut loaded_posts: Option<Posts> = None;
    // as the chat view, which draws a call's recap cards only in a 1:1 or group chat
    let plain_chat = !in_channel(conversation) && !system_message::is_meeting_chat(conversation);
    let mut recaps = Vec::new();
    // a page back from a message has not read the newer recordings that may hold its transcripts
    let mut newer = start.clone().filter(|_| plain_chat);
    let mut walk = Walk::from(start.clone());
    loop {
        // a page of one tells `--limit 0` whether an older row remains
        let page = core
            .messages(conversation.to_owned(), walk.cursor.clone(), limit.max(1))
            .await
            .map_err(|error| engine_error(&error))?;
        let cards = if plain_chat {
            recaps.extend(page.messages.iter().filter(|message| is_recap(message)).cloned());
            if let Some(from) = newer.take_if(|_| page.messages.iter().any(is_transcript)) {
                recaps.extend(newer_recaps(core, conversation, &from).await?);
            }
            meeting_recap::call_cards(&recaps)
        } else {
            HashMap::new()
        };
        for message in &page.messages {
            walk.passed(message);
            let last = match keep(message) {
                Keep::Skip => continue,
                Keep::Stop => return Ok(walk.rows.done(Stop::Kept)),
                Keep::Row => false,
                Keep::Last => true,
            };
            if let Some(text) = names.text(core, message, &cards).await {
                if walk.rows.rows.len() == limit {
                    return Ok(walk.rows.done(Stop::Limit));
                }
                let posts = loaded_posts.as_ref().or(posts);
                if !walk.rows.push(names.row(core, message, text, posts).await) {
                    return Ok(walk.rows.done(Stop::Line));
                }
            }
            if last {
                return Ok(walk.rows.done(Stop::Last));
            }
        }
        if page.next.is_some() {
            continue;
        }
        // a page of no rows (`--limit 0`) shows nothing that an older page could add to
        let Some(older) = older.as_deref_mut().filter(|_| limit > 0) else {
            return Ok(walk.rows.done(Stop::Store));
        };
        if !older.load().await {
            return Ok(walk.rows.done(Stop::Store));
        }
        if posts.is_some() {
            loaded_posts = Some(Posts::read(core, conversation).await?);
        }
        if !walk.unchanged(core, conversation, start.as_ref()).await? {
            walk = Walk::from(start.clone());
            recaps.clear();
            newer = start.clone().filter(|_| plain_chat);
        }
    }
}

/// How far a [`read_back`] went: the messages it passed, the newest first, and its rows.
struct Walk {
    cursor: Option<PageCursor>,
    passed: Vec<String>,
    rows: Fitting,
}

impl Walk {
    /// Nothing passed yet, from `cursor` (the newest without it).
    fn from(cursor: Option<PageCursor>) -> Self {
        Self {
            cursor,
            passed: Vec::new(),
            rows: Fitting::new(Response::Messages {
                messages: Vec::new(),
                synced: Some(false),
                end: Some(HistoryEnd::Beginning),
                cut: Some(Cut::Limit),
            }),
        }
    }

    fn passed(&mut self, message: &Message) {
        self.cursor = Some(PageCursor {
            arrival_time: message.arrival_time,
            id: message.id.clone(),
        });
        self.passed.push(message.id.clone());
    }

    /// Whether the store still holds, from `start`, just the messages this walk passed: a page of a sync answer's
    /// gap lands among them, newer than the walk's cursor, and the walk must start again to give it.
    async fn unchanged(
        &self,
        core: &dyn Core,
        conversation: &str,
        start: Option<&PageCursor>,
    ) -> Result<bool, CtlError> {
        if self.passed.is_empty() {
            return Ok(true);
        }
        let stored = core
            .messages(conversation.to_owned(), start.cloned(), self.passed.len())
            .await
            .map_err(|error| engine_error(&error))?;
        Ok(stored.messages.iter().map(|message| &message.id).eq(self.passed.iter()))
    }
}

/// An answer's rows, kept while they fit on its line: the codec refuses a line over [`MAX_LINE`], and an answer that
/// can't be written leaves the client without one.
pub(super) struct Fitting {
    pub(super) rows: Vec<MessageRow>,
    /// The bytes still free on the line.
    room: usize,
}

impl Fitting {
    /// No rows yet, the room on the line of `empty` (the answer without any) less its frame, its id at the longest.
    pub(super) fn new(empty: Response) -> Self {
        let frame = ResponseLine {
            id: u64::MAX,
            outcome: Outcome::Ok(empty),
        };
        let taken = codec::encode(&frame).map_or(MAX_LINE, |line| line.len());
        Self {
            rows: Vec::new(),
            room: MAX_LINE.saturating_sub(taken),
        }
    }

    fn done(self, stop: Stop) -> ReadBack {
        ReadBack { rows: self.rows, stop }
    }

    /// Keeps `row` when it fits, with the comma before it; `false`, keeping nothing, when it doesn't.
    pub(super) fn push(&mut self, row: MessageRow) -> bool {
        // its own line's break stands for the comma
        let size = codec::encode(&row).map_or(usize::MAX, |line| line.len());
        if size > self.room {
            return false;
        }
        self.room -= size;
        self.rows.push(row);
        true
    }
}

/// Where the page before message `id` of `chat` starts.
async fn cursor_at(core: &dyn Core, chat: &str, id: &str) -> Result<PageCursor, CtlError> {
    match core.message(chat.to_owned(), id.to_owned()).await {
        Ok(Some(message)) => Ok(PageCursor {
            arrival_time: message.arrival_time,
            id: message.id,
        }),
        Ok(None) => Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("the chat holds no message {id}"),
        )),
        Err(error) => Err(engine_error(&error)),
    }
}

/// A message's text as `search` and `events` give it, and whether it carries cards: a system message's as the chat
/// list previews it ([`system_message::preview`]), not the chat view's line that `messages` gives; `None` for one it
/// leaves out.
#[must_use]
pub fn text_of(message: &Message) -> Option<ReadText> {
    if message.delete_time.is_some() {
        return Some(ReadText::default());
    }
    match system_message::preview(&message.message_type, &message.content, &message.conversation_id) {
        Preview::Skipped => None,
        Preview::Said(text) => Some(ReadText {
            text,
            card: false,
            system: true,
            parts: TextParts::default(),
        }),
        Preview::Text if !chat_list::is_text(message) => None,
        Preview::Text => Some(plain_text(message, None)),
    }
}

/// A message's text, whether it carries cards (a card message, or a text message with a link's app cards), and whether
/// it is a line that Teams says in the chat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadText {
    pub text: String,
    pub card: bool,
    pub system: bool,
    pub parts: TextParts,
}

/// A text message's whole text, read from its sanitized rich text with the marks of its structure ([`text::of_message`];
/// as it came for a `Text` message), without the line breaks that end it, then the text of its cards
/// ([`message_cards_text`]); Teams' "Sent a card" for a card message whose cards give no text. `forward_name` names a
/// forwarded message's original sender.
fn plain_text(message: &Message, forward_name: Option<&str>) -> ReadText {
    let cards = message_cards_text(&message.message_type, &message.content, message.properties.as_deref());
    let Marked { text: own, parts } = if message.message_type == CARD_TYPE {
        Marked::default()
    } else if message.message_type == "Text" {
        Marked {
            text: message.content.trim_end().to_owned(),
            parts: TextParts::default(),
        }
    } else {
        text::of_message(message, forward_name)
    };
    let text = match cards.as_deref().filter(|cards| !cards.is_empty()) {
        Some(cards) if own.is_empty() => cards.to_owned(),
        Some(cards) => format!("{own}\n{cards}"),
        None if own.is_empty() && message.message_type == CARD_TYPE => SENT_A_CARD.to_owned(),
        None => own,
    };
    ReadText {
        text,
        card: cards.is_some() || message.message_type == CARD_TYPE,
        system: false,
        parts,
    }
}

/// Whether `message` is a recording's or a transcript's, which [`meeting_recap::call_cards`] makes the recap cards of.
fn is_recap(message: &Message) -> bool {
    matches!(
        chat_event(&message.message_type, &message.content),
        Some(ChatEvent::Recording(_) | ChatEvent::Transcript(_))
    )
}

fn is_transcript(message: &Message) -> bool {
    matches!(
        chat_event(&message.message_type, &message.content),
        Some(ChatEvent::Transcript(_))
    )
}

/// The recordings and transcripts of `conversation` from the message `from` up to the newest.
async fn newer_recaps(core: &dyn Core, conversation: &str, from: &PageCursor) -> Result<Vec<Message>, CtlError> {
    let mut recaps = Vec::new();
    let mut cursor = None;
    loop {
        let page = core
            .messages(conversation.to_owned(), cursor, MAX_MESSAGES)
            .await
            .map_err(|error| engine_error(&error))?;
        for message in &page.messages {
            if (message.arrival_time, message.id.as_str()) < (from.arrival_time, from.id.as_str()) {
                return Ok(recaps);
            }
            if is_recap(message) {
                recaps.push(message.clone());
            }
        }
        cursor = page.next;
        if cursor.is_none() {
            return Ok(recaps);
        }
    }
}

/// Whether `conversation` is a channel (or a post's thread in one), whose own events the chat view leaves out.
pub(super) fn in_channel(conversation: &str) -> bool {
    teams_proto::is_team_thread_id(conversation.split(';').next().unwrap_or(conversation))
}

/// A message's reactions as the wire gives them, as the chat view counts them ([`chat_view::count_reactions`]).
#[must_use]
pub(super) fn reaction_rows(reactions: &[Reaction], me: &str) -> Vec<ReactionRow> {
    chat_view::count_reactions(reactions, me)
        .into_iter()
        .map(|reaction| ReactionRow {
            count: u64::try_from(reaction.count()).unwrap_or(u64::MAX),
            reaction: reaction.key,
            mine: reaction.mine,
        })
        .collect()
}

/// The previews of a message's links as the wire gives them.
fn link_rows(message: &Message) -> Vec<LinkRow> {
    link_preview::previews_of(message.properties.as_deref())
        .into_iter()
        .map(|preview| LinkRow {
            url: preview.url,
            title: preview.title,
            description: preview.description,
        })
        .collect()
}

async fn members(core: &dyn Core, chat: &str, cx: &AsyncApp) -> Result<Response, CtlError> {
    let chat = address::chat(core, chat).await?;
    let stored = core.members(chat.id).await.map_err(|error| engine_error(&error))?;
    let mut names = Names::new(cx, None);
    let mut members = Vec::with_capacity(stored.len());
    for member in stored {
        members.push(MemberRow {
            name: names.name(core, &member.mri, None).await,
            mri: member.mri,
            role: member.role,
        });
    }
    Ok(Response::Members { members })
}

async fn activity(
    core: &dyn Core,
    filter: Option<&str>,
    search: Option<&str>,
    limit: Option<u32>,
    window: Window,
) -> Result<Response, CtlError> {
    let filter = match filter.map(str::trim) {
        None | Some("") => ActivityFilter::All,
        Some(key) => ActivityFilter::of_key(key).ok_or_else(|| {
            let keys: Vec<&str> = ActivityFilter::CHIPS.iter().map(|chip| chip.key()).collect();
            CtlError::new(
                ErrorCode::BadRequest,
                format!("no activity filter is {key}: one of all, {}", keys.join(", ")),
            )
        })?,
    };
    let words = search.unwrap_or_default();
    let limit = count(limit, usize::MAX, usize::MAX);
    let feed = core.activity().await.map_err(|error| engine_error(&error))?;
    let mut rows = HashMap::new();
    let mut items = Vec::new();
    for item in feed
        .items
        .iter()
        .filter(|item| feed.keeps(filter, item) && window.holds(item.at_ms))
    {
        if items.len() >= limit {
            break;
        }
        let place = place(core, item, &mut rows).await;
        if !item.matches(words)
            && !place
                .as_deref()
                .is_some_and(|place| activity_view::place_matches(place, words))
        {
            continue;
        }
        items.push(ActivityRow {
            id: item.id.clone(),
            kind: item.kind.key().to_owned(),
            title: item.title(),
            preview: Some(item.preview.clone()).filter(|preview| !preview.is_empty()),
            place,
            chat: item.thread.clone(),
            message: item.message.clone().or_else(|| item.reply_chain.clone()),
            at: item.at_ms,
            read: feed.is_read(item),
        });
    }
    Ok(Response::Activity { items })
}

/// Where an item happened, as the pane's third line says it ([`activity_view::ActivityView::place`]): a channel by the
/// name the item carries, a chat as [`activity_view::chat_place`] says it from the chat list's row of it (`rows`
/// keeps each one built).
async fn place(
    core: &dyn Core,
    item: &ActivityItem,
    rows: &mut HashMap<String, Option<chat_list::ChatRow>>,
) -> Option<String> {
    if matches!(item.kind, ActivityKind::MissedCall | ActivityKind::Voicemail) {
        return Some(activity_view::TEAMS_CALL.to_owned());
    }
    let Some(thread) = item.thread.as_deref().filter(|_| !item.in_channel()) else {
        return item.topic.clone();
    };
    if !rows.contains_key(thread) && !thread.ends_with("@unq.gbl.spaces") {
        let row = match core.conversation(thread.to_owned()).await {
            Ok(Some(conversation)) => Some(chat_list::build_row(core, &conversation).await),
            _ => None,
        };
        rows.insert(thread.to_owned(), row);
    }
    let place = activity_view::chat_place(item, rows.get(thread).and_then(Option::as_ref));
    Some(place).filter(|place| !place.is_empty())
}

async fn unread(account: &Addressed, cx: &mut AsyncApp) -> Result<Response, CtlError> {
    let Some(tray) = &account.tray else {
        return Err(CtlError::new(
            ErrorCode::Stopped,
            "the window holds no tile of the account",
        ));
    };
    counted(tray, cx).await?;
    let (total, counts): (Option<u64>, HashMap<String, u64>) = cx.update(|cx| {
        let tray = tray.read(cx);
        let counts = tray
            .unread_chats()
            .map(|(chat, count)| (chat.to_owned(), count))
            .collect();
        (tray.total(), counts)
    });
    let total = total.ok_or_else(not_counted)?;
    let core = &*account.core;
    let mut chats = Vec::with_capacity(counts.len());
    // the chat list's order: the latest activity first
    for conversation in address::listed(core).await? {
        if let Some(count) = counts.get(&conversation.id) {
            chats.push(UnreadRow {
                title: chat_list::chat_name(core, &conversation).await.to_string(),
                chat: conversation.id,
                count: *count,
            });
        }
    }
    Ok(Response::Unread(Unread { total, chats }))
}

/// Waits until `tray` counted once, up to [`FIRST_COUNT`].
///
/// # Errors
/// [`ErrorCode::Timeout`] when it hasn't counted by then (its first count runs a moment after the tile is built; one
/// that failed is tried again only once a chat changes).
async fn counted(tray: &Entity<Tray>, cx: &mut AsyncApp) -> Result<(), CtlError> {
    let executor = cx.background_executor().clone();
    let counted = async {
        observed(tray, |tray, cx| tray.read(cx).total().is_some(), cx).await;
        Ok(())
    };
    super::writes::within(FIRST_COUNT, &not_counted().message, counted, &executor).await
}

/// Waits until `done` holds for `entity`, as each change of it is told.
async fn observed<T: 'static>(
    entity: &Entity<T>,
    done: impl Fn(&Entity<T>, &gpui::App) -> bool + 'static,
    cx: &mut AsyncApp,
) {
    let (told, finished) = async_channel::bounded::<()>(1);
    let observing = cx.update(|cx| {
        if done(entity, cx) {
            return None;
        }
        Some(cx.observe(entity, move |entity, cx| {
            if done(&entity, cx) {
                let _ = told.try_send(());
            }
        }))
    });
    if observing.is_some() {
        let _ = finished.recv().await;
    }
}

fn not_counted() -> CtlError {
    CtlError::new(ErrorCode::Timeout, "the unread badge hasn't counted yet")
}

/// People's names and bots' apps as the engine has them, each asked once.
pub(super) struct Names {
    people: HashMap<String, Option<String>>,
    apps: HashMap<String, Option<StoreApp>>,
    /// The conversation whose team's outgoing webhooks are read, if it is a channel, before its first bot is looked up,
    /// as the chat view does; taken at that first bot, and `None` for rows that aren't one conversation's messages.
    webhooks: Option<String>,
    executor: BackgroundExecutor,
    /// When the bot reads' [`BOT_READ`] is spent, set at the first: no more are tried after it.
    deadline: Option<Instant>,
}

impl Names {
    /// Names for the rows of `conversation`, when they are its messages.
    pub(super) fn new(cx: &AsyncApp, conversation: Option<&str>) -> Self {
        Self {
            people: HashMap::new(),
            apps: HashMap::new(),
            webhooks: conversation.map(str::to_owned),
            deadline: None,
            executor: cx.background_executor().clone(),
        }
    }

    /// `mri`'s name: the engine's, else `carried` (the one a message of theirs carried).
    pub(super) async fn name(&mut self, core: &dyn Core, mri: &str, carried: Option<&str>) -> Option<String> {
        self.ask(core, mri).await;
        self.people
            .get(mri)
            .cloned()
            .flatten()
            .or_else(|| carried.map(str::to_owned))
            .filter(|name| !name.trim().is_empty())
    }

    /// Asks the engine for `mri`'s name, once.
    async fn ask(&mut self, core: &dyn Core, mri: &str) {
        if !self.people.contains_key(mri) {
            let name = core.person(mri.to_owned()).await.ok().and_then(|person| person.name);
            self.people.insert(mri.to_owned(), name);
        }
    }

    /// The app of the bot `mri`, once asked of the engine; `None` for a person.
    async fn app(&mut self, core: &dyn Core, mri: &str) -> Option<&StoreApp> {
        if !bot_face::is_bot(mri) {
            return None;
        }
        if !self.apps.contains_key(mri) {
            // the bot index knows a webhook's replies' senders only once its team's webhooks are read
            if let Some(channel) = self
                .webhooks
                .take()
                .filter(|channel| bot_face::reads_webhooks(core, channel))
            {
                self.bounded(async {
                    bot_face::read_webhooks(core, &channel).await;
                    Ok(())
                })
                .await;
            }
            let app = self
                .bounded(async { Ok(bot_face::store_app(core, mri).await) })
                .await
                .flatten();
            self.apps.insert(mri.to_owned(), app);
        }
        self.apps.get(mri).and_then(Option::as_ref)
    }

    /// `read`'s answer within what is left of [`BOT_READ`]; `None` for one that takes longer, and once it is spent.
    async fn bounded<T>(&mut self, read: impl Future<Output = Result<T, CtlError>>) -> Option<T> {
        let now = self.executor.now();
        let left = self
            .deadline
            .get_or_insert(now + BOT_READ)
            .saturating_duration_since(now);
        if left.is_zero() {
            return None;
        }
        super::writes::within(left, "", read, &self.executor).await.ok()
    }

    /// A message's text as `messages` gives it (see the module docs): a text or card message's as [`text_of`] reads
    /// it, a system message's line as the chat view draws it; `None` for one it leaves out. A transcript is a row only
    /// where the view draws its recap card (`cards`).
    async fn text(
        &mut self,
        core: &dyn Core,
        message: &Message,
        cards: &HashMap<String, RecapCard>,
    ) -> Option<ReadText> {
        let preview = system_message::preview(&message.message_type, &message.content, &message.conversation_id);
        if message.delete_time.is_some() || preview == Preview::Text {
            return text_of(message);
        }
        if in_channel(&message.conversation_id) && message.message_type.starts_with(THREAD_EVENT) {
            return None;
        }
        for mri in system_message::people(&message.message_type, &message.content) {
            self.ask(core, &mri).await;
        }
        let names = Known {
            me: core.me(),
            names: &self.people,
        };
        let shown = system_message::shown(
            &message.message_type,
            &message.content,
            &message.conversation_id,
            message.sender.as_deref(),
            &names,
        );
        match shown {
            Some(Shown::Line(line) | Shown::TimedLine(line)) => Some(ReadText {
                text: line.text(),
                card: false,
                system: true,
                parts: TextParts::default(),
            }),
            Some(Shown::Nothing) => None,
            Some(Shown::Transcript) if !cards.contains_key(&message.id) => None,
            Some(Shown::Transcript) | None => text_of(message),
        }
    }

    /// `text` with a forwarded message's header naming the original's sender by the engine's name for them.
    async fn forward_named(&mut self, core: &dyn Core, message: &Message, text: ReadText) -> ReadText {
        let sender = text.parts.forwarded.as_ref().and_then(|origin| origin.sender.clone());
        let Some(sender) = sender else {
            return text;
        };
        match self.name(core, &sender, None).await {
            Some(name) => plain_text(message, Some(&name)),
            None => text,
        }
    }

    /// `message` as a row, its text `text`; a channel's (`posts`) with its post or its replies, its subject and its
    /// email.
    pub(super) async fn row(
        &mut self,
        core: &dyn Core,
        message: &Message,
        text: ReadText,
        posts: Option<&Posts>,
    ) -> MessageRow {
        let me = core.me();
        let text = self.forward_named(core, message, text).await;
        let app = match message.sender.as_deref() {
            Some(sender) => self.app(core, sender).await.cloned(),
            None => None,
        };
        let sender_name = match (&message.sender, &app) {
            (Some(_), Some(app)) => Some(app.app.name.clone()),
            (Some(sender), None) => self.name(core, sender, message.sender_name.as_deref()).await,
            (None, _) => message.sender_name.clone(),
        };
        let reactions = if message.delete_time.is_some() {
            Vec::new()
        } else {
            // as in the chat view: a failed read shows no reactions
            let reactions = core
                .reactions(message.conversation_id.clone(), message.id.clone())
                .await
                .unwrap_or_default();
            reaction_rows(&reactions, me)
        };
        let channel = posts.map(|posts| posts.parts(message)).unwrap_or_default();
        MessageRow {
            sender_name,
            app: NameMark::of(app.as_ref()) == NameMark::App,
            reactions,
            post: channel.post,
            replies: channel.replies,
            subject: channel.subject,
            email: channel.email,
            ..own_row(message, text, me)
        }
    }
}

/// `message` as a row, its text `text`, with what the message itself tells: the sender's name as it carried it, and
/// no app mark, reaction or channel field.
fn own_row(message: &Message, text: ReadText, me: &str) -> MessageRow {
    let own = message.sender.as_deref() == Some(me);
    // the view's text message: a policy's notice and the links' cards go with its text
    let shows_text = !text.system && message.delete_time.is_none() && message.message_type != CARD_TYPE;
    let policy = shows_text
        .then(|| policy_notice::of(message.properties.as_deref(), own))
        .flatten();
    MessageRow {
        id: message.id.clone(),
        chat: message.conversation_id.clone(),
        sender: message.sender.clone(),
        sender_name: message.sender_name.clone().filter(|name| !name.trim().is_empty()),
        at: message.arrival_time,
        text: text.text,
        card: text.card,
        // the verdict's own update sets an edit time Teams doesn't show
        edited: message.edit_time.is_some() && message.delete_time.is_none() && policy.is_none(),
        deleted: message.delete_time.is_some(),
        from_me: own,
        mentions_me: Mentions::of_message(message, me).names_me(),
        attachments: super::download::attachments(message)
            .into_iter()
            .map(|attachment| attachment.row)
            .collect(),
        bot: message.sender.as_deref().is_some_and(bot_face::is_bot),
        app: false,
        system: text.system,
        reactions: Vec::new(),
        policy: policy.map(|notice| policy_notice::words(notice, own).to_owned()),
        links: if shows_text { link_rows(message) } else { Vec::new() },
        parts: text.parts,
        ..MessageRow::default()
    }
}

/// What a `message` or `message_edited` event tells besides its text (see [`super::events`]): the fields of
/// `message`'s row that the message itself tells, its text `text`; a channel's post, subject and email; the chat's
/// title from the stored data alone ([`address::title`]). It reads no name and no app from the service, so that
/// the stream does not wait for it.
pub(super) async fn event_row(core: &dyn Core, message: &Message, text: ReadText) -> EventRow {
    let row = own_row(message, text, core.me());
    let channel = if in_channel(&message.conversation_id) {
        // a failed read tells no post rather than a wrong one
        Posts::of_message(core, message)
            .await
            .map(|posts| posts.parts(message))
            .unwrap_or_default()
    } else {
        MessageRow::default()
    };
    EventRow {
        chat_title: address::title(core, &message.conversation_id, std::slice::from_ref(message)).await,
        card: row.card,
        system: row.system,
        bot: row.bot,
        attachments: row.attachments,
        post: channel.post,
        subject: channel.subject,
        email: channel.email,
        policy: row.policy,
        links: row.links,
    }
}

/// What a channel's rows carry besides a chat's: the post of each stored reply, and how many replies each post has.
#[derive(Default)]
pub(super) struct Posts {
    /// Each stored reply's post, by the reply's id.
    roots: HashMap<String, String>,
    replies: HashMap<String, u32>,
}

impl Posts {
    /// The posts of `target`'s messages when it is a channel; `None` for a chat.
    pub(super) async fn of(core: &dyn Core, target: &Target) -> Result<Option<Self>, CtlError> {
        if !target.channel {
            return Ok(None);
        }
        Self::read(core, &target.id).await.map(Some)
    }

    /// The posts of channel `channel`'s stored messages.
    async fn read(core: &dyn Core, channel: &str) -> Result<Self, CtlError> {
        let roots: HashMap<String, String> = core
            .reply_roots(channel.to_owned())
            .await
            .map_err(|error| engine_error(&error))?
            .into_iter()
            .filter(|(message, post)| message != post)
            .collect();
        let mut replies: HashMap<String, u32> = HashMap::new();
        for post in roots.values() {
            *replies.entry(post.clone()).or_default() += 1;
        }
        Ok(Self { roots, replies })
    }

    /// The post of the channel message `message` alone, with no reply counts.
    async fn of_message(core: &dyn Core, message: &Message) -> Result<Self, CtlError> {
        let roots = core
            .reply_roots(message.conversation_id.clone())
            .await
            .map_err(|error| engine_error(&error))?
            .into_iter()
            .filter(|(id, post)| *id == message.id && id != post)
            .collect();
        Ok(Self {
            roots,
            replies: HashMap::new(),
        })
    }

    /// The post that message `id` belongs to: its own id for a post.
    pub(super) fn post_of<'a>(&'a self, id: &'a str) -> &'a str {
        self.roots.get(id).map_or(id, String::as_str)
    }

    /// The channel's fields of `message`'s row; the rest left as a chat's.
    fn parts(&self, message: &Message) -> MessageRow {
        let post = self.roots.get(&message.id).cloned();
        let replies = post
            .is_none()
            .then(|| self.replies.get(&message.id).copied().unwrap_or_default());
        let properties = message
            .properties
            .as_deref()
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
            .unwrap_or_default();
        MessageRow {
            post,
            replies,
            subject: teams_proto::chat::subject(&properties),
            email: EmailDetails::of_properties(&properties).map(|details| email_row(&details)),
            ..MessageRow::default()
        }
    }
}

/// The email a post came from, as the wire tells it.
fn email_row(details: &EmailDetails) -> EmailRow {
    let people = |users: &[EmailUser]| users.iter().map(email_person).collect();
    EmailRow {
        from: details.from.as_ref().map(email_person),
        sender: details
            .sender
            .as_ref()
            .filter(|sender| Some(*sender) != details.from.as_ref())
            .map(email_person),
        to: people(&details.to),
        cc: people(&details.cc),
        recipients: u32::try_from(details.total_recipients).unwrap_or(u32::MAX),
    }
}

fn email_person(user: &EmailUser) -> EmailPerson {
    EmailPerson {
        name: user.name.clone(),
        address: user.smtp.clone(),
    }
}

/// `teams`: the account's teams as the Teams list shows them, waiting for their first read when the store holds none.
async fn teams(account: &Addressed, cx: &mut AsyncApp) -> Result<Response, CtlError> {
    let executor = cx.background_executor().clone();
    let late = "the teams aren't read yet: ask again in a moment";
    super::writes::within(TEAMS_ANSWER, late, teams_read(account, cx), &executor).await
}

/// The account's teams once they are stored, or the failure of the last read when none are.
async fn teams_read(account: &Addressed, cx: &mut AsyncApp) -> Result<Response, CtlError> {
    loop {
        let told = cx.update(|cx| told_at(&account.chats, cx));
        if let Some(teams) = account.core.teams().await.map_err(|error| engine_error(&error))? {
            return Ok(Response::Teams {
                teams: teams.iter().map(team_row).collect(),
            });
        }
        let (stored, failed) = told;
        if failed > stored {
            return Err(CtlError::new(ErrorCode::Engine, "the teams can't be read right now"));
        }
        observed(&account.chats, move |chats, cx| told_at(chats, cx) != told, cx).await;
    }
}

/// The revisions of the models' last teams change and last failed teams read.
fn told_at(chats: &Entity<Chats>, cx: &gpui::App) -> (u64, u64) {
    let chats = chats.read(cx);
    (chats.teams_at(), chats.teams_failed_at())
}

fn team_row(team: &Team) -> TeamRow {
    TeamRow {
        id: team.id.clone(),
        name: team.name.clone(),
        archived: team.archived,
        channels: team
            .channels
            .iter()
            .map(|channel| ChannelRow {
                id: channel.id.clone(),
                name: channel.name.clone(),
                title: address::channel_title(&team.name, &channel.name),
                general: channel.general,
                channel_type: match channel.kind {
                    ChannelKind::Standard => "standard",
                    ChannelKind::Private => "private",
                    ChannelKind::Shared => "shared",
                }
                .to_owned(),
                hidden: !channel.shown,
                archived: channel.about.archived,
            })
            .collect(),
    }
}

/// How a system message names people in `messages`: by the names the engine gave, as the chat view names them.
struct Known<'n> {
    me: &'n str,
    names: &'n HashMap<String, Option<String>>,
}

impl Naming for Known<'_> {
    fn is_me(&self, mri: &str) -> bool {
        mri == self.me
    }

    fn name(&self, mri: &str, carried: Option<&str>) -> String {
        self.names
            .get(mri)
            .cloned()
            .flatten()
            .or_else(|| carried.map(str::to_owned))
            .unwrap_or_else(|| chat_list::unnamed(mri).to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use gpui::TestAppContext;
    use teams_core::sync::{CatchUpReport, Synced};
    use teams_core::{
        Action, Availability, CalendarEvent, CallAction, CallId, ChatListing, EngineError, FileStream, OwnStatus,
        Person, PictureBytes, Reply, Strip, Transient, TransientSent,
    };
    use teams_store::{Conversation, Member, MessagePage, OutboxEntry, Reaction, ReadHorizon, SearchHit, Team};

    use super::*;

    const CHAT: &str = "19:made-up@thread.v2";
    const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";

    /// A store of one chat's messages and the service's older pages, each loaded as a whole.
    struct Paged {
        stored: Mutex<Vec<Message>>,
        service: Mutex<Vec<Vec<Message>>>,
    }

    fn message(at: i64) -> Message {
        Message {
            conversation_id: CHAT.to_owned(),
            id: at.to_string(),
            version: 1,
            client_message_id: None,
            sender: None,
            sender_name: None,
            message_type: "Text".to_owned(),
            content: format!("Message {at}"),
            properties: None,
            arrival_time: at,
            compose_time: None,
            edit_time: None,
            delete_time: None,
        }
    }

    fn messages(times: impl Iterator<Item = i64>) -> Vec<Message> {
        times.map(message).collect()
    }

    fn stopped<T>() -> Reply<T> {
        Reply::ready(Err(EngineError::Stopped))
    }

    macro_rules! stopped {
        ($($name:ident($($arg:ty),*) -> $out:ty;)*) => {
            $(fn $name(&self, $(_: $arg),*) -> Reply<$out> {
                stopped()
            })*
        };
    }

    impl Core for Paged {
        fn me(&self) -> &str {
            ME
        }

        fn messages(&self, _: String, before: Option<PageCursor>, limit: usize) -> Reply<MessagePage> {
            let mut older: Vec<Message> = self
                .stored
                .lock()
                .unwrap()
                .iter()
                .filter(|message| {
                    before.as_ref().is_none_or(|before| {
                        (message.arrival_time, message.id.as_str()) < (before.arrival_time, before.id.as_str())
                    })
                })
                .cloned()
                .collect();
            older.sort_by_key(|message| std::cmp::Reverse(message.arrival_time));
            let more = older.len() > limit;
            older.truncate(limit);
            let next = more.then(|| older.last()).flatten().map(|message| PageCursor {
                arrival_time: message.arrival_time,
                id: message.id.clone(),
            });
            Reply::ready(Ok(MessagePage { messages: older, next }))
        }

        fn load_older(&self, _: String) -> Reply<Option<Synced>> {
            let mut service = self.service.lock().unwrap();
            if service.is_empty() {
                return Reply::ready(Ok(None));
            }
            self.stored.lock().unwrap().extend(service.remove(0));
            Reply::ready(Ok(Some(Synced::default())))
        }

        stopped! {
            write(Action) -> OutboxEntry;
            resend(i64) -> OutboxEntry;
            transient(Transient) -> TransientSent;
            own_availability(OwnStatus) -> TransientSent;
            sync() -> CatchUpReport;
            conversations(usize) -> Vec<Conversation>;
            message(String, String) -> Option<Message>;
            reactions(String, String) -> Vec<Reaction>;
            members(String) -> Vec<Member>;
            unread_count(String) -> u64;
            person(String) -> Person;
            presence(String) -> Availability;
            reaction_animation(String) -> Option<Strip>;
            message_picture(String) -> Option<PictureBytes>;
            file_thumbnail(String) -> Option<PictureBytes>;
            file_stream(String, u64, u64) -> FileStream;
            file_size(String) -> u64;
            recent_reactions(usize) -> Vec<String>;
            frequent_reactions(usize) -> Vec<String>;
            read_horizon(String) -> Option<ReadHorizon>;
            history_complete(String) -> Option<bool>;
            outbox_entry(i64) -> Option<OutboxEntry>;
            outbox_unsettled(String) -> Vec<OutboxEntry>;
            left_by_earlier_runs() -> Vec<OutboxEntry>;
            search(String, Vec<String>, usize) -> Vec<SearchHit>;
            teams() -> Option<Vec<Team>>;
            chat_listing() -> ChatListing;
            sync_conversation(String) -> Synced;
            reply_roots(String) -> Vec<(String, String)>;
            call(CallAction) -> CallId;
            calendar(i64, i64) -> Vec<CalendarEvent>;
            stored_calendar(i64, i64) -> Vec<CalendarEvent>;
        }
    }

    #[gpui::test]
    async fn a_loaded_page_newer_than_the_read_starts_it_again(cx: &mut TestAppContext) {
        // a gap between the newest and the older stored messages, then the older history
        let core = Paged {
            stored: Mutex::new([messages(100..110), messages(10..20)].concat()),
            service: Mutex::new(vec![messages(50..60), messages(0..10)]),
        };
        let cx = cx.to_async();
        let mut older = Older::new(&core, CHAT, &cx);
        let span = Span {
            cursor: None,
            limit: MAX_MESSAGES,
            posts: None,
        };
        let mut names = Names::new(&cx, None);
        let read = read_back(&core, &mut names, CHAT, span, Some(&mut older), |_| Keep::Row)
            .await
            .unwrap();
        let ids: Vec<i64> = read.rows.iter().map(|row| row.at).collect();
        let all: Vec<i64> = (0..20).chain(50..60).chain(100..110).rev().collect();
        assert_eq!(ids, all, "the gap's messages too, in order");
        assert_eq!(read.stop, Stop::Store);
    }

    #[gpui::test]
    async fn the_limit_cuts_only_before_an_older_row(cx: &mut TestAppContext) {
        let core = Paged {
            stored: Mutex::new(messages(0..10)),
            service: Mutex::new(Vec::new()),
        };
        let cx = cx.to_async();
        let read = |limit, since: i64| {
            let core = &core;
            let cx = &cx;
            async move {
                let mut older = Older::new(core, CHAT, cx);
                let span = Span {
                    cursor: None,
                    limit,
                    posts: None,
                };
                let mut names = Names::new(cx, None);
                read_back(core, &mut names, CHAT, span, Some(&mut older), |message| {
                    if message.arrival_time < since {
                        Keep::Stop
                    } else {
                        Keep::Row
                    }
                })
                .await
                .unwrap()
                .stop
            }
        };
        assert_eq!(read(5, 5).await, Stop::Kept, "the next message is older than since");
        assert_eq!(read(5, 0).await, Stop::Limit, "an older row remains");
        assert_eq!(read(10, 0).await, Stop::Store, "nothing older");
    }

    #[gpui::test]
    async fn a_read_of_no_rows_loads_nothing_from_the_service(cx: &mut TestAppContext) {
        let core = Paged {
            stored: Mutex::new(messages(10..20)),
            service: Mutex::new(vec![messages(0..10)]),
        };
        let cx = cx.to_async();
        let mut older = Older::new(&core, CHAT, &cx);
        let span = Span {
            cursor: None,
            limit: 0,
            posts: None,
        };
        let mut names = Names::new(&cx, None);
        let read = read_back(&core, &mut names, CHAT, span, Some(&mut older), |_| Keep::Row)
            .await
            .unwrap();
        assert!(read.rows.is_empty());
        assert_eq!(read.stop, Stop::Limit, "a stored row remains");
        assert_eq!(core.service.lock().unwrap().len(), 1, "no page loaded");
    }

    const BOT: &str = "28:00000000-0000-4000-8000-0000000000bb";
    const BOT_CHAT: &str =
        "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-0000000000bb@unq.gbl.spaces";

    /// A bot's 1:1 chat stored with `members` and the messages `stored`; an app read fails the test, as the event
    /// stream must not wait on one.
    struct BotChat {
        members: Vec<Member>,
        stored: Vec<Message>,
    }

    impl Core for BotChat {
        fn me(&self) -> &str {
            ME
        }

        fn conversation(&self, id: String) -> Reply<Option<Conversation>> {
            Reply::ready(Ok(Some(Conversation {
                id,
                kind: teams_store::ConversationKind::OneToOne,
                topic: None,
                version: 1,
                last_activity: None,
            })))
        }

        fn members(&self, _: String) -> Reply<Vec<Member>> {
            Reply::ready(Ok(self.members.clone()))
        }

        fn messages(&self, _: String, _: Option<PageCursor>, _: usize) -> Reply<MessagePage> {
            Reply::ready(Ok(MessagePage {
                messages: self.stored.clone(),
                next: None,
            }))
        }

        fn bot_app(&self, _: String) -> Reply<Option<teams_proto::StoreApp>> {
            panic!("an event's title reads no app")
        }

        fn known_bot_app(&self, _: String) -> Reply<Option<teams_proto::StoreApp>> {
            panic!("an event's title reads no app")
        }

        stopped! {
            load_older(String) -> Option<Synced>;
            write(Action) -> OutboxEntry;
            resend(i64) -> OutboxEntry;
            transient(Transient) -> TransientSent;
            own_availability(OwnStatus) -> TransientSent;
            sync() -> CatchUpReport;
            conversations(usize) -> Vec<Conversation>;
            message(String, String) -> Option<Message>;
            reactions(String, String) -> Vec<Reaction>;
            unread_count(String) -> u64;
            person(String) -> Person;
            presence(String) -> Availability;
            reaction_animation(String) -> Option<Strip>;
            message_picture(String) -> Option<PictureBytes>;
            file_thumbnail(String) -> Option<PictureBytes>;
            file_stream(String, u64, u64) -> FileStream;
            file_size(String) -> u64;
            recent_reactions(usize) -> Vec<String>;
            frequent_reactions(usize) -> Vec<String>;
            read_horizon(String) -> Option<ReadHorizon>;
            history_complete(String) -> Option<bool>;
            outbox_entry(i64) -> Option<OutboxEntry>;
            outbox_unsettled(String) -> Vec<OutboxEntry>;
            left_by_earlier_runs() -> Vec<OutboxEntry>;
            search(String, Vec<String>, usize) -> Vec<SearchHit>;
            teams() -> Option<Vec<Team>>;
            chat_listing() -> ChatListing;
            sync_conversation(String) -> Synced;
            reply_roots(String) -> Vec<(String, String)>;
            call(CallAction) -> CallId;
            calendar(i64, i64) -> Vec<CalendarEvent>;
            stored_calendar(i64, i64) -> Vec<CalendarEvent>;
        }
    }

    #[gpui::test]
    async fn a_bot_s_chat_is_titled_on_an_event_from_the_store_alone() {
        let in_chat = |at: i64, sender: &str| {
            let mut said = message(at);
            said.conversation_id = BOT_CHAT.to_owned();
            said.sender = Some(sender.to_owned());
            said
        };
        let from_bot = in_chat(1, BOT);
        let from_me = in_chat(2, ME);
        let title = async |members: &[&str], stored: &[&Message], said: &Message| {
            let core = BotChat {
                members: members.iter().map(|mri| Member::new(mri, None)).collect(),
                stored: stored.iter().map(|&message| message.clone()).collect(),
            };
            event_row(&core, said, ReadText::default()).await.chat_title
        };
        assert_eq!(
            title(&[ME, BOT], &[], &from_me).await.as_deref(),
            Some(chat_list::BOT),
            "a `28:` member"
        );
        assert_eq!(
            title(&[], &[], &from_bot).await.as_deref(),
            Some(chat_list::BOT),
            "no member stored: the bot's message names it"
        );
        assert_eq!(
            title(&[], &[&from_me, &from_bot], &from_me).await.as_deref(),
            Some(chat_list::BOT),
            "no member stored: the bot's stored message names it on the account's own message"
        );
        assert_eq!(
            title(&[], &[&from_me], &from_me).await.as_deref(),
            Some(chat_list::UNKNOWN_USER),
            "no message from the bot stored: its id alone names no bot"
        );
    }

    #[test]
    fn the_bot_bound_starts_at_the_first_bounded_read() {
        let cx = gpui::TestAppContext::single();
        let mut names = Names::new(&cx.to_async(), None);
        let foreground = cx.foreground_executor();
        cx.executor().advance_clock(BOT_READ);
        assert_eq!(foreground.block_test(names.bounded(async { Ok(1) })), Some(1));
        cx.executor().advance_clock(BOT_READ);
        assert_eq!(foreground.block_test(names.bounded(async { Ok(2) })), None);
    }
}
