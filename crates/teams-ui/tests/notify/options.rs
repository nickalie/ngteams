//! The notifier follows the account's Teams notification options (`teams_ui::notify::rules`): previews, the mention
//! levels, channel posts and followed replies, meeting chats, the sounds, the dismiss time, the test notification and
//! the status notifications. Every id and name is made up.

use teams_core::{Availability, CatchUpReport, Cause, EngineError, EventResponse, StatusFollow};
use teams_proto::{AlertSound, MeetingChat};
use teams_store::{OutboxKind, OutboxState};
use teams_ui::notify::rules::HIDDEN_PREVIEW;
use teams_ui::settings::{DismissAfter, ManualStatus, attach_sounds};
use teams_ui::sounds::SoundEvent;
use teams_ui::sounds::synth::NamedSound;

use super::*;

const MEETING: &str = "19:meeting_MadeUpOptionsSync01@thread.v2";

/// `message` with a mention of everyone in its properties.
fn mentioning_everyone(mut message: Message) -> Message {
    message.properties = Some(
        serde_json::json!({"mentions": serde_json::json!([{"itemid": 0, "mentionType": "everyone"}]).to_string()})
            .to_string(),
    );
    message
}

/// The channel's own preferences, none set: only the account's options decide.
fn plain_channel(n: &Notifying) {
    n.rig.core.channel_data.lock().unwrap().insert(
        format!("preferences:{CHANNEL}"),
        teams_proto::ChannelData(serde_json::json!({"properties": {}})),
    );
}

fn with_sounds(n: &Notifying) -> Arc<SoundNotices> {
    let sounds = Arc::new(SoundNotices::default());
    n.rig.cx.update(|cx| attach_sounds(&n.settings, sounds.clone(), cx));
    sounds
}

fn test_notification(n: &Notifying) {
    n.rig.cx.update(|cx| {
        n.rig
            .models
            .feed
            .update(cx, |_, cx| cx.emit(teams_ui::models::FeedEvent::TestNotification));
    });
    n.settle();
}

#[test]
fn previews_off_hide_the_text_of_a_message_a_collapsed_chat_and_an_app_item() {
    let n = Notifying::start(Settings::default());
    n.tell(NotificationSettings {
        previews: false,
        ..NotificationSettings::default()
    });
    n.arrive(
        message(AB, "1", LAB_B, "<p>the secret plan</p>", 5_000),
        Source::Delivery,
    );
    n.settle();
    let shown = n.server.shown();
    assert_eq!(
        (shown[0].summary.as_str(), shown[0].body.as_str()),
        ("Bee", HIDDEN_PREVIEW)
    );
    *n.rig.core.app_settings.lock().unwrap() = Some(teams_proto::UserGraphSettings::default());
    n.arrive(app_item("9", APP_TYPE, 5_100, false), Source::Delivery);
    n.settle();
    let item = n.server.shown().pop().unwrap();
    assert_eq!(
        (item.summary.as_str(), item.body.as_str()),
        ("Build finished", "Made-up flows")
    );
    assert!(n.server.shown().iter().all(|notice| !notice.body.contains("secret")));
}

#[test]
fn a_mention_below_the_banner_level_shows_as_a_plain_message_or_not_at_all() {
    let n = Notifying::start(Settings::default());
    n.tell(NotificationSettings {
        personal_mentions: Level::Activity,
        everyone_mentions: Level::Off,
        ..NotificationSettings::default()
    });
    n.arrive(
        mentioning(message(TRIO, "1", LAB_B, "<p>see this</p>", 5_000), LAB_A),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(
        n.server.shown()[0].kind,
        NoticeKind::Message,
        "the chat's rule shows it"
    );
    n.tell(NotificationSettings {
        chat_messages: Level::Off,
        personal_mentions: Level::Activity,
        everyone_mentions: Level::Off,
        ..NotificationSettings::default()
    });
    n.arrive(
        mentioning(message(TRIO, "2", LAB_B, "<p>again</p>", 5_001), LAB_A),
        Source::Delivery,
    );
    n.arrive(
        mentioning_everyone(message(TRIO, "3", LAB_B, "<p>all</p>", 5_002)),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(n.server.shown().len(), 1);
    n.tell(NotificationSettings {
        chat_messages: Level::Off,
        ..NotificationSettings::default()
    });
    n.arrive(
        mentioning_everyone(message(TRIO, "4", LAB_B, "<p>all</p>", 5_003)),
        Source::Delivery,
    );
    n.settle();
    let shown = n.server.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].kind, NoticeKind::Mention);
}

#[test]
fn posts_in_all_shown_channels_and_include_replies_show_a_channel_s_posts() {
    let n = Notifying::start(Settings::default());
    plain_channel(&n);
    n.rig.core.roots.lock().unwrap().insert(
        CHANNEL.to_owned(),
        vec![
            ("1".to_owned(), "1".to_owned()),
            ("2".to_owned(), "1".to_owned()),
            ("3".to_owned(), "3".to_owned()),
            ("4".to_owned(), "3".to_owned()),
        ],
    );
    n.arrive(message(CHANNEL, "1", LAB_B, "<p>a post</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown(), [], "Teams leaves the posts off");
    n.tell(NotificationSettings {
        channel_posts: Level::Banner,
        ..NotificationSettings::default()
    });
    n.arrive(message(CHANNEL, "2", LAB_C, "<p>a reply</p>", 5_001), Source::Delivery);
    n.arrive(
        message(CHANNEL, "3", LAB_B, "<p>a new post</p>", 5_002),
        Source::Delivery,
    );
    n.settle();
    let bodies: Vec<String> = n.server.shown().into_iter().map(|notice| notice.body).collect();
    assert_eq!(bodies, ["a new post"]);
    n.tell(NotificationSettings {
        channel_posts: Level::Banner,
        include_replies: true,
        ..NotificationSettings::default()
    });
    n.arrive(
        message(CHANNEL, "4", LAB_C, "<p>its reply</p>", 5_003),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(n.server.shown().len(), 2);
}

#[test]
fn a_channel_set_to_off_shows_no_post_while_posts_in_all_shown_channels_shows_banners() {
    let n = Notifying::start(Settings::default());
    n.rig.core.channel_data.lock().unwrap().insert(
        format!("preferences:{CHANNEL}"),
        teams_proto::ChannelData(serde_json::json!({"properties": {
            "channelNotificationSettings": "{\"allNewPosts\":\"Off\",\"includeReplies\":false}"
        }})),
    );
    n.tell(NotificationSettings {
        channel_posts: Level::Banner,
        include_replies: true,
        ..NotificationSettings::default()
    });
    n.arrive(message(CHANNEL, "1", LAB_B, "<p>a post</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown(), []);
}

#[test]
fn a_reply_in_a_thread_the_account_follows_shows_by_its_level() {
    let n = Notifying::start(Settings::default());
    plain_channel(&n);
    n.rig.core.roots.lock().unwrap().insert(
        CHANNEL.to_owned(),
        vec![
            ("1".to_owned(), "1".to_owned()),
            ("2".to_owned(), "1".to_owned()),
            ("5".to_owned(), "5".to_owned()),
            ("6".to_owned(), "5".to_owned()),
            ("7".to_owned(), "1".to_owned()),
        ],
    );
    n.rig.core.messages.lock().unwrap().insert(
        CHANNEL.to_owned(),
        vec![
            message(CHANNEL, "1", LAB_A, "<p>my post</p>", 4_000),
            message(CHANNEL, "5", LAB_B, "<p>their post</p>", 4_100),
        ],
    );
    n.arrive(message(CHANNEL, "2", LAB_B, "<p>re: mine</p>", 5_000), Source::Delivery);
    n.arrive(
        message(CHANNEL, "6", LAB_C, "<p>re: theirs</p>", 5_001),
        Source::Delivery,
    );
    n.settle();
    let bodies: Vec<String> = n.server.shown().into_iter().map(|notice| notice.body).collect();
    assert_eq!(bodies, ["re: mine"]);
    n.tell(NotificationSettings {
        replies: Level::Activity,
        ..NotificationSettings::default()
    });
    n.arrive(
        message(CHANNEL, "7", LAB_B, "<p>re: mine again</p>", 5_002),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(n.server.shown().len(), 1);
}

#[test]
fn a_meeting_chat_follows_the_choice_of_the_account_s_answer() {
    let n = Notifying::start(Settings::default());
    n.rig
        .core
        .conversations
        .lock()
        .unwrap()
        .push(chat(MEETING, ConversationKind::Group, Some("Options sync")));
    n.arrive(message(MEETING, "1", LAB_B, "<p>accepted</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown().len(), 1, "no answer known: the accepted rule, Unmute");
    let mut event = meeting_event();
    event.response = EventResponse::Tentative;
    n.rig.core.calendar.lock().unwrap().stored.push(event);
    n.arrive(
        message(MEETING, "2", LAB_B, "<p>tentative</p>", 5_001),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(n.server.shown().len(), 1, "muted until the account takes part");
    n.rig.core.messages.lock().unwrap().insert(
        MEETING.to_owned(),
        vec![message(MEETING, "0", LAB_A, "<p>hi</p>", 4_000)],
    );
    n.arrive(
        message(MEETING, "3", LAB_B, "<p>after mine</p>", 5_002),
        Source::Delivery,
    );
    n.settle();
    assert_eq!(n.server.shown().len(), 2);
    n.tell(NotificationSettings {
        tentative_meeting_chat: MeetingChat::Mute,
        ..NotificationSettings::default()
    });
    n.arrive(message(MEETING, "4", LAB_B, "<p>muted</p>", 5_003), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown().len(), 2);
}

/// A made-up meeting on the stored calendar, its chat [`MEETING`].
fn meeting_event() -> teams_core::CalendarEvent {
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap();
    teams_core::CalendarEvent {
        id: "made-up-event".to_owned(),
        subject: "Options sync".to_owned(),
        start: teams_core::EventTime::Instant(now),
        end: teams_core::EventTime::Instant(now + 30 * 60_000),
        all_day: false,
        kind: teams_core::EventKind::Single,
        cancelled: false,
        online: true,
        join_url: None,
        meeting_chat: Some(MEETING.to_owned()),
        meeting: None,
        meeting_code: None,
        location: None,
        organizer_name: None,
        organizer_address: None,
        is_organizer: false,
        response: EventResponse::Accepted,
        show_as: teams_core::ShowAs::Busy,
        private: false,
        preview: None,
        conference_id: None,
        attendees: Vec::new(),
        series_master_id: None,
        channel_meeting: None,
        reminder: teams_core::EventReminder::Unknown,
    }
}

#[test]
fn the_sounds_follow_play_sounds_the_named_sound_and_the_busy_option() {
    let mut settings = Settings::default();
    settings.set_manual_status(LAB_A, ManualStatus::DoNotDisturb);
    let n = Notifying::start(settings);
    let sounds = with_sounds(&n);
    n.arrive(message(AB, "1", LAB_B, "<p>one</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(
        *sounds.0.lock().unwrap(),
        [SoundEvent::Message],
        "Default: the app's own sound"
    );
    n.tell(NotificationSettings {
        alert_sound: AlertSound::Ping,
        ..NotificationSettings::default()
    });
    n.arrive(message(TRIO, "2", LAB_B, "<p>two</p>", 5_001), Source::Delivery);
    n.settle();
    assert_eq!(*sounds.1.lock().unwrap(), [NamedSound::Alert(AlertSound::Ping)]);
    n.tell(NotificationSettings {
        busy_sounds: false,
        ..NotificationSettings::default()
    });
    n.arrive(message(TRIO, "3", LAB_C, "<p>three</p>", 5_002), Source::Delivery);
    n.settle();
    assert_eq!(
        sounds.0.lock().unwrap().len() + sounds.1.lock().unwrap().len(),
        2,
        "busy"
    );
    n.tell(NotificationSettings {
        play_sounds: false,
        ..NotificationSettings::default()
    });
    n.arrive(message(AB, "4", LAB_B, "<p>four</p>", 5_003), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown().len(), 4, "the banners still show");
    assert_eq!(sounds.0.lock().unwrap().len(), 1);
    assert_eq!(sounds.1.lock().unwrap().len(), 1);
}

#[test]
fn a_banner_goes_after_the_dismiss_time_of_the_settings() {
    let mut settings = Settings::default();
    settings.toasts.dismiss = DismissAfter::OneMinute;
    let n = Notifying::start(settings);
    n.arrive(message(AB, "1", LAB_B, "<p>one</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown()[0].expire, Some(Duration::from_secs(60)));
}

#[test]
fn the_test_notification_follows_the_previews_the_sound_and_the_dismiss_time() {
    let mut settings = Settings::default();
    settings.toasts.dismiss = DismissAfter::FifteenSeconds;
    let n = Notifying::start(settings);
    let sounds = with_sounds(&n);
    n.tell(NotificationSettings {
        previews: false,
        alert_sound: AlertSound::Vibe,
        ..NotificationSettings::default()
    });
    test_notification(&n);
    let shown = n.server.shown();
    assert_eq!(
        (shown[0].summary.as_str(), shown[0].body.as_str(), shown[0].expire),
        (
            teams_ui::notify::TEST_TITLE,
            HIDDEN_PREVIEW,
            Some(Duration::from_secs(15))
        )
    );
    assert_eq!(*sounds.1.lock().unwrap(), [NamedSound::Alert(AlertSound::Vibe)]);
}

#[test]
fn the_settings_and_the_follows_are_read_only_once_the_engine_reached_the_service() {
    let n = Notifying::start_unreached(Settings::default(), |_| {});
    let reads = || {
        let mut reads = n.rig.core.asked();
        reads.retain(|ask| matches!(*ask, "notification_settings" | "status_follows"));
        reads.sort_unstable();
        reads
    };
    assert_eq!(
        reads(),
        Vec::<&str>::new(),
        "an engine that never connected is asked for no token"
    );
    n.rig.send(Event::Connected {
        endpoint: "made-up-endpoint".to_owned(),
    });
    assert_eq!(reads(), ["notification_settings", "status_follows"]);
    n.rig.send(Event::Disconnected {
        down: Down::Closed,
        heard: None,
    });
    n.rig.send(Event::Connected {
        endpoint: "made-up-endpoint".to_owned(),
    });
    assert_eq!(
        reads(),
        ["notification_settings", "status_follows"],
        "each is read once, also after a reconnect"
    );
}

#[test]
fn an_engine_without_a_push_channel_reads_the_settings_after_its_first_catch_up() {
    let n = Notifying::start_unreached(Settings::default(), |_| {});
    let asked = |what: &str| n.rig.core.asked().into_iter().filter(|ask| *ask == what).count();
    let caught_up = || {
        n.rig.send(Event::CaughtUp {
            cause: Cause::Connected,
            report: CatchUpReport::default(),
        });
    };
    assert_eq!(asked("notification_settings"), 0);
    caught_up();
    assert_eq!((asked("notification_settings"), asked("status_follows")), (1, 1));
    caught_up();
    assert_eq!(
        (asked("notification_settings"), asked("status_follows")),
        (1, 2),
        "the settings are read once, the follows after each catch-up"
    );
}

#[test]
fn a_followed_person_becoming_available_or_going_offline_shows_a_banner_never_the_first_read() {
    let rig_follows = vec![StatusFollow {
        mri: LAB_B.to_owned(),
        contact: "made-up-contact".to_owned(),
        email: None,
    }];
    let n = Notifying::start_with(Settings::default(), |rig| {
        *rig.core.status_follows.lock().unwrap() = rig_follows;
    });
    n.rig.cx.run_until_parked();
    assert!(n.rig.core.presence_asked.lock().unwrap().contains(&LAB_B.to_owned()));
    let presence = |availability| {
        n.rig.send(Event::Presence {
            mri: LAB_B.to_owned(),
            availability,
        });
        n.rig.cx.run_until_parked();
    };
    presence(Availability::Available);
    assert_eq!(n.server.shown(), [], "the first read");
    presence(Availability::Away);
    presence(Availability::Available);
    presence(Availability::Offline);
    let lines: Vec<(NoticeKind, String)> = n
        .server
        .shown()
        .into_iter()
        .map(|notice| (notice.kind, notice.summary))
        .collect();
    assert_eq!(
        lines,
        [
            (NoticeKind::Status, "Bee is now available".to_owned()),
            (NoticeKind::Status, "Bee appears offline".to_owned()),
        ]
    );
    assert_eq!(n.server.shown()[0].expire, Some(FIVE_SECONDS));
    n.rig.send(Event::Presence {
        mri: LAB_C.to_owned(),
        availability: Availability::Offline,
    });
    n.rig.send(Event::Presence {
        mri: LAB_C.to_owned(),
        availability: Availability::Available,
    });
    n.tell(NotificationSettings {
        mute_all: true,
        ..NotificationSettings::default()
    });
    presence(Availability::Available);
    assert_eq!(n.server.shown().len(), 2);
}

#[test]
fn a_named_alert_sound_obeys_the_app_s_own_sound_switch() {
    let mut settings = Settings::default();
    settings
        .sounds
        .change_event(SoundEvent::Message, |sound| sound.on = false);
    let n = Notifying::start(settings);
    let sounds = with_sounds(&n);
    n.tell(NotificationSettings {
        alert_sound: AlertSound::Ping,
        ..NotificationSettings::default()
    });
    n.arrive(message(AB, "1", LAB_B, "<p>one</p>", 5_000), Source::Delivery);
    n.settle();
    assert_eq!(n.server.shown().len(), 1);
    assert_eq!(*sounds.1.lock().unwrap(), []);
}

#[test]
fn a_sent_follow_or_unfollow_after_the_start_changes_who_shows_a_status_banner() {
    let n = Notifying::start(Settings::default());
    n.rig.cx.run_until_parked();
    let presence = |mri: &str, availability| {
        n.rig.send(Event::Presence {
            mri: mri.to_owned(),
            availability,
        });
        n.rig.cx.run_until_parked();
    };
    let settled = |kind, state| {
        n.rig.send(Event::Outbox(common::outbox_row(7, kind, state)));
        n.rig.cx.run_until_parked();
    };
    presence(LAB_B, Availability::Away);
    *n.rig.core.status_follows.lock().unwrap() = vec![StatusFollow {
        mri: LAB_B.to_owned(),
        contact: "made-up-contact".to_owned(),
        email: None,
    }];
    settled(OutboxKind::StatusFollow, OutboxState::Pending);
    settled(OutboxKind::StatusFollow, OutboxState::Failed);
    assert!(
        !n.rig.core.presence_asked.lock().unwrap().contains(&LAB_B.to_owned()),
        "a follow not sent yet reads nothing"
    );
    settled(OutboxKind::StatusFollow, OutboxState::Sent);
    assert!(n.rig.core.presence_asked.lock().unwrap().contains(&LAB_B.to_owned()));
    presence(LAB_B, Availability::Available);
    assert_eq!(n.server.shown().len(), 1, "followed after the start");
    n.rig.core.status_follows.lock().unwrap().clear();
    settled(OutboxKind::StatusUnfollow, OutboxState::Sent);
    presence(LAB_B, Availability::Offline);
    assert_eq!(n.server.shown().len(), 1, "unfollowed");
}

#[test]
fn an_older_read_of_the_follows_that_ends_later_does_not_replace_a_newer_one() {
    let n = Notifying::start(Settings::default());
    n.rig.cx.run_until_parked();
    let follow = |mri: &str| StatusFollow {
        mri: mri.to_owned(),
        contact: "made-up-contact".to_owned(),
        email: None,
    };
    let sent_follow = || {
        n.rig.send(Event::Outbox(common::outbox_row(
            7,
            OutboxKind::StatusFollow,
            OutboxState::Sent,
        )));
        n.rig.cx.run_until_parked();
    };
    let presence = |mri: &str, availability| {
        n.rig.send(Event::Presence {
            mri: mri.to_owned(),
            availability,
        });
        n.rig.cx.run_until_parked();
    };
    presence(LAB_B, Availability::Away);
    presence(LAB_C, Availability::Away);
    *n.rig.core.hold_status_follows.lock().unwrap() = true;
    sent_follow();
    sent_follow();
    let mut held = std::mem::take(&mut *n.rig.core.held_status_follows.lock().unwrap());
    assert_eq!(held.len(), 2);
    let newer = held.pop().unwrap();
    let older = held.pop().unwrap();
    newer.send(Ok(vec![follow(LAB_C)]));
    n.rig.cx.run_until_parked();
    older.send(Ok(vec![follow(LAB_B)]));
    n.rig.cx.run_until_parked();
    let asked = n.rig.core.presence_asked.lock().unwrap().clone();
    assert!(asked.contains(&LAB_C.to_owned()));
    assert!(!asked.contains(&LAB_B.to_owned()), "the older answer is dropped");
    presence(LAB_B, Availability::Available);
    assert_eq!(n.server.shown().len(), 0, "not followed by the newer read");
    presence(LAB_C, Availability::Available);
    assert_eq!(n.server.shown().len(), 1);
}

#[test]
fn a_failed_newer_read_of_the_follows_keeps_an_older_answer() {
    let n = Notifying::start(Settings::default());
    n.rig.cx.run_until_parked();
    let presence = |availability| {
        n.rig.send(Event::Presence {
            mri: LAB_B.to_owned(),
            availability,
        });
        n.rig.cx.run_until_parked();
    };
    presence(Availability::Away);
    *n.rig.core.hold_status_follows.lock().unwrap() = true;
    for _ in 0..2 {
        n.rig.send(Event::Outbox(common::outbox_row(
            7,
            OutboxKind::StatusFollow,
            OutboxState::Sent,
        )));
        n.rig.cx.run_until_parked();
    }
    let mut held = std::mem::take(&mut *n.rig.core.held_status_follows.lock().unwrap());
    let newer = held.pop().unwrap();
    let older = held.pop().unwrap();
    newer.send(Err(EngineError::StatusFollowsUnread));
    n.rig.cx.run_until_parked();
    older.send(Ok(vec![StatusFollow {
        mri: LAB_B.to_owned(),
        contact: "made-up-contact".to_owned(),
        email: None,
    }]));
    n.rig.cx.run_until_parked();
    assert!(n.rig.core.presence_asked.lock().unwrap().contains(&LAB_B.to_owned()));
    presence(Availability::Available);
    assert_eq!(n.server.shown().len(), 1);
}
