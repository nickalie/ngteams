//! QA of tasks 1401 and 1463: longer Russian words, narrow windows and the largest font. In English and in Russian,
//! at 900 and 1280 px and at the default and the largest font, no control of the calendar's toolbar, the teams page's
//! header or a team's settings goes past the window's edge: as in Teams, the calendar's toolbar moves what has no
//! room into "…", and a narrow header puts its title over a dropdown of the tabs. The title and the date range show
//! whole when they show, and the month's weekday names stay on one line. A message's menu is as wide as its longest
//! row, also in a channel's thread. Each tab opens from a header's dropdown by the pointer and by the keyboard, and an
//! open menu stays inside a window that gets narrow. A test program of its own, since the language shown is the
//! process's.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "the helpers every test file shares; these tests use some of them"
)]
mod common;
// the shell's and a chat view's parts over the rig
#[path = "common/parts.rs"]
mod parts;

use std::sync::{Arc, Mutex, PoisonError};

use chrono::NaiveDate;
use common::Rig;
use gpui::{
    AppContext as _, Bounds, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels,
    TestAppContext, VisualTestContext, point, px, size,
};
use teams_store::{ChannelKind, Message, Team, TeamAbout, TeamChannel};
use teams_ui::ViewTrace;
use teams_ui::calendar::Mode;
use teams_ui::chat_view::ChatView;
use teams_ui::l10n::{self, Choice, Language};
use teams_ui::manage_team::{ManageTab, tabs_of};
use teams_ui::settings::{Settings, SettingsModel};
use teams_ui::shell::{Shell, ShellParts};
use teams_ui::teams_page::PageTab;
use teams_ui::theme::{self, Appearance, FONT_SIZES};
use teams_ui::window::KitRoot;

/// The language shown is the process's: one test at a time sets it.
static LANGUAGE: Mutex<()> = Mutex::new(());

const ALPHA: &str = "19:team0001@thread.tacv2";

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

/// The shell in the kit's root, as the app opens it, with one team, in `language`.
fn shell_in(rig: &Rig, language: Language) -> (Entity<Shell>, &'static mut VisualTestContext) {
    l10n::start(Choice::Fixed(language));
    rig.cx.update(teams_ui::window::init);
    *rig.core.teams.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![team()]);
    let settings = Settings {
        language: Choice::Fixed(language),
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let found = drawn(cx, selector);
    cx.simulate_mouse_move(found.center(), None, Modifiers::none());
    cx.simulate_click(found.center(), Modifiers::none());
    draw(cx);
}

fn language(cx: &mut VisualTestContext, language: Language) {
    cx.update(|_, cx| l10n::set(Choice::Fixed(language), cx));
    draw(cx);
}

fn assert_inside(cx: &mut VisualTestContext, selector: &str, wide: f32, at: &str) {
    let found = drawn(cx, selector);
    assert!(
        found.right() <= px(wide) + px(0.5) && found.size.width > px(0.0),
        "{at}: {selector} {found:?} inside the {wide}px window"
    );
}

/// The width `selector` has in a window wide enough for all, at this language and font.
fn whole_width(cx: &mut VisualTestContext, selector: &str, wide: f32) -> Option<Pixels> {
    resize(cx, 2400.);
    let whole = bounds(cx, selector).map(|found| found.size.width);
    resize(cx, wide);
    whole
}

/// `selector` shows whole when it shows: as wide as `whole`, and not cut by the window.
fn assert_whole_when_shown(cx: &mut VisualTestContext, selector: &str, whole: Option<Pixels>, at: &str) {
    if let (Some(shown), Some(whole)) = (bounds(cx, selector), whole) {
        assert!(
            shown.size.width + px(1.0) >= whole,
            "{at}: {selector} is cut: {shown:?}, whole {whole:?}"
        );
    }
}

/// The sizes the fit is checked at: 900 and 1280 px, at the default and the largest font.
fn sizes() -> [(f32, u16); 4] {
    let (default, largest) = (Appearance::default().font_size, *FONT_SIZES.end());
    [(900., default), (900., largest), (1280., largest), (1280., default)]
}

fn calendar_fits(cx: &mut VisualTestContext, shell: &Entity<Shell>, (wide, font): (f32, u16), at: &str) {
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.show_calendar(window, cx)));
    let view = cx.update(|_, cx| shell.read(cx).calendar_view().clone());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            if let Some(date) = NaiveDate::from_ymd_opt(2026, 12, 9) {
                view.go_to(date, cx);
            }
        });
    });
    for mode in [Mode::WorkWeek, Mode::Month] {
        cx.update(|_, cx| view.update(cx, |view, cx| view.set_mode(mode, cx)));
        let at = format!("{at} calendar {mode:?}");
        let whole = whole_width(cx, "calendar-dates-text", wide);
        let toolbar = drawn(cx, "calendar-toolbar");
        assert!(toolbar.right() <= px(wide) + px(0.5), "{at}: {toolbar:?} inside");
        for selector in [
            "calendar-today",
            "calendar-more",
            "calendar-meet-now",
            "calendar-new",
            "calendar-new-more",
        ] {
            assert_inside(cx, selector, wide, &at);
        }
        assert_whole_when_shown(cx, "calendar-dates-text", whole, &at);
        if wide < 1000. || font > Appearance::default().font_size {
            assert!(bounds(cx, "calendar-pane").is_none(), "{at}: the pane hides by itself");
        }
        if mode == Mode::Month {
            // the names' row stretches its cells to one height: a wide window gives the height of one line
            resize(cx, 2400.);
            let one_line = drawn(cx, "calendar-month-name-friday").size.height;
            resize(cx, wide);
            for day in [
                "monday",
                "tuesday",
                "wednesday",
                "thursday",
                "friday",
                "saturday",
                "sunday",
            ] {
                let name = drawn(cx, &format!("calendar-month-name-{day}"));
                assert_eq!(name.size.height, one_line, "{at}: {day} stays on one line");
            }
        }
    }
}

fn teams_page_fits(cx: &mut VisualTestContext, shell: &Entity<Shell>, wide: f32, at: &str) {
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_teams_page(window, cx)));
    let at = format!("{at} teams page");
    let whole = whole_width(cx, "teams-page-title", wide);
    for selector in ["teams-create", "teams-create-more", "teams-search", "teams-sort"] {
        assert_inside(cx, selector, wide, &at);
    }
    let tabs = bounds(cx, "teams-tab-teams").is_some();
    assert!(
        tabs != bounds(cx, "teams-tabs-menu").is_some(),
        "{at}: the tabs show in a row or in a dropdown"
    );
    if tabs {
        assert_inside(cx, "teams-tab-analytics", wide, &at);
        assert_whole_when_shown(cx, "teams-page-title", whole, &at);
    } else {
        assert_inside(cx, "teams-tabs-menu", wide, &at);
    }
}

fn team_settings_fit(cx: &mut VisualTestContext, shell: &Entity<Shell>, wide: f32, at: &str) {
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(ALPHA.to_owned(), ManageTab::Tags, window, cx);
        });
    });
    let at = format!("{at} team settings");
    draw(cx);
    if bounds(cx, "manage-tabs").is_some() {
        let row = drawn(cx, "manage-tabs");
        assert!(row.right() <= px(wide) + px(0.5), "{at}: {row:?} inside");
        for key in ["channels", "members", "settings", "tags"] {
            let tab = drawn(cx, &format!("manage-tab-{key}"));
            assert!(
                tab.left() >= row.left() - px(0.5) && tab.right() <= row.right() + px(0.5),
                "{at}: the {key} tab {tab:?} shows whole in {row:?}"
            );
        }
    } else {
        assert_inside(cx, "manage-tabs-menu", wide, &at);
    }
}

#[test]
fn no_header_or_toolbar_control_goes_past_a_narrow_window_in_english_or_russian_at_any_font() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::English);
    for shown in [Language::English, Language::Russian] {
        language(cx, shown);
        for (wide, font) in sizes() {
            let at = format!("{shown:?} {wide}px font {font}");
            font_size(cx, font);
            resize(cx, wide);
            calendar_fits(cx, &shell, (wide, font), &at);
            teams_page_fits(cx, &shell, wide, &at);
            team_settings_fit(cx, &shell, wide, &at);
        }
    }
}

#[test]
fn a_narrow_teams_page_puts_its_title_over_a_dropdown_of_the_tabs() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 2400.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_teams_page(window, cx)));
    let whole = drawn(cx, "teams-page-title").size.width;
    let labelled = drawn(cx, "teams-create").size.width;
    assert!(
        bounds(cx, "teams-tabs-menu").is_none(),
        "a wide header shows the tabs in a row"
    );
    resize(cx, 1100.);
    assert!(
        bounds(cx, "teams-tab-teams").is_none(),
        "1100px: the tabs leave the row"
    );
    let title = drawn(cx, "teams-page-title");
    assert!(
        title.size.width + px(1.0) >= whole,
        "1100px: the title is whole: {title:?}"
    );
    assert_eq!(
        drawn(cx, "teams-create").size.width,
        labelled,
        "Create team keeps its label"
    );
    // the stacked title is smaller: Create team keeps its label where the large title would not fit
    let mut wide = 1100_u16;
    while drawn(cx, "teams-page-title").size.width + px(1.0) >= whole {
        wide -= 10;
        resize(cx, f32::from(wide));
    }
    assert_eq!(
        drawn(cx, "teams-create").size.width,
        labelled,
        "{wide}px: Create team keeps its label beside the smaller title"
    );
    resize(cx, 1100.);
    click(cx, "teams-tabs-menu");
    assert!(bounds(cx, "teams-tabs-menu-teams").is_some(), "the menu opens");
    resize(cx, 2400.);
    resize(cx, 1100.);
    assert!(
        bounds(cx, "teams-tabs-menu-teams").is_none(),
        "the menu closes when the header shows the tabs in a row"
    );
    click(cx, "teams-tabs-menu");
    click(cx, "teams-tabs-menu-analytics");
    assert!(bounds(cx, "teams-tabs-menu-teams").is_none(), "the menu closes");
    let tab = cx.update(|_, cx| shell.read(cx).teams_page().map(|page| page.read(cx).tab()));
    assert_eq!(tab, Some(teams_ui::teams_page::PageTab::Analytics));
    resize(cx, 2400.);
    assert!(
        bounds(cx, "teams-tab-analytics").is_some(),
        "a wide header shows the tabs again"
    );
    assert_eq!(drawn(cx, "teams-create").size.width, labelled);

    font_size(cx, Appearance::default().font_size);
    resize(cx, 1280.);
    language(cx, Language::English);
    assert!(
        bounds(cx, "teams-tab-teams").is_some(),
        "English shows the tabs in a row at 1280px"
    );
    let english = drawn(cx, "teams-create").size.width;
    assert!(
        english > px(60.0),
        "English keeps the label of Create team at 1280px: {english:?}"
    );
}

#[test]
fn a_narrow_team_settings_header_puts_the_name_over_a_dropdown_of_the_tabs() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 1280.);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(ALPHA.to_owned(), ManageTab::Tags, window, cx);
        });
    });
    draw(cx);
    assert!(bounds(cx, "manage-tabs").is_none(), "the tabs leave the row");
    click(cx, "manage-tabs-menu");
    click(cx, "manage-tabs-menu-members");
    let tab = cx.update(|_, cx| shell.read(cx).manage_team().map(|page| page.read(cx).tab()));
    assert_eq!(tab, Some(ManageTab::Members));
    assert!(bounds(cx, "manage-tabs-menu-tags").is_none(), "the menu closes");
    font_size(cx, Appearance::default().font_size);
    resize(cx, 2400.);
    assert!(
        bounds(cx, "manage-tab-members").is_some(),
        "a wide header shows the tabs in a row"
    );
}

#[test]
fn the_calendar_toolbar_moves_the_range_into_more_options_when_it_has_no_room() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 900.);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.show_calendar(window, cx)));
    draw(cx);
    assert!(
        bounds(cx, "calendar-pane").is_none(),
        "a narrow calendar hides its pane by itself"
    );
    assert!(
        bounds(cx, "calendar-dates").is_some(),
        "the range has room without the pane"
    );
    click(cx, "calendar-pane-toggle");
    assert!(
        bounds(cx, "calendar-pane").is_some(),
        "the user can show the pane in a narrow window"
    );
    assert!(
        bounds(cx, "calendar-dates").is_none(),
        "beside the pane the range leaves the toolbar"
    );
    assert!(
        bounds(cx, "calendar-mode").is_none(),
        "the view switcher leaves the toolbar"
    );
    assert!(bounds(cx, "calendar-filter").is_none(), "the Filter leaves the toolbar");
    assert_inside(cx, "calendar-new-more", 900., "beside the pane");
    open_more_submenu(cx, 1, "calendar-mode-month");
    click(cx, "calendar-mode-month");
    let mode = cx.update(|_, cx| shell.read(cx).calendar_view().read(cx).mode());
    assert_eq!(mode, Mode::Month, "the views in More options change the view");
    open_more_submenu(cx, 2, "calendar-filter-clear");
    cx.simulate_keystrokes("escape escape");
    draw(cx);
    click(cx, "calendar-more");
    click(cx, "calendar-more-dates");
    assert!(
        bounds(cx, "calendar-picker").is_some(),
        "the range in More options opens the month picker"
    );
    font_size(cx, Appearance::default().font_size);
    resize(cx, 2400.);
    for selector in ["calendar-dates", "calendar-mode", "calendar-filter", "calendar-pane"] {
        assert!(bounds(cx, selector).is_some(), "a wide calendar shows {selector} again");
    }
}

#[test]
fn a_teams_header_settles_on_one_layout_at_every_width() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_teams_page(window, cx)));
    assert_settles(cx, "teams-tab-teams", 900..=1600);
}

#[test]
fn a_team_settings_header_settles_on_one_layout_at_every_width() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(ALPHA.to_owned(), ManageTab::Tags, window, cx);
        });
    });
    assert_settles(cx, "manage-tabs", 1200..=2000);
}

/// Steps the window's width over `widths`: at each width the header shows `row` (its tabs in a row) or not, and still
/// so after one more frame. Each layout must show at some width.
fn assert_settles(cx: &mut VisualTestContext, row: &'static str, widths: std::ops::RangeInclusive<u16>) {
    let mut seen = [false; 2];
    for wide in widths.step_by(10) {
        resize(cx, f32::from(wide));
        let shown = bounds(cx, row).is_some();
        // one more frame: a header that goes back and forth shows the other layout now
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx.run_until_parked();
        let again = cx.debug_bounds(row).is_some();
        assert_eq!(shown, again, "{wide}px: the header keeps its layout");
        seen[usize::from(shown)] = true;
    }
    assert_eq!(seen, [true, true], "the widths cross the band where {row} changes");
}

#[test]
fn a_shorter_range_comes_back_from_more_options_after_a_date_step() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.show_calendar(window, cx)));
    let view = cx.update(|_, cx| shell.read(cx).calendar_view().clone());
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.set_mode(Mode::Week, cx);
            if let Some(date) = NaiveDate::from_ymd_opt(2026, 12, 30) {
                view.go_to(date, cx);
            }
        });
    });
    // the narrowest width where the long range across the year still shows
    let mut wide = 2400_u16;
    while wide > 600 && bounds(cx, "calendar-dates").is_some() {
        wide -= 10;
        resize(cx, f32::from(wide));
    }
    assert!(
        bounds(cx, "calendar-dates").is_none(),
        "the long range goes into More options"
    );
    click_steady(cx, "calendar-previous");
    assert!(
        bounds(cx, "calendar-dates").is_some(),
        "{wide}px: the week before has a shorter range, which comes back"
    );
    click_steady(cx, "calendar-next");
    assert!(
        bounds(cx, "calendar-dates").is_none(),
        "{wide}px: the long range goes into More options again"
    );
}

/// Clicks `selector` in the toolbar: no frame after it shows the controls that the toolbar's last level hides.
fn click_steady(cx: &mut VisualTestContext, selector: &str) {
    let found = drawn(cx, selector);
    cx.simulate_mouse_move(found.center(), None, Modifiers::none());
    cx.simulate_click(found.center(), Modifiers::none());
    for frame in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        for hidden in ["calendar-mode", "calendar-filter"] {
            assert!(
                cx.debug_bounds(hidden).is_none(),
                "frame {frame} after {selector}: {hidden} stays in More options"
            );
        }
    }
}

/// Opens More options and the submenu at `row` (the range is row 0), which must show `item`.
fn open_more_submenu(cx: &mut VisualTestContext, row: usize, item: &str) {
    click(cx, "calendar-more");
    cx.simulate_keystrokes(&format!("{}right", "down ".repeat(row + 1)));
    draw(cx);
    assert!(bounds(cx, item).is_some(), "More options holds {item}");
}

#[test]
fn a_narrow_calendar_keeps_the_pane_the_user_hid_in_a_wide_one() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 2400.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.show_calendar(window, cx)));
    draw(cx);
    click(cx, "calendar-pane-toggle");
    assert!(bounds(cx, "calendar-pane").is_none(), "the user hides the pane");
    resize(cx, 900.);
    click(cx, "calendar-pane-toggle");
    assert!(
        bounds(cx, "calendar-pane").is_some(),
        "a narrow window shows it on request"
    );
    resize(cx, 2400.);
    assert!(
        bounds(cx, "calendar-pane").is_none(),
        "a wide window keeps the pane the user hid, also when a narrow one shows it"
    );
}

const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";

/// A made-up message of the a–b chat from b.
fn theirs() -> Message {
    Message {
        conversation_id: AB.to_owned(),
        id: "1".to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(common::LAB_B.to_owned()),
        sender_name: Some("Lab Bee".to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: "<p>theirs, made up</p>".to_owned(),
        properties: None,
        arrival_time: 1_767_268_800_000,
        compose_time: Some(1_767_268_800_000),
        edit_time: None,
        delete_time: None,
    }
}

#[test]
fn a_message_menu_is_as_wide_as_its_longest_row_in_english_and_russian() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    l10n::start(Choice::Fixed(Language::Russian));
    let rig = Rig::start();
    rig.core
        .messages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(AB.to_owned(), vec![theirs()]);
    rig.cx.update(teams_ui::window::init);
    let parts = parts::parts(&rig, Settings::default(), Arc::new(ViewTrace::off()));
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (_view, cx) = app.add_window_view(|window, cx| ChatView::new(parts, AB.to_owned(), window, cx));
    cx.simulate_resize(size(px(800.0), px(600.0)));
    draw(cx);
    let mut widths = Vec::new();
    for shown in [Language::Russian, Language::English] {
        language(cx, shown);
        let bubble = drawn(cx, "bubble-1");
        let at = point(bubble.left() + px(4.0), bubble.center().y);
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        draw(cx);
        let menu = drawn(cx, "message-menu");
        for row in ["action-reply", "action-copy", "action-mark-unread"] {
            let label = drawn(cx, &format!("{row}-label"));
            let whole = drawn(cx, row);
            assert!(
                label.right() <= whole.right() + px(0.5) && whole.right() <= menu.right() + px(0.5),
                "{shown:?}: {row}'s words {label:?} inside its row {whole:?} and the menu {menu:?}"
            );
            assert!(
                label.size.height < px(30.0),
                "{shown:?}: {row}'s words stay on one line: {label:?}"
            );
        }
        widths.push(menu.size.width);
        cx.simulate_keystrokes("escape");
        draw(cx);
    }
    assert!(
        widths[0] > widths[1],
        "the Russian menu is wider than the English: {widths:?}"
    );
}

/// Presses each key of `keys`, down and up, as a person does: a focused control is clicked on the key's release.
fn press(cx: &mut VisualTestContext, keys: &'static str) {
    for spec in keys.split(' ') {
        let Ok(keystroke) = Keystroke::parse(spec) else {
            panic!("{spec} is a key");
        };
        draw(cx);
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        draw(cx);
    }
}

fn teams_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<PageTab> {
    cx.update(|_, cx| shell.read(cx).teams_page().map(|page| page.read(cx).tab()))
}

fn manage_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<ManageTab> {
    cx.update(|_, cx| shell.read(cx).manage_team().map(|page| page.read(cx).tab()))
}

#[test]
fn each_tab_opens_from_the_teams_page_dropdown_by_pointer_and_by_keyboard() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 1100.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_teams_page(window, cx)));
    assert!(bounds(cx, "teams-tab-teams").is_none(), "the tabs are in a dropdown");
    let menu_row = |tab: PageTab| format!("teams-tabs-menu-{}", tab.key());
    for tab in PageTab::ALL {
        click(cx, "teams-tabs-menu");
        for listed in PageTab::ALL {
            assert_inside(cx, &menu_row(listed), 1100., "the open dropdown");
        }
        click(cx, &menu_row(tab));
        assert_eq!(teams_tab(&shell, cx), Some(tab), "the dropdown opens {tab:?}");
        assert!(bounds(cx, &menu_row(tab)).is_none(), "{tab:?} closes the dropdown");
        assert_inside(cx, "teams-tabs-menu", 1100., &format!("{tab:?} chosen"));
    }

    click(cx, "teams-tabs-menu");
    press(cx, "escape");
    assert!(
        bounds(cx, &menu_row(PageTab::Teams)).is_none(),
        "Escape closes the dropdown"
    );
    press(cx, "shift-tab tab enter");
    assert!(
        bounds(cx, &menu_row(PageTab::Teams)).is_some(),
        "Tab reaches the dropdown and Enter opens it"
    );
    press(cx, "home enter");
    assert_eq!(
        teams_tab(&shell, cx),
        Some(PageTab::ALL[0]),
        "Home, Enter: the first tab"
    );
    press(cx, "enter");
    assert!(
        bounds(cx, &menu_row(PageTab::Teams)).is_some(),
        "the keyboard is back on the dropdown after a choice"
    );
    press(cx, "end enter");
    assert_eq!(
        teams_tab(&shell, cx),
        PageTab::ALL.last().copied(),
        "End, Enter: the last tab"
    );
    press(cx, "enter escape");
    assert!(
        bounds(cx, &menu_row(PageTab::Teams)).is_none(),
        "Escape closes the dropdown"
    );

    resize(cx, 2400.);
    assert!(bounds(cx, "teams-tabs-menu").is_none(), "a wide header has no dropdown");
    assert!(
        bounds(cx, &format!("teams-tab-{}", PageTab::Analytics.key())).is_some(),
        "a wide header shows the tabs in a row again"
    );
}

#[test]
fn each_tab_opens_from_the_team_settings_dropdown_by_pointer_and_by_keyboard() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 1280.);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(ALPHA.to_owned(), ManageTab::Channels, window, cx);
        });
    });
    draw(cx);
    assert!(bounds(cx, "manage-tabs").is_none(), "the tabs are in a dropdown");
    let tabs = tabs_of(&team());
    let menu_row = |tab: ManageTab| format!("manage-tabs-menu-{}", tab.key());
    choose_each_manage_tab(&shell, cx, &tabs);

    let first = menu_row(tabs[0]);
    click(cx, "manage-tabs-menu");
    press(cx, "escape");
    assert!(bounds(cx, &first).is_none(), "Escape closes the dropdown");
    press(cx, "shift-tab tab enter");
    assert!(
        bounds(cx, &first).is_some(),
        "Tab reaches the dropdown and Enter opens it"
    );
    press(cx, "home enter");
    assert_eq!(manage_tab(&shell, cx), Some(tabs[0]), "Home, Enter: the first tab");
    press(cx, "enter");
    assert!(
        bounds(cx, &first).is_some(),
        "the keyboard is back on the dropdown after a choice"
    );
    press(cx, "end enter");
    assert_eq!(manage_tab(&shell, cx), tabs.last().copied(), "End, Enter: the last tab");

    click(cx, "manage-tabs-menu");
    font_size(cx, Appearance::default().font_size);
    resize(cx, 2400.);
    assert!(
        bounds(cx, "manage-tabs").is_some(),
        "a wide header shows the tabs in a row"
    );
    assert!(
        bounds(cx, &first).is_none(),
        "the open dropdown closes in a wide header"
    );
    font_size(cx, *FONT_SIZES.end());
    resize(cx, 1280.);
    assert!(bounds(cx, "manage-tabs-menu").is_some(), "the narrow header is back");
    assert!(bounds(cx, &first).is_none(), "the dropdown stays closed");
}

/// Chooses each of `tabs` from the team settings' dropdown, by the pointer.
fn choose_each_manage_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext, tabs: &[ManageTab]) {
    let menu_row = |tab: ManageTab| format!("manage-tabs-menu-{}", tab.key());
    for tab in tabs.iter().copied() {
        click(cx, "manage-tabs-menu");
        for listed in tabs.iter().copied() {
            assert_inside(cx, &menu_row(listed), 1280., "the open dropdown");
        }
        click(cx, &menu_row(tab));
        assert_eq!(manage_tab(shell, cx), Some(tab), "the dropdown opens {tab:?}");
        assert!(bounds(cx, &menu_row(tab)).is_none(), "{tab:?} closes the dropdown");
        assert!(
            bounds(cx, "manage-tabs").is_none(),
            "{tab:?}: the tabs stay in the dropdown"
        );
        assert_inside(cx, "manage-tabs-menu", 1280., &format!("{tab:?} chosen"));
    }
}

const CHANNEL: &str = "19:team0001@thread.tacv2-two";
const POST: &str = "1760000300000";
const REPLY: &str = "1760000300100";

fn channel_message(id: &str, content: &str) -> Message {
    Message {
        conversation_id: CHANNEL.to_owned(),
        id: id.to_owned(),
        arrival_time: 1_760_000_300_000,
        compose_time: Some(1_760_000_300_000),
        content: content.to_owned(),
        ..theirs()
    }
}

#[test]
fn a_channels_message_menus_show_their_rows_whole_in_russian_in_the_posts_and_the_thread() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    rig.core.messages.lock().unwrap_or_else(PoisonError::into_inner).insert(
        CHANNEL.to_owned(),
        vec![
            channel_message(REPLY, "<p>a reply, made up</p>"),
            channel_message(POST, "<p>a post, made up</p>"),
        ],
    );
    rig.core.roots.lock().unwrap_or_else(PoisonError::into_inner).insert(
        CHANNEL.to_owned(),
        [REPLY, POST].map(|id| (id.to_owned(), POST.to_owned())).to_vec(),
    );
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 1280.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    for font in [Appearance::default().font_size, *FONT_SIZES.end()] {
        font_size(cx, font);
        right_click(cx, POST);
        assert_rows_whole(
            cx,
            &["action-copy", "action-mark-unread"],
            &format!("post, font {font}"),
        );
        click(cx, "action-reply-in-thread");
        // a reply in a thread offers no Mark as unread
        right_click(cx, REPLY);
        assert_rows_whole(cx, &["action-copy"], &format!("reply, font {font}"));
        press(cx, "escape");
        // the thread shows the post too: closed, a right click on the post is on the channel's
        click(cx, "channel-thread-close");
    }
}

/// Each of `rows` in the open message menu: its words inside the row and the menu, on one line; the menu inside the
/// 1280 px window.
fn assert_rows_whole(cx: &mut VisualTestContext, rows: &[&str], at: &str) {
    let menu = drawn(cx, "message-menu");
    assert!(menu.right() <= px(1280.5), "{at}: the menu {menu:?} inside the window");
    let line = drawn(cx, "action-copy-label").size.height;
    for row in rows {
        let label = drawn(cx, &format!("{row}-label"));
        let whole = drawn(cx, row);
        assert!(
            label.right() <= whole.right() + px(0.5) && whole.right() <= menu.right() + px(0.5),
            "{at}: {row}'s words {label:?} inside its row {whole:?} and the menu {menu:?}"
        );
        assert!(
            label.size.height < line * 1.5,
            "{at}: {row}'s words stay on one line: {label:?}, one line {line:?}"
        );
    }
}

/// A right click a little in from the left edge of the bubble of message `id`.
fn right_click(cx: &mut VisualTestContext, id: &str) {
    let bubble = drawn(cx, &format!("bubble-{id}"));
    let at = point(bubble.left() + px(4.0), bubble.center().y);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    draw(cx);
}

#[test]
fn an_open_menu_stays_inside_the_window_when_the_window_gets_narrow() {
    let _language = LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner);
    let rig = Rig::start();
    rig.core
        .messages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(AB.to_owned(), vec![theirs()]);
    let (shell, cx) = shell_in(&rig, Language::Russian);
    resize(cx, 1280.);
    font_size(cx, *FONT_SIZES.end());
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.show_calendar(window, cx)));
    click(cx, "calendar-more");
    assert!(bounds(cx, "calendar-refresh").is_some(), "More options opens");
    resize(cx, 900.);
    if bounds(cx, "calendar-refresh").is_some() {
        assert_inside(cx, "calendar-refresh", 900., "More options after the resize");
    }
    assert_inside(cx, "calendar-more", 900., "the toolbar after the resize");
    press(cx, "escape");

    resize(cx, 1280.);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_chat(AB.to_owned(), window, cx)));
    right_click(cx, "1");
    assert!(bounds(cx, "message-menu").is_some(), "the message menu opens");
    resize(cx, 900.);
    if bounds(cx, "message-menu").is_some() {
        assert_inside(cx, "message-menu", 900., "the message menu after the resize");
        assert_inside(cx, "action-mark-unread", 900., "the message menu after the resize");
    }
}
