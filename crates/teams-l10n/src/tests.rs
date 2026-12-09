use std::collections::HashMap;

use chrono::NaiveDate;

use super::*;

fn placeholders(text: &str) -> Vec<&str> {
    let mut found: Vec<&str> = text
        .match_indices('{')
        .filter_map(|(at, _)| {
            let close = text[at..].find('}')?;
            Some(&text[at..=at + close])
        })
        .collect();
    found.sort_unstable();
    found
}

/// The whitespace a text starts and ends with: a fragment joined to others keeps its English's.
fn edges(text: &str) -> (&str, &str) {
    let start = &text[..text.len() - text.trim_start().len()];
    let end = &text[text.trim_end().len()..];
    (start, end)
}

#[test]
fn english_is_the_default_and_its_text_is_the_key_itself() {
    assert_eq!(Language::default(), Language::English);
    assert_eq!(translate(Language::English, "Chat"), "Chat");
    assert_eq!(translate(Language::English, "no such text"), "no such text");
}

#[test]
fn russian_has_teams_words_and_keeps_english_it_lacks() {
    assert_eq!(translate(Language::Russian, "Chat"), "Чат");
    assert_eq!(translate(Language::Russian, "Teams"), "Команды");
    assert_eq!(translate(Language::Russian, "Calendar"), "Календарь");
    assert_eq!(translate(Language::Russian, "Settings"), "Параметры");
    assert_eq!(translate(Language::Russian, "Avery Example"), "Avery Example");
}

#[test]
fn every_table_entry_is_whole_and_keeps_its_placeholders() {
    let mut seen: HashMap<&str, &str> = HashMap::new();
    for (english, russian) in ru::TABLES.iter().flat_map(|words| words.iter()) {
        assert!(!english.is_empty() && !russian.trim().is_empty(), "{english:?}");
        assert_eq!(
            edges(english),
            edges(russian),
            "{english:?}: other spaces around {russian:?}"
        );
        assert_eq!(
            placeholders(english),
            placeholders(russian),
            "{english:?} → {russian:?}"
        );
        if let Some(earlier) = seen.insert(english, russian) {
            assert_eq!(earlier, *russian, "{english:?} translated twice, differently");
        }
    }
    let mut counted: HashMap<&str, [&str; 3]> = HashMap::new();
    for (other, forms) in ru::PLURALS.iter().flat_map(|counts| counts.iter()) {
        if let Some(earlier) = counted.insert(other, *forms) {
            assert_eq!(earlier, *forms, "{other:?} counted twice, differently");
        }
        assert!(other.contains("{0}"), "{other:?}");
        for form in forms {
            assert!(form.contains("{0}"), "{other:?} → {form:?}");
        }
    }
}

#[test]
fn a_word_in_a_context_takes_that_context_s_russian_else_its_own() {
    assert_eq!(translate_in_context(Language::Russian, "call", "Speaker"), "Докладчик");
    assert_eq!(translate_in_context(Language::Russian, "nowhere", "Chat"), "Чат");
    assert_eq!(translate_in_context(Language::English, "call", "Speaker"), "Speaker");
    for (context, english, russian) in ru::IN_CONTEXT {
        assert!(!context.is_empty() && !english.is_empty() && !russian.is_empty());
        assert_eq!(
            placeholders(english),
            placeholders(russian),
            "{english:?} in {context:?}"
        );
    }
}

#[test]
fn russian_counts_take_one_few_or_many() {
    for (count, form) in [
        (0, Form::Many),
        (1, Form::One),
        (2, Form::Few),
        (4, Form::Few),
        (5, Form::Many),
        (11, Form::Many),
        (12, Form::Many),
        (14, Form::Many),
        (21, Form::One),
        (22, Form::Few),
        (25, Form::Many),
        (101, Form::One),
        (111, Form::Many),
        (1004, Form::Few),
    ] {
        assert_eq!(russian_form(count), form, "{count}");
    }
    let messages = |language, count| plural_in(language, count, "{0} message", "{0} messages");
    assert_eq!(messages(Language::English, 1), "1 message");
    assert_eq!(messages(Language::English, 3), "3 messages");
    assert_eq!(messages(Language::Russian, 1), "1 сообщение");
    assert_eq!(messages(Language::Russian, 3), "3 сообщения");
    assert_eq!(messages(Language::Russian, 11), "11 сообщений");
    assert_eq!(messages(Language::Russian, 21), "21 сообщение");
    assert_eq!(
        plural_in(Language::Russian, 2, "{0} widget", "{0} widgets"),
        "2 widgets",
        "a count the table lacks stays English"
    );
}

#[test]
fn templates_are_filled_by_position_and_odd_braces_are_kept() {
    assert_eq!(fill("{0} of {1}", &[&3, &"ten"]), "3 of ten");
    assert_eq!(fill("{1}, {0}", &[&"a", &"b"]), "b, a");
    assert_eq!(fill("{2} {x} {", &[&1]), "{2} {x} {");
    assert_eq!(fill("no values", &[]), "no values");
}

#[test]
fn locale_tags_name_a_language() {
    for (tag, language) in [
        ("ru", Some(Language::Russian)),
        ("ru-RU", Some(Language::Russian)),
        ("ru_RU.UTF-8", Some(Language::Russian)),
        ("RU", Some(Language::Russian)),
        ("en-US", Some(Language::English)),
        ("en_GB@euro", Some(Language::English)),
        ("de-DE", None),
        ("", None),
    ] {
        assert_eq!(Language::from_tag(tag), language, "{tag:?}");
    }
    let tags = |tags: &[&str]| tags.iter().map(|tag| (*tag).to_owned()).collect::<Vec<_>>();
    assert_eq!(preferred_language(tags(&["ru-RU", "en-US"])), Language::Russian);
    assert_eq!(preferred_language(tags(&["en-US", "ru-RU"])), Language::English);
    assert_eq!(preferred_language(tags(&["de-DE", "ru-RU"])), Language::English);
    assert_eq!(preferred_language(tags(&[])), Language::English);
    assert!(Language::ALL.contains(&system_language()));
}

#[test]
fn a_choice_goes_by_its_key_and_names_languages_in_their_own_words() {
    for choice in Choice::ALL {
        assert_eq!(Choice::from_key(choice.key()), Some(choice));
    }
    assert_eq!(Choice::from_key("de"), None);
    assert_eq!(Choice::default(), Choice::System);
    assert_eq!(Choice::Fixed(Language::Russian).label(), "Русский");
    assert_eq!(Choice::Fixed(Language::English).label(), "English");
    assert_eq!(Choice::Fixed(Language::Russian).resolve(), Language::Russian);
    assert_eq!(Choice::System.resolve(), system_language());
}

/// The one test that changes the process's language, so the others never see it changed.
#[test]
fn the_language_shown_is_the_last_set() {
    assert_eq!(current(), Language::English);
    assert_eq!(Choice::System.label(), "Follow the system");
    set(Language::Russian);
    assert_eq!(current(), Language::Russian);
    assert_eq!(tr("Chat"), "Чат");
    assert_eq!(trf("{0} of {1}", &[&1, &2]), "1 из 2");
    assert_eq!(plural(5, "{0} minute", "{0} minutes"), "5 минут");
    assert_eq!(Choice::System.label(), "Как в системе");
    let day = NaiveDate::from_ymd_opt(2026, 12, 7).expect("date");
    assert_eq!(dates::localize("%-d %B", &day), "%-d декабря");
    set(Language::English);
    assert_eq!(tr("Chat"), "Chat");
    assert_eq!(dates::localize("%-d %B", &day), "%-d %B");
}

#[test]
fn russian_dates_name_months_and_weekdays_as_russian_writes_them() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 7).expect("a Monday");
    let ru = |format| dates::localize_in(Language::Russian, format, &day).into_owned();
    let shown = |format| day.format(&ru(format)).to_string();
    assert_eq!(shown("%-d %B %Y"), "7 декабря 2026");
    assert_eq!(shown("%B %Y"), "Декабрь 2026");
    assert_eq!(shown("%A, %-d %B"), "Понедельник, 7 декабря");
    assert_eq!(shown("%a %-d"), "Пн 7");
    assert_eq!(shown("%-d %b"), "7 дек.");
    assert_eq!(shown("%b"), "Дек.");
    assert_eq!(shown("за %B"), "за декабрь");
}

#[test]
fn russian_dates_leave_other_directives_and_english_alone() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 7).expect("a Monday");
    let ru = |format| dates::localize_in(Language::Russian, format, &day).into_owned();
    assert_eq!(ru("%H:%M %%B"), "%H:%M %%B");
    assert_eq!(ru("%"), "%");
    assert_eq!(ru("plain"), "plain");
    let may = NaiveDate::from_ymd_opt(2026, 5, 3).expect("a Sunday");
    assert_eq!(
        may.format(&dates::localize_in(Language::Russian, "%e %h, %A", &may))
            .to_string(),
        " 3 мая, воскресенье"
    );
    assert_eq!(dates::localize_in(Language::English, "%-d %B", &day), "%-d %B");
    assert_eq!(dates::short_weekday(Language::Russian, 6), "вс");
    assert_eq!(dates::short_weekday(Language::English, 0), "Mon");
}

#[test]
fn russian_dates_find_the_day_in_every_spelling() {
    let day = NaiveDate::from_ymd_opt(2026, 12, 7).expect("a Monday");
    let ru = |format| dates::localize_in(Language::Russian, format, &day).into_owned();
    for format in ["%d %B", "%_d %B", "%0e %B", "%-e %B", "%_e %B"] {
        assert!(ru(format).ends_with(" декабря"), "{format}");
    }
    assert_eq!(ru("%%d %B"), "%%d декабрь");
}
