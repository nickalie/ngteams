//! The interface's languages, without a UI kit: English, the text the code is written in and the default, and Russian.
//!
//! - **Words by their English text**: a view says what it shows in English and asks [`tr`] for it in the language
//!   shown; a language's table maps the English text to its own ([`ru`]). A text a table lacks stays English, so a
//!   missing translation shows the English words rather than nothing. Only the interface's own words are looked up:
//!   people's names, messages and what Teams sends are never.
//! - **Words with values**: [`trf`] fills `{0}`, `{1}`… of a template after translating it, so a language may put the
//!   values where its grammar wants them; [`plural`] picks a count's form (one of English's two, one of Russian's
//!   three).
//! - **The language shown** is the process's ([`set`], [`current`]): the settings' [`Choice`], following the system's
//!   preferred language ([`system_language`]) by default. Until something sets it, it is English.
//! - **Dates**: [`dates`] gives the names of months and weekdays, which `chrono` only knows in English.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

pub mod dates;
mod plurals;
pub mod ru;

pub use plurals::{Form, russian_form};

/// A language the interface can be shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Language {
    /// The code's own text.
    #[default]
    English,
    Russian,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::Russian];

    /// Its ISO 639-1 code, as the settings file and the UI kit name it.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Russian => "ru",
        }
    }

    /// Its name in its own language, as a language picker shows it whatever the language shown.
    #[must_use]
    pub fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Russian => "Русский",
        }
    }

    /// The language a locale tag names (`ru`, `ru-RU`, `ru_RU.UTF-8`, `en-US`…), if the interface has it.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        let language = tag.split(['-', '_', '.', '@']).next().unwrap_or_default();
        Self::ALL
            .into_iter()
            .find(|known| known.code().eq_ignore_ascii_case(language))
    }

    fn from_index(index: u8) -> Self {
        Self::ALL.get(usize::from(index)).copied().unwrap_or_default()
    }

    fn index(self) -> u8 {
        match self {
            Self::English => 0,
            Self::Russian => 1,
        }
    }
}

/// The language the user chose for the interface (the settings' `language`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The system's preferred language, when the interface has it; English otherwise.
    #[default]
    System,
    /// This language, whatever the system's.
    Fixed(Language),
}

impl Choice {
    pub const ALL: [Self; 3] = [
        Self::System,
        Self::Fixed(Language::English),
        Self::Fixed(Language::Russian),
    ];

    /// Its name in the settings file: `system`, or the language's code.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Fixed(language) => language.code(),
        }
    }

    /// The choice a settings file's name gives.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }

    /// What a picker calls it: "Follow the system" in the language shown, a language by its own name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr("Follow the system"),
            Self::Fixed(language) => language.native_name(),
        }
    }

    /// The language it shows: the system's for [`Choice::System`].
    #[must_use]
    pub fn resolve(self) -> Language {
        match self {
            Self::System => system_language(),
            Self::Fixed(language) => language,
        }
    }
}

/// The system's preferred interface language (the first of the user's preferred languages, as the platform lists
/// them), when the interface has it; English otherwise.
#[must_use]
pub fn system_language() -> Language {
    preferred_language(sys_locale::get_locales())
}

/// The language the first of `tags` (locale tags, most preferred first) names, when the interface has it; English
/// otherwise, and for none.
#[must_use]
pub fn preferred_language(tags: impl IntoIterator<Item = String>) -> Language {
    tags.into_iter()
        .next()
        .and_then(|tag| Language::from_tag(&tag))
        .unwrap_or_default()
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Shows the interface in `language` from now on (what [`tr`] and the others give).
pub fn set(language: Language) {
    CURRENT.store(language.index(), Ordering::Relaxed);
}

/// The language the interface is shown in now: English until [`set`] says otherwise.
#[must_use]
pub fn current() -> Language {
    Language::from_index(CURRENT.load(Ordering::Relaxed))
}

/// `english` in the language shown (see [`translate`]).
#[must_use]
pub fn tr(english: &str) -> &str {
    translate(current(), english)
}

/// `english` in `language`: its table's text for it, or `english` itself when that is the language or the table has
/// no text for it.
#[must_use]
pub fn translate(language: Language, english: &str) -> &str {
    match language {
        Language::English => english,
        Language::Russian => russian().get(english).copied().unwrap_or(english),
    }
}

/// `english` in the language shown, in `context` (a few words naming where it stands, such as "call view"): for an
/// English word that means different things in different places ("Speaker": a loudspeaker in the settings, the one
/// talking in a call), the table's text for it in that context, else [`tr`]'s.
#[must_use]
pub fn trc<'a>(context: &str, english: &'a str) -> &'a str {
    translate_in_context(current(), context, english)
}

/// [`trc`] in `language`.
#[must_use]
pub fn translate_in_context<'a>(language: Language, context: &str, english: &'a str) -> &'a str {
    match language {
        Language::English => english,
        Language::Russian => russian_in_context()
            .get(&(context, english))
            .copied()
            .unwrap_or_else(|| translate(language, english)),
    }
}

/// The English template `english` in the language shown, its `{0}`, `{1}`… filled with `values` ([`fill`]).
#[must_use]
pub fn trf(english: &str, values: &[&dyn Display]) -> String {
    fill(tr(english), values)
}

/// `template` with each `{n}` replaced by the `n`th of `values`; a `{n}` with no value, or any other brace, is kept
/// as it is.
#[must_use]
pub fn fill(template: &str, values: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 8 * values.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let value = after
            .find('}')
            .and_then(|close| Some((close, after[..close].parse::<usize>().ok()?)))
            .and_then(|(close, index)| Some((close, values.get(index)?)));
        if let Some((close, value)) = value {
            out.push_str(&value.to_string());
            rest = &after[close + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `count` with the form of the words that suits it, `{0}` in the form filled with the count: in English `one` for
/// 1 and `other` otherwise; in Russian the table's one, few or many form for `other` ([`russian_form`]), or the
/// English when the table has none.
#[must_use]
pub fn plural(count: u64, one: &str, other: &str) -> String {
    plural_in(current(), count, one, other)
}

/// [`plural`] in `language`.
#[must_use]
pub fn plural_in(language: Language, count: u64, one: &str, other: &str) -> String {
    let english = if count == 1 { one } else { other };
    let form = match language {
        Language::English => english,
        Language::Russian => russian_plurals()
            .get(other)
            .map_or(english, |forms| match russian_form(count) {
                Form::One => forms[0],
                Form::Few => forms[1],
                Form::Many => forms[2],
            }),
    };
    fill(form, &[&count])
}

fn russian() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for (english, russian) in ru::TABLES.iter().flat_map(|words| words.iter()) {
            table.entry(*english).or_insert(*russian);
        }
        table
    })
}

fn russian_in_context() -> &'static HashMap<(&'static str, &'static str), &'static str> {
    static TABLE: OnceLock<HashMap<(&'static str, &'static str), &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        ru::IN_CONTEXT
            .iter()
            .map(|(context, english, russian)| ((*context, *english), *russian))
            .collect()
    })
}

fn russian_plurals() -> &'static HashMap<&'static str, [&'static str; 3]> {
    static TABLE: OnceLock<HashMap<&'static str, [&'static str; 3]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for (other, forms) in ru::PLURALS.iter().flat_map(|counts| counts.iter()) {
            table.entry(*other).or_insert(*forms);
        }
        table
    })
}

#[cfg(test)]
mod tests;
