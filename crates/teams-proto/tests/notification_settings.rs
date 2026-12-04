//! Synthetic notification settings and status contacts (`tests/fixtures/chatsvc/user-personal-settings.json`,
//! `tests/fixtures/mt/status-contacts.json`); no tenant data.

use serde_json::{Value, json};
use teams_proto::{
    AlertSound, CALENDAR_APP, CALENDAR_FORWARD_TYPES, CALENDAR_INVITE_TYPES, EmailDelay, FollowStatus, Level,
    MeetingChat, Method, NotificationChange, NotificationSettings, PersonalSettings, Read, Request, Service,
    SetUserGraphSettings, SetUserPersonalSettings, StatusContact, StatusContactsRead, UnfollowStatus, UrgentSound,
    UserGraphSettings,
};

const SETTINGS: &str = include_str!("../../../tests/fixtures/chatsvc/user-personal-settings.json");
const CONTACTS: &str = include_str!("../../../tests/fixtures/mt/status-contacts.json");

#[cfg(test)]
fn fixture() -> Value {
    serde_json::from_str(SETTINGS).unwrap()
}

#[cfg(test)]
/// The own-properties answer of `personal` and `graph`, each as JSON text.
fn answer(personal: &Value, graph: &Value) -> Vec<u8> {
    json!({"userPersonalSettings": personal.to_string(), "userGraphSettings": graph.to_string()})
        .to_string()
        .into_bytes()
}

#[cfg(test)]
fn personal(value: &Value) -> PersonalSettings {
    PersonalSettings::read_answer(&answer(value, &json!({}))).unwrap()
}

#[cfg(test)]
fn text_of(settings: &PersonalSettings) -> Value {
    serde_json::from_str(&settings.json_text()).unwrap()
}

#[cfg(test)]
/// The keys that `change` writes into empty settings.
fn written(change: NotificationChange) -> Value {
    let mut settings = PersonalSettings::default();
    settings.apply(change).unwrap();
    text_of(&settings)
}

#[test]
fn every_option_reads_its_stored_value() {
    let fixture = fixture();
    let read = NotificationSettings::from_answer(
        200,
        &answer(&fixture["userPersonalSettings"], &fixture["userGraphSettings"]),
    )
    .unwrap();
    let expected = NotificationSettings {
        mute_all: true,
        allow_urgent: false,
        play_sounds: false,
        alert_sound: AlertSound::Ping,
        urgent_sounds: false,
        urgent_sound: UrgentSound::Alarm,
        call_sounds: false,
        busy_sounds: false,
        previews: false,
        during_meetings: false,
        missed_activity_emails: EmailDelay::Daily,
        chat_messages: Level::Off,
        mentions: false,
        channel_mentions: Level::Activity,
        tag_mentions: Level::Off,
        everyone_mentions: Level::Banner,
        personal_mentions: Level::Activity,
        replies: Level::Off,
        likes: Level::Activity,
        channel_posts: Level::Banner,
        include_replies: true,
        meeting_start: false,
        meeting_join_bar: false,
        meet_now_start: true,
        accepted_meeting_chat: MeetingChat::Mute,
        tentative_meeting_chat: MeetingChat::Unmute,
        calendar_invites: Level::Banner,
        calendar_forwards: Level::Off,
        unfamiliar: Vec::new(),
    };
    assert_eq!(read, expected);
}

#[test]
fn absent_settings_read_as_the_teams_defaults() {
    let defaults = NotificationSettings::default();
    assert_eq!(NotificationSettings::from_answer(200, b"{}").unwrap(), defaults);
    let absent = br#"{"errorCode":404,"standardizedError":{"errorCode":404,"errorSubCode":1}}"#;
    assert_eq!(NotificationSettings::from_answer(404, absent).unwrap(), defaults);
    assert!(defaults.allow_urgent && defaults.during_meetings && defaults.meeting_start && !defaults.meet_now_start);
    assert_eq!(defaults.missed_activity_emails, EmailDelay::Hourly);
    assert_eq!(defaults.channel_posts, Level::Off);
    assert_eq!(defaults.calendar_invites, Level::Activity);
    assert_eq!(defaults.tentative_meeting_chat, MeetingChat::MuteUntilJoin);
    assert_eq!(
        NotificationSettings::of(&PersonalSettings::default(), &UserGraphSettings::default()),
        defaults
    );
}

#[test]
fn a_bad_answer_is_an_error_and_an_unfamiliar_value_shows_its_default() {
    for (status, body) in [
        (200, "broken"),
        (200, r#"{"userPersonalSettings": {}}"#),
        (200, r#"{"userPersonalSettings": "[]"}"#),
        (200, r#"{"userGraphSettings": "broken"}"#),
        (404, "{}"),
        (500, "{}"),
    ] {
        assert!(
            NotificationSettings::from_answer(status, body.as_bytes()).is_err(),
            "{body}"
        );
    }
    let odd = json!({
        "toastSettings": {"muteGenericNotifications": true, "alertSoundType": "Gong", "liveMeetingStatusBanner": "On"},
        "soundsSettings": "made up",
        "activityGenerationSettings": {"Chat": true, "Mention_Tag": "yes", "Reply": true},
        "chatSettings": {"meetingChatNotificationForAcceptedMeetings": 3},
    });
    let mut toast = odd.clone();
    toast["toastSettings"]["Chat"] = json!(false);
    toast["toastSettings"]["Reply"] = json!(1);
    let graph = json!({CALENDAR_APP: {"activityGenerationSettings": {"privateMeetingCreated": "on"}}});
    let read = NotificationSettings::from_answer(200, &answer(&toast, &graph)).unwrap();
    let defaults = NotificationSettings::default();
    assert_eq!(read.mute_all, defaults.mute_all);
    assert_eq!(read.alert_sound, defaults.alert_sound);
    assert_eq!(
        read.chat_messages, defaults.chat_messages,
        "Show in Activity is no choice of chat messages"
    );
    assert_eq!(read.tag_mentions, defaults.tag_mentions);
    assert_eq!(read.replies, defaults.replies);
    assert_eq!(read.calendar_invites, Level::Activity);
    assert_eq!(
        read.unfamiliar,
        [
            "toastSettings.muteGenericNotifications",
            "soundsSettings.alertSound",
            "toastSettings.alertSoundType",
            "soundsSettings.incomingCallsAndMeetingStartSound",
            "toastSettings.Chat",
            "activityGenerationSettings.Mention_Tag",
            "toastSettings.Reply",
            "toastSettings.liveMeetingStatusBanner",
            "chatSettings.meetingChatNotificationForAcceptedMeetings",
            &format!("{CALENDAR_APP}.privateMeetingCreated"),
        ]
    );
}

#[test]
fn a_change_keeps_every_other_key_and_the_write_puts_the_whole_object() {
    let fixture = fixture();
    let mut settings = personal(&fixture["userPersonalSettings"]);
    settings.apply(NotificationChange::MuteAll(false)).unwrap();
    let mut expected = fixture["userPersonalSettings"].clone();
    expected["toastSettings"]["muteGenericNotifications"] = json!("Off");
    assert_eq!(text_of(&settings), expected);
    let write = SetUserPersonalSettings(settings.clone());
    assert_eq!(write.method(), Method::Put);
    assert_eq!(write.service(), Service::ChatService);
    assert_eq!(write.endpoint().segments(), ["v1", "users", "ME", "properties"]);
    assert_eq!(
        write.endpoint().query(),
        [("name".to_owned(), "userPersonalSettings".to_owned())]
    );
    assert_eq!(
        write.body().unwrap(),
        json!({"userPersonalSettings": settings.json_text()})
    );
    assert!(write.is_write());
    assert!(format!("{settings:?}").find("muteGeneric").is_none());
}

#[test]
fn the_switches_and_pickers_write_their_captured_values() {
    use NotificationChange as C;
    let cases = [
        (
            C::MuteAll(true),
            json!({"toastSettings": {"muteGenericNotifications": "On"}}),
        ),
        (
            C::AllowUrgent(false),
            json!({"toastSettings": {"allowUrgentNotifications": "Off"}}),
        ),
        (C::PlaySounds(true), json!({"soundsSettings": {"alertSound": "All"}})),
        (C::PlaySounds(false), json!({"soundsSettings": {"alertSound": "Off"}})),
        (
            C::AlertSound(AlertSound::Summon),
            json!({"toastSettings": {"alertSoundType": "Summon"}}),
        ),
        (
            C::UrgentSounds(true),
            json!({"toastSettings": {"PlayNotificationSoundsForUrgentAndPriority": "On"}}),
        ),
        (
            C::UrgentSound(UrgentSound::Default),
            json!({"toastSettings": {"alertUrgentSoundType": "DefaultUrgent"}}),
        ),
        (
            C::CallSounds(false),
            json!({"soundsSettings": {"incomingCallsAndMeetingStartSound": "Off"}}),
        ),
        (
            C::BusySounds(true),
            json!({"toastSettings": {"PlayNotificationSoundsWhenBusyOrInMeetings": "On"}}),
        ),
        (
            C::Previews(false),
            json!({"toastSettings": {"ShowPreviewInToasts": "Off"}}),
        ),
        (
            C::DuringMeetings(false),
            json!({"toastSettings": {"MuteNotificationsDuringMeetings": "On"}}),
        ),
        (
            C::DuringMeetings(true),
            json!({"toastSettings": {"MuteNotificationsDuringMeetings": "Off"}}),
        ),
        (
            C::MissedActivityEmails(EmailDelay::EveryTenMinutes),
            json!({"emailSettings": {"EmailNotificationDelay": "Every10Mins"}}),
        ),
        (
            C::AcceptedMeetingChat(MeetingChat::MuteUntilJoin),
            json!({"chatSettings": {"meetingChatNotificationForAcceptedMeetings": "MeetingsUserParticipatesIn"}}),
        ),
        (
            C::TentativeMeetingChat(MeetingChat::Mute),
            json!({"chatSettings": {"meetingChatNotificationForTentativeMeetings": "MeetingsManuallyUnmuted"}}),
        ),
        (
            C::MeetingJoinBar(false),
            json!({"toastSettings": {"liveMeetingStatusBanner": false}}),
        ),
        (
            C::MeetNowStart(true),
            json!({"toastSettings": {"HuddleStartedNotification": true}}),
        ),
        (
            C::MeetingStart(false),
            json!({"toastSettings": {"MeetingWentLiveNotification": false}}),
        ),
        (
            C::MeetingStart(true),
            json!({"toastSettings": {"MeetingWentLiveNotification": true},
                "activityGenerationSettings": {"MeetingWentLiveNotification": true},
                "emailSettings": {"MeetingWentLiveNotification": true}}),
        ),
    ];
    for (change, expected) in cases {
        assert_eq!(written(change), expected, "{change:?}");
    }
}

#[test]
fn the_three_level_rule_sets_each_key_of_an_option() {
    use NotificationChange as C;
    let banner = json!({"activityGenerationSettings": {"Reply": true, "ReplyToReply": true},
        "toastSettings": {"Reply": true, "ReplyToReply": true}, "emailSettings": {"Reply": true, "ReplyToReply": true}});
    assert_eq!(written(C::Replies(Level::Banner)), banner);
    let activity = json!({"activityGenerationSettings": {"Like": true, "LikeInChat_v2": true},
        "toastSettings": {"Like": false, "LikeInChat_v2": false}, "emailSettings": {"Like": false, "LikeInChat_v2": false}});
    assert_eq!(written(C::Likes(Level::Activity)), activity);
    let mut settings = personal(&json!({"toastSettings": {"Chat": true}, "emailSettings": {"Chat": true}}));
    settings.apply(C::ChatMessages(Level::Off)).unwrap();
    assert_eq!(
        text_of(&settings),
        json!({"activityGenerationSettings": {"Chat": false}, "toastSettings": {"Chat": true}, "emailSettings": {"Chat": true}}),
        "Off keeps the toast and the email"
    );
    for (change, keys) in [
        (
            C::ChannelMentions(Level::Off),
            ["Mention_Team", "Visible_ChannelMention_v2"].as_slice(),
        ),
        (C::TagMentions(Level::Off), ["Mention_Tag"].as_slice()),
        (C::EveryoneMentions(Level::Off), ["MentionInChat_Everyone"].as_slice()),
        (
            C::PersonalMentions(Level::Activity),
            ["Mention_Person", "MentionInChat_Person_v2"].as_slice(),
        ),
    ] {
        let value = written(change);
        let generation = value["activityGenerationSettings"].as_object().unwrap();
        let mut keys = keys.to_vec();
        keys.sort_unstable();
        // serde_json keeps the insertion order when another crate of the build turns on `preserve_order`
        let mut written_keys = generation.keys().map(String::as_str).collect::<Vec<_>>();
        written_keys.sort_unstable();
        assert_eq!(written_keys, keys, "{change:?}");
    }
}

#[test]
fn the_mentions_switch_turns_every_mention_off_and_on_as_teams_does() {
    let mut settings = PersonalSettings::default();
    settings.apply(NotificationChange::Mentions(false)).unwrap();
    let off = text_of(&settings);
    for key in [
        "Mention_Team",
        "Visible_ChannelMention_v2",
        "Mention_Tag",
        "MentionInChat_Everyone",
        "Mention_Person",
        "MentionInChat_Person_v2",
    ] {
        for category in ["activityGenerationSettings", "toastSettings", "emailSettings"] {
            assert_eq!(off[category][key], false, "{category}.{key}");
        }
    }
    assert_eq!(off["activityGenerationSettings"]["Global_Mention"], false);
    assert!(off["toastSettings"].get("Global_Mention").is_none());
    let read = NotificationSettings::of(&settings, &UserGraphSettings::default());
    assert!(!read.mentions);
    assert_eq!(read.channel_mentions, Level::Off);
    settings.apply(NotificationChange::Mentions(true)).unwrap();
    let read = NotificationSettings::of(&settings, &UserGraphSettings::default());
    assert!(read.mentions);
    assert_eq!(read.personal_mentions, Level::Banner);
    assert_eq!(read.channel_mentions, Level::Activity);
    assert_eq!(read.tag_mentions, Level::Activity);
    assert_eq!(read.everyone_mentions, Level::Activity);
}

#[test]
fn channel_posts_off_clears_both_keys_and_include_replies_follows_the_posts() {
    use NotificationChange as C;
    let mut settings = PersonalSettings::default();
    settings.apply(C::IncludeReplies(true)).unwrap();
    let read = |settings: &PersonalSettings| NotificationSettings::of(settings, &UserGraphSettings::default());
    assert!(!read(&settings).include_replies, "not while the posts are off");
    settings.apply(C::ChannelPosts(Level::Activity)).unwrap();
    settings.apply(C::IncludeReplies(true)).unwrap();
    assert_eq!(read(&settings).channel_posts, Level::Activity);
    assert!(read(&settings).include_replies);
    settings.apply(C::ChannelPosts(Level::Banner)).unwrap();
    let value = text_of(&settings);
    assert_eq!(
        value["toastSettings"]["Visible_ChannelReplyMessage_v2"], true,
        "the replies follow the posts"
    );
    settings.apply(C::ChannelPosts(Level::Off)).unwrap();
    let value = text_of(&settings);
    for key in ["Visible_ChannelNewMessage_v2", "Visible_ChannelReplyMessage_v2"] {
        for category in ["activityGenerationSettings", "toastSettings", "emailSettings"] {
            assert_eq!(value[category][key], false, "{category}.{key}");
        }
    }
    settings.apply(C::ChannelPosts(Level::Banner)).unwrap();
    assert!(!read(&settings).include_replies);
    settings.apply(C::IncludeReplies(true)).unwrap();
    settings.apply(C::IncludeReplies(false)).unwrap();
    assert!(!read(&settings).include_replies);
}

#[test]
fn a_category_in_an_unknown_shape_is_not_overwritten() {
    let original = json!({"toastSettings": [], "emailSettings": "x"});
    let mut settings = personal(&original);
    for change in [
        NotificationChange::MuteAll(true),
        NotificationChange::MissedActivityEmails(EmailDelay::Off),
        NotificationChange::Replies(Level::Banner),
        NotificationChange::CalendarInvites(Level::Off),
    ] {
        assert!(settings.apply(change).is_err(), "{change:?}");
    }
    assert_eq!(text_of(&settings), original);
}

#[test]
fn the_calendar_options_write_user_graph_settings_and_keep_other_apps() {
    let fixture = fixture();
    let graph = fixture["userGraphSettings"].clone();
    let body = json!({"userGraphSettings": graph.to_string()}).to_string();
    let mut settings = UserGraphSettings::read_answer(body.as_bytes()).unwrap();
    let (types, level) = NotificationChange::CalendarInvites(Level::Off).calendar().unwrap();
    assert_eq!(types, CALENDAR_INVITE_TYPES);
    settings.set_calendar(types, level).unwrap();
    let (types, level) = NotificationChange::CalendarForwards(Level::Activity)
        .calendar()
        .unwrap();
    assert_eq!(types, CALENDAR_FORWARD_TYPES);
    settings.set_calendar(types, level).unwrap();
    let value: Value = serde_json::from_str(&settings.json_text()).unwrap();
    assert_eq!(value["made-up-app"], graph["made-up-app"]);
    for kind in CALENDAR_INVITE_TYPES {
        assert_eq!(value[CALENDAR_APP]["activityGenerationSettings"][kind], false);
        assert_eq!(value[CALENDAR_APP]["toastSettings"][kind], false);
    }
    for kind in CALENDAR_FORWARD_TYPES {
        assert_eq!(value[CALENDAR_APP]["activityGenerationSettings"][kind], true);
        assert_eq!(value[CALENDAR_APP]["toastSettings"][kind], false);
    }
    assert_eq!(settings.calendar_level(CALENDAR_INVITE_TYPES), (Level::Off, true));
    assert_eq!(settings.calendar_level(CALENDAR_FORWARD_TYPES), (Level::Activity, true));
}

#[test]
fn a_calendar_level_reads_back_and_the_write_names_its_property() {
    let fixture = fixture();
    let body = json!({"userGraphSettings": fixture["userGraphSettings"].to_string()}).to_string();
    let mut settings = UserGraphSettings::read_answer(body.as_bytes()).unwrap();
    settings.set_calendar(CALENDAR_INVITE_TYPES, Level::Banner).unwrap();
    assert_eq!(settings.calendar_level(CALENDAR_INVITE_TYPES), (Level::Banner, true));
    assert_eq!(settings.calendar_level(&[]), (Level::Activity, true));
    assert_eq!(NotificationChange::Replies(Level::Off).calendar(), None);
    let write = SetUserGraphSettings(settings);
    assert_eq!(
        write.endpoint().query(),
        [("name".to_owned(), "userGraphSettings".to_owned())]
    );
}

#[test]
fn a_calendar_change_refuses_a_calendar_entry_of_another_shape() {
    let mut odd = UserGraphSettings::read_answer(
        json!({"userGraphSettings": json!({CALENDAR_APP: []}).to_string()})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert!(odd.set_calendar(CALENDAR_INVITE_TYPES, Level::Off).is_err());
    let mut odd = UserGraphSettings::read_answer(
        json!({"userGraphSettings": json!({CALENDAR_APP: {"toastSettings": 1}}).to_string()})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert!(odd.set_calendar(CALENDAR_INVITE_TYPES, Level::Off).is_err());
}

#[test]
fn a_change_keeps_stable_names_in_the_outbox() {
    let changes = [
        (
            NotificationChange::MuteAll(true),
            json!({"option": "mute_all", "value": true}),
        ),
        (
            NotificationChange::MissedActivityEmails(EmailDelay::EveryEightHours),
            json!({"option": "missed_activity_emails", "value": "every_eight_hours"}),
        ),
        (
            NotificationChange::CalendarForwards(Level::Banner),
            json!({"option": "calendar_forwards", "value": "banner"}),
        ),
        (
            NotificationChange::TentativeMeetingChat(MeetingChat::MuteUntilJoin),
            json!({"option": "tentative_meeting_chat", "value": "mute_until_join"}),
        ),
        (
            NotificationChange::UrgentSound(UrgentSound::Escalate),
            json!({"option": "urgent_sound", "value": "escalate"}),
        ),
    ];
    for (change, stored) in changes {
        assert_eq!(serde_json::to_value(change).unwrap(), stored);
        assert_eq!(serde_json::from_value::<NotificationChange>(stored).unwrap(), change);
    }
    for (sound, wire) in [
        (AlertSound::Default, "Default"),
        (AlertSound::Vibe, "Vibe"),
        (AlertSound::Nudge, "Nudge"),
    ] {
        assert_eq!(sound.wire(), wire);
        assert_eq!(AlertSound::from_wire(wire), Some(sound));
    }
    for sound in [AlertSound::Tap, AlertSound::Flick, AlertSound::Pluck] {
        assert_eq!(AlertSound::from_wire(sound.wire()), Some(sound));
    }
    for delay in [EmailDelay::Immediately, EmailDelay::Hourly, EmailDelay::Off] {
        assert_eq!(EmailDelay::from_wire(delay.wire()), Some(delay));
    }
    assert_eq!(EmailDelay::Off.wire(), "Never");
    assert_eq!(UrgentSound::from_wire("Prioritize"), Some(UrgentSound::Prioritize));
    assert_eq!(UrgentSound::from_wire("Default"), None);
}

#[test]
fn the_contact_list_reads_followed_people() {
    let fixture: Value = serde_json::from_str(CONTACTS).unwrap();
    let contacts = StatusContact::list_answer(fixture["list"].to_string().as_bytes()).unwrap();
    assert_eq!(contacts.len(), 3);
    assert!(contacts[0].followed);
    assert_eq!(contacts[0].mri.as_deref(), Some("8:orgid:<guid:c1>"));
    assert_eq!(contacts[0].default_email(), Some("first@example.com"));
    assert!(!format!("{:?}", contacts[0]).contains("first@"));
    assert!(!contacts[1].followed);
    assert_eq!(contacts[2].mri, None);
    assert!(StatusContact::list_answer(b"{}").is_err());
    assert!(StatusContact::list_answer(b"broken").is_err());
    let created = StatusContact::created_answer(fixture["created"].to_string().as_bytes()).unwrap();
    assert_eq!(created.id, "made-up-contact-5");
    assert!(StatusContact::created_answer(b"{}").is_err());
    assert!(StatusContact::created_answer(b"broken").is_err());
}

#[test]
fn the_contact_read_has_the_captured_shape() {
    assert_eq!(StatusContactsRead.service(), Service::MiddleTier);
    assert_eq!(StatusContactsRead.endpoint().segments(), ["beta", "contactsv3"]);
    assert_eq!(
        StatusContactsRead.endpoint().query(),
        [("pageSize".to_owned(), "200".to_owned())]
    );
}

#[test]
fn a_follow_has_the_captured_shape() {
    let tenant = "00000000-0000-4000-8000-0000000000aa";
    let follow = FollowStatus::new("8:orgid:00000000-0000-4000-8000-00000000c005", tenant).unwrap();
    assert_eq!(follow.method(), Method::Post);
    assert_eq!(follow.service(), Service::MiddleTier);
    assert_eq!(follow.endpoint().segments(), ["beta", "contactsv3"]);
    assert_eq!(
        follow.body().unwrap(),
        json!({"mri": "8:orgid:00000000-0000-4000-8000-00000000c005", "names": [],
            "webAccounts": [{"userId": format!("OID:00000000-0000-4000-8000-00000000c005@{tenant}"),
                "service": "Profile", "source": "Profile"}],
            "systemTags": [{"displayName": "Tagged"}]})
    );
    assert!(follow.is_write());
    assert!(FollowStatus::new("28:bot", tenant).is_none());
    assert!(FollowStatus::new("8:orgid:", tenant).is_none());
    assert!(FollowStatus::new("8:orgid:00000000-0000-4000-8000-00000000c005", "").is_none());
}

#[test]
fn an_unfollow_has_the_captured_shape() {
    let mri = "8:orgid:00000000-0000-4000-8000-00000000c001";
    let unfollow = UnfollowStatus::new("made-up-contact-1", mri, Some("first@lab.example.invalid")).unwrap();
    assert_eq!(unfollow.method(), Method::Patch);
    assert_eq!(
        unfollow.endpoint().segments(),
        ["beta", "contactsv3", "made-up-contact-1"]
    );
    assert_eq!(
        unfollow.endpoint().query(),
        [("isConcatenatedId".to_owned(), "false".to_owned())]
    );
    assert_eq!(
        unfollow.body().unwrap(),
        json!({"id": "made-up-contact-1", "mri": mri, "defaultEmail": "first@lab.example.invalid",
            "systemTags": [{"displayName": "Tagged", "action": "Delete"}]})
    );
    assert!(!format!("{unfollow:?}").contains("first@"));
    let without = UnfollowStatus::new("made-up-contact-3", mri, None).unwrap();
    assert!(without.body().unwrap().get("defaultEmail").is_none());
    assert!(UnfollowStatus::new("", mri, None).is_none());
    assert!(UnfollowStatus::new("made-up-contact-3", "", None).is_none());
}
