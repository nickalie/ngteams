//! The Russian interface: each English text the views show and its Russian, as Microsoft Teams' Russian interface
//! words it («Чат», «Команды», «Календарь»…). A text in two tables takes the first's. A template keeps the English's
//! `{0}`, `{1}`… (`crate::trf`); a count's words are in [`PLURALS`].

/// The words every part of the app shares: the rail's places and common templates.
const WORDS: &[(&str, &str)] = &[
    ("Chat", "Чат"),
    ("Teams", "Команды"),
    ("Calendar", "Календарь"),
    ("Settings", "Параметры"),
    ("Follow the system", "Как в системе"),
    ("{0} of {1}", "{0} из {1}"),
];

/// A count's words shared by the app.
const COUNTS: &[(&str, [&str; 3])] = &[
    ("{0} minutes", ["{0} минута", "{0} минуты", "{0} минут"]),
    ("{0} messages", ["{0} сообщение", "{0} сообщения", "{0} сообщений"]),
];

/// Every table, the first one's text winning.
pub const TABLES: &[&[(&str, &str)]] = &[WORDS];

/// Every table of a count's words: the English `other` form [`crate::plural`] is given, and Russian's one, few and
/// many forms; the first one's forms winning.
pub const PLURALS: &[&[(&str, [&str; 3])]] = &[COUNTS];

/// Words that mean different things in different places (`crate::trc`): the place, the English and its Russian there.
pub const IN_CONTEXT: &[(&str, &str, &str)] = &[
    ("call", "Speaker", "Докладчик"),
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
