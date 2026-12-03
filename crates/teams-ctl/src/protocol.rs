//! What crosses the control socket.
//!
//! - A request is one line: `{"id":N,"cmd":"<cmd>","account":"<upn|mri|index>"?,…}` ([`RequestLine`]). `account`
//!   addresses one of the app's accounts; without it the server takes the account shown in the window (a call command:
//!   the account that rings or is in the call).
//! - Its response is one line with the same id: `{"id":N,"ok":{"kind":"<kind>",…}}` or
//!   `{"id":N,"error":{"code":"<code>","message":…}}` ([`ResponseLine`]). A line too malformed to carry an id is
//!   answered with id 0; a client numbers its requests from 1.
//! - `subscribe` turns the connection into a stream of `{"event":"<kind>","account":…,"at":<ms>,…}` lines
//!   ([`EventLine`]) after its `subscribed` response. A subscriber that falls behind gets a last `lagged` line, and the
//!   connection closes.
//! - The first exchange is `hello` ([`Request::Hello`]); a server of another [`PROTOCOL_VERSION`] answers
//!   [`ErrorCode::VersionMismatch`].
//!
//! Every type here is the wire's own, mapped from the engine's and the store's by the server: open-ended values the
//! engine names (a presence's availability, a call's state, an engine's state) cross as its words in plain strings.

use serde::{Deserialize, Serialize};

pub mod camera;
pub mod compose;
pub mod people;
pub mod recap;
pub mod search;
pub mod shared;
pub mod text;

pub use camera::{CameraStats, StageRow, ThreadCpuRow};
pub use compose::{EVERYONE, Mention, mentions_placed};
pub use people::{CardPersonRow, PEOPLE_ANSWER, PRESENCE_MOST, PRESENCE_WAIT, PeopleRow, PersonCard, PresenceRow};
pub use recap::{
    RECAP_ANSWER, Recap, RecapFileRow, RecapPartRow, RecapStepRow, RecapSummaryRow, RecapTopicRow, TranscriptLineRow,
    TranscriptPartRow, TranscriptSource, Transcripts,
};
pub use search::{FileRow, HitSource, SEARCH_ANSWER, SearchTab, ServiceGap, search_window};
pub use shared::{
    MAX_SHARED_ROWS, SHARED_ANSWER, SHARED_NAMES, SHARED_ROWS, Shared, SharedKind, SharedPick, SharedRow,
};
pub use text::{CUT_MARK, ForwardedRow, HyperlinkRow, MentionRow, QuoteRow, TextParts};

/// The protocol's version: a `hello` from a client of another version is refused.
pub const PROTOCOL_VERSION: u32 = 8;

/// How long a write asked to `wait` waits for its outbox row to settle before it answers [`ErrorCode::Timeout`]: past
/// the outbox's own retries of a send that keeps failing for a while.
pub const WRITE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long the app takes at most to answer a write before it waits for the row ([`WRITE_WAIT`] more with `wait`): the
/// row's first attempt and the chat's sync after it, each request bounded by the transport's 30 s, behind whatever the
/// engine was doing first. Past it the app answers [`ErrorCode::Timeout`], and the write may still go out
/// ([`UNANSWERED_WRITE`]).
pub const WRITE_ANSWER: std::time::Duration = std::time::Duration::from_secs(90);

/// How long the app takes at most to answer a `sync`: a catch-up reads every conversation changed since the last one,
/// each read bounded by the transport's 30 s. Past it the app answers [`ErrorCode::Timeout`], and the catch-up goes
/// on.
pub const SYNC_ANSWER: std::time::Duration = std::time::Duration::from_secs(300);

/// How long the app waits at most for a channel's sync before `messages` or `thread` answers from the store: the
/// sync reads a few pages, each bounded by the transport's 30 s. Past it the answer says the sync did not work
/// (`synced` false), and the sync goes on.
pub const CHANNEL_SYNC: std::time::Duration = std::time::Duration::from_secs(30);

/// How long `messages` loads older history from the service at most, as the chat view loads it on a scroll back: each
/// page bounded by the transport's 30 s. Past it the answer gives what the store holds (`end` `store`), and the load
/// goes on.
pub const HISTORY_LOAD: std::time::Duration = std::time::Duration::from_secs(60);

/// How long the app waits at most for the teams' first read before `teams` answers [`ErrorCode::Timeout`]: the
/// engine reads them in the background when the store holds none.
pub const TEAMS_ANSWER: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the app takes at most to answer a call command: the engine's answer to its call action (a start is taken
/// within the engine's 15 s or refused, a leave's request bounded by the transport's 30 s) and the call as the app
/// then shows it. Past it the app answers [`ErrorCode::Timeout`], and the action goes on (`ngteamsctl calls` shows
/// where the call stands).
pub const CALL_ANSWER: std::time::Duration = std::time::Duration::from_secs(60);

/// How long the app takes at most to answer a calendar read (`calendar`, `calendar show`): one read of the service
/// takes up to the transport's 30 s, and up to twice that and a throttled service's wait (at most 30 s) more when it
/// is tried again (a token renewed, or the service throttling); a range over 62 days is read 62 days at a time. Past
/// it the app answers [`ErrorCode::Timeout`]. An occurrence's series read in `calendar show` gets what is left of it,
/// and when that runs out the event is still told, as part of a series.
pub const CALENDAR_ANSWER: std::time::Duration = std::time::Duration::from_secs(90);

/// What `open-link` and the hand-off launch tell when the app answers a link with its window's state: a link the app
/// does not open, only its window shown.
pub const LINK_NOT_OPENED: &str = "that link isn't a Teams link the app opens: its window is shown";

/// How long the app takes at most to answer a calendar write (`calendar respond`, `create`, `cancel`): the event's
/// read whole first ([`CALENDAR_ANSWER`]), then the write, one attempt and one more after a token renewed or a short
/// throttle ([`WRITE_ANSWER`]). Past it the app answers [`ErrorCode::Timeout`], and the write may still go out
/// ([`UNANSWERED_EVENT_WRITE`]).
pub const EVENT_WRITE_ANSWER: std::time::Duration = std::time::Duration::from_secs(180);

/// What to do about a calendar write whose outcome isn't known: it may have been saved, so the calendar is read before
/// it is written again.
pub const UNANSWERED_EVENT_WRITE: &str = "`ngteamsctl calendar` and `ngteamsctl calendar show <id>` show what the \
                                          calendar holds: look there before writing it again";

/// How long the app takes at most to answer a `download`: the files are read and written one after the other, a big
/// file at the speed of the network. Past it the app answers [`ErrorCode::Timeout`], and the download continues to
/// its end in the app, also with the files after the one it reads then.
pub const DOWNLOAD_ANSWER: std::time::Duration = std::time::Duration::from_secs(3600);

/// What to do about a write whose answer didn't come in time: it may still go out, so it is looked for before it is
/// written again.
pub const UNANSWERED_WRITE: &str = "`ngteamsctl events --follow --kind outbox` shows its row as it changes, and \
                                    `ngteamsctl messages <chat>` what the chat holds: look there before writing it \
                                    again";

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's `skip_serializing_if` passes a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// A request with its id and the account it addresses: one line from the client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestLine {
    /// Pairs the response with the request; a client numbers its requests from 1.
    pub id: u64,
    /// The account addressed, by UPN (an own server's: `<server>/<UPN>`, or its bare UPN while no other account has
    /// it), MRI or index; the shown account (or the call's) without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(flatten)]
    pub request: Request,
}

/// What a client asks, by its `cmd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// The first exchange: the client's protocol version and its own version.
    Hello { protocol: u32, client: String },
    /// The app's accounts with their engines' state, the window, and the call up.
    Status,
    /// The app's accounts.
    Accounts,
    /// The account's chats, the most recent first.
    Chats {
        /// Only the chats with unread messages.
        #[serde(default)]
        unread_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// A chat's or a channel's messages, the newest first. A channel is synced from the service first, as the app
    /// syncs it when it opens. When the store holds too few, older history is loaded from the service, as the chat
    /// view loads it on a scroll back.
    Messages {
        chat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Only the messages before this message id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// Only the messages that arrived at this time or later, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i64>,
        /// Only the messages that arrived before this time, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
    /// The unread counts the badge shows: per chat and the account's total.
    Unread,
    /// The account's teams and their channels, as the Teams list shows them.
    Teams,
    /// One thread of a channel: a post and its replies, the newest first. The channel is synced first, as for
    /// `messages`. A reply's id names the thread of its post. `before` pages back from one of its messages, from the
    /// store without a sync.
    Thread {
        channel: String,
        post: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    /// What the app's search finds for the query on one of its tabs ([`search`]): the messages of the store and the
    /// service by default.
    Search {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Only the messages that arrived (the files changed) at this time or later, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i64>,
        /// Only the messages that arrived (the files changed) before this time, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
        /// The tab (`search --kind`); the messages when it is absent.
        #[serde(default, skip_serializing_if = "SearchTab::is_messages")]
        tab: SearchTab,
    },
    /// A chat's members.
    Members { chat: String },
    /// The account's activity feed, the newest first, as the Activity pane lists it.
    Activity {
        /// Only the items one of the pane's chips keeps, by its key (`unread`, `mentions`, `reactions`,
        /// `missed-calls`, `replies`, `voicemail`, `apps`); all of them without it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        /// Only the items whose title, preview or place holds these words, as the pane's search finds them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Only the items of this time or later, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i64>,
        /// Only the items before this time, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
    /// Show, hide (to the tray), toggle or focus the main window.
    Window { op: WindowOp },
    /// Open a view in the window.
    Open { target: OpenTarget },
    /// Show another account in the window.
    SwitchAccount { to: String },
    /// What the window shows.
    UiState,
    /// Dispatch a registered `teams_ui::` action to the main window, by its full or unique short name.
    Action { name: String },
    /// The registered `teams_ui::` actions.
    ActionList,
    /// Turn the connection into an event stream.
    Subscribe {
        #[serde(default)]
        filter: EventFilter,
    },
    /// Bring the window to the front (a second launch hands off with it).
    Activate,
    /// Send text (line breaks kept) to a chat, a channel (a new post), or a channel post's thread: by
    /// `<channel>;messageid=<post>` or with `reply_to` (a post's id or a reply's). The text is plain, or markdown
    /// with `markdown`, with the `mentions` at their `@<name>` ([`compose`]).
    ///
    /// Each write answers with its outbox row as its first attempt left it ([`WRITE_ANSWER`] at most), or with `wait`
    /// once the row settled: sent, failed, or `unknown` (it may have arrived, and only a `resend` sends it again);
    /// [`WRITE_WAIT`] more at most. A `mark_read` with nothing to mark answers `done`. Past either bound the answer
    /// is [`ErrorCode::Timeout`], and the write may still go out ([`UNANSWERED_WRITE`]).
    Send {
        chat: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        markdown: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<Mention>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Replace the text of one of the account's messages, its text made as a `send`'s.
    Edit {
        chat: String,
        message: String,
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        markdown: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<Mention>,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Delete one of the account's messages.
    Delete {
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Add a reaction to a message.
    React {
        chat: String,
        message: String,
        reaction: String,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Take the account's reaction off a message.
    Unreact {
        chat: String,
        message: String,
        reaction: String,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Mark a chat read up to its latest message.
    MarkRead {
        chat: String,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Start a chat with these people (UPNs or MRIs). A group chat gets the name `topic` when one is given, as New
    /// message's "Add group name" names it; a 1:1 chat takes no name.
    NewChat {
        people: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        topic: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Name a group chat, as "Name group chat" does; an empty name takes the name off.
    RenameChat {
        chat: String,
        name: String,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Add people to a group chat (each as [`Request::Person`] names them), as "Add people" does: they see as much of
    /// the chat's history as `history` says.
    AddPeople {
        chat: String,
        people: Vec<String>,
        #[serde(default)]
        history: SharedHistory,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Mark a chat unread, as the chat list's "Mark as unread" does; from the message `from` on, as a message's
    /// "Mark as unread" does.
    MarkUnread {
        chat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Mark an item of the activity feed read (or `unread`), by its id as `activity` lists it.
    ActivityRead {
        item: String,
        #[serde(default, skip_serializing_if = "is_false")]
        unread: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Mark every item of the activity feed read, as the Activity pane's "Mark all as read" does.
    ActivityAllRead {
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// Send an outbox row again.
    Resend {
        row: i64,
        #[serde(default, skip_serializing_if = "is_false")]
        wait: bool,
    },
    /// The account's reported status and its manual choice.
    GetStatus,
    /// Choose the account's status, as its status menu does.
    SetStatus { status: StatusChoice },
    /// Catch the account up with the service.
    Sync,
    /// The invitation that rings and the call up.
    Calls,
    /// Call a chat: its other member, or a group chat's members.
    Call { chat: String },
    /// Answer the invitation that rings.
    Answer,
    /// Decline the invitation that rings.
    Decline,
    /// Leave the call up.
    HangUp,
    /// Turn the microphone on or off in the call up.
    Mute { op: Toggle },
    /// Turn the camera on or off in the call up.
    Camera { op: Toggle },
    /// The timings of the camera loop: its newest window ([`camera`]).
    CameraStats,
    /// Join the running call of a group chat.
    Join { chat: String },
    /// The account's calendar between two local dates (`YYYY-MM-DD`, both included); today without them.
    Calendar {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// One calendar event, by its id (named `event`: the line's own `id` pairs it with its answer).
    CalendarEvent { event: String },
    /// Open a meeting's prejoin, or join it at once (`now`).
    JoinMeeting {
        event: String,
        #[serde(default)]
        now: bool,
    },
    /// Answer the invitation of event `event` as the event card's buttons do: its whole series with `series` (the
    /// series' master answered), told to the organizer with `note` unless `no_send`.
    RespondEvent {
        event: String,
        answer: RsvpChoice,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        no_send: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        series: bool,
    },
    /// Create an event as the New event form saves it.
    CreateEvent(Box<NewEvent>),
    /// Cancel the account's own event `event` as its card's Cancel does (its whole series with `series`), `note` sent
    /// with the cancellation.
    CancelEvent {
        event: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        series: bool,
    },
    /// Turn event `event`'s reminder or its meeting started notification on, off or to the other state, as its card's
    /// Reminder and Meeting started switches do: the reminder of its whole series with `series`.
    SetEventAlert {
        event: String,
        alert: EventAlert,
        op: Toggle,
        #[serde(default, skip_serializing_if = "is_false")]
        series: bool,
    },
    /// Open a Teams link (a meeting's join link, or a chat's, a channel's or a message's link) as the app would.
    OpenLink { url: String },
    /// Save attachments of a message in the folder `dir` (an absolute path), each file by the name it has in the
    /// message. The app reads them as the chat view reads them, so the client gets no token.
    ///
    /// `name` or `index` (as `messages` lists them) selects one attachment, `all` selects all of them. Without one, the
    /// message's only attachment is saved. A file that is in `dir` already is replaced only with `force`.
    Download {
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        #[serde(default, skip_serializing_if = "is_false")]
        all: bool,
        dir: String,
        #[serde(default, skip_serializing_if = "is_false")]
        force: bool,
    },
    /// The people the people search finds for `query` (a name, an email or a UPN), as its People tab lists them.
    People {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// One person's profile card: by MRI, UPN, email or a name only one person has ([`people`]).
    Person { who: String },
    /// The presence of these people (each as [`Request::Person`] names them), as the presence badges read it; at most
    /// [`PRESENCE_MOST`].
    Presence { people: Vec<String> },
    /// The recap of a meeting, named by its calendar event or by its chat (one of the two), as the Recap tab shows it.
    Recap {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
    },
    /// The transcripts of a meeting named as [`Request::Recap`] names it: each part's, or only part `part` (from 1).
    Transcript {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<u32>,
    },
    /// What a chat's or a channel's Shared tab lists ([`shared`]): the files and links of its stored messages, the
    /// newest first.
    Shared {
        chat: String,
        /// The tab's pill; files and links when it is absent.
        #[serde(default, skip_serializing_if = "SharedPick::is_all")]
        pick: SharedPick,
        /// Only the items whose name or link holds these words, as the tab's keyword box finds them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Only the items shared at this time or later, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i64>,
        /// Only the items shared before this time, in ms since the epoch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<i64>,
    },
}

/// How much of a group chat's history the people [`Request::AddPeople`] adds see, as "Add people" offers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedHistory {
    /// "Don't include chat history", the default.
    #[default]
    None,
    /// "Include history from the past number of days": this many days (at least 1).
    Days(u32),
    /// "Include all chat history".
    All,
}

/// How a calendar date is spelled on the wire and the command line.
pub const DATE_FORMAT: &str = "%Y-%m-%d";

/// How a local time of an event is spelled on the wire and the command line.
pub const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M";

/// A meeting's alert the event card switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventAlert {
    /// The account's reminder of the event.
    Reminder,
    /// The meeting started notification: the meeting's chat muted while it is off.
    MeetingStarted,
}

/// An answer to an invitation, as the event card's buttons give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RsvpChoice {
    Accept,
    Tentative,
    Decline,
}

/// How a new event repeats: the choices of the New event form's repeat drop-down, each from the start's day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatChoice {
    /// Every weekday (Mon - Fri).
    Weekdays,
    Daily,
    /// On the start's weekday.
    Weekly,
    /// On the start's week of the month.
    Monthly,
    /// On the start's date.
    Yearly,
}

/// A new event, with the fields of the New event form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEvent {
    #[serde(default)]
    pub subject: String,
    /// The local start ([`TIME_FORMAT`]); for an all-day event its first day ([`DATE_FORMAT`]).
    pub start: String,
    /// The local end ([`TIME_FORMAT`]); for an all-day event its last day, included ([`DATE_FORMAT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// How long it lasts, in minutes, instead of `end`; 30 without either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub all_day: bool,
    /// The required attendees' addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attendees: Vec<String>,
    /// The optional attendees' addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub optional: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Its text, plain: each line a paragraph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// A Teams meeting.
    #[serde(default, skip_serializing_if = "is_false")]
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<RepeatChoice>,
    /// The series' last day ([`DATE_FORMAT`]); it never ends without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// The longest event [`event_times`] takes, in days: a year.
const LONGEST_EVENT_DAYS: i64 = 366;

/// A new event's local start and end, and the last day of its series, read from `event` (see [`NewEvent`]): an
/// all-day event from the midnight of its first day to the one after its last.
///
/// # Errors
/// [`ErrorCode::BadRequest`] for a time or date that doesn't read, an end not after the start (a last day before the
/// first for an all-day event), an end past the calendar's last day, a length of more than [`LONGEST_EVENT_DAYS`] days,
/// minutes for an all-day event, or a last day of a series before its start or without a repeat.
pub fn event_times(
    event: &NewEvent,
) -> Result<(chrono::NaiveDateTime, chrono::NaiveDateTime, Option<chrono::NaiveDate>), CtlError> {
    let bad = |message: String| CtlError::new(ErrorCode::BadRequest, message);
    let date = |text: &str| {
        chrono::NaiveDate::parse_from_str(text.trim(), DATE_FORMAT)
            .map_err(|_| bad(format!("{text:?} isn't a date (YYYY-MM-DD)")))
    };
    let time = |text: &str| {
        chrono::NaiveDateTime::parse_from_str(text.trim(), TIME_FORMAT)
            .map_err(|_| bad(format!("{text:?} isn't a local time (YYYY-MM-DDTHH:MM)")))
    };
    let (start, end) = if event.all_day {
        if event.minutes.is_some() {
            return Err(bad("an all-day event takes days, not minutes".to_owned()));
        }
        let first = date(&event.start)?;
        let last = event.end.as_deref().map(date).transpose()?.unwrap_or(first);
        if last < first {
            return Err(bad(format!("the last day ({last}) is before the first day ({first})")));
        }
        let after = last
            .succ_opt()
            .ok_or_else(|| bad(format!("{last} is the calendar's last day")))?;
        (
            first.and_time(chrono::NaiveTime::MIN),
            after.and_time(chrono::NaiveTime::MIN),
        )
    } else {
        let start = time(&event.start)?;
        let end = match (&event.end, event.minutes) {
            (Some(end), _) => time(end)?,
            (None, minutes) => start
                .checked_add_signed(chrono::TimeDelta::minutes(i64::from(minutes.unwrap_or(30))))
                .ok_or_else(|| bad("the event ends after the calendar's last day".to_owned()))?,
        };
        (start, end)
    };
    if end <= start {
        let (end, start) = (end.format(TIME_FORMAT), start.format(TIME_FORMAT));
        return Err(bad(format!("the event's end ({end}) isn't after its start ({start})")));
    }
    if end - start > chrono::TimeDelta::days(LONGEST_EVENT_DAYS) {
        return Err(bad(format!("the event lasts more than {LONGEST_EVENT_DAYS} days")));
    }
    let until = event.until.as_deref().map(date).transpose()?;
    match until {
        Some(_) if event.repeat.is_none() => Err(bad("a last day needs a repeat".to_owned())),
        Some(until) if until < start.date() => Err(bad(format!(
            "the series' last day ({until}) is before its start ({})",
            start.date()
        ))),
        _ => Ok((start, end, until)),
    }
}

/// The window [`Request::Calendar`] reads, in ms since the epoch: from the local midnight starting `from` to the one
/// ending `to`, both days included. Without `from` it starts `today`; without `to` it ends with its first day.
///
/// # Errors
/// [`ErrorCode::BadRequest`] for a date that isn't `YYYY-MM-DD`, or a `to` before the first day.
pub fn calendar_window(from: Option<&str>, to: Option<&str>, today: chrono::NaiveDate) -> Result<(i64, i64), CtlError> {
    let date = |text: &str| {
        chrono::NaiveDate::parse_from_str(text.trim(), DATE_FORMAT)
            .map_err(|_| CtlError::new(ErrorCode::BadRequest, format!("{text:?} isn't a date (YYYY-MM-DD)")))
    };
    let first = from.map(date).transpose()?.unwrap_or(today);
    let last = to.map(date).transpose()?.unwrap_or(first);
    if last < first {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("the calendar's last day ({last}) is before its first ({first})"),
        ));
    }
    let Some(after) = last.succ_opt() else {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("{last} is the calendar's last day"),
        ));
    };
    Ok((midnight_in(&chrono::Local, first), midnight_in(&chrono::Local, after)))
}

/// Today in the local time zone, as [`calendar_window`] counts it.
#[must_use]
pub fn local_today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// The first instant of `date` in `zone`, in ms since the epoch: its midnight, the earlier one where a change of clock
/// repeats it. Where the clock skips midnight the day starts when it jumps, the first time on the clock that date has
/// (the next day's midnight when the whole date is skipped).
#[must_use]
pub fn midnight_in<Tz: chrono::TimeZone>(zone: &Tz, date: chrono::NaiveDate) -> i64 {
    use chrono::Offset as _;
    let midnight = date.and_time(chrono::NaiveTime::MIN);
    if let Some(time) = zone.from_local_datetime(&midnight).earliest() {
        return time.timestamp_millis();
    }
    // the jump is at midnight on the clock before it: the offset a day earlier, before the change
    let as_utc = midnight.and_utc().timestamp_millis();
    midnight
        .checked_sub_signed(chrono::TimeDelta::days(1))
        .map_or(as_utc, |day_before| {
            let before = zone.offset_from_utc_datetime(&day_before).fix();
            as_utc - i64::from(before.local_minus_utc()) * 1000
        })
}

/// What [`Request::Window`] does to the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowOp {
    Show,
    /// To the tray; refused ([`ErrorCode::NoTray`]) without a tray item, since closing would quit the app.
    Hide,
    Toggle,
    Focus,
}

/// The view [`Request::Open`] opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum OpenTarget {
    /// A chat, by id or title.
    Chat {
        chat: String,
    },
    /// A channel, by id or name.
    Channel {
        channel: String,
    },
    Calendar,
    /// The Activity pane.
    Activity,
    /// The settings, at a page of them.
    Settings {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<String>,
    },
    /// The search results of a query.
    Search {
        query: String,
    },
}

/// A switch set on, off, or to the other state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Toggle {
    On,
    Off,
    Toggle,
}

/// The status menu's choices; `reset` hands the status back to the app's idle policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusChoice {
    Available,
    Busy,
    Dnd,
    Away,
    Reset,
}

/// The status the account's user chose: `automatic` while the idle policy decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualStatus {
    Automatic,
    Available,
    Busy,
    Dnd,
    Away,
}

/// One response line: the request's id, and its answer or its error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseLine {
    pub id: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

/// A request's answer or its error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(Response),
    Error(CtlError),
}

/// A request's answer, by its `kind`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Response {
    Hello(Hello),
    Status(AppStatus),
    Accounts {
        accounts: Vec<AccountRow>,
    },
    Chats {
        chats: Vec<ChatRow>,
    },
    Messages {
        messages: Vec<MessageRow>,
        /// For a channel read from its first page: whether its sync from the service worked. When it did not, the
        /// rows are what the store held.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        synced: Option<bool>,
        /// Why the answer has no older message. Absent when the answer stopped at its limit or at the line's cap
        /// (`cut`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<HistoryEnd>,
        /// Why the answer stopped while older messages remain: its limit or the line's cap. The client pages on from
        /// the last row with `before`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cut: Option<Cut>,
    },
    Unread(Unread),
    Teams {
        teams: Vec<TeamRow>,
    },
    /// The tab `tab` of the search's results: its rows, and the others empty.
    Search {
        messages: Vec<MessageRow>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        people: Vec<PeopleRow>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<FileRow>,
        #[serde(default, skip_serializing_if = "SearchTab::is_messages")]
        tab: SearchTab,
        /// Why the service's part is missing; absent when the service answered.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service: Option<ServiceGap>,
    },
    Members {
        members: Vec<MemberRow>,
    },
    Activity {
        items: Vec<ActivityRow>,
    },
    UiState(UiState),
    /// The action was handed to the window; GPUI runs it later.
    Dispatched {
        action: String,
    },
    Actions {
        actions: Vec<String>,
    },
    /// Event lines follow.
    Subscribed,
    /// Done, with nothing to tell.
    Done,
    Outbox(OutboxRow),
    OwnStatus(OwnStatus),
    Synced(SyncReport),
    Calls {
        calls: Vec<CallRow>,
    },
    Call(CallRow),
    /// The newest window of the camera loop; none before a camera ran for a window in a call.
    CameraStats {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stats: Option<CameraStats>,
    },
    Calendar {
        events: Vec<CalendarRow>,
    },
    CalendarEvent(Box<CalendarRow>),
    /// A calendar write that the engine confirmed.
    EventWritten(EventWritten),
    /// The files a `download` saved, in the order of the message.
    Downloaded {
        files: Vec<SavedFile>,
    },
    People {
        people: Vec<PeopleRow>,
    },
    /// Boxed: a card is far bigger than any other answer.
    Person(Box<PersonCard>),
    Presence {
        people: Vec<PresenceRow>,
    },
    Recap(Box<Recap>),
    Transcript(Box<Transcripts>),
    Shared(Box<Shared>),
}

/// The server's half of `hello`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// The app's version.
    pub app: String,
}

/// The app as `status` sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppStatus {
    pub app: String,
    pub accounts: Vec<AccountRow>,
    pub window: WindowState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<CallRow>,
}

/// Where the main window is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    Shown,
    /// Closed to the tray: the app runs on.
    Tray,
    /// Closed, with no tray item (a call window may keep the app running).
    Closed,
}

/// One of the app's accounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRow {
    /// Its place in the app's accounts, from 0: what `--account <index>` names.
    pub index: u32,
    pub upn: String,
    /// Its own server's origin; absent for a Microsoft 365 account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    pub mri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The account the window shows.
    pub shown: bool,
    /// Its engine's state, as the app names it.
    pub state: String,
}

/// A chat in the chat list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRow {
    pub id: String,
    /// As the chat list shows it: the topic, otherwise the other members' names.
    pub title: String,
    /// What it is (one-to-one, group, meeting, channel, …), as the app names it.
    pub chat_type: String,
    pub unread: u64,
    /// When its last message came (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<i64>,
    /// Its last message as plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// Why a `messages` or `thread` answer holds no older message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryEnd {
    /// The last row is the first message: of the chat or channel (the store holds its whole history), or of the thread
    /// (its post).
    Beginning,
    /// The store holds no older message, but the service can hold more: its load failed, took longer than
    /// [`HISTORY_LOAD`], read its 20 pages, or the conversation was never synced.
    Store,
    /// The next older message arrived before the request's `since`.
    Since,
}

/// Why a `messages`, `thread` or `shared` answer stopped while older rows remain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cut {
    /// The request's limit was reached. A `shared` answer can hold fewer rows: its page ends on a whole time.
    Limit,
    /// The next row does not fit on the answer's line ([`crate::codec::MAX_LINE`]).
    Line,
}

/// A team in the Teams list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRow {
    /// Its id: its general channel's.
    pub id: String,
    pub name: String,
    /// Archived: read-only for everyone.
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    /// Its channels in the order of the list, the general one first.
    pub channels: Vec<ChannelRow>,
}

/// A channel of a team.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelRow {
    /// Its id: what `messages`, `thread` and `open channel` take.
    pub id: String,
    pub name: String,
    /// `<team> > <channel>`: a name that `messages`, `thread` and `open channel` also take.
    pub title: String,
    /// The team's general channel.
    #[serde(default, skip_serializing_if = "is_false")]
    pub general: bool,
    /// Who it is for: `standard`, `private` or `shared`.
    pub channel_type: String,
    /// Not in the account's channel list.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
}

/// A chat named by id and title: an ambiguous title's candidates. For an ambiguous person, the id is a person's MRI
/// and the title their name and address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRef {
    pub id: String,
    pub title: String,
}

/// A message as plain text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a flag of its own the message carries: edited, deleted, sent by the account"
)]
pub struct MessageRow {
    pub id: String,
    pub chat: String,
    /// The sender's MRI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    /// When it arrived (ms).
    pub at: i64,
    /// Its text; a card's is the text on its cards, one line for each text, fact or button.
    pub text: String,
    /// It carries cards: each card message (also one whose cards cannot be read), or a text message with a link's app
    /// cards. Left out when `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub card: bool,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub from_me: bool,
    #[serde(default)]
    pub mentions_me: bool,
    /// The files and pictures it carries: its shared files in their order, then the pictures in its text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRow>,
    /// In a channel, a reply's post: the id of the post its thread starts with. Absent for a post and in a chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<String>,
    /// In a channel, a post's replies that the store holds. Absent for a reply and in a chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replies: Option<u32>,
    /// A channel post's subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The email that a channel post came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<EmailRow>,
    /// The sender is a bot, an app or a service (`28:`), not a person. Left out when `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bot: bool,
    /// The app shows Teams' "App" mark beside the sender's name: an outgoing webhook's reply. Left out when `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub app: bool,
    /// A line that Teams says in the chat (a call that started, ended or was missed, people added, left or removed, a
    /// new chat name), not a message that someone wrote. Its text is the line. Left out when `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub system: bool,
    /// Its reactions as the chat shows them under it: each kind with how many gave it, in the order first given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<ReactionRow>,
    /// What a tenant's policy did to it, in the words of Teams over its text ("This message was blocked.").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// The previews of the links it carries, as the cards under its text, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRow>,
    /// A search hit's source. Absent outside `search`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<HitSource>,
    /// A search hit's place: its chat's title as the chat list names it, or `<team> > <channel>`. Absent outside
    /// `search`, and for a chat that neither the app nor the service names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The quotes, links, mentions and origin in its text ([`TextParts`]).
    #[serde(flatten)]
    pub parts: TextParts,
}

/// The email that a channel post came from, as the post's card names it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<EmailPerson>,
    /// Who sent it for `from`, when the email names another sender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<EmailPerson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<EmailPerson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<EmailPerson>,
    /// How many people it went to, the ones not named too.
    pub recipients: u32,
}

/// A sender or a recipient of an email: a name, an address or both.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailPerson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// The preview of a link that a message carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkRow {
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A file or a picture that a message carries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRow {
    /// Its place in the message's attachments, from 1: what `download --index` names.
    pub index: u32,
    /// Its name: what `download --name` selects. A picture is `image-<index>`. Where the file is saved, its name made
    /// safe and different from the others of the download, is [`SavedFile::path`].
    pub name: String,
    pub kind: AttachmentKind,
    /// The type of a file, as the app names it (`pdf`, `word`, `image`, `video`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_type: Option<String>,
}

/// What an attachment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// A shared file: on SharePoint or OneDrive, or on an own server.
    File,
    /// A picture in the message's text (on AMS, or on an own server's media service).
    Picture,
}

/// A file that `download` saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFile {
    /// Its place in the message's attachments, from 1.
    pub index: u32,
    /// The attachment's name.
    pub name: String,
    /// Where the app saved it.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
}

/// The badge's unread counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unread {
    pub total: u64,
    /// The chats with unread messages.
    pub chats: Vec<UnreadRow>,
}

/// One chat's unread count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadRow {
    pub chat: String,
    pub title: String,
    pub count: u64,
}

/// A chat's member.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRow {
    pub mri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its role in the chat, as the service names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// An item of the activity feed, as the Activity pane shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityRow {
    /// The feed message's id (the newest one's, for reactions folded into one item).
    pub id: String,
    /// What it tells (`mention`, `everyone`, `reaction`, `reply`, `missed-call`, `meeting-updated`, `app`, …), as the
    /// app names it.
    pub kind: String,
    /// As the pane titles it: "Lab B +1 reacted to your message".
    pub title: String,
    /// The message's text as the service previews it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// Where it happened, as the pane's third line says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// The chat or channel it opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// The message it opens at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// When it happened (ms).
    pub at: i64,
    pub read: bool,
}

/// What the window shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiState {
    /// The UPN of the account shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    pub view: View,
    /// The chat or channel open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_title: Option<String>,
    pub window: WindowState,
    pub call_window: bool,
    /// The list pane shows the Activity pane (left of the main view).
    #[serde(default, skip_serializing_if = "is_false")]
    pub activity: bool,
}

/// The window's main view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Chat,
    Channel,
    Calendar,
    Settings,
    Teams,
    Search,
    /// Another view of the app's (activity, sign-in, …).
    Other,
}

/// An outbox row: one write and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxRow {
    pub id: i64,
    /// The write it is (send, edit, delete, reaction, …), as the app names it.
    pub write: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    pub state: OutboxState,
    /// The service's id for the message, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Why the last attempt didn't send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where an outbox row stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxState {
    /// Waiting for its first attempt or a retry.
    Queued,
    Sent,
    /// Refused, for good: nothing more is tried without a resend.
    Failed,
    /// An attempt began and whether it arrived isn't known yet: the outbox checks, never resends blindly.
    Unknown,
}

/// The account's own status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnStatus {
    /// The availability reported for the account, as the app names it.
    pub reported: String,
    pub manual: ManualStatus,
}

/// What a catch-up did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncReport {
    pub conversations: u64,
    pub messages: u64,
    /// Conversations that couldn't be synced (synced again by a later catch-up).
    pub failed: u64,
    /// Conversations the account can't read.
    pub unreadable: u64,
    /// Nothing failed that trying again soon may change.
    pub caught_up: bool,
}

/// An invitation that rings, or a call up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRow {
    pub id: String,
    /// The UPN of the account it rings at or is up on.
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// Its state, as the app names it.
    pub state: String,
    /// An invitation that rings here, not answered yet.
    #[serde(default)]
    pub ringing: bool,
    /// Who calls, when it rings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub camera: bool,
}

/// A calendar event.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a flag of its own the event carries: all day, cancelled, a Teams meeting, joinable"
)]
pub struct CalendarRow {
    pub id: String,
    pub subject: String,
    /// When it starts and ends (ms), a time with no offset taken as local.
    pub start: i64,
    pub end: i64,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub cancelled: bool,
    /// A Teams meeting.
    #[serde(default)]
    pub online: bool,
    /// It can be joined from the app.
    #[serde(default)]
    pub joinable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer: Option<String>,
    /// The fields below only `calendar show` fills, from the event read whole; a list leaves them out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer_address: Option<String>,
    /// The account's answer, as the event card says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<EventAnswer>,
    /// Who it invites (the organizer not among them), in the order the event names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attendees: Vec<AttendeeRow>,
    /// The Teams meeting's join link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_url: Option<String>,
    /// The id of the series it belongs to, which `calendar show` also takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    /// How the series repeats, in the scheduling form's words ("Occurs every Tuesday starting 10/27/2026").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<String>,
    /// Its text, plain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// A calendar write that the engine confirmed: what it did, and to which event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventWritten {
    pub action: EventAction,
    /// The event written: the one answered (a series' master for a whole series), cancelled or deleted, or the new
    /// one. Absent only for a new event whose answer didn't read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The new event's row, as `calendar` lists it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Box<CalendarRow>>,
}

/// What a calendar write did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventAction {
    Accepted,
    Tentative,
    Declined,
    Created,
    /// The meeting was cancelled: its attendees were told.
    Cancelled,
    /// The event was deleted, as its card's Delete or Remove from calendar does.
    Deleted,
    /// The event's reminder was turned on, 15 minutes before its start.
    ReminderOn,
    /// The event's reminder was turned off.
    ReminderOff,
    /// The meeting started notification was turned on: the meeting's chat unmuted.
    MeetingStartedOn,
    /// The meeting started notification was turned off: the meeting's chat muted.
    MeetingStartedOff,
}

/// Someone an event invites.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendeeRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default)]
    pub optional: bool,
    /// Their answer: only the organizer's copy of an event tells it, as the event card shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<EventAnswer>,
}

/// An answer to an invitation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventAnswer {
    /// The account organizes it.
    Organizer,
    Accepted,
    Tentative,
    Declined,
    NotResponded,
}

/// An error answer: its code and a message for a person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct CtlError {
    pub code: ErrorCode,
    pub message: String,
    /// An ambiguous chat's or person's candidates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<ChatRef>,
}

impl CtlError {
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            candidates: Vec::new(),
        }
    }
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// No account is the UPN, MRI or index given.
    UnknownAccount,
    /// No chat has the id or title given.
    UnknownChat,
    /// Several chats have the title given ([`CtlError::candidates`]).
    AmbiguousChat,
    /// Another call is up or rings.
    Busy,
    /// The app runs without calling.
    NoCalling,
    /// No call is up.
    NoCall,
    /// No invitation rings.
    NotRinging,
    /// No camera to turn on.
    NoVideo,
    /// The calendar event isn't a Teams meeting the app can join.
    NoMeeting,
    /// The calendar has no event of the id given.
    UnknownEvent,
    /// The app offers no such write for the event: a cancel of another organizer's or a channel's meeting that still
    /// stands (with a whole series, its master), an answer to an own, cancelled or unasked one, or a whole series
    /// for an event of none; or a call's microphone or camera while the account holds the call.
    NotOffered,
    /// The write went out, but its outcome isn't known: it may have been saved ([`UNANSWERED_EVENT_WRITE`]).
    OutcomeUnknown,
    /// No tray item to hide the window to.
    NoTray,
    /// The main window is closed.
    NoWindow,
    /// No registered action has the name given, or several do.
    UnknownAction,
    /// The read-only mode refuses writes.
    RefusedReadOnly,
    /// The account's engine stopped.
    Stopped,
    /// The answer didn't come in time.
    Timeout,
    /// The request didn't read: not JSON, no id, an unknown `cmd` or a missing field.
    BadRequest,
    /// The client speaks another protocol version.
    VersionMismatch,
    /// The engine refused or failed, as its message says.
    Engine,
    /// The message has no attachment of the name or index given, or several and none was selected.
    NoAttachment,
    /// A file of the name to save is in the folder already, and `force` was not given.
    FileExists,
    /// No person has the name or address given.
    UnknownPerson,
    /// Several people have the name given ([`CtlError::candidates`]).
    AmbiguousPerson,
    /// The chat isn't a group chat: a 1:1 chat, a meeting's chat or a channel takes no name and no added people.
    NotAGroupChat,
    /// The activity feed has no item of the id given.
    UnknownActivity,
}

impl ErrorCode {
    /// The code as the wire spells it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownAccount => "unknown_account",
            Self::UnknownChat => "unknown_chat",
            Self::AmbiguousChat => "ambiguous_chat",
            Self::Busy => "busy",
            Self::NoCalling => "no_calling",
            Self::NoCall => "no_call",
            Self::NotRinging => "not_ringing",
            Self::NoVideo => "no_video",
            Self::NoMeeting => "no_meeting",
            Self::UnknownEvent => "unknown_event",
            Self::NotOffered => "not_offered",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::NoTray => "no_tray",
            Self::NoWindow => "no_window",
            Self::UnknownAction => "unknown_action",
            Self::RefusedReadOnly => "refused_read_only",
            Self::Stopped => "stopped",
            Self::Timeout => "timeout",
            Self::BadRequest => "bad_request",
            Self::VersionMismatch => "version_mismatch",
            Self::Engine => "engine",
            Self::NoAttachment => "no_attachment",
            Self::FileExists => "file_exists",
            Self::UnknownPerson => "unknown_person",
            Self::AmbiguousPerson => "ambiguous_person",
            Self::NotAGroupChat => "not_a_group_chat",
            Self::UnknownActivity => "unknown_activity",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which events a subscriber wants: each filter set narrows the stream, none set lets every event through.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventFilter {
    /// Event kinds; one ending in `*` names every kind it starts (`message*`). Empty: every kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// Only this account's events (UPN, MRI or index).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Only this chat's events (id or title).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// Only a message, an edit or a typing from this person: by MRI, by display name in any case, or one of the app's
    /// accounts by UPN (anyone else's UPN is refused as a bad request).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Only messages and edits that mention the account.
    #[serde(default)]
    pub mentions_me: bool,
    /// A `reaction` event carries the message's current reactions.
    #[serde(default)]
    pub detail: bool,
    /// The minutes before a meeting's start at which `meeting_starting` fires; 5 and 0 when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leads: Vec<u32>,
}

impl EventFilter {
    /// Whether the filter's kinds let an event of `kind` through.
    #[must_use]
    pub fn wants_kind(&self, kind: &str) -> bool {
        self.kinds.is_empty()
            || self.kinds.iter().any(|wanted| match wanted.strip_suffix('*') {
                Some(prefix) => kind.starts_with(prefix),
                None => wanted == kind,
            })
    }
}

/// One event line: the event, the account it happened on, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventLine {
    /// The account's UPN; none for the stream's own events (`lagged`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// When the app saw it (ms).
    pub at: i64,
    #[serde(flatten)]
    pub event: CtlEvent,
}

/// What a message event came by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageSource {
    /// The push channel.
    Push,
    /// A read that brought the account up to date.
    CatchUp,
    /// A delivery the service made again.
    Replay,
}

/// Where the push channel is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Connected,
    /// Down, to be connected again.
    Disconnected,
    /// Down for good, until the app starts it again.
    Stopped,
}

/// A reaction on a message, with how many gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionRow {
    pub reaction: String,
    pub count: u64,
    /// The account gave it.
    #[serde(default)]
    pub mine: bool,
}

/// Someone in a call or its lobby.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonRow {
    pub mri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// What a `message` or `message_edited` event tells besides its text, as a `messages` row tells it ([`MessageRow`]),
/// with the title of its chat. Each field is left out when it is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRow {
    /// The chat's title as `chats` gives it; a channel's `<team> > <channel>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_title: Option<String>,
    /// It carries cards ([`MessageRow::card`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub card: bool,
    /// A line that Teams says in the chat ([`MessageRow::system`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub system: bool,
    /// The sender is a bot, an app or a service (`28:`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub bot: bool,
    /// The files and pictures it carries, as `download` names them ([`MessageRow::attachments`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRow>,
    /// In a channel, a reply's post: the id of the post its thread starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<String>,
    /// A channel post's subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The email that a channel post came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<EmailRow>,
    /// What a tenant's policy did to it ([`MessageRow::policy`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// The previews of the links it carries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkRow>,
}

/// An event, by its `event` kind. Each carries only what its source holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum CtlEvent {
    /// A new message: never older history, nor a catch-up or replay older than the notifier's cutoff.
    Message {
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender_name: Option<String>,
        text: String,
        from_me: bool,
        mentions_me: bool,
        source: MessageSource,
        /// The quotes, links, mentions and origin in its text ([`TextParts`]).
        #[serde(flatten)]
        parts: Box<TextParts>,
        /// What a `messages` row tells besides its text ([`EventRow`]).
        #[serde(flatten)]
        row: Box<EventRow>,
    },
    /// A message was edited: its new text and row, when the store holds the message.
    MessageEdited {
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sender_name: Option<String>,
        /// The new text; absent when the store does not hold the message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        from_me: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mentions_me: bool,
        #[serde(flatten)]
        parts: Box<TextParts>,
        #[serde(flatten)]
        row: Box<EventRow>,
    },
    MessageDeleted {
        chat: String,
        message: String,
    },
    /// A message's reactions changed; with `detail`, the reactions it has now.
    Reaction {
        chat: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reactions: Option<Vec<ReactionRow>>,
    },
    Typing {
        chat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        who: Option<String>,
        on: bool,
    },
    /// The account's read horizon in a chat moved.
    Read {
        chat: String,
    },
    ChatChanged {
        chat: String,
    },
    TeamsChanged,
    /// A chat's unread count or the account's total (its unread chats) changed: a line per chat whose count changed,
    /// or one without a chat (count 0) for the badge's first count.
    Unread {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
        count: u64,
        total: u64,
    },
    Presence {
        mri: String,
        availability: String,
    },
    /// The account's reported status changed (from the menu, ctl or the idle policy): `connecting`, `available`,
    /// `busy`, `do-not-disturb`, `away`, `not-set` (a status chosen whose report failed), `inactive` (idle), `halted`
    /// or `stopped`.
    OwnStatus {
        availability: String,
    },
    Outbox(OutboxRow),
    IncomingCall {
        call: String,
        caller: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caller_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
    },
    RingEnded {
        call: String,
        how: String,
    },
    Call {
        call: String,
        state: String,
        /// How it ended, once ended.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    CallParticipants {
        call: String,
        joined: Vec<PersonRow>,
        left: Vec<PersonRow>,
    },
    Lobby {
        call: String,
        waiting: Vec<PersonRow>,
    },
    Voicemail {
        call: String,
    },
    CallWindow {
        open: bool,
    },
    /// A meeting starts in `minutes` (a subscriber's lead).
    MeetingStarting {
        id: String,
        subject: String,
        start: i64,
        minutes: i64,
        joinable: bool,
    },
    Connection {
        state: Connection,
    },
    CaughtUp,
    CatchUpFailed {
        error: String,
    },
    EngineFailed {
        during: String,
        error: String,
    },
    SignedOut,
    AccountAdded,
    AccountRemoved,
    /// A desktop notification the app showed.
    Notification {
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chat: Option<String>,
    },
    /// The shown account, view, chat or window changed.
    Ui {
        state: UiState,
    },
    /// The subscriber fell behind: events were dropped, and the stream ends.
    Lagged,
}

impl CtlEvent {
    /// Every event kind, as the wire spells it.
    pub const KINDS: &[&str] = &[
        "message",
        "message_edited",
        "message_deleted",
        "reaction",
        "typing",
        "read",
        "chat_changed",
        "teams_changed",
        "unread",
        "presence",
        "own_status",
        "outbox",
        "incoming_call",
        "ring_ended",
        "call",
        "call_participants",
        "lobby",
        "voicemail",
        "call_window",
        "meeting_starting",
        "connection",
        "caught_up",
        "catch_up_failed",
        "engine_failed",
        "signed_out",
        "account_added",
        "account_removed",
        "notification",
        "ui",
        "lagged",
    ];

    /// The event's kind, as the wire spells it.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Message { .. } => "message",
            Self::MessageEdited { .. } => "message_edited",
            Self::MessageDeleted { .. } => "message_deleted",
            Self::Reaction { .. } => "reaction",
            Self::Typing { .. } => "typing",
            Self::Read { .. } => "read",
            Self::ChatChanged { .. } => "chat_changed",
            Self::TeamsChanged => "teams_changed",
            Self::Unread { .. } => "unread",
            Self::Presence { .. } => "presence",
            Self::OwnStatus { .. } => "own_status",
            Self::Outbox(_) => "outbox",
            Self::IncomingCall { .. } => "incoming_call",
            Self::RingEnded { .. } => "ring_ended",
            Self::Call { .. } => "call",
            Self::CallParticipants { .. } => "call_participants",
            Self::Lobby { .. } => "lobby",
            Self::Voicemail { .. } => "voicemail",
            Self::CallWindow { .. } => "call_window",
            Self::MeetingStarting { .. } => "meeting_starting",
            Self::Connection { .. } => "connection",
            Self::CaughtUp => "caught_up",
            Self::CatchUpFailed { .. } => "catch_up_failed",
            Self::EngineFailed { .. } => "engine_failed",
            Self::SignedOut => "signed_out",
            Self::AccountAdded => "account_added",
            Self::AccountRemoved => "account_removed",
            Self::Notification { .. } => "notification",
            Self::Ui { .. } => "ui",
            Self::Lagged => "lagged",
        }
    }
}
