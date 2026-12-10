//! QA of task 1401: longer Russian words in narrow windows and at the largest font. The title of "Your teams and
//! channels" shows whole because Create team drops its label, the tabs of a team's settings scroll so the chosen tab
//! shows, and the calendar's toolbar keeps the range and its actions inside a narrow window. A test program of its
//! own, since the language shown is the process's.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "the helpers every test file shares; these tests use some of them"
)]
mod common;

use std::sync::{Arc, Mutex, PoisonError};

use chrono::NaiveDate;
use common::Rig;
use gpui::{AppContext as _, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px, size};
use teams_store::{ChannelKind, Team, TeamAbout, TeamChannel};
use teams_ui::ViewTrace;
use teams_ui::calendar_view::CalendarView;
use teams_ui::l10n::{self, Choice, Language};
use teams_ui::manage_team::ManageTab;
use teams_ui::settings::{Settings, SettingsModel};
use teams_ui::shell::{Shell, ShellParts};
use teams_ui::theme::{self, Appearance, FONT_SIZES};
use teams_ui::window::KitRoot;

/// The language shown is the process's: one test at a time sets it.
static LANGUAGE: Mutex<()> = Mutex::new(());

const ALPHA: &str = "19:team0001@thread.tacv2";
const TABS: [&str; 7] = [
    "channels",
    "members",
    "pending-requests",
    "settings",
    "analytics",
    "apps",
    "tags",
];

fn team() -> Team {
    let channel = |id: String, name: &str, general: bool| TeamChannel {
        id,
        name: name.to_owned(),
        general,
        kind: ChannelKind::Standard,
        about: teams_store::ChannelAbout::default(),
        shown: true,
    };
    Team {
        id: ALPHA.to_owned(),
        name: "Alpha".to_owned(),
        group_id: Some("00000000-0000-4000-8000-0000000000aa".to_owned()),
        owner: true,
        can_add_channel: true,
        can_add_private_channel: true,
        about: TeamAbout {
            description: "Made up".to_owned(),
            people: 3,
            ..TeamAbout::default()
        },
        channels: vec![
            channel(ALPHA.to_owned(), "General", true),
            channel(format!("{ALPHA}-two"), "Made-up Channel", false),
        ],
        ..Team::default()
    }
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    draw(cx);
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    bounds(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn resize(cx: &mut VisualTestContext, wide: f32) {
    cx.simulate_resize(size(px(wide), px(850.)));
    draw(cx);
}

fn font_size(cx: &mut VisualTestContext, font_size: u16) {
    let appearance = Appearance {
        font_size,
        ..Appearance::default()
    };
    cx.update(|_, cx| theme::set_appearance(&appearance, cx));
    draw(cx);
}

/// The shell in the kit's root, as the app opens it, with one team, in Russian.
fn russian_shell(rig: &Rig) -> (Entity<Shell>, &'static mut VisualTestContext) {
    l10n::start(Choice::Fixed(Language::Russian));
    rig.cx.update(teams_ui::window::init);
    *rig.core.teams.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![team()]);
    let settings = Settings {
        language: Choice::Fixed(Language::Russian),
        ..Settings::default()
    };
    let parts = ShellParts {
        core: rig.cx.read(|cx| rig.bridge.read(cx).core()),
        models: rig.models.clone(),
        settings: rig.cx.update(|cx| cx.new(|_| SettingsModel::in_memory(settings))),
        trace: Arc::new(ViewTrace::off()),
    };
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (root, cx) = app.add_window_view(|window, cx| {
        let shell = cx.new(|cx| Shell::new(parts, window, cx));
        KitRoot::new(shell, window, cx)
    });
    let shell = cx.update(|_, cx| {
        root.read(cx)
            .view()
            .clone()
            .downcast::<Shell>()
            .unwrap_or_else(|_| panic!("the root is the shell"))
    });
    draw(cx);
    (shell, cx)
}

/// The title of the teams page is whole when its width is the one it has in a window wide enough for all.
fn assert_title_whole(cx: &mut VisualTestContext, whole: Pixels, at: &str) {
    let title = drawn(cx, "teams-page-title");
    let create = drawn(cx, "teams-create");
    assert!(
        title.size.width + px(1.0) >= whole,
        "{at}: the title is cut: {title:?}, whole {whole:?}"
    );
    assert!(title.right() <= create.left(), "{at}: {title:?} before {create:?}");
}

#[test]
fn the_russian_teams_page_title_shows_whole_in_a_narrower_window_and_at_the_largest_font() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = russian_shell(&rig);
    resize(cx, 2400.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_teams_page(window, cx)));
    let whole = drawn(cx, "teams-page-title").size.width;
    let labelled = drawn(cx, "teams-create").size.width;
    resize(cx, 1100.);
    assert_title_whole(cx, whole, "1100px");
    assert!(
        drawn(cx, "teams-create").size.width < labelled,
        "Create team drops its label at 1100px"
    );
    resize(cx, 2400.);
    assert_eq!(
        drawn(cx, "teams-create").size.width,
        labelled,
        "Create team shows its label again in a wide window"
    );

    font_size(cx, *FONT_SIZES.end());
    let whole = drawn(cx, "teams-page-title").size.width;
    resize(cx, 1600.);
    assert_title_whole(cx, whole, "1600px at the largest font");

    font_size(cx, Appearance::default().font_size);
    resize(cx, 1280.);
    cx.update(|_, cx| l10n::set(Choice::Fixed(Language::English), cx));
    draw(cx);
    let english = drawn(cx, "teams-create").size.width;
    assert!(
        english > px(60.0),
        "English keeps the label of Create team at 1280px: {english:?}"
    );
}

/// The tab of the team's settings that is furthest right.
fn last_tab(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    TABS.iter()
        .filter_map(|key| bounds(cx, &format!("manage-tab-{key}")))
        .max_by(|one, other| f32::from(one.left()).total_cmp(&f32::from(other.left())))
        .unwrap_or_else(|| panic!("the tabs are drawn"))
}

#[test]
fn the_russian_team_settings_tabs_scroll_to_the_chosen_tab_at_the_largest_font() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = russian_shell(&rig);
    for (wide, font) in [(1280., Appearance::default().font_size), (1600., *FONT_SIZES.end())] {
        font_size(cx, font);
        resize(cx, wide);
        for (tab, key) in [(ManageTab::Channels, "channels"), (ManageTab::Tags, "tags")] {
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_manage_team(ALPHA.to_owned(), tab, window, cx);
                });
            });
            let row = drawn(cx, "manage-tabs");
            let chosen = drawn(cx, &format!("manage-tab-{key}"));
            assert!(
                chosen.left() >= row.left() - px(0.5) && chosen.right() <= row.right() + px(0.5),
                "{wide}px, font {font}: {key} {chosen:?} in {row:?}"
            );
        }
        let row = drawn(cx, "manage-tabs");
        assert!(
            last_tab(cx).right() <= row.right() + px(0.5),
            "{wide}px, font {font}: Tags is in view"
        );
    }
}

#[test]
fn the_russian_calendar_toolbar_keeps_the_range_and_its_actions_in_a_narrow_window() {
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
        KitRoot::new(view, window, cx)
    });
    let view = cx.update(|_, cx| {
        root.read(cx)
            .view()
            .clone()
            .downcast::<CalendarView>()
            .unwrap_or_else(|_| panic!("the root is the calendar"))
    });
    resize(cx, 2400.);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            if let Some(date) = NaiveDate::from_ymd_opt(2026, 12, 9) {
                view.go_to(date, cx);
            }
            view.set_shown(true, window, cx);
        });
    });
    for mode in [
        teams_ui::calendar::Mode::WorkWeek,
        teams_ui::calendar::Mode::Month,
        teams_ui::calendar::Mode::Day,
    ] {
        cx.update(|_, cx| view.update(cx, |view, cx| view.set_mode(mode, cx)));
        font_size(cx, Appearance::default().font_size);
        for (wide, font) in [(900., Appearance::default().font_size), (1280., *FONT_SIZES.end())] {
            font_size(cx, font);
            resize(cx, wide);
            let toolbar = drawn(cx, "calendar-toolbar");
            let dates = drawn(cx, "calendar-dates");
            let new_more = drawn(cx, "calendar-new-more");
            assert!(
                new_more.right() <= toolbar.right() + px(0.5),
                "{mode:?} {wide}px font {font}: {new_more:?} inside {toolbar:?}"
            );
            assert!(
                dates.size.width > px(0.0),
                "{mode:?} {wide}px font {font}: the range shows"
            );
        }
    }
}
