//! What the page shows of a change before the server's copy comes back: the value the next read gives, as
//! `teams_proto::PersonalSettings::apply` writes it and the read takes it.

use teams_proto::{Level, NotificationChange, NotificationSettings};

/// `settings` with `change` made.
pub(crate) fn with(mut settings: NotificationSettings, change: NotificationChange) -> NotificationSettings {
    use NotificationChange as C;
    let s = &mut settings;
    match change {
        C::MuteAll(on) => s.mute_all = on,
        C::AllowUrgent(on) => s.allow_urgent = on,
        C::PlaySounds(on) => s.play_sounds = on,
        C::AlertSound(sound) => s.alert_sound = sound,
        C::UrgentSounds(on) => s.urgent_sounds = on,
        C::UrgentSound(sound) => s.urgent_sound = sound,
        C::CallSounds(on) => s.call_sounds = on,
        C::BusySounds(on) => s.busy_sounds = on,
        C::Previews(on) => s.previews = on,
        C::DuringMeetings(on) => s.during_meetings = on,
        C::MissedActivityEmails(delay) => s.missed_activity_emails = delay,
        C::ChatMessages(level) => s.chat_messages = level,
        C::Mentions(on) => mentions(s, on),
        C::ChannelMentions(level) => s.channel_mentions = level,
        C::TagMentions(level) => s.tag_mentions = level,
        C::EveryoneMentions(level) => s.everyone_mentions = level,
        C::PersonalMentions(level) => s.personal_mentions = level,
        C::Replies(level) => s.replies = level,
        C::Likes(level) => s.likes = level,
        C::ChannelPosts(level) => {
            s.channel_posts = level;
            s.include_replies &= level != Level::Off;
        }
        C::IncludeReplies(on) => s.include_replies = on && s.channel_posts != Level::Off,
        C::MeetingStart(on) => s.meeting_start = on,
        C::MeetingJoinBar(on) => s.meeting_join_bar = on,
        C::MeetNowStart(on) => s.meet_now_start = on,
        C::AcceptedMeetingChat(choice) => s.accepted_meeting_chat = choice,
        C::TentativeMeetingChat(choice) => s.tentative_meeting_chat = choice,
        C::CalendarInvites(level) => s.calendar_invites = level,
        C::CalendarForwards(level) => s.calendar_forwards = level,
    }
    settings
}

/// The @Mentions switch: off turns every mention off; on shows the others in Activity and a personal one as a banner.
fn mentions(settings: &mut NotificationSettings, on: bool) {
    settings.mentions = on;
    let others = [
        &mut settings.channel_mentions,
        &mut settings.tag_mentions,
        &mut settings.everyone_mentions,
    ];
    if on {
        for level in others {
            if *level == Level::Off {
                *level = Level::Activity;
            }
        }
        settings.personal_mentions = Level::Banner;
    } else {
        for level in others {
            *level = Level::Off;
        }
        settings.personal_mentions = Level::Off;
    }
}
