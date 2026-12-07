//! The account's Teams notification options ([`NotificationSettings`], Settings > Notifications and activity), as the
//! desktop obeys them. The engine reads them from the server; [`NotificationRules`] keeps the last copy for the
//! account's alerts ([`crate::Models::notifications`]). Until the first copy comes, Teams' defaults hold.
//!
//! - **Banners** ([`banners_now`]): none while "Mute all" is on (calls and meetings still notify), nor while the
//!   account is in a call and "Show notifications during calls and meetings" is off.
//! - **A chat's message** shows a banner while "Chat message notifications" shows banners; a meeting's chat follows
//!   its meeting chat choice ([`meeting_chat_banner`]). **A channel's post** shows one by the channel's own choice or
//!   by "Posts in all shown channels" (and "Include replies"); a reply in a thread the account posted or replied in
//!   by "Replies to followed threads and posts".
//! - **A mention** ([`mention_scope`]) shows a banner as a mention only while its kind of mention is "Show in Activity
//!   and banner". A tag mention never names the account here: the app does not know who is in a tag.
//! - **Previews** ([`preview`]): off, a banner says [`HIDDEN_PREVIEW`] in place of the message's text.
//! - **Sounds** ([`message_sound`], [`call_sound`]): "Play sounds with notifications" with the alert sound the
//!   account chose ("Default" is the app's own sound), "Play sounds with incoming calls, requests to join, and meeting
//!   start notifications", and "Play sounds when I'm busy or in a meeting".
//! - **Meetings** ([`meeting_start_on`]): "Meeting start notifications" for a scheduled meeting's start, "Meet now
//!   start notifications" for a group chat's Meet now.
//!
//! The urgent and priority contact options, "Show meeting join bar" and "Likes and reactions" are shown and saved
//! only: no capture showed how Teams marks an urgent message (`docs/backlog/notification-options-shown-only.md`).

use std::sync::Arc;

use gpui::{App, AsyncApp, Entity};
use teams_proto::chat::MentionKind;
use teams_proto::{AlertSound, Level, MeetingChat, NotificationSettings};
use teams_store::Message;

use crate::bridge::Core;
use crate::models::Status;
use crate::rich_text::read_mentions;
use crate::sounds::SoundEvent;
pub use crate::sounds::busy;
use crate::sounds::synth::NamedSound;

/// What a banner says in place of the message's text while previews are off.
pub const HIDDEN_PREVIEW: &str = "Sent a message";

/// The account's notification options as the engine last told them (see the module docs).
#[derive(Debug, Default)]
pub struct NotificationRules {
    settings: NotificationSettings,
    read: bool,
    asked: bool,
}

impl NotificationRules {
    /// The options now: the engine's last copy, else Teams' defaults.
    #[must_use]
    pub fn settings(&self) -> &NotificationSettings {
        &self.settings
    }

    /// The engine told `settings`; whether they changed.
    pub fn told(&mut self, settings: NotificationSettings) -> bool {
        self.read = true;
        let changed = self.settings != settings;
        self.settings = settings;
        changed
    }

    /// Asks the engine for its copy once per account, when the engine reached the service ([`Status::reached`]); a copy
    /// told before the answer comes is kept.
    pub fn ask(rules: &Entity<Self>, core: &Arc<dyn Core>, status: &Entity<Status>, cx: &mut App) {
        if status.read(cx).reached() {
            Self::ask_now(rules, core, cx);
            return;
        }
        let (rules, core) = (rules.downgrade(), Arc::clone(core));
        cx.observe(status, move |status, cx| {
            if let Some(rules) = rules.upgrade().filter(|_| status.read(cx).reached()) {
                Self::ask_now(&rules, &core, cx);
            }
        })
        .detach();
    }

    fn ask_now(rules: &Entity<Self>, core: &Arc<dyn Core>, cx: &mut App) {
        let asked = rules.update(cx, |rules, _| std::mem::replace(&mut rules.asked, true));
        if asked {
            return;
        }
        let reply = core.notification_settings();
        let rules = rules.downgrade();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let Ok(settings) = reply.await else { return };
            let _ = rules.update(cx, |rules, cx| {
                if !rules.read && rules.told(settings) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// Whether a chat's, a channel's or an app's banner may show now (`in_call`: the account is in a call).
#[must_use]
pub fn banners_now(settings: &NotificationSettings, in_call: bool) -> bool {
    !settings.mute_all && meeting_banners_now(settings, in_call)
}

/// Whether a meeting's banner may show now: "Mute all" leaves meetings alone.
#[must_use]
pub fn meeting_banners_now(settings: &NotificationSettings, in_call: bool) -> bool {
    settings.during_meetings || !in_call
}

/// Whether a meeting's start shows a banner: a Meet now's (`meet_now`) by "Meet now start notifications", a scheduled
/// meeting's by "Meeting start notifications".
#[must_use]
pub fn meeting_start_on(settings: &NotificationSettings, meet_now: bool) -> bool {
    if meet_now {
        settings.meet_now_start
    } else {
        settings.meeting_start
    }
}

/// Which mention option a mention of the account falls under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MentionScope {
    /// "Personal @mentions".
    Personal,
    /// "Everyone in chat @mentions".
    Everyone,
    /// "Channel and team @mentions".
    ChannelOrTeam,
}

/// The mention of the account `message` carries, the most personal first; a channel or a team is mentioned only in a
/// channel's message (`channel`). `None` when it mentions none, or it is the account's own.
#[must_use]
pub fn mention_scope(message: &Message, me: &str, channel: bool) -> Option<MentionScope> {
    if message.sender.as_deref() == Some(me) {
        return None;
    }
    let mut scope = None;
    for mention in read_mentions(message.properties.as_deref()) {
        let found = match mention.kind {
            MentionKind::Everyone => MentionScope::Everyone,
            MentionKind::Channel | MentionKind::Team if channel => MentionScope::ChannelOrTeam,
            _ if mention.mri.as_deref() == Some(me) => return Some(MentionScope::Personal),
            _ => continue,
        };
        if scope != Some(MentionScope::Everyone) {
            scope = Some(found);
        }
    }
    scope
}

/// Whether a mention of `scope` shows a banner as a mention: the "@Mentions" switch on, its level a banner.
#[must_use]
pub fn mention_banner(settings: &NotificationSettings, scope: MentionScope) -> bool {
    let level = match scope {
        MentionScope::Personal => settings.personal_mentions,
        MentionScope::Everyone => settings.everyone_mentions,
        MentionScope::ChannelOrTeam => settings.channel_mentions,
    };
    settings.mentions && level == Level::Banner
}

/// Whether a chat's message shows a banner: "Chat message notifications" shows banners.
#[must_use]
pub fn chat_banner(settings: &NotificationSettings) -> bool {
    settings.chat_messages == Level::Banner
}

/// The account's answer to a meeting, as its meeting chat choices group them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeetingAnswer {
    /// Accepted or organized, or not known.
    Accepted,
    /// Tentative, or not answered.
    Tentative,
}

/// Whether a meeting chat's message shows a banner, for a meeting the account answered so (`participated`: it sent a
/// message in the chat or was in the meeting's call).
#[must_use]
pub fn meeting_chat_banner(settings: &NotificationSettings, answer: MeetingAnswer, participated: bool) -> bool {
    chat_banner(settings)
        && match meeting_chat_choice(settings, answer) {
            MeetingChat::Unmute => true,
            MeetingChat::Mute => false,
            MeetingChat::MuteUntilJoin => participated,
        }
}

/// The meeting chat choice for a meeting the account answered so.
#[must_use]
pub fn meeting_chat_choice(settings: &NotificationSettings, answer: MeetingAnswer) -> MeetingChat {
    match answer {
        MeetingAnswer::Accepted => settings.accepted_meeting_chat,
        MeetingAnswer::Tentative => settings.tentative_meeting_chat,
    }
}

/// Whether a channel's new post (or a reply to one, `reply`) shows a banner by "Posts in all shown channels" and
/// "Include replies".
#[must_use]
pub fn channel_banner(settings: &NotificationSettings, reply: bool) -> bool {
    settings.channel_posts == Level::Banner && (!reply || settings.include_replies)
}

/// Whether a reply in a thread the account follows shows a banner: "Replies to followed threads and posts".
#[must_use]
pub fn followed_reply_banner(settings: &NotificationSettings) -> bool {
    settings.replies == Level::Banner
}

/// What a banner says of a message whose text is `text`: the text, or [`HIDDEN_PREVIEW`] while previews are off.
#[must_use]
pub fn preview(settings: &NotificationSettings, text: String) -> String {
    if settings.previews {
        text
    } else {
        crate::l10n::tr(HIDDEN_PREVIEW).to_owned()
    }
}

/// The sound a banner plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerSound {
    /// The app's own sound of the event, from its sound pack ("Default").
    Pack(SoundEvent),
    /// The sound the account named.
    Named(NamedSound),
}

/// The sound a chat's, a channel's or an app's banner of `event` plays, if any (`busy`: [`busy`]).
#[must_use]
pub fn message_sound(settings: &NotificationSettings, event: SoundEvent, busy: bool) -> Option<BannerSound> {
    if !settings.play_sounds || busy && !settings.busy_sounds {
        return None;
    }
    Some(match settings.alert_sound {
        AlertSound::Default => BannerSound::Pack(event),
        named => BannerSound::Named(NamedSound::Alert(named)),
    })
}

/// Whether an incoming call's ringtone or a meeting's start plays its sound (`busy`: [`busy`]).
#[must_use]
pub fn call_sound(settings: &NotificationSettings, busy: bool) -> bool {
    settings.call_sounds && (settings.busy_sounds || !busy)
}

#[cfg(test)]
mod tests;
