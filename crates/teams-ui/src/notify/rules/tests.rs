use teams_proto::UrgentSound;

use super::*;
use crate::settings::{ManualStatus, Settings};

const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
const OTHER: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";

fn mentioning(kind: &str, mri: Option<&str>) -> Message {
    let mri = mri.map_or_else(String::new, |mri| format!(",\"mri\":\"{mri}\""));
    let mentions = format!("[{{\"itemid\":0,\"mentionType\":\"{kind}\"{mri},\"displayName\":\"Made-up\"}}]");
    Message {
        conversation_id: "19:chat@thread.v2".to_owned(),
        id: "1".to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(OTHER.to_owned()),
        sender_name: None,
        message_type: "RichText/Html".to_owned(),
        content: "<p>hi</p>".to_owned(),
        properties: Some(serde_json::json!({ "mentions": mentions }).to_string()),
        arrival_time: 1,
        compose_time: None,
        edit_time: None,
        delete_time: None,
    }
}

#[test]
fn mute_all_and_calls_hold_banners_back_but_meetings_ignore_mute_all() {
    let defaults = NotificationSettings::default();
    assert!(banners_now(&defaults, false) && banners_now(&defaults, true));
    let muted = NotificationSettings {
        mute_all: true,
        ..NotificationSettings::default()
    };
    assert!(!banners_now(&muted, false));
    assert!(meeting_banners_now(&muted, false), "calls and meetings still notify");
    let quiet_in_calls = NotificationSettings {
        during_meetings: false,
        ..NotificationSettings::default()
    };
    assert!(banners_now(&quiet_in_calls, false));
    assert!(!banners_now(&quiet_in_calls, true));
    assert!(!meeting_banners_now(&quiet_in_calls, true));
}

#[test]
fn meeting_starts_follow_their_own_options() {
    let defaults = NotificationSettings::default();
    assert!(meeting_start_on(&defaults, false));
    assert!(!meeting_start_on(&defaults, true), "Teams leaves Meet now off");
    let swapped = NotificationSettings {
        meeting_start: false,
        meet_now_start: true,
        ..NotificationSettings::default()
    };
    assert!(!meeting_start_on(&swapped, false));
    assert!(meeting_start_on(&swapped, true));
}

#[test]
fn a_mention_s_scope_is_the_most_personal_one() {
    assert_eq!(
        mention_scope(&mentioning("person", Some(ME)), ME, false),
        Some(MentionScope::Personal)
    );
    assert_eq!(mention_scope(&mentioning("person", Some(OTHER)), ME, false), None);
    assert_eq!(
        mention_scope(&mentioning("everyone", None), ME, false),
        Some(MentionScope::Everyone)
    );
    assert_eq!(
        mention_scope(&mentioning("channel", None), ME, true),
        Some(MentionScope::ChannelOrTeam)
    );
    assert_eq!(
        mention_scope(&mentioning("team", None), ME, true),
        Some(MentionScope::ChannelOrTeam)
    );
    assert_eq!(
        mention_scope(&mentioning("channel", None), ME, false),
        None,
        "not a channel"
    );
    assert_eq!(
        mention_scope(&mentioning("tag", None), ME, true),
        None,
        "a tag's people aren't known"
    );
    let mut own = mentioning("everyone", None);
    own.sender = Some(ME.to_owned());
    assert_eq!(mention_scope(&own, ME, false), None);
    let both = Message {
        properties: Some(
            serde_json::json!({"mentions": serde_json::json!([
                {"itemid": 0, "mentionType": "everyone"},
                {"itemid": 1, "mentionType": "person", "mri": ME},
            ])
            .to_string()})
            .to_string(),
        ),
        ..mentioning("everyone", None)
    };
    assert_eq!(mention_scope(&both, ME, false), Some(MentionScope::Personal));
}

#[test]
fn a_mention_shows_as_one_only_at_the_banner_level_with_the_switch_on() {
    let defaults = NotificationSettings::default();
    for scope in [
        MentionScope::Personal,
        MentionScope::Everyone,
        MentionScope::ChannelOrTeam,
    ] {
        assert!(mention_banner(&defaults, scope), "{scope:?}");
    }
    let lowered = NotificationSettings {
        personal_mentions: Level::Activity,
        everyone_mentions: Level::Off,
        channel_mentions: Level::Activity,
        ..NotificationSettings::default()
    };
    assert!(!mention_banner(&lowered, MentionScope::Personal));
    assert!(!mention_banner(&lowered, MentionScope::Everyone));
    assert!(!mention_banner(&lowered, MentionScope::ChannelOrTeam));
    let off = NotificationSettings {
        mentions: false,
        ..NotificationSettings::default()
    };
    assert!(!mention_banner(&off, MentionScope::Personal));
}

#[test]
fn chat_messages_channel_posts_and_followed_replies_follow_their_levels() {
    let defaults = NotificationSettings::default();
    assert!(chat_banner(&defaults));
    assert!(!channel_banner(&defaults, false), "Teams leaves the posts off");
    assert!(followed_reply_banner(&defaults));
    let changed = NotificationSettings {
        chat_messages: Level::Off,
        channel_posts: Level::Banner,
        replies: Level::Activity,
        ..NotificationSettings::default()
    };
    assert!(!chat_banner(&changed));
    assert!(channel_banner(&changed, false));
    assert!(!channel_banner(&changed, true), "Include replies off");
    assert!(!followed_reply_banner(&changed));
    let with_replies = NotificationSettings {
        include_replies: true,
        ..changed
    };
    assert!(channel_banner(&with_replies, true));
    let activity = NotificationSettings {
        channel_posts: Level::Activity,
        ..with_replies
    };
    assert!(!channel_banner(&activity, false) && !channel_banner(&activity, true));
}

#[test]
fn a_meeting_chat_follows_the_choice_of_the_account_s_answer() {
    let defaults = NotificationSettings::default();
    assert!(meeting_chat_banner(&defaults, MeetingAnswer::Accepted, false));
    assert!(!meeting_chat_banner(&defaults, MeetingAnswer::Tentative, false));
    assert!(meeting_chat_banner(&defaults, MeetingAnswer::Tentative, true));
    let muted = NotificationSettings {
        accepted_meeting_chat: MeetingChat::Mute,
        tentative_meeting_chat: MeetingChat::Unmute,
        ..NotificationSettings::default()
    };
    assert!(!meeting_chat_banner(&muted, MeetingAnswer::Accepted, true));
    assert!(meeting_chat_banner(&muted, MeetingAnswer::Tentative, false));
    let no_chats = NotificationSettings {
        chat_messages: Level::Off,
        ..muted
    };
    assert!(!meeting_chat_banner(&no_chats, MeetingAnswer::Tentative, false));
}

#[test]
fn previews_off_hide_the_text() {
    let defaults = NotificationSettings::default();
    assert_eq!(preview(&defaults, "lunch?".to_owned()), "lunch?");
    let hidden = NotificationSettings {
        previews: false,
        ..defaults
    };
    assert_eq!(preview(&hidden, "lunch?".to_owned()), HIDDEN_PREVIEW);
}

#[test]
fn the_sounds_follow_their_switches_the_named_sound_and_the_busy_option() {
    let defaults = NotificationSettings::default();
    let event = SoundEvent::Mention;
    assert_eq!(message_sound(&defaults, event, false), Some(BannerSound::Pack(event)));
    assert_eq!(message_sound(&defaults, event, true), Some(BannerSound::Pack(event)));
    let ping = NotificationSettings {
        alert_sound: AlertSound::Ping,
        ..NotificationSettings::default()
    };
    assert_eq!(
        message_sound(&ping, event, false),
        Some(BannerSound::Named(NamedSound::Alert(AlertSound::Ping)))
    );
    let silent = NotificationSettings {
        play_sounds: false,
        ..NotificationSettings::default()
    };
    assert_eq!(message_sound(&silent, event, false), None);
    assert!(call_sound(&silent, false), "the calls' own switch");
    let not_busy = NotificationSettings {
        busy_sounds: false,
        urgent_sound: UrgentSound::Alarm,
        ..NotificationSettings::default()
    };
    assert_eq!(message_sound(&not_busy, event, true), None);
    assert!(message_sound(&not_busy, event, false).is_some());
    assert!(!call_sound(&not_busy, true) && call_sound(&not_busy, false));
    let no_calls = NotificationSettings {
        call_sounds: false,
        ..NotificationSettings::default()
    };
    assert!(!call_sound(&no_calls, false));
}

#[test]
fn busy_is_a_call_or_a_busy_status() {
    let mut local = Settings::default();
    assert!(!busy(&local, ME, false));
    assert!(busy(&local, ME, true));
    local.set_manual_status(ME, ManualStatus::DoNotDisturb);
    assert!(busy(&local, ME, false));
    local.set_manual_status(ME, ManualStatus::Busy);
    assert!(busy(&local, ME, false));
    local.set_manual_status(ME, ManualStatus::Away);
    assert!(!busy(&local, ME, false));
}

#[test]
fn a_copy_told_counts_as_read_and_says_whether_it_changed() {
    let mut rules = NotificationRules::default();
    assert!(!rules.read);
    assert!(!rules.told(NotificationSettings::default()), "Teams' defaults already");
    assert!(rules.read);
    let muted = NotificationSettings {
        mute_all: true,
        ..NotificationSettings::default()
    };
    assert!(rules.told(muted.clone()));
    assert_eq!(rules.settings(), &muted);
}
