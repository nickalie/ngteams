//! Teams' sections of "Notifications and activity", each box and row with Teams' words, choices and enable rules.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use teams_proto::{AlertSound, EmailDelay, Level, MeetingChat, NotificationChange, NotificationSettings, UrgentSound};

use super::super::{Toggle, toggle};
use super::controls::{self, button, checkbox, choice, head, lead, line, panel, section, tile};
use super::on_view;
use gpui_component::Sizable as _;

use crate::icons::{Glyph, icon_button, selected_by};
use crate::l10n::tr;
use crate::models::FeedEvent;
use crate::settings::{DismissAfter, Settings, ToastPosition, ToastSize};
use crate::settings_view::{Apply, Pick, SettingsView};
use crate::sounds::synth::NamedSound;
use crate::theme::Palette;

/// What a choice of the page writes.
type Change = Rc<dyn Fn(NotificationChange) -> Apply>;
/// A choice's key and words.
type Words<T> = (fn(T) -> &'static str, fn(T) -> &'static str);

/// The words of a three-level dropdown's choice.
fn level_label(level: Level) -> &'static str {
    match level {
        Level::Banner => "Show in Activity and banner",
        Level::Activity => "Show in Activity",
        Level::Off => "Off",
    }
}

fn level_key(level: Level) -> &'static str {
    match level {
        Level::Banner => "banner",
        Level::Activity => "activity",
        Level::Off => "off",
    }
}

const LEVELS: [Level; 3] = [Level::Banner, Level::Activity, Level::Off];

fn alert_sound_label(sound: AlertSound) -> &'static str {
    sound.wire()
}

const ALERT_SOUNDS: [AlertSound; 8] = [
    AlertSound::Default,
    AlertSound::Vibe,
    AlertSound::Nudge,
    AlertSound::Tap,
    AlertSound::Flick,
    AlertSound::Pluck,
    AlertSound::Summon,
    AlertSound::Ping,
];

fn urgent_sound_label(sound: UrgentSound) -> &'static str {
    match sound {
        UrgentSound::Default => "Default",
        UrgentSound::Prioritize => "Prioritize",
        UrgentSound::Escalate => "Escalate",
        UrgentSound::Alarm => "Alarm",
    }
}

const URGENT_SOUNDS: [UrgentSound; 4] = [
    UrgentSound::Default,
    UrgentSound::Prioritize,
    UrgentSound::Escalate,
    UrgentSound::Alarm,
];

fn email_label(delay: EmailDelay) -> &'static str {
    match delay {
        EmailDelay::Immediately => "As soon as possible",
        EmailDelay::EveryTenMinutes => "Once every 10 mins",
        EmailDelay::Hourly => "Once every hour",
        EmailDelay::EveryEightHours => "Once every 8 hours",
        EmailDelay::Daily => "Daily",
        EmailDelay::Off => "Off",
    }
}

fn email_key(delay: EmailDelay) -> &'static str {
    match delay {
        EmailDelay::Immediately => "immediately",
        EmailDelay::EveryTenMinutes => "10-minutes",
        EmailDelay::Hourly => "hourly",
        EmailDelay::EveryEightHours => "8-hours",
        EmailDelay::Daily => "daily",
        EmailDelay::Off => "off",
    }
}

const EMAIL_DELAYS: [EmailDelay; 6] = [
    EmailDelay::Immediately,
    EmailDelay::EveryTenMinutes,
    EmailDelay::Hourly,
    EmailDelay::EveryEightHours,
    EmailDelay::Daily,
    EmailDelay::Off,
];

fn meeting_chat_label(choice: MeetingChat) -> &'static str {
    match choice {
        MeetingChat::Mute => "Mute",
        MeetingChat::Unmute => "Unmute",
        MeetingChat::MuteUntilJoin => "Mute until I join or send a message",
    }
}

fn meeting_chat_key(choice: MeetingChat) -> &'static str {
    match choice {
        MeetingChat::Mute => "mute",
        MeetingChat::Unmute => "unmute",
        MeetingChat::MuteUntilJoin => "mute-until-join",
    }
}

const MEETING_CHATS: [MeetingChat; 3] = [MeetingChat::Mute, MeetingChat::Unmute, MeetingChat::MuteUntilJoin];

/// The picks of `values`, each named by `key` and `label`, `chosen` the one set; choosing one writes `set` of it.
fn picks<T: Copy + PartialEq + 'static>(
    values: &[T],
    chosen: T,
    (key, label): Words<T>,
    set: fn(T) -> NotificationChange,
    change: &Change,
) -> Vec<Pick> {
    values
        .iter()
        .map(|value| Pick {
            key: key(*value).to_owned(),
            label: tr(label(*value)).into(),
            status: None,
            chosen: *value == chosen,
            apply: change(set(*value)),
        })
        .collect()
}

fn sound_key(sound: AlertSound) -> &'static str {
    match sound {
        AlertSound::Default => "default",
        AlertSound::Vibe => "vibe",
        AlertSound::Nudge => "nudge",
        AlertSound::Tap => "tap",
        AlertSound::Flick => "flick",
        AlertSound::Pluck => "pluck",
        AlertSound::Summon => "summon",
        AlertSound::Ping => "ping",
    }
}

fn urgent_key(sound: UrgentSound) -> &'static str {
    match sound {
        UrgentSound::Default => "default",
        UrgentSound::Prioritize => "prioritize",
        UrgentSound::Escalate => "escalate",
        UrgentSound::Alarm => "alarm",
    }
}

/// A switch's or a checkbox's write of `set`.
fn toggled(change: &Change, set: fn(bool) -> NotificationChange) -> Toggle {
    let change = Rc::clone(change);
    Rc::new(move |on: bool, cx: &mut App| change(set(on))(cx))
}

impl SettingsView {
    /// Teams' sections, the values `shown` and whether the controls write.
    pub(super) fn teams_sections(
        &self,
        settings: &Settings,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(page) = self.notifications.as_ref() else {
            return Vec::new();
        };
        let shown = page.shown();
        let view = cx.entity().downgrade();
        let change: Change =
            Rc::new(move |change| on_view(&view, move |view, cx| view.change_notification(change, cx)));
        let on = self.notifications_writable();
        let mut boxes: Vec<AnyElement> = self.notification_problem(palette).into_iter().collect();
        boxes.extend([
            section(
                "General",
                self.general_boxes(&shown, settings, (on, &change), palette, cx),
            ),
            section("Chats and channels", chats_boxes(&shown, (on, &change), palette)),
            section("Meetings", vec![meetings_box(&shown, (on, &change), palette)]),
            section("Presence", vec![presence_box(on, palette, cx)]),
            section("Calendar", vec![calendar_box(&shown, (on, &change), palette)]),
        ]);
        boxes
    }

    fn general_boxes(
        &self,
        shown: &NotificationSettings,
        settings: &Settings,
        (on, change): (bool, &Change),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            panel(
                "notifications-general",
                vec![
                    head(
                        Glyph::BELL_OFF,
                        "Mute all notifications (except for calls and meetings)",
                        None,
                        Some(toggle(
                            "notifications-mute-all",
                            shown.mute_all,
                            on,
                            toggled(change, NotificationChange::MuteAll),
                            palette,
                        )),
                        palette,
                    ),
                    lead(
                        checkbox(
                            "notifications-allow-urgent",
                            "Always allow urgent and priority contact notifications",
                            shown.allow_urgent,
                            on && shown.mute_all,
                            toggled(change, NotificationChange::AllowUrgent),
                        ),
                        None,
                    ),
                ],
                palette,
            ),
            self.sound_box(shown, (on, change), palette, cx),
            self.display_box(shown, settings, on, palette, cx),
            panel(
                "notifications-emails-box",
                vec![head(
                    Glyph::MAIL,
                    "Missed activity emails",
                    None,
                    Some(choice(
                        "notifications-emails",
                        picks(
                            &EMAIL_DELAYS,
                            shown.missed_activity_emails,
                            (email_key, email_label),
                            NotificationChange::MissedActivityEmails,
                            change,
                        ),
                        on,
                        palette,
                    )),
                    palette,
                )],
                palette,
            ),
        ]
    }

    fn sound_box(
        &self,
        shown: &NotificationSettings,
        (on, change): (bool, &Change),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let alert = self.sound_choice(
            "notifications-alert-sound",
            picks(
                &ALERT_SOUNDS,
                shown.alert_sound,
                (sound_key, alert_sound_label),
                NotificationChange::AlertSound,
                change,
            ),
            (on && shown.play_sounds, NamedSound::Alert(shown.alert_sound)),
            palette,
            cx,
        );
        let urgent = self.sound_choice(
            "notifications-urgent-sound",
            picks(
                &URGENT_SOUNDS,
                shown.urgent_sound,
                (urgent_key, urgent_sound_label),
                NotificationChange::UrgentSound,
                change,
            ),
            (on && shown.urgent_sounds, NamedSound::Urgent(shown.urgent_sound)),
            palette,
            cx,
        );
        panel(
            "notifications-sound",
            vec![
                head(Glyph::VOLUME, "Sound", None, None, palette),
                lead(
                    checkbox(
                        "notifications-play-sounds",
                        "Play sounds with notifications",
                        shown.play_sounds,
                        on,
                        toggled(change, NotificationChange::PlaySounds),
                    ),
                    Some(alert),
                ),
                lead(
                    checkbox(
                        "notifications-urgent-sounds",
                        "Play sounds with urgent and priority contact notifications",
                        shown.urgent_sounds,
                        on,
                        toggled(change, NotificationChange::UrgentSounds),
                    ),
                    Some(urgent),
                ),
                lead(
                    checkbox(
                        "notifications-call-sounds",
                        "Play sounds with incoming calls, requests to join, and meeting start notifications",
                        shown.call_sounds,
                        on,
                        toggled(change, NotificationChange::CallSounds),
                    ),
                    None,
                ),
                lead(
                    checkbox(
                        "notifications-busy-sounds",
                        "Play sounds when I'm busy or in a meeting",
                        shown.busy_sounds,
                        on,
                        toggled(change, NotificationChange::BusySounds),
                    ),
                    None,
                ),
            ],
            palette,
        )
    }

    /// A sound's dropdown, `group`, and its play button `<group>-play` that plays `event`'s sound (none without a
    /// speaker).
    fn sound_choice(
        &self,
        group: &'static str,
        picks: Vec<Pick>,
        (enabled, sound): (bool, NamedSound),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let play = self.model.read(cx).sound_player().cloned().map(|player| {
            let id = SharedString::from(format!("{group}-play"));
            selected_by(
                id.to_string(),
                icon_button(id, Glyph::PLAY, "Play sound")
                    .small()
                    .on_click(move |_, _, _| match sound {
                        // "Default" is the app's own message sound, from its sound pack
                        NamedSound::Alert(AlertSound::Default) => player.preview(crate::sounds::SoundEvent::Message),
                        named => player.preview_named(named),
                    }),
            )
        });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(choice(group, picks, enabled, palette))
            .children(play)
            .into_any_element()
    }

    fn display_box(
        &self,
        shown: &NotificationSettings,
        settings: &Settings,
        on: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.notifications.as_ref();
        let feed = page.map(|page| page.models.feed.clone());
        let test: Apply = Rc::new(move |cx: &mut App| {
            if let Some(feed) = &feed {
                feed.update(cx, |_, cx| cx.emit(FeedEvent::TestNotification));
            }
        });
        let view = cx.entity().downgrade();
        let change: Change =
            Rc::new(move |change| on_view(&view, move |view, cx| view.change_notification(change, cx)));
        let dismiss = DismissAfter::ALL
            .iter()
            .map(|dismiss| {
                let dismiss = *dismiss;
                Pick {
                    key: dismiss.key().to_owned(),
                    label: dismiss.label().into(),
                    status: None,
                    chosen: settings.toasts.dismiss == dismiss,
                    apply: self.changer(move |settings| settings.toasts.dismiss = dismiss),
                }
            })
            .collect();
        panel(
            "notifications-display",
            vec![
                head(
                    Glyph::EYE,
                    "Display",
                    None,
                    Some(button("notifications-test", "Test notification", true, test)),
                    palette,
                ),
                lead(
                    checkbox(
                        "notifications-previews",
                        "Show message and content previews in notifications",
                        shown.previews,
                        on,
                        toggled(&change, NotificationChange::Previews),
                    ),
                    None,
                ),
                lead(
                    checkbox(
                        "notifications-during-meetings",
                        "Show notifications during calls and meetings",
                        shown.during_meetings,
                        on,
                        toggled(&change, NotificationChange::DuringMeetings),
                    ),
                    None,
                ),
                line(
                    "Dismiss notifications after this amount of time",
                    choice("notifications-dismiss", dismiss, true, palette),
                ),
                self.position_tiles(settings, palette),
                self.size_tiles(settings, palette),
            ],
            palette,
        )
    }

    fn position_tiles(&self, settings: &Settings, palette: Palette) -> AnyElement {
        let tiles = ToastPosition::ALL.iter().map(|position| {
            let position = *position;
            let chosen = settings.toasts.position == position;
            tile(
                ("notifications-position", position.key()),
                position.label(),
                controls::corner_picture(position.top(), position.left(), chosen, palette),
                chosen,
                self.changer(move |settings| settings.toasts.position = position),
                palette,
            )
        });
        tiles_row("Position on the screen", tiles.collect())
    }

    fn size_tiles(&self, settings: &Settings, palette: Palette) -> AnyElement {
        let tiles = ToastSize::ALL.iter().map(|size| {
            let size = *size;
            let chosen = settings.toasts.size == size;
            tile(
                ("notifications-size", size.key()),
                size.label(),
                controls::size_picture(size == ToastSize::Compact, chosen, palette),
                chosen,
                self.changer(move |settings| settings.toasts.size = size),
                palette,
            )
        });
        tiles_row("Size", tiles.collect())
    }
}

/// A row of tiles under its title.
fn tiles_row(title: &'static str, tiles: Vec<AnyElement>) -> AnyElement {
    div()
        .pl(px(36.0))
        .py_2()
        .flex()
        .flex_col()
        .gap_2()
        .child(crate::l10n::tr(title))
        .child(div().flex().flex_wrap().gap_3().children(tiles))
        .into_any_element()
}

/// One box of a single dropdown with its icon; the box's test selector `<group>-box`, the dropdown's `group`.
fn level_box(
    (glyph, title): (Glyph, &'static str),
    (panel_selector, group): (&'static str, &'static str),
    (levels, chosen): (&[Level], Level),
    set: fn(Level) -> NotificationChange,
    (on, change): (bool, &Change),
    palette: Palette,
) -> AnyElement {
    let picks = picks(levels, chosen, (level_key, level_label), set, change);
    panel(
        panel_selector,
        vec![head(
            glyph,
            title,
            None,
            Some(choice(group, picks, on, palette)),
            palette,
        )],
        palette,
    )
}

fn chats_boxes(shown: &NotificationSettings, (on, change): (bool, &Change), palette: Palette) -> Vec<AnyElement> {
    let chat_picks = [Level::Banner, Level::Off]
        .iter()
        .map(|level| Pick {
            key: level_key(*level).to_owned(),
            label: tr(if *level == Level::Banner {
                "Show in banner"
            } else {
                "Off"
            })
            .into(),
            status: None,
            chosen: shown.chat_messages == *level,
            apply: change(NotificationChange::ChatMessages(*level)),
        })
        .collect();
    vec![
        panel(
            "notifications-chat-box",
            vec![head(
                Glyph::CHAT,
                "Chat message notifications",
                None,
                Some(choice("notifications-chat", chat_picks, on, palette)),
                palette,
            )],
            palette,
        ),
        mentions_box(shown, (on, change), palette),
        level_box(
            (Glyph::THREAD, "Replies to followed threads and posts"),
            ("notifications-replies-box", "notifications-replies"),
            (&LEVELS, shown.replies),
            NotificationChange::Replies,
            (on, change),
            palette,
        ),
        level_box(
            (Glyph::THUMBS_UP, "Likes and reactions"),
            ("notifications-likes-box", "notifications-likes"),
            (&LEVELS, shown.likes),
            NotificationChange::Likes,
            (on, change),
            palette,
        ),
        posts_box(shown, (on, change), palette),
    ]
}

fn mentions_box(shown: &NotificationSettings, (on, change): (bool, &Change), palette: Palette) -> AnyElement {
    let enabled = on && shown.mentions;
    let row = |title: &'static str,
               group: &'static str,
               levels: &[Level],
               chosen: Level,
               set: fn(Level) -> NotificationChange| {
        line(
            title,
            choice(
                group,
                picks(levels, chosen, (level_key, level_label), set, change),
                enabled,
                palette,
            ),
        )
    };
    panel(
        "notifications-mentions-box",
        vec![
            head(
                Glyph::AT_SIGN,
                "@Mentions",
                None,
                Some(toggle(
                    "notifications-mentions",
                    shown.mentions,
                    on,
                    toggled(change, NotificationChange::Mentions),
                    palette,
                )),
                palette,
            ),
            row(
                "Channel and team @mentions",
                "notifications-channel-mentions",
                &LEVELS,
                shown.channel_mentions,
                NotificationChange::ChannelMentions,
            ),
            row(
                "Tag @mentions",
                "notifications-tag-mentions",
                &LEVELS,
                shown.tag_mentions,
                NotificationChange::TagMentions,
            ),
            row(
                "Everyone in chat @mentions",
                "notifications-everyone-mentions",
                &LEVELS,
                shown.everyone_mentions,
                NotificationChange::EveryoneMentions,
            ),
            row(
                "Personal @mentions",
                "notifications-personal-mentions",
                &[Level::Banner, Level::Activity],
                shown.personal_mentions,
                NotificationChange::PersonalMentions,
            ),
        ],
        palette,
    )
}

fn posts_box(shown: &NotificationSettings, (on, change): (bool, &Change), palette: Palette) -> AnyElement {
    let picks = picks(
        &LEVELS,
        shown.channel_posts,
        (level_key, level_label),
        NotificationChange::ChannelPosts,
        change,
    );
    panel(
        "notifications-posts-box",
        vec![
            head(
                Glyph::USERS,
                "Posts in all shown channels",
                None,
                Some(choice("notifications-posts", picks, on, palette)),
                palette,
            ),
            lead(
                checkbox(
                    "notifications-include-replies",
                    "Include replies",
                    shown.include_replies,
                    on && shown.channel_posts != Level::Off,
                    toggled(change, NotificationChange::IncludeReplies),
                ),
                None,
            ),
        ],
        palette,
    )
}

fn meetings_box(shown: &NotificationSettings, (on, change): (bool, &Change), palette: Palette) -> AnyElement {
    let chat = |group: &'static str, chosen: MeetingChat, set: fn(MeetingChat) -> NotificationChange| {
        choice(
            group,
            picks(
                &MEETING_CHATS,
                chosen,
                (meeting_chat_key, meeting_chat_label),
                set,
                change,
            ),
            on,
            palette,
        )
    };
    let switch = |id: &'static str, value: bool, set: fn(bool) -> NotificationChange| {
        toggle(id, value, on, toggled(change, set), palette)
    };
    panel(
        "notifications-meetings",
        vec![
            head(Glyph::CALENDAR, "Meetings", None, None, palette),
            line(
                "Meeting start notifications",
                switch(
                    "notifications-meeting-start",
                    shown.meeting_start,
                    NotificationChange::MeetingStart,
                ),
            ),
            line(
                "Show meeting join bar",
                switch(
                    "notifications-join-bar",
                    shown.meeting_join_bar,
                    NotificationChange::MeetingJoinBar,
                ),
            ),
            line(
                "Meeting chat notifications for meetings I've accepted",
                chat(
                    "notifications-accepted-chat",
                    shown.accepted_meeting_chat,
                    NotificationChange::AcceptedMeetingChat,
                ),
            ),
            line(
                "Meeting chat notifications for meetings marked as tentative or no response",
                chat(
                    "notifications-tentative-chat",
                    shown.tentative_meeting_chat,
                    NotificationChange::TentativeMeetingChat,
                ),
            ),
            line(
                "Meet now start notifications",
                switch(
                    "notifications-meet-now",
                    shown.meet_now_start,
                    NotificationChange::MeetNowStart,
                ),
            ),
        ],
        palette,
    )
}

fn presence_box(on: bool, palette: Palette, cx: &mut Context<SettingsView>) -> AnyElement {
    let view = cx.entity().downgrade();
    let open = on_view(&view, SettingsView::open_status_page);
    panel(
        "notifications-presence",
        vec![head(
            Glyph::USERS,
            "Presence",
            Some("Keep track of someone's status and get notified when they appear available or offline."),
            Some(button("notifications-manage-status", "Manage notifications", on, open)),
            palette,
        )],
        palette,
    )
}

fn calendar_box(shown: &NotificationSettings, (on, change): (bool, &Change), palette: Palette) -> AnyElement {
    let row = |title: &'static str, group: &'static str, chosen: Level, set: fn(Level) -> NotificationChange| {
        line(
            title,
            choice(
                group,
                picks(&LEVELS, chosen, (level_key, level_label), set, change),
                on,
                palette,
            ),
        )
    };
    panel(
        "notifications-calendar",
        vec![
            head(Glyph::CALENDAR, "Calendar", None, None, palette),
            row(
                "New invites, updates and cancellations sent to me",
                "notifications-calendar-invites",
                shown.calendar_invites,
                NotificationChange::CalendarInvites,
            ),
            row(
                "When people forward meetings I\u{2019}ve organized",
                "notifications-calendar-forwards",
                shown.calendar_forwards,
                NotificationChange::CalendarForwards,
            ),
        ],
        palette,
    )
}
