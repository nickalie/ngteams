//! The interface's language in the views (`teams-l10n`): [`tr`] gives a view's English words in the language shown,
//! [`trf`] fills a template's values, [`plural`] a count's words. [`follow_settings`] shows the settings' language
//! (the system's by default) and switches it live: every window is drawn again, and what a view draws as it renders
//! changes at once; the UI kit's own words (its date picker's, its dialogs' buttons) follow it too.

use gpui::{App, Entity, Global, SharedString, Subscription};
pub use teams_l10n::{Choice, Language, current, dates, fill, plural, tr, trc, trf};

use crate::settings::SettingsModel;

/// `text` in the language shown: its translation when it is a text of the interface's, else `text` itself (for words
/// made as the view draws, held as a [`SharedString`]).
#[must_use]
pub fn tr_shared(text: SharedString) -> SharedString {
    let shown = tr(&text);
    if std::ptr::eq(shown, text.as_str()) {
        text
    } else {
        SharedString::new(shown)
    }
}

/// Whether the interface shows a translation: its layout fits the longer words, and English, the code's own text,
/// keeps the layout it was built with.
#[must_use]
pub fn translated() -> bool {
    current() != Language::English
}

/// Shows the interface in the language `choice` gives from the start, before any window opens (the sign-in window's
/// and the menus' words too); [`follow_settings`] keeps it following the settings after.
pub fn start(choice: Choice) {
    let language = resolve(choice);
    teams_l10n::set(language);
    gpui_component::set_locale(language.code());
}

/// The language `choice` gives. A test build never follows the system's: views under test show the English they
/// assert whatever the machine's language, and only a test that picks a language sees another.
fn resolve(choice: Choice) -> Language {
    if teams_proto::test_support_enabled() && choice == Choice::System {
        Language::English
    } else {
        choice.resolve()
    }
}

/// The language windows show now, once [`set`] ran.
struct Current(Language);

impl Global for Current {}

/// Shows the interface in the language `choice` gives from now on, the UI kit's words too, and redraws every window
/// when that is another language.
pub fn set(choice: Choice, cx: &mut App) {
    let language = resolve(choice);
    if cx.try_global::<Current>().is_some_and(|current| current.0 == language) {
        return;
    }
    teams_l10n::set(language);
    gpui_component::set_locale(language.code());
    cx.set_global(Current(language));
    cx.refresh_windows();
}

/// Applies the settings' language now and again each time the settings change, for as long as the returned
/// subscription is kept.
pub fn follow_settings(settings: &Entity<SettingsModel>, cx: &mut App) -> Subscription {
    set(settings.read(cx).settings().language, cx);
    cx.observe(settings, |settings, cx| {
        set(settings.read(cx).settings().language, cx);
    })
}
