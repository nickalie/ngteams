//! The account's notification settings (`docs/protocol/notification-settings.md`). Teams keeps them in the own
//! property `userPersonalSettings`, one JSON text, and puts the whole object back for each change. The two Calendar
//! options live in `userGraphSettings` under the Calendar app ([`CALENDAR_APP`]).
//!
//! [`PersonalSettings`] keeps every key, also the keys that this build does not know, so a write never drops one.
//! [`NotificationSettings`] gives the typed values, with the Teams default for each absent key. A value in a form that
//! no capture showed reads as the default, and its key goes into [`NotificationSettings::unfamiliar`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{UserGraphSettings, UserGraphSettingsRead};

/// The app id of Calendar in `userGraphSettings`.
pub const CALENDAR_APP: &str = "ef56c0de-36fc-4ef8-b417-3d82ba9d073c";

const GENERATION: &str = "activityGenerationSettings";
const TOAST: &str = "toastSettings";
const EMAIL: &str = "emailSettings";
const SOUNDS: &str = "soundsSettings";
const CHAT: &str = "chatSettings";

const CHAT_KEYS: &[&str] = &["Chat"];
const CHANNEL_MENTION_KEYS: &[&str] = &["Mention_Team", "Visible_ChannelMention_v2"];
const TAG_MENTION_KEYS: &[&str] = &["Mention_Tag"];
const EVERYONE_MENTION_KEYS: &[&str] = &["MentionInChat_Everyone"];
const PERSONAL_MENTION_KEYS: &[&str] = &["Mention_Person", "MentionInChat_Person_v2"];
const GLOBAL_MENTION: &str = "Global_Mention";
const REPLY_KEYS: &[&str] = &["Reply", "ReplyToReply"];
const LIKE_KEYS: &[&str] = &["Like", "LikeInChat_v2"];
const CHANNEL_POST: &str = "Visible_ChannelNewMessage_v2";
const CHANNEL_REPLY: &str = "Visible_ChannelReplyMessage_v2";
const MEETING_START: &str = "MeetingWentLiveNotification";

/// The Calendar activity types of "New invites, updates and cancellations sent to me".
pub const CALENDAR_INVITE_TYPES: &[&str] = &[
    "privateMeetingCreated",
    "privateMeetingUpdated",
    "privateMeetingCanceled",
    "channelMeetingCreated",
    "channelMeetingUpdated",
    "channelMeetingCanceled",
    "delegateMeetingCreated",
    "delegateMeetingUpdated",
    "delegateMeetingCanceled",
    "privateMeetingForwarded",
    "channelMeetingForwarded",
    "channelMeetingForwardedWithoutOrganizer",
];

/// The Calendar activity types of "When people forward meetings I've organized".
pub const CALENDAR_FORWARD_TYPES: &[&str] = &[
    "privateMeetingForwardedNotification",
    "privateMeetingForwardedNotificationWithAttendee",
    "privateMeetingForwardedNotificationWithTwoAttendee",
    "privateMeetingForwardedNotificationWithAttendeeAndTotal",
];

macro_rules! wire_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        impl $name {
            /// The value as Teams stores it.
            #[must_use]
            pub const fn wire(self) -> &'static str {
                match self { $(Self::$variant => $wire),+ }
            }

            /// The value that Teams stores as `text`; `None` for a form no capture showed.
            #[must_use]
            pub fn from_wire(text: &str) -> Option<Self> {
                match text { $($wire => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

/// A choice of the three-level dropdowns: "Show in Activity and banner", "Show in Activity", "Off".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// "Show in Activity and banner" ("Show in banner" for chat messages).
    Banner,
    /// "Show in Activity".
    Activity,
    Off,
}

/// The sound of "Play sounds with notifications".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSound {
    #[default]
    Default,
    Vibe,
    Nudge,
    Tap,
    Flick,
    Pluck,
    Summon,
    Ping,
}

wire_enum!(AlertSound {
    Default => "Default",
    Vibe => "Vibe",
    Nudge => "Nudge",
    Tap => "Tap",
    Flick => "Flick",
    Pluck => "Pluck",
    Summon => "Summon",
    Ping => "Ping",
});

/// The sound of "Play sounds with urgent and priority contact notifications".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrgentSound {
    /// The label "Default".
    #[default]
    Default,
    Prioritize,
    Escalate,
    Alarm,
}

wire_enum!(UrgentSound {
    Default => "DefaultUrgent",
    Prioritize => "Prioritize",
    Escalate => "Escalate",
    Alarm => "Alarm",
});

/// How often "Missed activity emails" go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailDelay {
    /// "As soon as possible".
    Immediately,
    /// "Once every 10 mins".
    EveryTenMinutes,
    /// "Once every hour".
    #[default]
    Hourly,
    /// "Once every 8 hours".
    EveryEightHours,
    /// "Daily".
    Daily,
    /// "Off".
    Off,
}

wire_enum!(EmailDelay {
    Immediately => "Immediately",
    EveryTenMinutes => "Every10Mins",
    Hourly => "Hourly",
    EveryEightHours => "EveryEightHours",
    Daily => "Daily",
    Off => "Never",
});

/// The meeting chat notification choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingChat {
    /// "Mute".
    Mute,
    /// "Unmute".
    Unmute,
    /// "Mute until I join or send a message".
    MuteUntilJoin,
}

wire_enum!(MeetingChat {
    Mute => "MeetingsManuallyUnmuted",
    Unmute => "MeetingsUserIsInvitedTo",
    MuteUntilJoin => "MeetingsUserParticipatesIn",
});

/// The typed value of each notification option that Teams keeps on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one of Teams' independent switches or checkboxes"
)]
pub struct NotificationSettings {
    /// "Mute all notifications (except for calls and meetings)".
    pub mute_all: bool,
    /// "Always allow urgent and priority contact notifications" (Teams enables it only while all is muted).
    pub allow_urgent: bool,
    /// "Play sounds with notifications".
    pub play_sounds: bool,
    pub alert_sound: AlertSound,
    /// "Play sounds with urgent and priority contact notifications".
    pub urgent_sounds: bool,
    pub urgent_sound: UrgentSound,
    /// "Play sounds with incoming calls, requests to join, and meeting start notifications".
    pub call_sounds: bool,
    /// "Play sounds when I'm busy or in a meeting".
    pub busy_sounds: bool,
    /// "Show message and content previews in notifications".
    pub previews: bool,
    /// "Show notifications during calls and meetings".
    pub during_meetings: bool,
    /// "Missed activity emails".
    pub missed_activity_emails: EmailDelay,
    /// "Chat message notifications": [`Level::Banner`] or [`Level::Off`].
    pub chat_messages: Level,
    /// The "@Mentions" switch.
    pub mentions: bool,
    /// "Channel and team @mentions".
    pub channel_mentions: Level,
    /// "Tag @mentions".
    pub tag_mentions: Level,
    /// "Everyone in chat @mentions".
    pub everyone_mentions: Level,
    /// "Personal @mentions" (Teams offers no Off).
    pub personal_mentions: Level,
    /// "Replies to followed threads and posts".
    pub replies: Level,
    /// "Likes and reactions".
    pub likes: Level,
    /// "Posts in all shown channels".
    pub channel_posts: Level,
    /// "Include replies" of the channel posts (Teams enables it only when the posts are not off).
    pub include_replies: bool,
    /// "Meeting start notifications".
    pub meeting_start: bool,
    /// "Show meeting join bar".
    pub meeting_join_bar: bool,
    /// "Meet now start notifications".
    pub meet_now_start: bool,
    /// "Meeting chat notifications for meetings I've accepted".
    pub accepted_meeting_chat: MeetingChat,
    /// "Meeting chat notifications for meetings marked as tentative or no response".
    pub tentative_meeting_chat: MeetingChat,
    /// Calendar: "New invites, updates and cancellations sent to me".
    pub calendar_invites: Level,
    /// Calendar: "When people forward meetings I've organized".
    pub calendar_forwards: Level,
    /// The keys (`category.key`) whose stored value has a form no capture showed: each shows its default.
    pub unfamiliar: Vec<String>,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            mute_all: false,
            allow_urgent: true,
            play_sounds: true,
            alert_sound: AlertSound::Default,
            urgent_sounds: true,
            urgent_sound: UrgentSound::Default,
            call_sounds: true,
            busy_sounds: true,
            previews: true,
            during_meetings: true,
            missed_activity_emails: EmailDelay::Hourly,
            chat_messages: Level::Banner,
            mentions: true,
            channel_mentions: Level::Banner,
            tag_mentions: Level::Banner,
            everyone_mentions: Level::Banner,
            personal_mentions: Level::Banner,
            replies: Level::Banner,
            likes: Level::Banner,
            channel_posts: Level::Off,
            include_replies: false,
            meeting_start: true,
            meeting_join_bar: true,
            meet_now_start: false,
            accepted_meeting_chat: MeetingChat::Unmute,
            tentative_meeting_chat: MeetingChat::MuteUntilJoin,
            calendar_invites: Level::Activity,
            calendar_forwards: Level::Activity,
            unfamiliar: Vec::new(),
        }
    }
}

/// One option set to a new value, as the outbox keeps it (the names are stable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "option", content = "value", rename_all = "snake_case")]
pub enum NotificationChange {
    MuteAll(bool),
    AllowUrgent(bool),
    PlaySounds(bool),
    AlertSound(AlertSound),
    UrgentSounds(bool),
    UrgentSound(UrgentSound),
    CallSounds(bool),
    BusySounds(bool),
    Previews(bool),
    DuringMeetings(bool),
    MissedActivityEmails(EmailDelay),
    ChatMessages(Level),
    Mentions(bool),
    ChannelMentions(Level),
    TagMentions(Level),
    EveryoneMentions(Level),
    PersonalMentions(Level),
    Replies(Level),
    Likes(Level),
    ChannelPosts(Level),
    IncludeReplies(bool),
    MeetingStart(bool),
    MeetingJoinBar(bool),
    MeetNowStart(bool),
    AcceptedMeetingChat(MeetingChat),
    TentativeMeetingChat(MeetingChat),
    CalendarInvites(Level),
    CalendarForwards(Level),
}

impl NotificationChange {
    /// The Calendar activity types that the change sets in `userGraphSettings`; `None` for a change of
    /// `userPersonalSettings`.
    #[must_use]
    pub fn calendar(self) -> Option<(&'static [&'static str], Level)> {
        match self {
            Self::CalendarInvites(level) => Some((CALENDAR_INVITE_TYPES, level)),
            Self::CalendarForwards(level) => Some((CALENDAR_FORWARD_TYPES, level)),
            _ => None,
        }
    }
}

/// The settings cannot be read, or a change cannot go into them safely: nothing is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the account's notification settings could not be read")]
pub struct PersonalSettingsError;

/// The whole `userPersonalSettings` object. Unknown keys stay; `Debug` omits the contents.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PersonalSettings(Map<String, Value>);

impl std::fmt::Debug for PersonalSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalSettings").finish_non_exhaustive()
    }
}

impl PersonalSettings {
    /// Reads the own-properties answer ([`UserGraphSettingsRead`]). An absent setting is empty.
    ///
    /// # Errors
    /// Returns [`PersonalSettingsError`] for an unknown answer or setting shape.
    pub fn read_answer(body: &[u8]) -> Result<Self, PersonalSettingsError> {
        let answer: Map<String, Value> = serde_json::from_slice(body).map_err(|_| PersonalSettingsError)?;
        let Some(setting) = answer.get("userPersonalSettings") else {
            return Ok(Self::default());
        };
        let text = setting.as_str().ok_or(PersonalSettingsError)?;
        serde_json::from_str(text).map(Self).map_err(|_| PersonalSettingsError)
    }

    /// The setting that an answer of `status` carries: the known empty-account 404 is empty.
    ///
    /// # Errors
    /// Returns [`PersonalSettingsError`] for a failed read or an unknown answer.
    pub fn settings_of(status: u16, body: &[u8]) -> Result<Self, PersonalSettingsError> {
        match status {
            404 if UserGraphSettingsRead::is_absent_answer(body) => Ok(Self::default()),
            200..=299 => Self::read_answer(body),
            _ => Err(PersonalSettingsError),
        }
    }

    /// The complete setting, as the write's JSON string value.
    #[must_use]
    pub fn json_text(&self) -> String {
        Value::Object(self.0.clone()).to_string()
    }

    /// Changes exactly the keys that browser Teams changes for `change`. Every other key stays.
    ///
    /// # Errors
    /// Returns [`PersonalSettingsError`] for a Calendar change, or when a category it writes is not an object. The
    /// settings then stay as they were.
    pub fn apply(&mut self, change: NotificationChange) -> Result<(), PersonalSettingsError> {
        let mut changed = self.clone();
        changed.apply_in_place(change)?;
        *self = changed;
        Ok(())
    }

    fn apply_in_place(&mut self, change: NotificationChange) -> Result<(), PersonalSettingsError> {
        use NotificationChange as C;
        match change {
            C::MuteAll(on) => self.put(TOAST, "muteGenericNotifications", on_off(on)),
            C::AllowUrgent(on) => self.put(TOAST, "allowUrgentNotifications", on_off(on)),
            C::PlaySounds(on) => self.put(SOUNDS, "alertSound", Value::from(if on { "All" } else { "Off" })),
            C::AlertSound(sound) => self.put(TOAST, "alertSoundType", Value::from(sound.wire())),
            C::UrgentSounds(on) => self.put(TOAST, "PlayNotificationSoundsForUrgentAndPriority", on_off(on)),
            C::UrgentSound(sound) => self.put(TOAST, "alertUrgentSoundType", Value::from(sound.wire())),
            C::CallSounds(on) => self.put(SOUNDS, "incomingCallsAndMeetingStartSound", on_off(on)),
            C::BusySounds(on) => self.put(TOAST, "PlayNotificationSoundsWhenBusyOrInMeetings", on_off(on)),
            C::Previews(on) => self.put(TOAST, "ShowPreviewInToasts", on_off(on)),
            C::DuringMeetings(show) => self.put(TOAST, "MuteNotificationsDuringMeetings", on_off(!show)),
            C::MissedActivityEmails(delay) => self.put(EMAIL, "EmailNotificationDelay", Value::from(delay.wire())),
            C::AcceptedMeetingChat(choice) => self.put(
                CHAT,
                "meetingChatNotificationForAcceptedMeetings",
                Value::from(choice.wire()),
            ),
            C::TentativeMeetingChat(choice) => self.put(
                CHAT,
                "meetingChatNotificationForTentativeMeetings",
                Value::from(choice.wire()),
            ),
            C::MeetingJoinBar(on) => self.put(TOAST, "liveMeetingStatusBanner", Value::Bool(on)),
            C::MeetNowStart(on) => self.put(TOAST, "HuddleStartedNotification", Value::Bool(on)),
            C::MeetingStart(on) => self.meeting_start(on),
            change => self.apply_activity(change),
        }
    }

    /// The changes of the activity types: the three-level dropdowns and the "@Mentions" switch.
    fn apply_activity(&mut self, change: NotificationChange) -> Result<(), PersonalSettingsError> {
        use NotificationChange as C;
        match change {
            C::ChatMessages(level) => self.set_levels(CHAT_KEYS, level),
            C::ChannelMentions(level) => self.set_levels(CHANNEL_MENTION_KEYS, level),
            C::TagMentions(level) => self.set_levels(TAG_MENTION_KEYS, level),
            C::EveryoneMentions(level) => self.set_levels(EVERYONE_MENTION_KEYS, level),
            C::PersonalMentions(level) => self.set_levels(PERSONAL_MENTION_KEYS, level),
            C::Replies(level) => self.set_levels(REPLY_KEYS, level),
            C::Likes(level) => self.set_levels(LIKE_KEYS, level),
            C::Mentions(on) => self.mentions(on),
            C::ChannelPosts(level) => self.channel_posts(level),
            C::IncludeReplies(on) => self.include_replies(on),
            _ => Err(PersonalSettingsError),
        }
    }

    fn category(&mut self, category: &str) -> Result<&mut Map<String, Value>, PersonalSettingsError> {
        self.0
            .entry(category)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or(PersonalSettingsError)
    }

    fn put(&mut self, category: &str, key: &str, value: Value) -> Result<(), PersonalSettingsError> {
        self.category(category)?.insert(key.to_owned(), value);
        Ok(())
    }

    /// The three-level rule: a banner sets the generation, toast and email `true`; Activity keeps the generation
    /// `true` and sets toast and email `false`; Off sets the generation `false` and keeps the rest.
    fn set_level(&mut self, key: &str, level: Level) -> Result<(), PersonalSettingsError> {
        let (generation, rest) = match level {
            Level::Banner => (true, Some(true)),
            Level::Activity => (true, Some(false)),
            Level::Off => (false, None),
        };
        self.put(GENERATION, key, Value::Bool(generation))?;
        if let Some(rest) = rest {
            self.put(TOAST, key, Value::Bool(rest))?;
            self.put(EMAIL, key, Value::Bool(rest))?;
        }
        Ok(())
    }

    fn set_levels(&mut self, keys: &[&str], level: Level) -> Result<(), PersonalSettingsError> {
        keys.iter().try_for_each(|key| self.set_level(key, level))
    }

    fn all(&mut self, key: &str, on: bool) -> Result<(), PersonalSettingsError> {
        [GENERATION, TOAST, EMAIL]
            .iter()
            .try_for_each(|category| self.put(category, key, Value::Bool(on)))
    }

    fn mentions(&mut self, on: bool) -> Result<(), PersonalSettingsError> {
        let mention_keys = CHANNEL_MENTION_KEYS
            .iter()
            .chain(TAG_MENTION_KEYS)
            .chain(EVERYONE_MENTION_KEYS)
            .chain(PERSONAL_MENTION_KEYS);
        if !on {
            for key in mention_keys {
                self.all(key, false)?;
            }
            return self.put(GENERATION, GLOBAL_MENTION, Value::Bool(false));
        }
        for key in mention_keys.chain(std::iter::once(&GLOBAL_MENTION)) {
            self.put(GENERATION, key, Value::Bool(true))?;
        }
        for key in PERSONAL_MENTION_KEYS {
            self.put(TOAST, key, Value::Bool(true))?;
            self.put(EMAIL, key, Value::Bool(true))?;
        }
        Ok(())
    }

    fn channel_posts(&mut self, level: Level) -> Result<(), PersonalSettingsError> {
        if level == Level::Off {
            self.all(CHANNEL_POST, false)?;
            return self.all(CHANNEL_REPLY, false);
        }
        let replies = self.flag(GENERATION, CHANNEL_REPLY) == Some(true);
        self.set_level(CHANNEL_POST, level)?;
        if replies {
            self.set_level(CHANNEL_REPLY, level)?;
        }
        Ok(())
    }

    fn include_replies(&mut self, on: bool) -> Result<(), PersonalSettingsError> {
        let posts = Reader::new(&self.0).level(CHANNEL_POST, Level::Off);
        if on && posts != Level::Off {
            self.set_level(CHANNEL_REPLY, posts)
        } else {
            self.all(CHANNEL_REPLY, false)
        }
    }

    fn meeting_start(&mut self, on: bool) -> Result<(), PersonalSettingsError> {
        self.put(TOAST, MEETING_START, Value::Bool(on))?;
        if on {
            self.put(GENERATION, MEETING_START, Value::Bool(true))?;
            self.put(EMAIL, MEETING_START, Value::Bool(true))?;
        }
        Ok(())
    }

    fn flag(&self, category: &str, key: &str) -> Option<bool> {
        self.0.get(category)?.get(key)?.as_bool()
    }
}

fn on_off(on: bool) -> Value {
    Value::from(if on { "On" } else { "Off" })
}

impl NotificationSettings {
    /// The typed values of both settings.
    #[must_use]
    pub fn of(personal: &PersonalSettings, graph: &UserGraphSettings) -> Self {
        let mut reader = Reader::new(&personal.0);
        let mut settings = reader.general();
        reader.activity(&mut settings);
        reader.meetings(&mut settings);
        settings.unfamiliar = reader.unfamiliar;
        let (invites, invites_known) = graph.calendar_level(CALENDAR_INVITE_TYPES);
        let (forwards, forwards_known) = graph.calendar_level(CALENDAR_FORWARD_TYPES);
        settings.calendar_invites = invites;
        settings.calendar_forwards = forwards;
        for (known, key) in [
            (invites_known, CALENDAR_INVITE_TYPES[0]),
            (forwards_known, CALENDAR_FORWARD_TYPES[0]),
        ] {
            if !known {
                settings.unfamiliar.push(format!("{CALENDAR_APP}.{key}"));
            }
        }
        settings
    }

    /// The typed values of an own-properties answer of `status` ([`UserGraphSettingsRead`]).
    ///
    /// # Errors
    /// Returns [`PersonalSettingsError`] for a failed read or a setting in an unknown shape.
    pub fn from_answer(status: u16, body: &[u8]) -> Result<Self, PersonalSettingsError> {
        let personal = PersonalSettings::settings_of(status, body)?;
        let graph = UserGraphSettingsRead::settings_of(status, body).map_err(|_| PersonalSettingsError)?;
        Ok(Self::of(&personal, &graph))
    }
}

/// Reads typed values from `userPersonalSettings`, and notes each key in a form no capture showed.
struct Reader<'a> {
    settings: &'a Map<String, Value>,
    unfamiliar: Vec<String>,
}

impl<'a> Reader<'a> {
    fn new(settings: &'a Map<String, Value>) -> Self {
        Self {
            settings,
            unfamiliar: Vec::new(),
        }
    }

    fn value(&mut self, category: &str, key: &str) -> Option<&'a Value> {
        match self.settings.get(category) {
            None => None,
            Some(Value::Object(values)) => values.get(key),
            Some(_) => {
                self.note(category, key);
                None
            }
        }
    }

    fn note(&mut self, category: &str, key: &str) {
        let key = format!("{category}.{key}");
        if !self.unfamiliar.contains(&key) {
            self.unfamiliar.push(key);
        }
    }

    fn text<T>(&mut self, category: &str, key: &str, default: T, read: impl Fn(&str) -> Option<T>) -> T {
        match self.value(category, key) {
            None => default,
            Some(value) => value.as_str().and_then(read).unwrap_or_else(|| {
                self.note(category, key);
                default
            }),
        }
    }

    fn on_off(&mut self, category: &str, key: &str, default: bool) -> bool {
        self.text(category, key, default, |text| match text {
            "On" => Some(true),
            "Off" => Some(false),
            _ => None,
        })
    }

    fn flag(&mut self, category: &str, key: &str, default: bool) -> bool {
        match self.value(category, key) {
            None => default,
            Some(Value::Bool(on)) => *on,
            Some(_) => {
                self.note(category, key);
                default
            }
        }
    }

    /// A level as the three-level rule writes it: the generation `false` is Off, toast `false` is Activity.
    fn level(&mut self, key: &str, default: Level) -> Level {
        match self.value(GENERATION, key) {
            None => default,
            Some(Value::Bool(false)) => Level::Off,
            Some(Value::Bool(true)) => match self.value(TOAST, key) {
                Some(Value::Bool(false)) => Level::Activity,
                None | Some(Value::Bool(true)) => Level::Banner,
                Some(_) => {
                    self.note(TOAST, key);
                    default
                }
            },
            Some(_) => {
                self.note(GENERATION, key);
                default
            }
        }
    }

    fn general(&mut self) -> NotificationSettings {
        let defaults = NotificationSettings::default();
        NotificationSettings {
            mute_all: self.on_off(TOAST, "muteGenericNotifications", defaults.mute_all),
            allow_urgent: self.on_off(TOAST, "allowUrgentNotifications", defaults.allow_urgent),
            play_sounds: self.text(SOUNDS, "alertSound", defaults.play_sounds, |text| match text {
                "All" => Some(true),
                "Off" => Some(false),
                _ => None,
            }),
            alert_sound: self.text(TOAST, "alertSoundType", defaults.alert_sound, AlertSound::from_wire),
            urgent_sounds: self.on_off(
                TOAST,
                "PlayNotificationSoundsForUrgentAndPriority",
                defaults.urgent_sounds,
            ),
            urgent_sound: self.text(
                TOAST,
                "alertUrgentSoundType",
                defaults.urgent_sound,
                UrgentSound::from_wire,
            ),
            call_sounds: self.on_off(SOUNDS, "incomingCallsAndMeetingStartSound", defaults.call_sounds),
            busy_sounds: self.on_off(
                TOAST,
                "PlayNotificationSoundsWhenBusyOrInMeetings",
                defaults.busy_sounds,
            ),
            previews: self.on_off(TOAST, "ShowPreviewInToasts", defaults.previews),
            during_meetings: !self.on_off(TOAST, "MuteNotificationsDuringMeetings", !defaults.during_meetings),
            missed_activity_emails: self.text(
                EMAIL,
                "EmailNotificationDelay",
                defaults.missed_activity_emails,
                EmailDelay::from_wire,
            ),
            ..defaults
        }
    }

    fn activity(&mut self, settings: &mut NotificationSettings) {
        let defaults = NotificationSettings::default();
        settings.chat_messages = match self.level(CHAT_KEYS[0], defaults.chat_messages) {
            Level::Activity => {
                self.note(TOAST, CHAT_KEYS[0]);
                defaults.chat_messages
            }
            level => level,
        };
        settings.mentions = self.flag(GENERATION, GLOBAL_MENTION, defaults.mentions);
        settings.channel_mentions = self.level(CHANNEL_MENTION_KEYS[0], defaults.channel_mentions);
        settings.tag_mentions = self.level(TAG_MENTION_KEYS[0], defaults.tag_mentions);
        settings.everyone_mentions = self.level(EVERYONE_MENTION_KEYS[0], defaults.everyone_mentions);
        settings.personal_mentions = self.level(PERSONAL_MENTION_KEYS[0], defaults.personal_mentions);
        settings.replies = self.level(REPLY_KEYS[0], defaults.replies);
        settings.likes = self.level(LIKE_KEYS[0], defaults.likes);
        settings.channel_posts = self.level(CHANNEL_POST, defaults.channel_posts);
        settings.include_replies = self.flag(GENERATION, CHANNEL_REPLY, defaults.include_replies);
    }

    fn meetings(&mut self, settings: &mut NotificationSettings) {
        let defaults = NotificationSettings::default();
        settings.meeting_start = self.flag(TOAST, MEETING_START, defaults.meeting_start);
        settings.meeting_join_bar = self.flag(TOAST, "liveMeetingStatusBanner", defaults.meeting_join_bar);
        settings.meet_now_start = self.flag(TOAST, "HuddleStartedNotification", defaults.meet_now_start);
        settings.accepted_meeting_chat = self.text(
            CHAT,
            "meetingChatNotificationForAcceptedMeetings",
            defaults.accepted_meeting_chat,
            MeetingChat::from_wire,
        );
        settings.tentative_meeting_chat = self.text(
            CHAT,
            "meetingChatNotificationForTentativeMeetings",
            defaults.tentative_meeting_chat,
            MeetingChat::from_wire,
        );
    }
}
