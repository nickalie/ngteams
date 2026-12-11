//! The words of a chat list row and a chat's messages, without GPUI: the preview line, the names of a chat and of its
//! people, and the times. The phone app takes them from here; the rules and words are the desktop's
//! (`teams_ui::chat_list`, `teams_ui::system_message`, `teams_ui::policy_notice` and `teams_ui::clock`), which keep
//! their own copies until they move here too.
//!
//! - **The preview** ([`preview`]): the newest text message on one line ([`message_line`]), read from its sanitized
//!   rich text, "You: " before the account's own; a meeting's start or end, a recording's state or a transcript in
//!   Teams' words ([`system_preview`]); empty when there is none.
//! - **A thread's own events** ([`thread_event`]): members added, joined, left or removed, the chat's name, a
//!   meeting chat's chat policy and an app added, as the lines of a chat in Teams' words.
//! - **Names**: someone without a name is never shown by MRI ([`unnamed`]); a group chat without a topic is named by
//!   its other members' first names as Teams joins them ([`joined`]).
//! - **Times** on the clock the host gives ([`HourCycle`]): a message's header ([`message_time`]), a list row's
//!   ([`list_time`]) and a day separator ([`day_label`]), in Teams' words. Each time takes its zone's offset at that
//!   time, as the desktop's local clock does: a time before a daylight-saving change is not an hour off.
//! - **Initials** ([`initials`], [`first_initial`], [`team_initials`]): one rule for every avatar, the desktop's too.

use chrono::{DateTime, Datelike as _, FixedOffset, NaiveDate, Offset as _, TimeZone as _, Utc};
use chrono_tz::Tz;
use teams_proto::TEAMS_ECHO_BOT_MRI;
use teams_proto::chat::{
    ChatEvent, MessageType, PolicyNotice, PolicyViolation, RecordingContents, RecordingStatus, RichText, chat_event,
    is_call_media, parse_html, with_everyone_shown,
};
use teams_store::Message;

mod initials;
mod thread_event;

pub use initials::{first_initial, initials, team_initials};
pub use thread_event::{Naming, ThreadEvent, event_people, thread_event};

/// The longest preview line, in characters.
pub const PREVIEW_CHARS: usize = 120;
/// The most members a group chat without a topic is named by.
pub const NAMED_MEMBERS: usize = 4;
/// What a member without a name is called.
pub const UNKNOWN_USER: &str = "Unknown user";
/// What a bot or a service (a `28:` id) without a name is called.
pub const BOT: &str = "Bot";
/// What the test call's echo service is called.
pub const ECHO: &str = "Test call";
/// What a deleted message's preview and body say.
pub const DELETED: &str = "This message was deleted";
/// What a message of a type that this build does not show says.
pub const UNSUPPORTED: &str = "This message can't be shown here";
/// What a card's preview says: its fallback text is never shown.
pub const SENT_A_CARD: &str = "Sent a card";
/// The type of a message that carries an app's card.
const CARD_TYPE: &str = "RichText/Media_Card";
/// The divider before the first unread message.
pub const NEW_MESSAGES: &str = "New messages";
/// How close two messages of one sender are to show under one name and time, ms.
pub const GROUP_MS: i64 = 5 * 60 * 1_000;

/// A message the list previews (and the store counts unread): text, deleted or not.
#[must_use]
pub fn is_text(message: &Message) -> bool {
    message.message_type == "Text" || message.message_type.starts_with("RichText")
}

/// `text` on one line, its whitespace folded to single spaces, at most [`PREVIEW_CHARS`] characters.
#[must_use]
pub fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= PREVIEW_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(PREVIEW_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// A text message on one line ([`one_line`]): read from its sanitized rich text with quotes left out and a mention of
/// everyone in the reader's words, or as it came for a `Text` message; [`DELETED`] for a deleted one; [`SENT_A_CARD`]
/// for a card; a policy's notice for one whose text a policy withheld.
#[must_use]
pub fn message_line(message: &Message) -> String {
    if message.delete_time.is_some() {
        return DELETED.to_owned();
    }
    if message.message_type == CARD_TYPE {
        return SENT_A_CARD.to_owned();
    }
    let line = if message.message_type == "Text" {
        // plain text: its `<` and `&` are the text's own
        one_line(&message.content)
    } else {
        text_line(parse_html(&message.content), message)
    };
    if line.is_empty()
        && let Some(notice) = withheld(message.properties.as_deref())
    {
        return one_line(policy_words(notice, false));
    }
    line
}

/// `text` (`message`'s) on one line, with quotes left out and a mention of everyone in the reader's words.
#[must_use]
pub fn text_line(text: RichText, message: &Message) -> String {
    one_line(&with_everyone_shown(text, message.properties.as_deref()).preview_text())
}

/// The policy notice that a message's `properties` (JSON text) call for, as anyone but its sender reads it.
#[must_use]
pub fn withheld(properties: Option<&str>) -> Option<PolicyNotice> {
    let properties: serde_json::Value = serde_json::from_str(properties?).ok()?;
    PolicyViolation::of(properties.get("policyViolation"))
        .known()?
        .notice(false)
}

/// The line of a policy's notice, as Teams words it for the sender (`own`) or anyone else.
#[must_use]
pub fn policy_words(notice: PolicyNotice, own: bool) -> &'static str {
    match notice {
        PolicyNotice::FileTypeBlocked => {
            "This message was blocked because it contains a file type that is not permitted."
        }
        PolicyNotice::HarmfulContentBlocked => "This message was blocked due to potentially harmful content.",
        PolicyNotice::HarmfulLink => "This message contains a link that might be harmful.",
        PolicyNotice::Phishing => "This message could be a phishing attempt.",
        PolicyNotice::Blocked { reported: true } if own => "Blocked. You've reported this to your admin.",
        PolicyNotice::Blocked { .. } if own => "This message was blocked.",
        PolicyNotice::Blocked { .. } => "This message was blocked due to organization policy.",
        PolicyNotice::Flagged { reported: true } => "Flagged. You've reported this to your admin.",
        PolicyNotice::Flagged { reported: false } => "This message was flagged.",
    }
}

/// The preview line of a chat from its newest messages (newest first), as Teams' list words it (see the module docs).
#[must_use]
pub fn preview(page: &[Message], me: &str) -> String {
    for message in page {
        let said = if message.delete_time.is_some() {
            Preview::Text
        } else {
            system_preview(&message.message_type, &message.content, &message.conversation_id)
        };
        match said {
            Preview::Skipped => {}
            Preview::Said(said) => return said,
            Preview::Text if !is_text(message) => {}
            Preview::Text => return own_line(message_line(message), message, me),
        }
    }
    String::new()
}

/// `text`, a line of `message`, with "You: " before it when the message is the account's own.
fn own_line(text: String, message: &Message, me: &str) -> String {
    if message.sender.as_deref() == Some(me) {
        format!("You: {text}")
    } else {
        text
    }
}

/// What the preview line says for a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
    /// The message's own text (a text message).
    Text,
    /// Teams' words for it.
    Said(String),
    /// Nothing: the line comes from an older message.
    Skipped,
}

/// Whether `conversation` is a meeting's chat: its id names a meeting (`19:meeting_…`).
#[must_use]
pub fn is_meeting_chat(conversation: &str) -> bool {
    conversation.contains("meeting_")
}

/// The preview of a message of `message_type` with `content` in `conversation`: a meeting's start or end, a
/// recording's state and a transcript in Teams' words; a text message's own text; anything else skipped.
#[must_use]
pub fn system_preview(message_type: &str, content: &str, conversation: &str) -> Preview {
    if message_type == MessageType::Text.as_str() || message_type == MessageType::RichTextHtml.as_str() {
        return Preview::Text;
    }
    let meeting = is_meeting_chat(conversation);
    match chat_event(message_type, content) {
        Some(ChatEvent::CallStarted(start)) if start.huddle || meeting => Preview::Said("Meeting started".to_owned()),
        Some(ChatEvent::CallEnded(end)) if end.huddle => Preview::Said("Meeting ended".to_owned()),
        Some(ChatEvent::CallEnded(end)) if meeting => match end.duration.filter(|_| !end.participants.is_empty()) {
            Some(duration) => Preview::Said(format!("Meeting ended: {}", duration_text(duration))),
            None => Preview::Skipped,
        },
        Some(ChatEvent::Recording(recording)) if recording.contents == RecordingContents::Transcript => {
            Preview::Skipped
        }
        Some(ChatEvent::Recording(recording)) => Preview::Said(
            match recording.status {
                RecordingStatus::Started => "Recording has started",
                RecordingStatus::Stopped => "Recording has stopped",
                RecordingStatus::Ready => "Recording is ready",
            }
            .to_owned(),
        ),
        Some(ChatEvent::Transcript(_)) => Preview::Said("Transcript is available".to_owned()),
        // a call's media message that is not read: its content is a record with ids in it, never shown as text
        None if is_call_media(message_type) => Preview::Skipped,
        None if message_type.starts_with("RichText") => Preview::Text,
        _ => Preview::Skipped,
    }
}

/// A call's or a recording's length as Teams words it: `1h 2m 3s`, the parts that are zero left out.
#[must_use]
pub fn duration_text(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    let parts: Vec<String> = [(hours, "h"), (minutes, "m"), (seconds, "s")]
        .into_iter()
        .filter(|(value, _)| *value > 0)
        .map(|(value, unit)| format!("{value}{unit}"))
        .collect();
    if parts.is_empty() {
        "0s".to_owned()
    } else {
        parts.join(" ")
    }
}

/// What someone without a name is called: never their MRI.
#[must_use]
pub fn unnamed(mri: &str) -> &'static str {
    if mri == TEAMS_ECHO_BOT_MRI {
        ECHO
    } else if mri.starts_with("28:") {
        BOT
    } else {
        UNKNOWN_USER
    }
}

/// The first word of a name, as Teams names a group chat's members.
#[must_use]
pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Names joined as Teams joins them: "A", "A and B", "A, B, and C"; with `more` others counted, "A, B, C, D, +2".
#[must_use]
pub fn joined(names: &[String], more: usize) -> String {
    if more > 0 {
        return format!("{}, +{more}", names.join(", "));
    }
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Which of the six colours of a face's initials `name` takes: the same name, the same colour.
#[must_use]
pub fn initials_colour(name: &str) -> u8 {
    let sum = name
        .bytes()
        .fold(0_usize, |sum, byte| sum.wrapping_add(usize::from(byte)));
    // `sum % 6` is below 6
    u8::try_from(sum % 6).unwrap_or(0)
}

/// The colour (`0xRRGGBB`) of a team's face while it has no picture: one of Teams' eight, the same name, the same
/// colour.
#[must_use]
pub fn team_colour(name: &str) -> u32 {
    const COLOURS: [u32; 8] = [
        0x0020_8c5c,
        0x0014_8a8f,
        0x0077_4dff,
        0x00e6_1a3a,
        0x0000_6fe6,
        0x00d6_10a9,
        0x0066_6666,
        0x00c8_5a00,
    ];
    let sum: usize = name.bytes().map(usize::from).sum();
    COLOURS[sum % COLOURS.len()]
}

/// The other one a 1:1 chat's id names (`19:<oid>_<oid>@unq.gbl.spaces`), as a work account's MRI, when one of the
/// two is `me`.
#[must_use]
pub fn one_to_one_partner(id: &str, me: &str) -> Option<String> {
    let pair = id.strip_prefix("19:")?.strip_suffix("@unq.gbl.spaces")?;
    let (first, second) = pair.split_once('_')?;
    let mine = me.strip_prefix("8:orgid:")?;
    match (first == mine, second == mine) {
        (true, false) => Some(format!("8:orgid:{second}")),
        (false, true) => Some(format!("8:orgid:{first}")),
        _ => None,
    }
}

/// The clock a time of day is shown on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HourCycle {
    /// "3:30 PM".
    Twelve,
    /// "15:30".
    TwentyFour,
}

impl HourCycle {
    /// The time of day's `chrono` format.
    #[must_use]
    pub fn time_of_day(self) -> &'static str {
        match self {
            Self::Twelve => "%-I:%M %p",
            Self::TwentyFour => "%H:%M",
        }
    }
}

/// The zone a time is shown in: a named zone, its offset at each time its own; else one offset for every time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Named(Tz),
    Fixed(FixedOffset),
}

impl Zone {
    fn offset_at(self, at: &DateTime<Utc>) -> FixedOffset {
        match self {
            Self::Named(zone) => zone.offset_from_utc_datetime(&at.naive_utc()).fix(),
            Self::Fixed(offset) => offset,
        }
    }
}

/// The time zone and clock that the host gives, and its time now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub now_ms: i64,
    pub zone: Zone,
    pub cycle: HourCycle,
}

impl Clock {
    /// A clock `offset_minutes` east of UTC at every time (out of range: UTC).
    #[must_use]
    pub fn new(now_ms: i64, offset_minutes: i32, cycle: HourCycle) -> Self {
        let offset = offset_minutes
            .checked_mul(60)
            .and_then(FixedOffset::east_opt)
            .unwrap_or_else(utc);
        Self {
            now_ms,
            zone: Zone::Fixed(offset),
            cycle,
        }
    }

    /// A clock in the IANA zone `zone` ("Europe/Berlin"); a zone this build does not know: `offset_minutes` east of
    /// UTC at every time, as [`Clock::new`].
    #[must_use]
    pub fn in_zone(now_ms: i64, zone: &str, offset_minutes: i32, cycle: HourCycle) -> Self {
        match zone.parse::<Tz>() {
            Ok(zone) => Self {
                now_ms,
                zone: Zone::Named(zone),
                cycle,
            },
            Err(_) => Self::new(now_ms, offset_minutes, cycle),
        }
    }

    fn now(&self) -> Option<DateTime<FixedOffset>> {
        self.at(self.now_ms)
    }

    fn at(&self, ms: i64) -> Option<DateTime<FixedOffset>> {
        DateTime::from_timestamp_millis(ms).map(|at| at.with_timezone(&self.zone.offset_at(&at)))
    }

    /// The local day of `ms`.
    #[must_use]
    pub fn day(&self, ms: i64) -> Option<NaiveDate> {
        self.at(ms).map(|at| at.date_naive())
    }
}

fn utc() -> FixedOffset {
    Utc.fix()
}

/// A message's time in its header: the time of day today; "Yesterday", the weekday within the week, else the day (and
/// the year, if not this one) before it.
#[must_use]
pub fn message_time(ms: i64, clock: &Clock) -> String {
    let (Some(at), Some(now)) = (clock.at(ms), clock.now()) else {
        return String::new();
    };
    let days = (now.date_naive() - at.date_naive()).num_days();
    let day = match days {
        0 => "",
        1 => "Yesterday ",
        2..7 => "%A ",
        _ if at.year() == now.year() => "%-d %B ",
        _ => "%-d %B %Y ",
    };
    at.format(&format!("{day}{}", clock.cycle.time_of_day())).to_string()
}

/// A list row's time: the time of day today, the short weekday within the week, else the day (and the year, if not
/// this one).
#[must_use]
pub fn list_time(ms: i64, clock: &Clock) -> String {
    let (Some(at), Some(now)) = (clock.at(ms), clock.now()) else {
        return String::new();
    };
    let days = (now.date_naive() - at.date_naive()).num_days();
    let format = match days {
        0 => clock.cycle.time_of_day(),
        1..7 => "%a",
        _ if at.year() == now.year() => "%-d %b",
        _ => "%-d %b %Y",
    };
    at.format(format).to_string()
}

/// A time in full, day and time of day, as Teams shows a quoted message's time: "10/28/2026 2:49 AM" (the month
/// first, as Teams' English does).
#[must_use]
pub fn full_time(ms: i64, clock: &Clock) -> String {
    clock
        .at(ms)
        .map(|at| {
            at.format(&format!("%-m/%-d/%Y {}", clock.cycle.time_of_day()))
                .to_string()
        })
        .unwrap_or_default()
}

/// A day separator's text.
#[must_use]
pub fn day_label(day: NaiveDate, clock: &Clock) -> String {
    let Some(today) = clock.now().map(|now| now.date_naive()) else {
        return String::new();
    };
    match (today - day).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ if day.year() == today.year() => day.format("%A, %-d %B").to_string(),
        _ => day.format("%A, %-d %B %Y").to_string(),
    }
}

/// Who is typing, as the line under the messages says it; `None` when nobody is.
#[must_use]
pub fn typing_line(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("{one} is typing…")),
        [one, two] => Some(format!("{one} and {two} are typing…")),
        _ => Some("Several people are typing…".to_owned()),
    }
}
