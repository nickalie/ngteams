//! The layout of longer Russian words: the calendar's toolbar drops its labels so the date range shows whole, and shows
//! them again when the bar grows, the font gets smaller or the language becomes English; and the
//! font picker's translated first row still means the system font. A test program of its own, since the language
//! shown is the process's.

#![cfg(test)]

pub mod common;
#[path = "common/parts.rs"]
mod parts;

use std::sync::{Arc, Mutex, PoisonError};

use chrono::NaiveDate;
use common::Rig;
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, px, size};
use teams_ui::ViewTrace;
use teams_ui::calendar_view::CalendarView;
use teams_ui::l10n::{self, Choice, Language};
use teams_ui::settings::Settings;
use teams_ui::shell::Shell;
use teams_ui::theme::{self, Appearance, FONT_SIZES};

/// The language shown is the process's: one test at a time sets it.
static LANGUAGE: Mutex<()> = Mutex::new(());

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
}

fn width(cx: &mut VisualTestContext, selector: &'static str) -> gpui::Pixels {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .size
        .width
}

#[test]
fn the_russian_calendar_toolbar_drops_its_labels_to_show_the_whole_range() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    l10n::start(Choice::Fixed(Language::Russian));
    let rig = Rig::start();
    rig.cx.update(teams_ui::window::init);
    let core = rig.core.clone();
    let calls = rig.models.calls.clone();
    let trace = Arc::new(ViewTrace::off());
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (root, cx) = app.add_window_view(|window, cx| {
        let view = cx.new(|cx| CalendarView::new(core, calls, trace, cx));
        teams_ui::window::KitRoot::new(view, window, cx)
    });
    let view = cx.update(|_, cx| root.read(cx).view().clone().downcast::<CalendarView>().unwrap());
    cx.simulate_resize(size(px(1300.), px(850.)));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.go_to(NaiveDate::from_ymd_opt(2026, 10, 27).unwrap(), cx);
            view.set_shown(true, window, cx);
        });
    });
    draw(cx);
    let toolbar = cx.debug_bounds("calendar-toolbar").unwrap();
    assert!(
        toolbar.size.width > px(900.0),
        "wide enough for English labels: {toolbar:?}"
    );
    assert!(
        width(cx, "calendar-meet-now") < px(60.0),
        "Meet now shows its icon alone"
    );
    assert!(width(cx, "calendar-dates") > px(150.0), "the range has room");
    let new_more = cx.debug_bounds("calendar-new-more").unwrap();
    assert!(new_more.right() <= toolbar.right(), "{new_more:?} inside {toolbar:?}");

    for (wide, labels) in [(2000., true), (1300., false), (2000., true), (1300., false)] {
        assert_eq!(meet_now_at(cx, wide) > px(60.0), labels, "the labels at {wide}px");
    }
    assert!(meet_now_at(cx, 2000.) > px(60.0), "the labels at 2000px");
    font_size(cx, *FONT_SIZES.end());
    assert!(
        cx.debug_bounds("calendar-filter").is_none(),
        "at the largest font the Filter goes into More options first, as in Teams"
    );
    let toolbar = cx.debug_bounds("calendar-toolbar").unwrap();
    let new_more = cx.debug_bounds("calendar-new-more").unwrap();
    assert!(new_more.right() <= toolbar.right(), "{new_more:?} inside {toolbar:?}");
    font_size(cx, Appearance::default().font_size);
    assert!(
        width(cx, "calendar-meet-now") > px(60.0),
        "the labels show again at the default font"
    );

    cx.update(|_, cx| l10n::set(Choice::Fixed(Language::English), cx));
    draw(cx);
    assert!(
        width(cx, "calendar-meet-now") > px(60.0),
        "English keeps its labels after a live switch"
    );
}

fn font_size(cx: &mut VisualTestContext, font_size: u16) {
    let appearance = Appearance {
        font_size,
        ..Appearance::default()
    };
    cx.update(|_, cx| theme::set_appearance(&appearance, cx));
    draw(cx);
}

fn meet_now_at(cx: &mut VisualTestContext, wide: f32) -> gpui::Pixels {
    cx.simulate_resize(size(px(wide), px(850.)));
    draw(cx);
    width(cx, "calendar-meet-now")
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    draw(cx);
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    draw(cx);
}

#[test]
fn the_russian_system_font_row_clears_the_font_family() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    l10n::start(Choice::Fixed(Language::Russian));
    let rig = Rig::start();
    rig.cx.update(teams_ui::window::init);
    let mut settings = Settings {
        language: Choice::Fixed(Language::Russian),
        ..Settings::default()
    };
    settings.appearance.font_family = Some("Synthetic missing family".to_owned());
    let parts = parts::parts(&rig, settings, Arc::new(ViewTrace::off()));
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (shell, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    cx.simulate_resize(size(px(1400.), px(1400.)));
    click(cx, "rail-settings");
    click(cx, "settings-page-appearance");
    click(cx, "font-family");
    cx.simulate_keystrokes("up enter");
    draw(cx);
    let (family, shown) = cx.update(|_, cx| {
        let shell = shell.read(cx);
        (
            shell.settings().read(cx).settings().appearance.font_family.clone(),
            shell.settings_view().read(cx).shown_font(cx),
        )
    });
    assert_eq!(family, None);
    assert_eq!(shown.as_deref(), Some("Системный шрифт"));
}
