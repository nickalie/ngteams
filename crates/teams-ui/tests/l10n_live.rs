//! The live language switch: a change of the settings' language shows the interface and the UI kit in that language
//! at once. The shown language is global to the process, thus this test has a binary of its own.

#![cfg(test)]

use gpui::{AppContext as _, TestAppContext};
use teams_ui::l10n::{self, Choice, Language};
use teams_ui::settings::{Settings, SettingsModel};

fn choose(settings: &gpui::Entity<SettingsModel>, choice: Choice, cx: &mut TestAppContext) {
    cx.update(|cx| settings.update(cx, |model, cx| model.change(|settings| settings.language = choice, cx)));
    cx.run_until_parked();
}

#[gpui::test]
fn a_change_of_the_settings_language_shows_the_interface_in_it_at_once(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsModel::in_memory(Settings::default()));
    let _following = cx.update(|cx| l10n::follow_settings(&settings, cx));
    assert_eq!(l10n::current(), Language::English);

    choose(&settings, Choice::Fixed(Language::Russian), cx);
    assert_eq!(l10n::current(), Language::Russian);
    assert_eq!(l10n::tr("Settings"), "Параметры");
    assert_eq!(&*gpui_component::locale(), "ru");

    choose(&settings, Choice::Fixed(Language::English), cx);
    assert_eq!(l10n::current(), Language::English);
    assert_eq!(l10n::tr("Settings"), "Settings");
    assert_eq!(&*gpui_component::locale(), "en");
}
