//! The Russian interface: the settings' language applied live, and the times and counts views show in it. A test
//! program of its own, since the language shown is the process's.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use chrono::{DateTime, FixedOffset, TimeZone as _};
use gpui::{AppContext as _, TestAppContext};
use teams_ui::clock::{HourCycle, full_time, list_time, message_time};
use teams_ui::l10n::{self, Choice, Language, plural, tr, trf};
use teams_ui::settings::{Settings, SettingsModel};

/// Wednesday 21 October 2026, 15:00 at UTC+3.
fn now() -> DateTime<FixedOffset> {
    zone().with_ymd_and_hms(2026, 10, 21, 15, 0, 0).single().unwrap()
}

fn zone() -> FixedOffset {
    FixedOffset::east_opt(3 * 3600).unwrap()
}

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
    zone()
        .with_ymd_and_hms(year, month, day, hour, minute, 0)
        .single()
        .unwrap()
        .timestamp_millis()
}

#[gpui::test]
fn the_settings_language_is_shown_live_and_russian_reads_as_teams_russian(cx: &mut TestAppContext) {
    let model = cx.update(|cx| {
        cx.new(|_| {
            SettingsModel::in_memory(Settings {
                language: Choice::Fixed(Language::English),
                ..Settings::default()
            })
        })
    });
    let _following = cx.update(|cx| l10n::follow_settings(&model, cx));
    assert_eq!(l10n::current(), Language::English);
    assert_eq!(tr("Chat"), "Chat");
    cx.update(|cx| {
        model.update(cx, |model, cx| {
            model.change(|settings| settings.language = Choice::Fixed(Language::Russian), cx);
        });
    });
    assert_eq!(l10n::current(), Language::Russian);
    assert_eq!(gpui_component::locale().to_string(), "ru");

    the_rail_s_places_are_teams_russian();
    times_name_russian_days_and_months();
    counts_take_russian_forms();

    cx.update(|cx| {
        model.update(cx, |model, cx| {
            model.change(|settings| settings.language = Choice::Fixed(Language::English), cx);
        });
    });
    assert_eq!(tr("Chat"), "Chat");
    assert_eq!(
        message_time(at(2026, 10, 20, 9, 0), &now(), HourCycle::TwentyFour),
        "Yesterday 09:00"
    );
}

fn the_rail_s_places_are_teams_russian() {
    for (english, russian) in [
        ("Activity", "Действия"),
        ("Chat", "Чат"),
        ("Calendar", "Календарь"),
        ("Settings", "Параметры"),
    ] {
        assert_eq!(tr(english), russian);
    }
}

fn times_name_russian_days_and_months() {
    let now = now();
    let cycle = HourCycle::TwentyFour;
    assert_eq!(message_time(at(2026, 10, 21, 9, 5), &now, cycle), "09:05");
    assert_eq!(message_time(at(2026, 10, 20, 9, 5), &now, cycle), "Вчера 09:05");
    assert_eq!(message_time(at(2026, 10, 19, 15, 30), &now, cycle), "Понедельник 15:30");
    assert_eq!(message_time(at(2026, 10, 14, 15, 30), &now, cycle), "14 октября 15:30");
    assert_eq!(
        message_time(at(2025, 12, 31, 23, 0), &now, cycle),
        "31 декабря 2025 23:00"
    );
    assert_eq!(list_time(at(2026, 10, 19, 15, 30), &now, cycle), "Пн");
    assert_eq!(list_time(at(2026, 10, 14, 15, 30), &now, cycle), "14 окт.");
    assert_eq!(list_time(at(2025, 5, 3, 15, 30), &now, cycle), "3 мая 2025");
    assert_eq!(full_time(at(2026, 10, 28, 2, 49), &zone(), cycle), "28.10.2026 02:49");
}

fn counts_take_russian_forms() {
    let minutes = |count| plural(count, "{0} minute", "{0} minutes");
    assert_eq!(minutes(1), "1 минута");
    assert_eq!(minutes(3), "3 минуты");
    assert_eq!(minutes(15), "15 минут");
    assert_eq!(minutes(21), "21 минута");
    assert_eq!(trf("{0} of {1}", &[&2, &5]), "2 из 5");
}
