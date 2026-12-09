//! The names of months and weekdays in the language shown, which `chrono`'s formats (`%B`, `%b`, `%A`, `%a`) give in
//! English only. [`localize`] puts them into a format before `chrono` reads it: in Russian, a format with a day of the
//! month takes the month in the genitive («7 декабря»), one without a day the nominative («Декабрь 2026»), and a name
//! that starts the text gets a capital letter. A Russian format with a day puts the day first, as Russian does.

use std::borrow::Cow;

use chrono::Datelike;

use crate::{Language, current};

const MONTHS: [&str; 12] = [
    "январь",
    "февраль",
    "март",
    "апрель",
    "май",
    "июнь",
    "июль",
    "август",
    "сентябрь",
    "октябрь",
    "ноябрь",
    "декабрь",
];
const MONTHS_OF: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const SHORT_MONTHS: [&str; 12] = [
    "янв.",
    "февр.",
    "март",
    "апр.",
    "май",
    "июнь",
    "июль",
    "авг.",
    "сент.",
    "окт.",
    "нояб.",
    "дек.",
];
const SHORT_MONTHS_OF: [&str; 12] = [
    "янв.",
    "февр.",
    "мар.",
    "апр.",
    "мая",
    "июн.",
    "июл.",
    "авг.",
    "сент.",
    "окт.",
    "нояб.",
    "дек.",
];
const WEEKDAYS: [&str; 7] = [
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
    "воскресенье",
];
const SHORT_WEEKDAYS: [&str; 7] = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];

/// `format` (a `chrono` format) for `date` in the language shown (see [`localize_in`]).
#[must_use]
pub fn localize<'a>(format: &'a str, date: &impl Datelike) -> Cow<'a, str> {
    localize_in(current(), format, date)
}

/// `format` with its month and weekday names (`%B`, `%b`, `%h`, `%A`, `%a`) written out for `date` in `language`;
/// in English it is `format` itself, as `chrono` names them so.
#[must_use]
pub fn localize_in<'a>(language: Language, format: &'a str, date: &impl Datelike) -> Cow<'a, str> {
    if language == Language::English || !format.contains('%') {
        return Cow::Borrowed(format);
    }
    let names = Names {
        month: date.month0() as usize,
        weekday: date.weekday().num_days_from_monday() as usize,
        with_day: has_day(format),
    };
    let mut out = String::with_capacity(format.len() + 16);
    let mut chars = format.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if ch != '%' {
            out.push(ch);
        } else if let Some(name) = chars.peek().and_then(|&(_, next)| names.of(next)) {
            chars.next();
            if at == 0 {
                push_capitalized(&mut out, name);
            } else {
                out.push_str(name);
            }
        } else {
            out.push('%');
            out.extend(chars.next().map(|(_, next)| next));
        }
    }
    Cow::Owned(out)
}

/// The format has a day-of-month directive (`%d`, `%e`, also with a `-`, `_` or `0` padding flag); `%%` is a literal.
fn has_day(format: &str) -> bool {
    let mut chars = format.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            continue;
        }
        let mut directive = chars.next();
        if matches!(directive, Some('-' | '_' | '0')) {
            directive = chars.next();
        }
        if matches!(directive, Some('d' | 'e')) {
            return true;
        }
    }
    false
}

/// A date's names, for the directives of its format.
struct Names {
    month: usize,
    weekday: usize,
    /// The format has the day of the month: a month's name takes the genitive.
    with_day: bool,
}

impl Names {
    /// The name the directive `%<directive>` stands for, if it is a name's.
    fn of(&self, directive: char) -> Option<&'static str> {
        let (month, weekday) = (self.month, self.weekday);
        match directive {
            'B' if self.with_day => Some(MONTHS_OF[month]),
            'B' => Some(MONTHS[month]),
            'b' | 'h' if self.with_day => Some(SHORT_MONTHS_OF[month]),
            'b' | 'h' => Some(SHORT_MONTHS[month]),
            'A' => Some(WEEKDAYS[weekday]),
            'a' => Some(SHORT_WEEKDAYS[weekday]),
            _ => None,
        }
    }
}

/// The short name of the weekday `from_monday` (0 for Monday) in `language`: "Mon", «пн».
#[must_use]
pub fn short_weekday(language: Language, from_monday: u32) -> &'static str {
    let index = from_monday as usize % 7;
    match language {
        Language::English => ENGLISH_SHORT_WEEKDAYS[index],
        Language::Russian => SHORT_WEEKDAYS[index],
    }
}

const ENGLISH_SHORT_WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn push_capitalized(out: &mut String, name: &str) {
    let mut chars = name.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
}
