//! `ngteamsctl`'s command line: its arguments, the socket they choose, the request each command asks, and the exit
//! code it ends with.
//!
//! - **The socket**: `--socket <path>`, otherwise `$NGTEAMS_CTL_SOCKET`, otherwise the mode's own path: a lab alias's
//!   (`--lab <alias>`), the read-only runner's (`--read-only`), or the personal app's ([`crate::path`]).
//! - **Output**: human-readable ([`crate::render`]): tables for chats and messages, one line per event. `--json`
//!   prints each response or event line as JSON instead.
//! - **Exit codes** ([`Exit`]): 0 on success, 1 on an error answer (or a stream that ended badly, or a write whose
//!   outbox row failed; with `--wait`, one not sent), 2 when no app runs on the socket or on a usage error, 3 when
//!   `wait` times out.
//! - **Writes** answer with their outbox row as its first attempt left it (the app answers within [`WRITE_ANSWER`]);
//!   `--wait` waits for it to settle: sent, failed, or `unknown` (it may have arrived), [`WRITE_WAIT`] more at most.
//!   `read` with nothing to mark, and `mark-unread` without `--from` on a chat that is unread already, answer done.
//!   The client waits a little past the app's bounds ([`answer_time`]); a write still unanswered then, or that the
//!   app timed out, may still go out, and the error says where to look. `send` and `edit` read their text from stdin
//!   when it is `-`. The chat admin writes ([`ChatAdminCommand`], [`ActivityCommand`]) name a group chat, add people
//!   to it, mark a chat unread and mark the activity feed.
//! - **Own status**: `status` alone is the app's; `status get` tells the account's reported status and the one
//!   chosen, `status set` chooses one as the status menu does. `sync` answers with what its catch-up did, the app
//!   answering within [`SYNC_ANSWER`].
//! - **Calls**: `calls` lists the call up and the invitation that rings; `call`, `join`, `answer`, `decline`,
//!   `hangup`, `mute` and `camera` answer with the call's row as the app shows it once the engine took the ask, the
//!   app answering within [`CALL_ANSWER`]. They default to the account ringing or in the call. `camera-stats`
//!   tells the timings of the camera loop in the newest window of 10 s.
//! - **Calendar**: `calendar` lists the account's events of today, or of the days `--from` and `--to` name;
//!   `calendar show <id>` one event read whole, as the event card shows it. `calendar respond`, `create`, `cancel`,
//!   `reminder` and `meeting-started` write the calendar as the event card and the New event form do, the app
//!   answering within [`EVENT_WRITE_ANSWER`];
//!   one still unanswered then may still go out ([`UNANSWERED_EVENT_WRITE`]). `join meeting <id>` opens a meeting's
//!   pre-join as the calendar's Join does, and with `--now` joins it as the pre-join's Join now does, answering with
//!   the call's row as `join` does.
//! - **Recaps**: `calendar recap <id>` and `recap <chat>` show a meeting's recap as its chat's Recap tab shows it,
//!   `calendar transcript <id>` and `transcript <chat>` its transcripts as timed lines with the speaker; the app
//!   answers within [`RECAP_ANSWER`]. A meeting that left nothing answers no parts, not an error.
//! - **Shared**: `shared <chat>` (also `files`) lists what the chat's Shared tab lists, the files and links of its
//!   stored messages; a file's row names the message and the index that `download` takes. The app answers within
//!   [`SHARED_ANSWER`].
//! - **Events**: `events --follow` prints every event the filters let through until the app closes the stream;
//!   without `--follow`, `events` prints the first one and exits. `wait <kind>` prints the first event of that kind
//!   whose JSON line matches `--match`, within `--timeout` (which the connect and the subscribe spend too). A kind
//!   that names no event kind is a usage error. A refused subscription is an error answer like any other. A
//!   `message` or `message_edited` event carries the fields of a `messages` row ([`crate::protocol::EventRow`]).
//! - **Cards**: a message's text is the text on its cards ([`crate::protocol::MessageRow::card`]); the table marks such
//!   a row `(card)`.
//! - **Channels**: `teams` lists the teams and their channels with their ids. `messages` takes a channel too, and
//!   `thread` reads one of its threads; the app syncs the channel first, within [`CHANNEL_SYNC`].
//! - **History**: `messages` loads older history from the service when the store holds too few, within
//!   [`HISTORY_LOAD`]. `--since` and `--until` ([`TimeArg`]) keep a time window, on `search` and `activity` too;
//!   on `search --kind people` they are a usage error.
//! - **Rows**: a `messages` row marks a bot's or an app's sender, a system line, a tenant policy's notice, its links'
//!   previews and its reactions, as the chat view shows them ([`crate::render`] for the table).
//! - **Downloads**: `messages` lists the attachments of each message. `download` asks the app to save them in the
//!   folder `--out` names (the current folder without it), sent as an absolute path. The app reads the files, so the
//!   client gets no token. `--name`, `--index` or `--all` selects them, and an existing file is replaced only with
//!   `--force`. The client waits for the answer past [`DOWNLOAD_ANSWER`].
//! - **Search**: `search` gives what the app's search gives: the store's and the service's messages (channels and
//!   messages older than the store too), each with its source and its place, or with `--kind people|files` the
//!   service's People or Files tab. A service that fails or answers later than [`SEARCH_ANSWER`] leaves the store's
//!   hits and a note.
//! - **People**: `people` lists whom the people search finds, `person` shows one person's profile card and
//!   `presence` the presence of people, each named by MRI, UPN, email or a name only one person has. The client waits
//!   past [`PEOPLE_ANSWER`] (and [`PRESENCE_WAIT`] more for `presence` and `person`).
//! - **Completions**: `completions bash|fish|zsh` prints that shell's completion script, and `events kinds` the event
//!   kinds, without asking the app.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, CommandFactory as _, Parser, Subcommand, ValueEnum};
use clap_complete::Generator as _;
use regex::Regex;

use crate::client::{Client, ClientError, Events, Refused, Timeouts};
use crate::path::{Env, Mode};
use crate::protocol::{
    CALENDAR_ANSWER, CALL_ANSWER, CHANNEL_SYNC, CtlEvent, DATE_FORMAT, DOWNLOAD_ANSWER, EVENT_WRITE_ANSWER, EventAlert,
    EventFilter, EventLine, HISTORY_LOAD, Mention, NewEvent, OpenTarget, OutboxState, Outcome, PEOPLE_ANSWER,
    PRESENCE_WAIT, RECAP_ANSWER, RepeatChoice, Request, Response, ResponseLine, RsvpChoice, SEARCH_ANSWER,
    SHARED_ANSWER, SYNC_ANSWER, SearchTab, StatusChoice, TEAMS_ANSWER, Toggle, UNANSWERED_EVENT_WRITE,
    UNANSWERED_WRITE, WRITE_ANSWER, WRITE_WAIT, WindowOp, event_times, mentions_placed, search_window,
};
use crate::render;

mod chat_admin;
mod people;
mod recap;
mod shared;

pub use chat_admin::{ActivityCommand, ActivityReadArgs, ChatAdminCommand};
pub use people::PeopleCommand;
pub use recap::{PartArg, RecapCommand};
pub use shared::{PickArg, SharedArgs};

#[derive(Debug, Parser)]
#[command(
    name = "ngteamsctl",
    version = teams_platform::VERSION,
    about = "Drive the running ngteams: read chats and messages, open views, and follow what happens."
)]
pub struct Cli {
    /// The account addressed, by UPN (an own server's: `<server>/<UPN>`, or its bare UPN while no other account has
    /// it), MRI or index (`ngteamsctl accounts`); the account the window shows by default.
    /// `events` and `wait`: only this account's events.
    #[arg(long, global = true, value_name = "UPN|MRI|INDEX")]
    pub account: Option<String>,
    /// Talk to the app of this lab alias (`scripts/run-lab.sh`).
    #[arg(long, global = true, value_name = "ALIAS", conflicts_with = "read_only")]
    pub lab: Option<String>,
    /// Talk to the read-only app (`scripts/run-personal-read-only.sh`).
    #[arg(long, global = true)]
    pub read_only: bool,
    /// The control socket to talk to, whatever the mode; `$NGTEAMS_CTL_SOCKET` when not given.
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    /// Print each response or event line as JSON, as the app sent it.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// The app's version, its accounts with their state, the window and the call up; `status get` and `status set`
    /// the account's own status.
    Status {
        #[command(subcommand)]
        command: Option<StatusCommand>,
    },
    /// Catch the account up with the service now, and print what the catch-up did.
    Sync,
    /// The app's accounts.
    Accounts,
    /// The account's chats, the most recent first.
    Chats {
        /// Only the chats with unread messages.
        #[arg(long)]
        unread: bool,
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
    },
    /// A chat's or a channel's messages, the newest first. A channel is synced first, as the app syncs it when it
    /// opens; each of its rows tells a post from a reply. When the store holds too few, the app loads older history
    /// from the service, as the chat view does on a scroll back. A card's text is the text on the card: each text,
    /// fact and button. A row marks a bot `(bot)` or an app `(app)`, a system line `(system)`, a tenant policy's
    /// notice `(policy: …)`, and gives the links' previews `<title url>` and the reactions `{kindxcount}` (`*`: the
    /// account's own). The text keeps its structure: a quote's lines start with `> `, under `> name wrote:` when it
    /// names its sender; a link is `text (url)`, a mention `@name`, list items `- ` or `1. `, table rows
    /// `| a | b |`, code in a fence.
    Messages {
        /// The chat's id or title, or the channel's id, `<team> > <channel>` or name (`ngteamsctl teams`).
        chat: String,
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
        /// Only the messages before this message id.
        #[arg(long, value_name = "MESSAGE")]
        before: Option<String>,
        #[command(flatten)]
        window: TimeWindow,
    },
    /// The account's teams and their channels with their ids, as the Teams list shows them.
    Teams,
    /// One thread of a channel: the post and its replies, the newest first. The channel is synced first,
    /// except for `--before`, which pages back from the store.
    Thread(ThreadArgs),
    /// Save files and pictures of a message in a folder, each by the name `messages` lists. The app reads them.
    Download(DownloadArgs),
    /// What a chat's or a channel's Shared tab lists: the files and links of its stored messages, the newest first.
    /// A file's row gives the message and the index that `download <chat> <message> --index N` takes.
    #[command(visible_alias = "files")]
    Shared(SharedArgs),
    /// The unread counts the badge shows: per chat and the total.
    Unread,
    /// What the app's search finds: the messages of the store and of the service (channels and older history too),
    /// or the people or files of the service's tabs.
    Search(SearchArgs),
    /// A chat's members.
    Members {
        /// The chat's id or title.
        chat: String,
    },
    /// The account's activity feed, the newest first, as the Activity pane lists it; `activity read` and
    /// `activity unread` mark its items.
    #[command(args_conflicts_with_subcommands = true)]
    Activity {
        #[command(subcommand)]
        command: Option<ActivityCommand>,
        /// Only the items one of the pane's chips keeps.
        #[arg(long, value_name = "CHIP", value_parser = [
            "all", "unread", "mentions", "reactions", "missed-calls", "replies", "voicemail", "apps",
        ])]
        filter: Option<String>,
        /// Only the items whose title, preview or place holds these words, as the pane's search finds them.
        #[arg(long, value_name = "WORDS")]
        search: Option<String>,
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
        #[command(flatten)]
        window: TimeWindow,
    },
    /// Show, hide (to the tray), toggle or focus the main window.
    Window {
        #[arg(value_enum)]
        op: WindowArg,
    },
    /// Open a view in the window.
    Open {
        #[command(subcommand)]
        target: OpenArg,
    },
    /// Open a Teams link as a click on it opens it: a meeting's join link (its pre-join), or a chat's, a channel's or a
    /// message's link. The same as `ngteams <url>` on a running app.
    OpenLink { url: String },
    /// The accounts the window shows.
    Account {
        #[command(subcommand)]
        command: AccountCommand,
    },
    /// What the window shows.
    Ui {
        #[command(subcommand)]
        command: UiCommand,
    },
    /// Dispatch one of the app's actions to its main window by its full or unique short name; `action list` lists
    /// them.
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Action {
        #[command(subcommand)]
        command: Option<ActionCommand>,
        /// The action's name (`teams_ui::ShowCalendar`, or `ShowCalendar` when only one action has it).
        #[arg(required = true)]
        name: Option<String>,
    },
    /// Bring the window to the front.
    Activate,
    /// The account's calendar events: today's, or those of the days `--from` and `--to` name; `calendar show <id>`
    /// one event; `recap` and `transcript` its meeting's recap; `respond`, `create` and `cancel` write the calendar.
    #[command(args_conflicts_with_subcommands = true)]
    Calendar {
        #[command(subcommand)]
        command: Option<CalendarCommand>,
        /// Today's events (what `calendar` alone lists).
        #[arg(long, conflicts_with_all = ["from", "to"])]
        today: bool,
        /// The first day (YYYY-MM-DD); today without it.
        #[arg(long, value_name = "DATE", value_parser = date)]
        from: Option<String>,
        /// The last day, included (YYYY-MM-DD); the first day without it.
        #[arg(long, value_name = "DATE", value_parser = date)]
        to: Option<String>,
    },
    #[command(flatten)]
    Write(WriteCommand),
    #[command(flatten)]
    ChatAdmin(ChatAdminCommand),
    #[command(flatten)]
    Call(CallCommand),
    #[command(flatten)]
    People(PeopleCommand),
    #[command(flatten)]
    Recap(RecapCommand),
    /// Print what happens in the app: with `--follow` every event the filters let through, otherwise the first one.
    /// `events kinds` lists the kinds. A `message` or `message_edited` event gives its text as `messages` does, with
    /// the chat's title, the attachments (`download` saves them) and a channel reply's post.
    #[command(args_conflicts_with_subcommands = true)]
    Events {
        #[command(subcommand)]
        command: Option<EventsCommand>,
        /// Go on until the app closes the stream.
        #[arg(long)]
        follow: bool,
        /// Only events of these kinds; `message*` names every kind it starts.
        #[arg(long = "kind", value_name = "KIND", value_delimiter = ',', value_parser = kind)]
        kinds: Vec<String>,
        #[command(flatten)]
        filter: FilterArgs,
    },
    /// Wait for the first event of a kind (and matching `--match`), print it and exit 0; exit 3 past `--timeout`.
    Wait {
        /// The event's kind; `message*` names every kind it starts.
        #[arg(value_parser = kind)]
        kind: String,
        /// A regular expression the event's JSON line must match.
        #[arg(long = "match", value_name = "REGEX")]
        pattern: Option<Regex>,
        /// Give up after this many seconds (fractions allowed).
        #[arg(long, value_name = "SECONDS", value_parser = seconds)]
        timeout: Option<Duration>,
        #[command(flatten)]
        filter: FilterArgs,
    },
    /// Print the shell's completion script for `ngteamsctl`, to source or put where the shell looks for it.
    Completions {
        #[arg(value_enum)]
        shell: ShellArg,
    },
}

/// The shells `completions` writes a script for.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ShellArg {
    Bash,
    Fish,
    Zsh,
}

/// The writes: each answers with its outbox row (exit 1 when it failed; with `--wait`, unless it was sent), `read`
/// with nothing to mark with done.
#[derive(Debug, Subcommand)]
pub enum WriteCommand {
    /// Send text to a chat, each line a paragraph; to a channel, a new post or a reply in a post's thread. The text
    /// is plain, or markdown with `--markdown`; `--mention` makes each `@<name>` in it a mention.
    Send {
        /// The chat's id or title; a channel's id or `<team> > <channel>`; a thread as `<channel>;messageid=<post>`.
        chat: String,
        /// The text; `-` reads it from stdin.
        text: String,
        /// Reply in the thread of this post of the channel (a reply's id names its post).
        #[arg(long, value_name = "POST")]
        reply_to: Option<String>,
        #[command(flatten)]
        rich: RichArgs,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Replace the text of one of the account's messages (its quote of another message kept), made as `send` makes
    /// it.
    Edit {
        /// The chat's id or title.
        chat: String,
        /// The message's id.
        message: String,
        /// The new text; `-` reads it from stdin.
        text: String,
        #[command(flatten)]
        rich: RichArgs,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Delete one of the account's messages.
    Delete {
        /// The chat's id or title.
        chat: String,
        /// The message's id.
        message: String,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// React to a message.
    React {
        /// The chat's id or title.
        chat: String,
        /// The message's id.
        message: String,
        /// The reaction's key: like, heart, laugh, surprised, sad, angry, …
        reaction: String,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Take the account's reaction off a message.
    Unreact {
        /// The chat's id or title.
        chat: String,
        /// The message's id.
        message: String,
        /// The reaction's key.
        reaction: String,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Mark a chat read up to its latest message.
    Read {
        /// The chat's id or title.
        chat: String,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Start a chat: the 1:1 chat with one person, a new group chat with more.
    NewChat {
        /// The people, by MRI or UPN.
        #[arg(required = true, num_args = 1..)]
        people: Vec<String>,
        /// The group chat's name, as New message's "Add group name" gives it (a 1:1 chat takes none).
        #[arg(long, value_name = "NAME")]
        topic: Option<String>,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Send an outbox row again (a write that failed).
    Resend {
        /// The row's id, as a write's answer or an `outbox` event names it.
        row: i64,
        #[command(flatten)]
        wait: WaitArg,
    },
}

impl WriteCommand {
    /// Whether it waits for its row to settle.
    #[must_use]
    pub fn waits(&self) -> bool {
        match self {
            Self::Send { wait, .. }
            | Self::Edit { wait, .. }
            | Self::Delete { wait, .. }
            | Self::React { wait, .. }
            | Self::Unreact { wait, .. }
            | Self::Read { wait, .. }
            | Self::NewChat { wait, .. }
            | Self::Resend { wait, .. } => wait.wait,
        }
    }
}

/// The call commands: each asked as the call buttons ask it, of the account `--account` names, otherwise the one
/// ringing or in the call, otherwise the one the window shows; each but `calls` answers with the call's row.
#[derive(Debug, Subcommand)]
pub enum CallCommand {
    /// The call up and the invitation that rings, of every account (only `--account`'s with it).
    Calls,
    /// Call a chat: a 1:1 chat's other member, a group chat's members.
    Call {
        /// The chat's id or title.
        chat: String,
    },
    /// Answer the invitation that rings.
    Answer,
    /// Decline the invitation that rings.
    Decline,
    /// Leave the call up (or cancel it while it rings at its callees).
    Hangup,
    /// Join the running call of a group chat; `join meeting <event>` a calendar event's meeting.
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Join {
        #[command(subcommand)]
        command: Option<JoinCommand>,
        /// The chat's id or title.
        #[arg(required = true)]
        chat: Option<String>,
    },
    /// Mute the microphone in the call up (`on`), unmute it (`off`), or the other way round (`toggle`).
    Mute {
        #[arg(value_enum)]
        op: ToggleArg,
    },
    /// Turn the camera on or off in the call up, or the other way round (`toggle`).
    Camera {
        #[arg(value_enum)]
        op: ToggleArg,
    },
    /// The timings of the camera loop in the newest window of 10 s: each stage of a frame, and the CPU time of the
    /// camera and model threads.
    CameraStats,
}

/// `join meeting`.
#[derive(Debug, Subcommand)]
pub enum JoinCommand {
    /// A calendar event's meeting: its pre-join opened, as the calendar's Join opens it; with `--now`, joined at once
    /// as the pre-join's Join now joins it (the microphone on, the camera off, the devices the settings chose).
    Meeting {
        /// The event's id, as `calendar` lists it.
        event: String,
        /// Join at once rather than open the pre-join.
        #[arg(long)]
        now: bool,
    },
}

/// `calendar show`, `recap`, `transcript`, `respond`, `create`, `cancel`, `reminder` and `meeting-started`.
#[derive(Debug, Subcommand)]
pub enum CalendarCommand {
    /// One event, by its id as `calendar` lists it, read whole as the event card shows it: the organizer and your
    /// answer, how its series repeats, its join link, its text, who it invites (optional ones marked) and, on your own
    /// meeting, how each answered.
    Show { event: String },
    /// A meeting's recap, by its event's id as `calendar` lists it, as its chat's Recap tab shows it: each part's
    /// recording, transcript and kept AI summary, the captions saved on this computer and the files shared in its chat.
    Recap { event: String },
    /// A meeting's transcripts, by its event's id as `calendar` lists it, as timed lines with the speaker: each
    /// part's, or one part's.
    Transcript {
        event: String,
        #[command(flatten)]
        part: PartArg,
    },
    /// Answer an invitation as the event card's Accept, Tentative and Decline do.
    Respond {
        /// The event's id, as `calendar` lists it.
        event: String,
        answer: RsvpArg,
        /// A message to the organizer with the answer.
        #[arg(long, value_name = "TEXT", conflicts_with = "no_send")]
        note: Option<String>,
        /// Do not tell the organizer ("Email organizer" not ticked).
        #[arg(long)]
        no_send: bool,
        /// Answer all events in the series, not only this occurrence.
        #[arg(long)]
        series: bool,
    },
    /// Create an event as the New event form saves it: its invitation goes to each attendee. Prints the new event.
    Create(CreateArgs),
    /// Turn a meeting's reminder on (15 minutes before), off or to the other state, as its card's Reminder switch does.
    /// Only your own calendar changes: nobody is told.
    Reminder {
        /// The event's id, as `calendar` lists it.
        event: String,
        op: ToggleArg,
        /// Change all events in the series, not only this occurrence.
        #[arg(long)]
        series: bool,
    },
    /// Turn a meeting's "meeting started" notification on, off or to the other state, as its card's Meeting started
    /// switch does: off mutes the meeting's chat, as Teams does. A series has one chat, so this changes all of it.
    MeetingStarted {
        /// The event's id, as `calendar` lists it.
        event: String,
        op: ToggleArg,
    },
    /// Cancel a meeting that you organize, as its card's Cancel meeting does: each attendee is told. An own event with
    /// no attendees or one cancelled already, and a meeting that its organizer cancelled, is deleted, as its card's
    /// Delete or Remove from calendar does. Another organizer's or a channel's meeting that still stands is refused.
    /// With `--series`, the series' master decides: one cancelled occurrence never removes a series that still stands.
    Cancel {
        /// The event's id, as `calendar` lists it.
        event: String,
        /// A message to the attendees with the cancellation.
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// Cancel all events in the series, not only this occurrence.
        #[arg(long)]
        series: bool,
    },
}

/// An answer to an invitation.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RsvpArg {
    Accept,
    Tentative,
    Decline,
}

/// How a new event repeats, from its start's day.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RepeatArg {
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

/// `calendar create`: the fields of the New event form.
#[derive(Debug, Args)]
pub struct CreateArgs {
    /// The event's title.
    #[arg(long, default_value = "")]
    pub title: String,
    /// The local start (YYYY-MM-DDTHH:MM); with `--all-day` the first day (YYYY-MM-DD).
    #[arg(long, value_name = "TIME")]
    pub start: String,
    /// The local end (YYYY-MM-DDTHH:MM); with `--all-day` the last day, included (YYYY-MM-DD).
    #[arg(long, value_name = "TIME", conflicts_with = "duration")]
    pub end: Option<String>,
    /// How long it lasts, in minutes (30 without `--end`).
    #[arg(long, value_name = "MINUTES", conflicts_with = "all_day")]
    pub duration: Option<u32>,
    /// It lasts whole days.
    #[arg(long)]
    pub all_day: bool,
    /// A required attendee's address; repeat it or separate them with commas.
    #[arg(long = "attendee", value_name = "ADDRESS", value_delimiter = ',')]
    pub attendees: Vec<String>,
    /// An optional attendee's address; repeat it or separate them with commas.
    #[arg(long = "optional", value_name = "ADDRESS", value_delimiter = ',')]
    pub optional: Vec<String>,
    #[arg(long)]
    pub location: Option<String>,
    /// Its text, plain: each line a paragraph.
    #[arg(long, value_name = "TEXT")]
    pub body: Option<String>,
    /// Make it a Teams meeting, with a join link.
    #[arg(long)]
    pub teams_meeting: bool,
    /// How it repeats, from the start's day.
    #[arg(long)]
    pub repeat: Option<RepeatArg>,
    /// The series' last day (YYYY-MM-DD); it never ends without it.
    #[arg(long, value_name = "DATE", value_parser = date, requires = "repeat")]
    pub until: Option<String>,
}

impl CreateArgs {
    /// The request's event.
    #[must_use]
    pub fn event(&self) -> NewEvent {
        let filled = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
        NewEvent {
            subject: self.title.clone(),
            start: self.start.clone(),
            end: self.end.clone(),
            minutes: self.duration,
            all_day: self.all_day,
            attendees: self.attendees.clone(),
            optional: self.optional.clone(),
            location: filled(&self.location),
            body: filled(&self.body),
            online: self.teams_meeting,
            repeat: self.repeat.map(|repeat| match repeat {
                RepeatArg::Weekdays => RepeatChoice::Weekdays,
                RepeatArg::Daily => RepeatChoice::Daily,
                RepeatArg::Weekly => RepeatChoice::Weekly,
                RepeatArg::Monthly => RepeatChoice::Monthly,
                RepeatArg::Yearly => RepeatChoice::Yearly,
            }),
            until: self.until.clone(),
        }
    }
}

/// A switch set on, off, or to the other state.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ToggleArg {
    On,
    Off,
    Toggle,
}

/// How `send` and `edit` read their text: plain or markdown, and its mentions.
#[derive(Clone, Debug, Args)]
pub struct RichArgs {
    /// Read the text as markdown: **bold**, *italic*, ~~strikethrough~~, `code`, blocks of code, lists, quotes,
    /// headings and [links](https://…), sent as the compose box formats them. Each line break stays one.
    #[arg(long)]
    pub markdown: bool,
    /// Mention a chat member (an MRI or a UPN) or `everyone` (a group chat) at each `@<name>` in the text. The name
    /// is the member's name in the app unless given after `=`. Give it once for each person.
    #[arg(long, value_name = "WHO[=NAME]")]
    pub mention: Vec<Mention>,
}

/// A write's `--wait`.
#[derive(Clone, Copy, Debug, Args)]
pub struct WaitArg {
    /// Answer once the write was sent, failed for good, or is unknown (it may have arrived; only `resend` sends it
    /// again), a minute at most, not as its first attempt left it.
    #[arg(long)]
    pub wait: bool,
}

/// The filters `events` and `wait` share, beside the kind and `--account`.
#[derive(Debug, Args)]
pub struct FilterArgs {
    /// Only this chat's events (its id or title).
    #[arg(long, value_name = "CHAT")]
    pub chat: Option<String>,
    /// Only messages, edits and typing from this person: an MRI, a display name, or one of the app's accounts by UPN.
    #[arg(long, value_name = "WHO")]
    pub from: Option<String>,
    /// Only messages and edits that mention the account.
    #[arg(long)]
    pub mentions: bool,
    /// A `reaction` event carries the message's current reactions.
    #[arg(long)]
    pub detail: bool,
    /// The minutes before a meeting's start at which `meeting_starting` fires (5 and 0 when not given).
    #[arg(long = "lead", value_name = "MINUTES", value_delimiter = ',')]
    pub leads: Vec<u32>,
}

impl FilterArgs {
    fn filter(&self, kinds: Vec<String>) -> EventFilter {
        EventFilter {
            kinds,
            account: None,
            chat: self.chat.clone(),
            from: self.from.clone(),
            mentions_me: self.mentions,
            detail: self.detail,
            leads: self.leads.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum WindowArg {
    Show,
    /// To the tray; refused without a tray item, since closing would quit the app.
    Hide,
    Toggle,
    Focus,
}

#[derive(Debug, Subcommand)]
pub enum OpenArg {
    /// A chat, by id or title.
    Chat { chat: String },
    /// A channel, by id or name.
    Channel { channel: String },
    /// The calendar.
    Calendar,
    /// The Activity pane.
    Activity,
    /// The settings, at a page of them.
    Settings { page: Option<String> },
    /// The search results of a query.
    Search {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AccountCommand {
    /// Show this account (UPN, MRI or index) in the window.
    Switch { to: String },
}

#[derive(Debug, Subcommand)]
pub enum StatusCommand {
    /// The status the app reports for the account, and the one chosen (`automatic` while the app decides).
    Get,
    /// Choose the account's status as its status menu does; `reset` hands it back to the app.
    Set {
        #[arg(value_enum)]
        status: StatusArg,
    },
}

/// `search`'s arguments.
#[derive(Args, Debug)]
pub struct SearchArgs {
    /// The words searched for.
    #[arg(required = true, num_args = 1..)]
    pub query: Vec<String>,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
    /// The tab of the results: messages (the default), people or files.
    #[arg(long, value_enum, default_value_t = SearchKindArg::Messages)]
    pub kind: SearchKindArg,
    #[command(flatten)]
    pub window: TimeWindow,
}

/// The tabs of the search's results that `search --kind` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum SearchKindArg {
    /// The messages of the store and of the service; `--since` and `--until` keep their arrival times.
    Messages,
    /// The people of the service's People tab.
    People,
    /// The files of the service's Files tab; `--since` and `--until` keep their times last changed.
    Files,
}

/// The status menu's choices.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum StatusArg {
    Available,
    Busy,
    /// Do not disturb.
    Dnd,
    /// Appear away.
    Away,
    /// Automatic again: the app decides (available while used, nothing reported once idle).
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum UiCommand {
    /// The account shown, the view, the chat open, and the windows.
    State,
}

#[derive(Debug, Subcommand)]
pub enum ActionCommand {
    /// The actions the app has.
    List,
}

#[derive(Debug, Subcommand)]
pub enum EventsCommand {
    /// The event kinds.
    Kinds,
}

/// How `ngteamsctl` ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Ok = 0,
    /// The app answered with an error, or a stream ended badly.
    Error = 1,
    /// No app runs on the socket, or the command line didn't read.
    NoApp = 2,
    /// `wait` saw no matching event in time.
    Timeout = 3,
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        Self::from(exit as u8)
    }
}

/// The socket `cli` talks to (see the module docs).
///
/// # Errors
/// The mode has no path in `env` (no runtime dir, no state home, an alias that isn't a plain name).
pub fn socket(cli: &Cli, env: &Env) -> Result<PathBuf, crate::path::PathError> {
    if let Some(socket) = &cli.socket {
        return Ok(socket.clone());
    }
    let mode = match (&cli.lab, cli.read_only) {
        (Some(alias), _) => Mode::Lab(alias.clone()),
        (None, true) => Mode::ReadOnly,
        (None, false) => Mode::Personal,
    };
    env.socket_path(&mode)
}

/// What the `ngteamsctl` binary runs: the process's arguments and environment, stdout and stderr.
#[must_use]
pub fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // clap prints help and version on stdout (exit 0) and usage errors on stderr (exit 2)
            let _ = error.print();
            return ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2));
        }
    };
    run(
        &cli,
        &Env::from_process(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
    .into()
}

/// Run `cli` against the socket `env` gives it, printing to `out` and telling errors on `err`.
pub fn run(cli: &Cli, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let request = match request(&cli.command, &mut || io::read_to_string(io::stdin())) {
        Ok(Some(request)) => request,
        Ok(None) => return local(&cli.command, out),
        Err(error) => return told(err, Exit::NoApp, &format!("the command couldn't be read: {error}")),
    };
    if let Some(message) = refused_here(&request) {
        return told(err, Exit::NoApp, &message);
    }
    let path = match socket(cli, env) {
        Ok(path) => path,
        Err(error) => return told(err, Exit::NoApp, &format!("no socket to talk to: {error}")),
    };
    // `wait --timeout` counts from here: the connect, the hello and the subscribe spend it as the events do
    let deadline = match &cli.command {
        Command::Wait {
            timeout: Some(timeout), ..
        } => Some(Instant::now() + *timeout),
        _ => None,
    };
    let client = match connect(&path, deadline) {
        Ok(client) => client,
        Err(error) => return setup_failed(err, &error, deadline),
    };
    match (request, &cli.command) {
        (Request::Subscribe { filter }, Command::Wait { pattern, .. }) => {
            let until = Until::Match {
                pattern: pattern.as_ref(),
                deadline,
            };
            stream(cli, client, filter, &until, out, err)
        }
        (Request::Subscribe { filter }, Command::Events { follow, .. }) => {
            stream(cli, client, filter, &Until::Events { follow: *follow }, out, err)
        }
        (request, _) => ask(cli, client, request, out, err),
    }
}

/// Why the app would refuse `request` as it reads, told as a usage error before any app is asked.
fn refused_here(request: &Request) -> Option<String> {
    match request {
        Request::CreateEvent(event) => event_times(event).err().map(|error| error.message),
        Request::Search { tab, since, until, .. } => {
            search_window(*tab, *since, *until).err().map(|error| error.message)
        }
        Request::Send { text, mentions, .. } | Request::Edit { text, mentions, .. } => {
            mentions_placed(text, mentions).err().map(|error| error.message)
        }
        _ => None,
    }
}

/// Run a command that asks the app nothing: `completions` and `events kinds`.
fn local(command: &Command, out: &mut dyn Write) -> Exit {
    match command {
        Command::Completions { shell } => written(completions(*shell, out)),
        _ => written(render::kinds(out)),
    }
}

/// Write `shell`'s completion script for `ngteamsctl` on `out`.
///
/// # Errors
/// `out` couldn't be written.
pub fn completions(shell: ShellArg, out: &mut dyn Write) -> io::Result<()> {
    let mut command = Cli::command();
    command.set_bin_name("ngteamsctl");
    command.build();
    let shell = match shell {
        ShellArg::Bash => clap_complete::Shell::Bash,
        ShellArg::Fish => clap_complete::Shell::Fish,
        ShellArg::Zsh => clap_complete::Shell::Zsh,
    };
    shell.try_generate(&command, out)?;
    out.flush()
}

/// Connect to the app at `path`, each wait no longer than what is left before `deadline`.
fn connect(path: &Path, deadline: Option<Instant>) -> Result<Client, ClientError> {
    let mut timeouts = Timeouts::default();
    if let Some(deadline) = deadline {
        let left = left(deadline).ok_or(ClientError::Timeout)?;
        timeouts = Timeouts {
            connect: timeouts.connect.min(left),
            read: timeouts.read.min(left),
            write: timeouts.write.min(left),
        };
    }
    Client::connect(path, timeouts)
}

/// The time left before `deadline`; none once it passed.
fn left(deadline: Instant) -> Option<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    (!left.is_zero()).then_some(left)
}

/// How early a socket's timeout may fire before the deadline it was set to (the kernel counts in scheduler ticks),
/// and still be the deadline's.
const TICK: Duration = Duration::from_millis(20);

/// The exit a client error before the first event ends with: a timeout at `wait`'s deadline is the deadline's (3),
/// any other as [`failed`].
fn setup_failed(err: &mut dyn Write, error: &ClientError, deadline: Option<Instant>) -> Exit {
    let at_deadline = deadline.is_some_and(|deadline| deadline.saturating_duration_since(Instant::now()) <= TICK);
    if matches!(error, ClientError::Timeout) && at_deadline {
        return timed_out(err);
    }
    failed(err, error)
}

fn timed_out(err: &mut dyn Write) -> Exit {
    told(err, Exit::Timeout, "no matching event came in time")
}

/// An event kind `events --kind` and `wait` take: one of [`CtlEvent::KINDS`] (the stream's own `lagged` left out),
/// or a prefix ending in `*` that names at least one.
fn kind(value: &str) -> Result<String, String> {
    let mut kinds = CtlEvent::KINDS.iter().filter(|kind| **kind != "lagged");
    let known = match value.strip_suffix('*') {
        Some(prefix) => kinds.any(|kind| kind.starts_with(prefix)),
        None => kinds.any(|kind| *kind == value),
    };
    if known {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "{value:?} isn't an event kind (`ngteamsctl events kinds` lists them)"
        ))
    }
}

/// The time window of `messages`, `search`, `activity` and `shared`.
#[derive(Args, Clone, Copy, Debug, Default)]
pub struct TimeWindow {
    /// Only what arrived at this time or later: RFC 3339 (`2026-11-20T09:00:00Z`) or a local date (`2026-11-20`, from
    /// its midnight).
    #[arg(long, value_name = "TIME", value_parser = TimeArg::parse)]
    pub since: Option<TimeArg>,
    /// Only what arrived before this time: RFC 3339, or a local date (that day included).
    #[arg(long, value_name = "TIME", value_parser = TimeArg::parse)]
    pub until: Option<TimeArg>,
}

impl TimeWindow {
    /// The window's start in ms since the epoch.
    #[must_use]
    pub fn since(self) -> Option<i64> {
        self.since.map(TimeArg::start)
    }

    /// The window's end in ms since the epoch, not included.
    #[must_use]
    pub fn until(self) -> Option<i64> {
        self.until.map(TimeArg::end)
    }
}

/// A time on the command line: an instant, or a date in the local time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeArg {
    /// An RFC 3339 instant, in ms since the epoch.
    At(i64),
    Day(chrono::NaiveDate),
}

impl TimeArg {
    /// `text` as an RFC 3339 time or a `YYYY-MM-DD` date.
    ///
    /// # Errors
    /// The text is neither.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if let Ok(day) = chrono::NaiveDate::parse_from_str(text, DATE_FORMAT) {
            return Ok(Self::Day(day));
        }
        chrono::DateTime::parse_from_rfc3339(text)
            .map(|time| Self::At(time.timestamp_millis()))
            .map_err(|_| format!("{text:?} is not a time (RFC 3339, 2026-11-20T09:00:00Z) or a date (2026-11-20)"))
    }

    /// The first instant: the time itself, or the date's local midnight.
    #[must_use]
    pub fn start(self) -> i64 {
        match self {
            Self::At(at) => at,
            Self::Day(day) => crate::protocol::midnight_in(&chrono::Local, day),
        }
    }

    /// The first instant after it: the time itself, or the next date's local midnight.
    #[must_use]
    pub fn end(self) -> i64 {
        match self {
            Self::At(at) => at,
            Self::Day(day) => day
                .succ_opt()
                .map_or(i64::MAX, |next| crate::protocol::midnight_in(&chrono::Local, next)),
        }
    }
}

/// Which thread `thread` reads, and which page of it.
#[derive(Args, Debug)]
pub struct ThreadArgs {
    /// The channel's id, `<team> > <channel>` or name.
    pub channel: String,
    /// The post's id (`messages` lists it); a reply's id names the thread of its post.
    pub post: String,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
    /// Only messages older than this one of the thread: the next page.
    #[arg(long, value_name = "MESSAGE")]
    pub before: Option<String>,
}

impl ThreadArgs {
    fn request(&self) -> Request {
        Request::Thread {
            channel: self.channel.clone(),
            post: self.post.clone(),
            limit: self.limit,
            before: self.before.clone(),
        }
    }
}

/// What `download` selects and where it saves.
#[derive(Args, Debug)]
pub struct DownloadArgs {
    /// The chat's id or title.
    pub chat: String,
    /// The message's id.
    pub message: String,
    /// The attachment of this name; without a selection, the message's only attachment.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["index", "all"])]
    pub name: Option<String>,
    /// The attachment at this place, from 1, as `messages` lists it.
    #[arg(long, value_name = "N", conflicts_with = "all")]
    pub index: Option<u32>,
    /// All the attachments of the message.
    #[arg(long)]
    pub all: bool,
    /// The folder to save in (made when it is not there); the current folder without it.
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,
    /// Replace a file of the same name in the folder.
    #[arg(long)]
    pub force: bool,
}

/// The request a command asks: `events` and `wait` subscribe; a write's text `-` is what `stdin` reads. None for a
/// command that asks the app nothing ([`local`]).
fn request(command: &Command, stdin: &mut dyn FnMut() -> io::Result<String>) -> io::Result<Option<Request>> {
    Ok(Some(match command {
        Command::Completions { .. }
        | Command::Events {
            command: Some(EventsCommand::Kinds),
            ..
        } => return Ok(None),
        Command::Write(write) => write_request(write, stdin)
            .map_err(|error| io::Error::new(error.kind(), format!("stdin couldn't be read: {error}")))?,
        Command::Call(call) => call_request(call),
        Command::People(people) => people.request(),
        Command::Recap(recap) => recap.request(),
        Command::Shared(shared) => shared.request(),
        Command::ChatAdmin(admin) => admin.request(),
        Command::Status { command } => status_request(command.as_ref()),
        Command::Sync => Request::Sync,
        Command::Accounts => Request::Accounts,
        Command::Chats { unread, limit } => Request::Chats {
            unread_only: *unread,
            limit: *limit,
        },
        Command::Messages {
            chat,
            limit,
            before,
            window,
        } => messages_request(chat, *limit, before.as_ref(), *window),
        Command::Teams => Request::Teams,
        Command::Thread(thread) => thread.request(),
        Command::Download(download) => download_request(download)?,
        Command::Unread => Request::Unread,
        Command::Search(search) => search_request(search),
        Command::Members { chat } => Request::Members { chat: chat.clone() },
        Command::Activity {
            command: Some(activity),
            ..
        } => activity.request(),
        Command::Activity {
            filter,
            search,
            limit,
            window,
            ..
        } => activity_request(filter.as_ref(), search.as_ref(), *limit, *window),
        Command::Window { op } => Request::Window { op: window_op(*op) },
        Command::Open { target } => Request::Open {
            target: open_target(target),
        },
        Command::OpenLink { url } => Request::OpenLink { url: url.clone() },
        Command::Account {
            command: AccountCommand::Switch { to },
        } => Request::SwitchAccount { to: to.clone() },
        Command::Ui {
            command: UiCommand::State,
        } => Request::UiState,
        Command::Action {
            command: Some(ActionCommand::List),
            ..
        } => Request::ActionList,
        Command::Action { name, .. } => Request::Action {
            name: name.clone().unwrap_or_default(),
        },
        Command::Activate => Request::Activate,
        Command::Calendar {
            command: Some(calendar),
            ..
        } => calendar_request(calendar),
        Command::Calendar { from, to, .. } => Request::Calendar {
            from: from.clone(),
            to: to.clone(),
        },
        Command::Events { kinds, filter, .. } => Request::Subscribe {
            filter: filter.filter(kinds.clone()),
        },
        Command::Wait { kind, filter, .. } => Request::Subscribe {
            filter: filter.filter(vec![kind.clone()]),
        },
    }))
}

/// The request `status` asks: the app's status, or the account's own with `get` and `set`.
fn status_request(command: Option<&StatusCommand>) -> Request {
    match command {
        None => Request::Status,
        Some(StatusCommand::Get) => Request::GetStatus,
        Some(StatusCommand::Set { status }) => Request::SetStatus {
            status: status_choice(*status),
        },
    }
}

/// The request `messages` asks.
fn messages_request(chat: &str, limit: Option<u32>, before: Option<&String>, window: TimeWindow) -> Request {
    Request::Messages {
        chat: chat.to_owned(),
        limit,
        before: before.cloned(),
        since: window.since(),
        until: window.until(),
    }
}

/// The request `search` asks.
fn search_request(search: &SearchArgs) -> Request {
    Request::Search {
        query: search.query.join(" "),
        limit: search.limit,
        since: search.window.since(),
        until: search.window.until(),
        tab: search_tab(search.kind),
    }
}

/// The tab `search --kind` asks for.
fn search_tab(kind: SearchKindArg) -> SearchTab {
    match kind {
        SearchKindArg::Messages => SearchTab::Messages,
        SearchKindArg::People => SearchTab::People,
        SearchKindArg::Files => SearchTab::Files,
    }
}

/// Whether `outcome` answers `command`, a `search`, with another tab than it asked for: an app older than
/// `search --kind` answers each kind with messages.
fn other_tab(command: &Command, outcome: &Outcome) -> bool {
    match (command, outcome) {
        (Command::Search(search), Outcome::Ok(Response::Search { tab, .. })) => *tab != search_tab(search.kind),
        _ => false,
    }
}

/// The request `activity` asks.
fn activity_request(
    filter: Option<&String>,
    search: Option<&String>,
    limit: Option<u32>,
    window: TimeWindow,
) -> Request {
    Request::Activity {
        filter: filter.cloned(),
        search: search.cloned(),
        limit,
        since: window.since(),
        until: window.until(),
    }
}

/// The request `download` asks.
fn download_request(download: &DownloadArgs) -> io::Result<Request> {
    Ok(Request::Download {
        chat: download.chat.clone(),
        message: download.message.clone(),
        name: download.name.clone(),
        index: download.index,
        all: download.all,
        dir: folder(download.out.as_deref())?,
        force: download.force,
    })
}

/// The folder `download --out` names as an absolute path (the current folder without it): the app does not share the
/// client's current folder.
fn folder(out: Option<&Path>) -> io::Result<String> {
    let folder = match out {
        Some(out) => std::path::absolute(out)?,
        None => std::env::current_dir()?,
    };
    folder
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the folder's path isn't UTF-8"))
}

/// The request a write asks.
fn write_request(write: &WriteCommand, stdin: &mut dyn FnMut() -> io::Result<String>) -> io::Result<Request> {
    let wait = write.waits();
    let text = |text: &str, stdin: &mut dyn FnMut() -> io::Result<String>| {
        if text == "-" { stdin() } else { Ok(text.to_owned()) }
    };
    Ok(match write {
        WriteCommand::Send {
            chat,
            text: given,
            reply_to,
            rich,
            ..
        } => Request::Send {
            chat: chat.clone(),
            text: text(given, stdin)?,
            markdown: rich.markdown,
            mentions: rich.mention.clone(),
            reply_to: reply_to.clone(),
            wait,
        },
        WriteCommand::Edit {
            chat,
            message,
            text: given,
            rich,
            ..
        } => Request::Edit {
            chat: chat.clone(),
            message: message.clone(),
            text: text(given, stdin)?,
            markdown: rich.markdown,
            mentions: rich.mention.clone(),
            wait,
        },
        WriteCommand::Delete { chat, message, .. } => Request::Delete {
            chat: chat.clone(),
            message: message.clone(),
            wait,
        },
        WriteCommand::React {
            chat,
            message,
            reaction,
            ..
        } => Request::React {
            chat: chat.clone(),
            message: message.clone(),
            reaction: reaction.clone(),
            wait,
        },
        WriteCommand::Unreact {
            chat,
            message,
            reaction,
            ..
        } => Request::Unreact {
            chat: chat.clone(),
            message: message.clone(),
            reaction: reaction.clone(),
            wait,
        },
        WriteCommand::Read { chat, .. } => Request::MarkRead {
            chat: chat.clone(),
            wait,
        },
        WriteCommand::NewChat { people, topic, .. } => Request::NewChat {
            people: people.clone(),
            topic: topic.clone(),
            wait,
        },
        WriteCommand::Resend { row, .. } => Request::Resend { row: *row, wait },
    })
}

/// The request a call command asks.
fn call_request(call: &CallCommand) -> Request {
    match call {
        CallCommand::Calls => Request::Calls,
        CallCommand::Call { chat } => Request::Call { chat: chat.clone() },
        CallCommand::Answer => Request::Answer,
        CallCommand::Decline => Request::Decline,
        CallCommand::Hangup => Request::HangUp,
        CallCommand::Join {
            command: Some(JoinCommand::Meeting { event, now }),
            ..
        } => Request::JoinMeeting {
            event: event.clone(),
            now: *now,
        },
        CallCommand::Join { chat, .. } => Request::Join {
            chat: chat.clone().unwrap_or_default(),
        },
        CallCommand::Mute { op } => Request::Mute { op: toggle(*op) },
        CallCommand::Camera { op } => Request::Camera { op: toggle(*op) },
        CallCommand::CameraStats => Request::CameraStats,
    }
}

fn toggle(op: ToggleArg) -> Toggle {
    match op {
        ToggleArg::On => Toggle::On,
        ToggleArg::Off => Toggle::Off,
        ToggleArg::Toggle => Toggle::Toggle,
    }
}

fn window_op(op: WindowArg) -> WindowOp {
    match op {
        WindowArg::Show => WindowOp::Show,
        WindowArg::Hide => WindowOp::Hide,
        WindowArg::Toggle => WindowOp::Toggle,
        WindowArg::Focus => WindowOp::Focus,
    }
}

fn calendar_request(command: &CalendarCommand) -> Request {
    match command {
        CalendarCommand::Show { event } => Request::CalendarEvent { event: event.clone() },
        CalendarCommand::Recap { event } => recap::event_recap(event),
        CalendarCommand::Transcript { event, part } => recap::event_transcript(event, *part),
        CalendarCommand::Respond {
            event,
            answer,
            note,
            no_send,
            series,
        } => Request::RespondEvent {
            event: event.clone(),
            answer: match answer {
                RsvpArg::Accept => RsvpChoice::Accept,
                RsvpArg::Tentative => RsvpChoice::Tentative,
                RsvpArg::Decline => RsvpChoice::Decline,
            },
            note: note.clone(),
            no_send: *no_send,
            series: *series,
        },
        CalendarCommand::Create(create) => Request::CreateEvent(Box::new(create.event())),
        CalendarCommand::Cancel { event, note, series } => Request::CancelEvent {
            event: event.clone(),
            note: note.clone(),
            series: *series,
        },
        CalendarCommand::Reminder { event, op, series } => Request::SetEventAlert {
            event: event.clone(),
            alert: EventAlert::Reminder,
            op: toggle(*op),
            series: *series,
        },
        CalendarCommand::MeetingStarted { event, op } => Request::SetEventAlert {
            event: event.clone(),
            alert: EventAlert::MeetingStarted,
            op: toggle(*op),
            series: false,
        },
    }
}

/// Whether `command` reads a meeting's recap, by its event or by its chat.
fn reads_recap(command: &Command) -> bool {
    matches!(
        command,
        Command::Recap(_)
            | Command::Calendar {
                command: Some(CalendarCommand::Recap { .. } | CalendarCommand::Transcript { .. }),
                ..
            }
    )
}

/// Whether `command` writes the calendar.
fn writes_calendar(command: &Command) -> bool {
    matches!(
        command,
        Command::Calendar {
            command: Some(
                CalendarCommand::Respond { .. }
                    | CalendarCommand::Create(_)
                    | CalendarCommand::Cancel { .. }
                    | CalendarCommand::Reminder { .. }
                    | CalendarCommand::MeetingStarted { .. }
            ),
            ..
        }
    )
}

fn status_choice(status: StatusArg) -> StatusChoice {
    match status {
        StatusArg::Available => StatusChoice::Available,
        StatusArg::Busy => StatusChoice::Busy,
        StatusArg::Dnd => StatusChoice::Dnd,
        StatusArg::Away => StatusChoice::Away,
        StatusArg::Reset => StatusChoice::Reset,
    }
}

fn open_target(target: &OpenArg) -> OpenTarget {
    match target {
        OpenArg::Chat { chat } => OpenTarget::Chat { chat: chat.clone() },
        OpenArg::Channel { channel } => OpenTarget::Channel {
            channel: channel.clone(),
        },
        OpenArg::Calendar => OpenTarget::Calendar,
        OpenArg::Activity => OpenTarget::Activity,
        OpenArg::Settings { page } => OpenTarget::Settings { page: page.clone() },
        OpenArg::Search { query } => OpenTarget::Search { query: query.join(" ") },
    }
}

/// Ask `request` and print its answer, waiting for it as long as [`answer_time`] says.
fn ask(cli: &Cli, mut client: Client, request: Request, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let unanswered = match &cli.command {
        command if write_waits(command).is_some() => Some(UNANSWERED_WRITE),
        command if writes_calendar(command) => Some(UNANSWERED_EVENT_WRITE),
        _ => None,
    };
    match client
        .set_read_timeout(answer_time(&cli.command))
        .and_then(|()| client.request_line(cli.account.as_deref(), request))
    {
        Ok(line) => answered(cli, line, out, err),
        Err(error) => ask_failed(err, &error, unanswered),
    }
}

/// How long `command`'s answer is waited for: a write's past the app's own bound on it ([`WRITE_ANSWER`], and
/// [`WRITE_WAIT`] more with `--wait`), a `sync`'s past [`SYNC_ANSWER`], a call command's (`join meeting` too) past
/// [`CALL_ANSWER`], a calendar read's and `open-link`'s past [`CALENDAR_ANSWER`] and a calendar write's past [`EVENT_WRITE_ANSWER`],
/// `messages` past a channel's sync ([`CHANNEL_SYNC`]) and the load of older history ([`HISTORY_LOAD`]), `thread` past
/// a channel's sync, `teams` past the teams' first read ([`TEAMS_ANSWER`]), a people read's past [`PEOPLE_ANSWER`]
/// ([`PRESENCE_WAIT`] more for `presence` and `person`), a recap read's past [`RECAP_ANSWER`], `shared` past
/// [`SHARED_ANSWER`], so the app's answer
/// (its own timeout too) comes first; any other's the client's default.
#[must_use]
pub fn answer_time(command: &Command) -> Duration {
    let slack = Timeouts::default().read;
    match command {
        command if write_waits(command) == Some(true) => WRITE_ANSWER + WRITE_WAIT + slack,
        command if write_waits(command).is_some() => WRITE_ANSWER + slack,
        Command::Sync => SYNC_ANSWER + slack,
        Command::Call(CallCommand::Calls | CallCommand::CameraStats) => slack,
        Command::Call(_) => CALL_ANSWER + slack,
        command if writes_calendar(command) => EVENT_WRITE_ANSWER + slack,
        command if reads_recap(command) => RECAP_ANSWER + slack,
        Command::Calendar { .. } | Command::OpenLink { .. } => CALENDAR_ANSWER + slack,
        Command::Download(_) => DOWNLOAD_ANSWER + slack,
        Command::Shared(_) => SHARED_ANSWER + slack,
        Command::Messages { .. } => CHANNEL_SYNC + HISTORY_LOAD + slack,
        Command::Thread(_) => CHANNEL_SYNC + slack,
        Command::Teams => TEAMS_ANSWER + slack,
        Command::Search(_) => SEARCH_ANSWER + slack,
        Command::People(PeopleCommand::Presence { .. } | PeopleCommand::Person { .. }) => {
            PEOPLE_ANSWER + PRESENCE_WAIT + slack
        }
        Command::People(_) => PEOPLE_ANSWER + slack,
        _ => slack,
    }
}

/// The exit a request that got no answer ends with, told on `err` as [`failed`] tells it; a write whose answer didn't
/// come in time is told it may still go out, which an exit of 1 alone wouldn't tell, and `unanswered` (a write's
/// hint: [`UNANSWERED_WRITE`], [`UNANSWERED_EVENT_WRITE`]) where to look.
pub fn ask_failed(err: &mut dyn Write, error: &ClientError, unanswered: Option<&str>) -> Exit {
    if let (Some(hint), ClientError::Timeout) = (unanswered, error) {
        return told(
            err,
            Exit::Error,
            &format!("the app didn't answer the write in time: it may still go out. {hint}"),
        );
    }
    failed(err, error)
}

fn waits(command: &Command) -> bool {
    write_waits(command) == Some(true)
}

/// For a write, whether it waits for its row to settle; `None` for a command that isn't a write.
fn write_waits(command: &Command) -> Option<bool> {
    match command {
        Command::Write(write) => Some(write.waits()),
        Command::ChatAdmin(admin) => Some(admin.waits()),
        Command::Activity {
            command: Some(activity),
            ..
        } => Some(activity.waits()),
        _ => None,
    }
}

/// Print an answer's line: its response on `out`, its error on `err` (both on `out` with `--json`). A write's row
/// that failed ends it with an error, as one that waited and wasn't sent. A `search` answered with another tab than it
/// asked for (an app older than `--kind`) prints nothing and fails on `err`, with `--json` too.
fn answered(cli: &Cli, line: ResponseLine, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let exit = |printed: Exit, response: &Response| {
        if printed == Exit::Ok && unsent(response, waits(&cli.command)) {
            Exit::Error
        } else {
            printed
        }
    };
    if other_tab(&cli.command, &line.outcome) {
        return told(
            err,
            Exit::Error,
            "the running app is older and does not know `search --kind`: restart it",
        );
    }
    if !cli.json && link_not_opened(&cli.command, &line.outcome) {
        return told(
            err,
            Exit::Ok,
            "that link isn't a Teams link the app opens: its window is shown",
        );
    }
    if cli.json {
        let printed = written(json_line(out, &line));
        return match &line.outcome {
            Outcome::Ok(response) => exit(printed, response),
            Outcome::Error(_) => Exit::Error,
        };
    }
    match line.outcome {
        Outcome::Ok(response) => exit(written(render::response(out, &response)), &response),
        Outcome::Error(error) => {
            let _ = render::error(err, &error);
            Exit::Error
        }
    }
}

/// Whether `outcome` is the window's state that `open-link` answers for a link the app does not open, as the hand-off
/// launch tells it.
fn link_not_opened(command: &Command, outcome: &Outcome) -> bool {
    matches!(
        (command, outcome),
        (Command::OpenLink { .. }, Outcome::Ok(Response::UiState(_)))
    )
}

/// Whether `response` is a write's row that failed, or with `waited` one not sent.
fn unsent(response: &Response, waited: bool) -> bool {
    match response {
        Response::Outbox(row) => row.state == OutboxState::Failed || (waited && row.state != OutboxState::Sent),
        _ => false,
    }
}

fn json_line(out: &mut dyn Write, line: &ResponseLine) -> io::Result<()> {
    serde_json::to_writer(&mut *out, line)?;
    writeln!(out)
}

/// When a stream's command ends.
enum Until<'a> {
    /// `events`: at the first event, or when the stream ends with `follow`.
    Events { follow: bool },
    /// `wait`: at the first event that matches, or past the deadline.
    Match {
        pattern: Option<&'a Regex>,
        deadline: Option<Instant>,
    },
}

/// Subscribe with `filter` and print events until `until` says the command is done.
fn stream(
    cli: &Cli,
    client: Client,
    filter: EventFilter,
    until: &Until<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    let deadline = match until {
        Until::Match { deadline, .. } => *deadline,
        Until::Events { .. } => None,
    };
    let mut events = match subscribe(cli, client, filter, deadline) {
        Ok(Ok(events)) => events,
        Ok(Err(refused)) => return answered(cli, refused.into(), out, err),
        Err(error) => return setup_failed(err, &error, deadline),
    };
    loop {
        let event = match next(&mut events, until) {
            Ok(Some(event)) => event,
            Ok(None) => return ended(err, until),
            Err(Next::TimedOut) => return timed_out(err),
            Err(Next::Failed(error)) => return failed(err, &error),
        };
        if matches!(event.event, CtlEvent::Lagged) {
            let _ = print_event(cli, out, &event);
            return told(
                err,
                Exit::Error,
                "fell behind the app's events: the app ended the stream",
            );
        }
        if !wanted(&event, until) {
            continue;
        }
        if let Err(error) = print_event(cli, out, &event) {
            return written(Err(error));
        }
        if !matches!(until, Until::Events { follow: true }) {
            return Exit::Ok;
        }
    }
}

/// Subscribe with `filter`, the answer waited for no longer than what is left before `deadline`.
fn subscribe(
    cli: &Cli,
    client: Client,
    filter: EventFilter,
    deadline: Option<Instant>,
) -> Result<Result<Events, Refused>, ClientError> {
    if let Some(deadline) = deadline {
        let left = left(deadline).ok_or(ClientError::Timeout)?;
        client.set_read_timeout(left.min(Timeouts::default().read))?;
    }
    client.try_subscribe(cli.account.as_deref(), filter)
}

enum Next {
    TimedOut,
    Failed(ClientError),
}

/// The next event, waiting no longer than the deadline.
fn next(events: &mut Events, until: &Until<'_>) -> Result<Option<EventLine>, Next> {
    let deadline = match until {
        Until::Match {
            deadline: Some(deadline),
            ..
        } => Some(*deadline),
        _ => None,
    };
    loop {
        if let Some(deadline) = deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Next::TimedOut);
            }
            events.set_read_timeout(Some(left)).map_err(Next::Failed)?;
        }
        match events.next_event() {
            Err(ClientError::Timeout) if deadline.is_some() => {}
            other => return other.map_err(Next::Failed),
        }
    }
}

/// Whether `event` ends a `wait` (every event counts for `events`).
fn wanted(event: &EventLine, until: &Until<'_>) -> bool {
    match until {
        Until::Match {
            pattern: Some(pattern), ..
        } => serde_json::to_string(event).is_ok_and(|line| pattern.is_match(&line)),
        _ => true,
    }
}

fn print_event(cli: &Cli, out: &mut dyn Write, event: &EventLine) -> io::Result<()> {
    if cli.json {
        serde_json::to_writer(&mut *out, event)?;
        writeln!(out)?;
    } else {
        writeln!(out, "{}", render::event(event))?;
    }
    out.flush()
}

/// The app closed the stream: the end of `events --follow`, early for the others.
fn ended(err: &mut dyn Write, until: &Until<'_>) -> Exit {
    match until {
        Until::Events { follow: true } => Exit::Ok,
        _ => told(err, Exit::Error, "the app closed the stream"),
    }
}

/// The exit a client error ends with, told on `err`.
fn failed(err: &mut dyn Write, error: &ClientError) -> Exit {
    match error {
        ClientError::NotRunning { .. } => told(err, Exit::NoApp, &error.to_string()),
        ClientError::Server(error) => {
            let _ = render::error(err, error);
            Exit::Error
        }
        error => told(err, Exit::Error, &error.to_string()),
    }
}

fn told(err: &mut dyn Write, exit: Exit, message: &str) -> Exit {
    let _ = writeln!(err, "ngteamsctl: {message}");
    exit
}

/// The exit after printing: a reader that went away (`| head -1`) ends it quietly, any other write error is an
/// error.
fn written(result: io::Result<()>) -> Exit {
    match result {
        Ok(()) => Exit::Ok,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Exit::Ok,
        Err(_) => Exit::Error,
    }
}

/// A day `calendar --from` and `--to` take: `YYYY-MM-DD`.
fn date(value: &str) -> Result<String, String> {
    chrono::NaiveDate::parse_from_str(value, DATE_FORMAT)
        .map(|_| value.to_owned())
        .map_err(|_| format!("{value:?} isn't a date (YYYY-MM-DD)"))
}

/// `--timeout`'s seconds, fractions allowed.
fn seconds(value: &str) -> Result<Duration, String> {
    let seconds: f64 = value
        .parse()
        .map_err(|_| format!("{value:?} isn't a number of seconds"))?;
    Duration::try_from_secs_f64(seconds).map_err(|_| format!("{value:?} isn't a number of seconds"))
}
