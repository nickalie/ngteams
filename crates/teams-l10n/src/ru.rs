//! The Russian interface: each English text the views show and its Russian, as Microsoft Teams' Russian interface
//! words it («Чат», «Команды», «Календарь»…). A table per area of the app; a text in two tables takes the first's.
//! A template keeps the English's `{0}`, `{1}`… (`crate::trf`); a count's words are in [`PLURALS`].

mod app;
mod calendar;
mod calls;
mod chat;
mod common;
mod settings;
mod shell;
mod teams;
mod workflows;

/// Every table, the first one's text winning.
pub const TABLES: &[&[(&str, &str)]] = &[
    common::WORDS,
    shell::WORDS,
    chat::WORDS,
    settings::WORDS,
    calendar::WORDS,
    calls::WORDS,
    teams::WORDS,
    workflows::WORDS,
    app::WORDS,
];

/// Every table of a count's words: the English `other` form [`crate::plural`] is given, and Russian's one, few and
/// many forms; the first one's forms winning.
pub const PLURALS: &[&[(&str, [&str; 3])]] = &[
    common::PLURALS,
    shell::PLURALS,
    chat::PLURALS,
    settings::PLURALS,
    calendar::PLURALS,
    calls::PLURALS,
    teams::PLURALS,
    workflows::PLURALS,
    app::PLURALS,
];

/// Words that mean different things in different places (`crate::trc`): the place, the English and its Russian there.
pub const IN_CONTEXT: &[(&str, &str, &str)] = &[
    ("call", "Speaker", "Докладчик"),
    ("call", "Start", "Запустить"),
    ("call", "End", "Завершить"),
    ("date range", "To", "До"),
    // the UI kit's date pickers format with `jiff`, which names months and weekdays in English only: numbers instead
    ("date picker", "%a %-m/%-d/%Y", "%d.%m.%Y"),
    ("date picker", "%-m/%-d/%Y", "%d.%m.%Y"),
    ("date picker", "%B %-d, %Y", "%d.%m.%Y"),
    ("date picker", "%A, %B %-d, %Y", "%d.%m.%Y"),
    ("transcript", "Speaker", "Говорящий"),
    ("event", "Private", "Частное"),
    ("recurrence", "On", "Дни недели"),
    // the plural that follows «по»: «по понедельникам»
    ("weekly list", "Sunday", "воскресеньям"),
    ("weekly list", "Monday", "понедельникам"),
    ("weekly list", "Tuesday", "вторникам"),
    ("weekly list", "Wednesday", "средам"),
    ("weekly list", "Thursday", "четвергам"),
    ("weekly list", "Friday", "пятницам"),
    ("weekly list", "Saturday", "субботам"),
];
