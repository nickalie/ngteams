//! The settings' "Notifications and activity" page over the fake engine (`common`): the values come from the engine's
//! copy and its later copies, each control sends its `NotificationChange` through the outbox and shows it at once, a
//! change the outbox could not send goes back, Teams' enable rules, the page while the read runs and after it failed
//! ("Try again"), the display choices kept in the settings file, "Test notification", and "Manage status
//! notifications" with its follows. Every id and name is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared stand-ins hold more than this test uses")]
mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{FakeCore, LAB_B, Rig, outbox_row};
use gpui::{AppContext as _, Entity, Modifiers, VisualTestContext, px, size};
use teams_core::{Action, EngineError, Event, Person, StatusFollow};
use teams_proto::{
    AlertSound, EmailDelay, Level, MeetingChat, NotificationChange, NotificationSettings, TeamPerson, UrgentSound,
};
use teams_store::{OutboxKind, OutboxState};
use teams_ui::models::FeedEvent;
use teams_ui::settings::{DismissAfter, Settings, SettingsModel, ToastPosition, ToastSize};
use teams_ui::settings_view::{Page, SettingsView};

const LAB_C: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";

struct Opened {
    view: Entity<SettingsView>,
    model: Entity<SettingsModel>,
    cx: VisualTestContext,
}

impl Opened {
    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        self.cx.run_until_parked();
    }

    fn shows(&mut self, selector: &str) -> bool {
        self.settle();
        self.cx
            .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
            .is_some()
    }

    fn click(&mut self, selector: &str) {
        self.settle();
        let bounds = self
            .cx
            .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
            .unwrap_or_else(|| panic!("no {selector}"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.settle();
    }

    /// Opens dropdown `group` and picks its row `key`.
    fn pick(&mut self, group: &str, key: &str) {
        self.click(group);
        self.click(&format!("{group}-{key}"));
    }

    fn shown(&mut self) -> NotificationSettings {
        self.settle();
        let view = self.view.clone();
        self.cx
            .read(|cx| view.read(cx).shown_notification_settings())
            .expect("the values are read")
    }

    fn settings(&mut self) -> Settings {
        let model = self.model.clone();
        self.cx.read(|cx| model.read(cx).settings().clone())
    }
}

/// The settings view over `rig`'s engine on its Notifications page, in a window tall enough for the whole page.
fn opened(rig: &Rig) -> Opened {
    let cx = &rig.cx;
    cx.update(teams_ui::window::init);
    cx.update(teams_ui::theme::init);
    let core = cx.read(|cx| rig.bridge.read(cx).core());
    let models = rig.models.clone();
    let mut made = None;
    let mut app = cx.clone();
    let window = app.add_window(|window, cx| {
        let model = cx.new(|_| SettingsModel::in_memory(Settings::default()));
        let view = cx.new(|cx| SettingsView::new(model.clone(), cx).with_core(core, &models, cx));
        view.update(cx, |view, cx| view.show_page(Page::Notifications, cx));
        made = Some((view.clone(), model));
        teams_ui::window::KitRoot::new(view, window, cx)
    });
    let (view, model) = made.unwrap();
    let mut opened = Opened {
        view,
        model,
        cx: VisualTestContext::from_window(window.into(), &app),
    };
    opened.cx.simulate_resize(size(px(1400.0), px(4200.0)));
    opened.settle();
    opened
}

fn changes(core: &FakeCore) -> Vec<NotificationChange> {
    core.actions
        .lock()
        .unwrap()
        .iter()
        .filter_map(|action| match action {
            Action::NotificationSetting { change } => Some(*change),
            _ => None,
        })
        .collect()
}

fn last_change(core: &FakeCore) -> Option<NotificationChange> {
    changes(core).last().copied()
}

/// Values that differ from Teams' defaults wherever they can.
fn set_off_default() -> NotificationSettings {
    NotificationSettings {
        mute_all: true,
        allow_urgent: false,
        play_sounds: false,
        alert_sound: AlertSound::Pluck,
        urgent_sounds: false,
        urgent_sound: UrgentSound::Alarm,
        call_sounds: false,
        busy_sounds: false,
        previews: false,
        during_meetings: false,
        missed_activity_emails: EmailDelay::Daily,
        chat_messages: Level::Off,
        mentions: true,
        channel_mentions: Level::Activity,
        tag_mentions: Level::Off,
        everyone_mentions: Level::Activity,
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
    }
}

#[test]
fn the_page_shows_the_engine_s_values_and_each_switch_and_checkbox_sends_its_change() {
    let rig = Rig::start();
    *rig.core.notification_settings.lock().unwrap() = set_off_default();
    let mut page = opened(&rig);
    assert_eq!(page.shown(), set_off_default());
    assert!(rig.core.asked().contains(&"notification_settings"));
    for (selector, expected) in [
        ("notifications-mute-all", NotificationChange::MuteAll(false)),
        ("notifications-play-sounds", NotificationChange::PlaySounds(true)),
        ("notifications-urgent-sounds", NotificationChange::UrgentSounds(true)),
        ("notifications-call-sounds", NotificationChange::CallSounds(true)),
        ("notifications-busy-sounds", NotificationChange::BusySounds(true)),
        ("notifications-previews", NotificationChange::Previews(true)),
        (
            "notifications-during-meetings",
            NotificationChange::DuringMeetings(true),
        ),
        (
            "notifications-include-replies",
            NotificationChange::IncludeReplies(false),
        ),
        ("notifications-meeting-start", NotificationChange::MeetingStart(true)),
        ("notifications-join-bar", NotificationChange::MeetingJoinBar(true)),
        ("notifications-meet-now", NotificationChange::MeetNowStart(false)),
        ("notifications-mentions", NotificationChange::Mentions(false)),
    ] {
        page.click(selector);
        assert_eq!(last_change(&rig.core), Some(expected), "{selector}");
    }
    // each shows at once, while its row is on its way
    let shown = page.shown();
    assert!(!shown.mute_all && shown.play_sounds && shown.previews && !shown.meet_now_start);
    assert!(!shown.mentions && shown.channel_mentions == Level::Off && shown.personal_mentions == Level::Off);
    assert!(!shown.include_replies);
}

/// Each dropdown, a row to pick in it, and the change the pick sends.
fn dropdown_picks() -> Vec<(&'static str, &'static str, NotificationChange)> {
    vec![
        (
            "notifications-alert-sound",
            "summon",
            NotificationChange::AlertSound(AlertSound::Summon),
        ),
        (
            "notifications-urgent-sound",
            "escalate",
            NotificationChange::UrgentSound(UrgentSound::Escalate),
        ),
        (
            "notifications-emails",
            "10-minutes",
            NotificationChange::MissedActivityEmails(EmailDelay::EveryTenMinutes),
        ),
        (
            "notifications-chat",
            "off",
            NotificationChange::ChatMessages(Level::Off),
        ),
        (
            "notifications-channel-mentions",
            "off",
            NotificationChange::ChannelMentions(Level::Off),
        ),
        (
            "notifications-tag-mentions",
            "activity",
            NotificationChange::TagMentions(Level::Activity),
        ),
        (
            "notifications-everyone-mentions",
            "off",
            NotificationChange::EveryoneMentions(Level::Off),
        ),
        (
            "notifications-personal-mentions",
            "activity",
            NotificationChange::PersonalMentions(Level::Activity),
        ),
        (
            "notifications-replies",
            "activity",
            NotificationChange::Replies(Level::Activity),
        ),
        ("notifications-likes", "off", NotificationChange::Likes(Level::Off)),
        (
            "notifications-posts",
            "banner",
            NotificationChange::ChannelPosts(Level::Banner),
        ),
        (
            "notifications-accepted-chat",
            "mute-until-join",
            NotificationChange::AcceptedMeetingChat(MeetingChat::MuteUntilJoin),
        ),
        (
            "notifications-tentative-chat",
            "mute",
            NotificationChange::TentativeMeetingChat(MeetingChat::Mute),
        ),
        (
            "notifications-calendar-invites",
            "off",
            NotificationChange::CalendarInvites(Level::Off),
        ),
        (
            "notifications-calendar-forwards",
            "banner",
            NotificationChange::CalendarForwards(Level::Banner),
        ),
    ]
}

#[test]
fn each_dropdown_sends_the_choice_picked() {
    let rig = Rig::start();
    let mut page = opened(&rig);
    for (group, key, expected) in dropdown_picks() {
        page.pick(group, key);
        assert_eq!(last_change(&rig.core), Some(expected), "{group}-{key}");
    }
    let shown = page.shown();
    assert_eq!(shown.alert_sound, AlertSound::Summon);
    assert_eq!(shown.calendar_forwards, Level::Banner);
    assert_eq!(shown.channel_posts, Level::Banner);
    assert!(
        !page.shows("notifications-chat-activity") && !page.shows("notifications-personal-mentions-off"),
        "chat messages and personal mentions offer no Show in Activity and no Off, as Teams"
    );
}

#[test]
fn the_dependent_controls_follow_teams_enable_rules() {
    let rig = Rig::start();
    *rig.core.notification_settings.lock().unwrap() = NotificationSettings {
        mentions: false,
        channel_mentions: Level::Off,
        tag_mentions: Level::Off,
        everyone_mentions: Level::Off,
        personal_mentions: Level::Off,
        ..NotificationSettings::default()
    };
    let mut page = opened(&rig);
    // not muted: "Always allow urgent" is greyed; posts off: "Include replies" is; mentions off: their dropdowns are
    page.click("notifications-allow-urgent");
    page.click("notifications-include-replies");
    page.click("notifications-channel-mentions");
    assert!(!page.shows("notifications-channel-mentions-off"));
    assert!(changes(&rig.core).is_empty());

    page.click("notifications-mute-all");
    page.click("notifications-allow-urgent");
    page.pick("notifications-posts", "activity");
    page.click("notifications-include-replies");
    page.click("notifications-mentions");
    page.pick("notifications-channel-mentions", "banner");
    assert_eq!(
        changes(&rig.core),
        [
            NotificationChange::MuteAll(true),
            NotificationChange::AllowUrgent(false),
            NotificationChange::ChannelPosts(Level::Activity),
            NotificationChange::IncludeReplies(true),
            NotificationChange::Mentions(true),
            NotificationChange::ChannelMentions(Level::Banner),
        ]
    );
    let shown = page.shown();
    assert_eq!(
        shown.tag_mentions,
        Level::Activity,
        "the switch on shows the others in Activity"
    );
    assert_eq!(shown.personal_mentions, Level::Banner);
    assert!(shown.include_replies);
}

#[test]
fn the_page_says_it_loads_then_a_failed_read_offers_try_again() {
    let rig = Rig::start();
    *rig.core.hold_notification_settings.lock().unwrap() = true;
    let mut page = opened(&rig);
    assert!(page.shows("notifications-loading"));
    assert!(!page.shows("notifications-mute-all"));
    assert!(page.shows("meeting-reminders"), "the app's own options show meanwhile");
    let held = rig.core.held_notification_settings.lock().unwrap().pop().unwrap();
    held.send(Err(EngineError::NotificationSettingsUnread));
    assert!(page.shows("notifications-unread"));
    assert!(!page.shows("notifications-loading"));

    *rig.core.hold_notification_settings.lock().unwrap() = false;
    *rig.core.notification_settings.lock().unwrap() = set_off_default();
    page.click("notifications-retry");
    assert!(!page.shows("notifications-unread"));
    assert!(page.shows("notifications-mute-all"));
    assert_eq!(page.shown(), set_off_default());
}

#[test]
fn a_change_that_could_not_be_sent_goes_back_and_says_so() {
    let rig = Rig::start();
    let mut page = opened(&rig);
    // refused by the engine
    rig.core.write_errors.lock().unwrap().push_back(EngineError::Stopped);
    page.click("notifications-previews");
    assert!(page.shown().previews);
    assert!(page.shows("notifications-change-failed"));

    // the outbox's first send failed it
    rig.core.write_answers.lock().unwrap().push_back(outbox_row(
        40,
        OutboxKind::NotificationSetting,
        OutboxState::Failed,
    ));
    page.click("notifications-busy-sounds");
    assert!(page.shown().busy_sounds);

    // sent at once: the server's value from then on, the problem gone
    rig.core.write_answers.lock().unwrap().push_back(outbox_row(
        41,
        OutboxKind::NotificationSetting,
        OutboxState::Sent,
    ));
    page.click("notifications-meet-now");
    assert!(page.shown().meet_now_start);
    assert!(!page.shows("notifications-change-failed"));

    // pending, then failed later: it holds until the outbox says so
    rig.core.write_answers.lock().unwrap().push_back(outbox_row(
        42,
        OutboxKind::NotificationSetting,
        OutboxState::Pending,
    ));
    page.click("notifications-call-sounds");
    assert!(!page.shown().call_sounds);
    rig.events
        .send(Event::Outbox(outbox_row(
            42,
            OutboxKind::NotificationSetting,
            OutboxState::Failed,
        )))
        .unwrap();
    assert!(page.shown().call_sounds);
    assert!(page.shows("notifications-change-failed"));
}

#[test]
fn a_copy_the_engine_tells_replaces_the_values_shown() {
    let rig = Rig::start();
    let mut page = opened(&rig);
    assert_eq!(page.shown(), NotificationSettings::default());
    rig.events
        .send(Event::NotificationSettings(Box::new(set_off_default())))
        .unwrap();
    assert_eq!(page.shown(), set_off_default());
}

#[test]
fn the_display_choices_are_kept_in_the_settings_file() {
    let rig = Rig::start();
    let mut page = opened(&rig);
    assert_eq!(page.settings().toasts.dismiss, DismissAfter::FiveSeconds);
    page.pick("notifications-dismiss", "1m");
    page.click("notifications-position-top-left");
    page.click("notifications-size-compact");
    let toasts = page.settings().toasts;
    assert_eq!(toasts.dismiss, DismissAfter::OneMinute);
    assert_eq!(toasts.position, ToastPosition::TopLeft);
    assert_eq!(toasts.size, ToastSize::Compact);
    assert!(changes(&rig.core).is_empty(), "nothing of them goes to the server");
}

#[test]
fn test_notification_asks_the_notifier_and_read_only_changes_nothing() {
    let rig = Rig::start();
    let told = Rc::new(RefCell::new(0));
    let counted = Rc::clone(&told);
    let _feed = rig.cx.update(|cx| {
        cx.subscribe(&rig.models.feed, move |_, event: &FeedEvent, _| {
            if *event == FeedEvent::TestNotification {
                *counted.borrow_mut() += 1;
            }
        })
    });
    *rig.core.read_only.lock().unwrap() = true;
    let mut page = opened(&rig);
    page.click("notifications-test");
    assert_eq!(*told.borrow(), 1);
    assert!(page.shows("notifications-read-only"));
    page.click("notifications-mute-all");
    page.click("notifications-previews");
    page.click("notifications-emails");
    assert!(!page.shows("notifications-emails-daily"));
    assert!(changes(&rig.core).is_empty());
}

fn follow(mri: &str, contact: &str) -> StatusFollow {
    StatusFollow {
        mri: mri.to_owned(),
        contact: contact.to_owned(),
        email: None,
    }
}

fn person(mri: &str, name: &str) -> Person {
    Person {
        mri: mri.to_owned(),
        name: Some(name.to_owned()),
        from: Some(teams_core::NameFrom::Graph),
        picture: None,
        looking: false,
    }
}

#[test]
fn manage_status_notifications_lists_follows_adds_and_removes_them() {
    let rig = Rig::start();
    rig.core.status_follows.lock().unwrap().push(follow(LAB_B, "contact-b"));
    rig.core
        .people
        .lock()
        .unwrap()
        .insert(LAB_B.to_owned(), person(LAB_B, "Lab Bee"));
    rig.core.addable.lock().unwrap().push(TeamPerson {
        mri: LAB_C.to_owned(),
        name: "Lab Sea".to_owned(),
        email: Some("lab.sea@example.com".to_owned()),
        job_title: None,
    });
    let mut page = opened(&rig);
    page.click("notifications-manage-status");
    assert!(page.shows("status-back"));
    assert!(page.shows(&format!("status-person-{LAB_B}")));
    assert!(
        !page.shows("notifications-mute-all"),
        "the sub-page shows in the page's place"
    );

    // Add people: the directory's search, a pick follows
    page.click("status-add");
    page.cx.simulate_input("lab");
    page.click(&format!("status-found-{LAB_C}"));
    assert!(page.shows("status-followed"));

    // the X ends a follow at once
    page.click(&format!("status-remove-{LAB_B}"));
    assert!(!page.shows(&format!("status-person-{LAB_B}")));
    let actions: Vec<Action> = rig.core.actions.lock().unwrap().clone();
    assert!(matches!(&actions[..], [
        Action::StatusFollow { mri },
        Action::StatusUnfollow { follow },
    ] if mri.as_str() == LAB_C && follow.contact == "contact-b"));

    // an end that could not be sent puts the person back
    rig.core.status_follows.lock().unwrap().push(follow(LAB_C, "contact-c"));
    page.click("status-back");
    page.click("notifications-manage-status");
    rig.core.write_errors.lock().unwrap().push_back(EngineError::Stopped);
    page.click(&format!("status-remove-{LAB_C}"));
    assert!(page.shows(&format!("status-person-{LAB_C}")));
    assert!(page.shows("status-failed"));

    page.click("status-back");
    assert!(page.shows("notifications-mute-all"));
}

#[test]
fn manage_status_notifications_and_back_open_at_their_top() {
    let rig = Rig::start();
    rig.core.status_follows.lock().unwrap().extend((0..40).map(|n| {
        follow(
            &format!("8:orgid:00000000-0000-4000-8000-{n:012}"),
            &format!("contact-{n}"),
        )
    }));
    let mut page = opened(&rig);
    page.cx.simulate_resize(size(px(1400.0), px(300.0)));
    let view = page.view.clone();
    let scrolled = |page: &mut Opened| {
        page.settle();
        page.cx.read(|cx| view.read(cx).page_scroll_top())
    };
    page.cx.read(|cx| page.view.read(cx).scroll_to_end());
    assert!(scrolled(&mut page) > 0.0, "the page is taller than the window");
    page.cx
        .update(|_, cx| page.view.update(cx, SettingsView::open_status_page));
    assert!(
        scrolled(&mut page).abs() < f32::EPSILON,
        "the sub-page opens at its top"
    );
    page.cx.read(|cx| page.view.read(cx).scroll_to_end());
    assert!(scrolled(&mut page) > 0.0, "the sub-page is taller than the window");
    page.cx
        .update(|_, cx| page.view.update(cx, SettingsView::close_status_page));
    assert!(
        scrolled(&mut page).abs() < f32::EPSILON,
        "the page opens at its top again"
    );
}

#[test]
fn the_follows_that_could_not_be_read_offer_try_again() {
    let rig = Rig::start();
    *rig.core.status_follows_unread.lock().unwrap() = true;
    let mut page = opened(&rig);
    page.click("notifications-manage-status");
    assert!(page.shows("status-unread"));
    *rig.core.status_follows_unread.lock().unwrap() = false;
    rig.core.status_follows.lock().unwrap().push(follow(LAB_B, "contact-b"));
    page.click("status-retry");
    assert!(page.shows(&format!("status-person-{LAB_B}")));
}
