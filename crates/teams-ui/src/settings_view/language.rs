//! The General page's "Language" group, as browser Teams sets the app's language: a switch that follows the system's
//! language (Teams follows the Microsoft 365 account's), and the "App language" list, which is usable only with the
//! switch off. The list shows each language in its own words, with its name in the language shown below it. Teams
//! applies a change after "Save and restart". This app applies it at once ([`crate::l10n::follow_settings`]).

use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb,
};
use gpui_component::Disableable as _;
use gpui_component::button::Button;
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};

use super::notifications::controls::{Toggle, toggle};
use super::{Apply, LANGUAGE_NOTE, SettingsView, group, row};
use crate::icons::{Glyph, selected_by};
use crate::l10n::{self, Choice, Language, tr};
use crate::settings::Settings;
use crate::theme::Palette;

/// What the switch says it does, under it.
const FOLLOW_NOTE: &str = "Show the app in the language of your system. If the app does not have that language, it \
                           shows English.";

/// The name of `language` in the language shown, as the list shows it under the language's own name.
fn shown_name(language: Language) -> &'static str {
    tr(match language {
        Language::English => "English",
        Language::Russian => "Russian",
    })
}

/// The switch's value as the settings keep it: on follows the system, off keeps the language shown now.
fn follow(settings: &mut Settings, on: bool) {
    settings.language = if on {
        Choice::System
    } else {
        Choice::Fixed(l10n::current())
    };
}

impl SettingsView {
    /// The "Language" group: the switch (`follow-system-language`) and the "App language" list (`app-language`, each
    /// row `app-language-<code>`).
    pub(super) fn language(&self, settings: &Settings, palette: Palette) -> AnyElement {
        let follows = settings.language == Choice::System;
        let shown = match settings.language {
            Choice::System => l10n::current(),
            Choice::Fixed(language) => language,
        };
        group(
            Some("Language"),
            vec![
                row(
                    "Follow the system language",
                    Some(FOLLOW_NOTE),
                    self.follow_switch(follows, palette),
                    palette,
                ),
                row(
                    "App language",
                    Some(LANGUAGE_NOTE),
                    self.language_list(shown, !follows, palette),
                    palette,
                ),
            ],
            palette,
        )
    }

    /// The switch, with "On" or "Off" before it as browser Teams draws it.
    fn follow_switch(&self, follows: bool, palette: Palette) -> AnyElement {
        let model = self.model.clone();
        let set: Toggle =
            Rc::new(move |on, cx| model.update(cx, |model, cx| model.change(|settings| follow(settings, on), cx)));
        toggle("follow-system-language", follows, true, set, palette)
    }

    /// The "App language" list, showing `shown`; with `usable` false it only shows it.
    fn language_list(&self, shown: Language, usable: bool, palette: Palette) -> AnyElement {
        let picks: Rc<Vec<(Language, Apply)>> = Rc::new(
            Language::ALL
                .into_iter()
                .map(|language| {
                    let apply = self.changer(move |settings| settings.language = Choice::Fixed(language));
                    (language, apply)
                })
                .collect(),
        );
        let face = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(shown.native_name()))
            .child(
                Glyph::CHEVRON_DOWN
                    .icon()
                    .size(px(14.0))
                    .text_color(rgb(palette.muted_foreground)),
            );
        selected_by(
            "app-language",
            Button::new("app-language")
                .outline()
                .min_w(px(220.0))
                .disabled(!usable)
                .child(face)
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    picks.iter().fold(menu.min_w(px(220.0)), |menu, (language, apply)| {
                        menu.item(language_item(*language, *language == shown, Rc::clone(apply), palette))
                    })
                }),
        )
        .into_any_element()
    }
}

/// A row of the list: the language's own name, and its name in the language shown below it.
fn language_item(language: Language, chosen: bool, apply: Apply, palette: Palette) -> PopupMenuItem {
    let selector = format!("app-language-{}", language.code());
    PopupMenuItem::element(move |_, _| {
        let selector = selector.clone();
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .child(language.native_name())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette.muted_foreground))
                    .child(shown_name(language)),
            )
    })
    .checked(chosen)
    .on_click(move |_, _, cx| apply(cx))
}
