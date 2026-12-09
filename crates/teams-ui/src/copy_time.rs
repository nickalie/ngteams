//! A message's time in a copy over several messages (`crate::message_copy`), as Teams' copy words it: its date part,
//! a space and its time of day, each in the locale's own format (the web client's `Intl.DateTimeFormat`).
//!
//! - **The date part**: none today; "Yesterday"; the weekday ("Monday") when fewer than seven whole days are between;
//!   the day and month as numbers ("12/1", "1/12") within the year; else with the year in two digits ("12/1/25").
//! - **The time of day**: hours and minutes, on the clock the settings give ([`HourCycle`]), not the locale's.
//! - **The locale**: the one the environment names for times ([`crate::clock::time_locale`]), as CLDR formats it
//!   (`icu_datetime`); without one, American English, the web client's default. A locale that CLDR does not know
//!   gets CLDR's root formats.

use chrono::{DateTime, Datelike as _, TimeZone, Timelike as _};
use icu_datetime::fieldsets::{self, enums::DateFieldSet};
use icu_datetime::input::{Date, Time};
use icu_datetime::options::YearStyle;
use icu_datetime::{DateTimeFormatter, NoCalendarFormatter};
use icu_locale_core::Locale;

use crate::clock::HourCycle;

/// The locale a copy's times are formatted in when the environment names none, or one that is not a valid locale tag.
const FALLBACK: &str = "en-US";

/// Teams' word for the day before today.
const YESTERDAY: &str = "Yesterday";

/// The locale a copy's times are formatted in, from the environment's time locale (`language[_TERRITORY][.codeset]
/// [@modifier]`), on `cycle`'s clock.
#[must_use]
pub fn locale(name: Option<&str>, cycle: HourCycle) -> Locale {
    let tag = name
        .map(|name| name.split(['.', '@']).next().unwrap_or_default().replace('_', "-"))
        .filter(|tag| !tag.is_empty() && tag != "C" && tag != "POSIX")
        .unwrap_or_else(|| FALLBACK.to_owned());
    let hours = match cycle {
        HourCycle::Twelve => "h12",
        HourCycle::TwentyFour => "h23",
    };
    format!("{tag}-u-hc-{hours}")
        .parse()
        .or_else(|_| format!("{FALLBACK}-u-hc-{hours}").parse())
        .unwrap_or(icu_locale_core::locale!("en-US"))
}

/// The locale a copy's times are formatted in now: the process environment's, on `cycle`'s clock.
#[must_use]
pub fn system_locale(cycle: HourCycle) -> Locale {
    locale(
        crate::clock::time_locale(|name| std::env::var(name).ok()).as_deref(),
        cycle,
    )
}

/// The time of `ms` in a copy's header, seen at `now` in `locale` ([`locale`]): see the module docs. Empty for a time
/// out of range.
#[must_use]
pub fn copy_time<Tz: TimeZone>(ms: i64, now: &DateTime<Tz>, locale: &Locale) -> String {
    let Some(at) = DateTime::from_timestamp_millis(ms) else {
        return String::new();
    };
    let at = at.with_timezone(&now.timezone());
    let Some(time) = time_of_day(&at, locale) else {
        return String::new();
    };
    match date_part(&at, now, locale) {
        Some(day) if !day.is_empty() => format!("{day} {time}"),
        _ => time,
    }
}

/// `at`'s hours and minutes in `locale`.
fn time_of_day<Tz: TimeZone>(at: &DateTime<Tz>, locale: &Locale) -> Option<String> {
    let time = Time::try_new(u8::try_from(at.hour()).ok()?, u8::try_from(at.minute()).ok()?, 0, 0).ok()?;
    let formatter = NoCalendarFormatter::try_new(locale.clone().into(), fieldsets::T::hm()).ok()?;
    Some(formatter.format(&time).to_string())
}

/// `at`'s date part seen at `now`: empty today.
fn date_part<Tz: TimeZone>(at: &DateTime<Tz>, now: &DateTime<Tz>, locale: &Locale) -> Option<String> {
    let (day, today) = (at.date_naive(), now.date_naive());
    if day == today {
        return Some(String::new());
    }
    if today.pred_opt() == Some(day) {
        return Some(YESTERDAY.to_owned());
    }
    // whole days between them, as the web client's `differenceInDays` counts them
    let whole_days = now.clone().signed_duration_since(at.clone()).num_days();
    let fields = if (0..7).contains(&whole_days) {
        DateFieldSet::E(fieldsets::E::long())
    } else if day.year() == today.year() {
        DateFieldSet::MD(fieldsets::MD::short())
    } else {
        DateFieldSet::YMD(fieldsets::YMD::short().with_year_style(YearStyle::Full))
    };
    let date = Date::try_new_iso(
        day.year(),
        u8::try_from(day.month()).ok()?,
        u8::try_from(day.day()).ok()?,
    )
    .ok()?;
    let formatter = DateTimeFormatter::try_new(locale.clone().into(), fields).ok()?;
    let text = formatter.format(&date).to_string();
    // Teams asks for the year in two digits, which CLDR's own year style gives only in some locales
    let year = day.year().to_string();
    Some(match year.get(year.len().saturating_sub(2)..) {
        Some(short) if year.len() == 4 => text.replacen(&year, short, 1),
        _ => text,
    })
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;

    fn ms(zone: FixedOffset, y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        zone.with_ymd_and_hms(y, mo, d, h, mi, 0)
            .single()
            .map_or(0, |at| at.timestamp_millis())
    }

    #[test]
    fn a_time_is_worded_by_its_day_in_the_locale_s_formats() {
        let zone = FixedOffset::east_opt(0).unwrap_or_else(|| unreachable!());
        let now = zone
            .with_ymd_and_hms(2026, 12, 5, 10, 0, 0)
            .single()
            .unwrap_or_else(|| unreachable!());
        let us = locale(Some("en_US.UTF-8"), HourCycle::Twelve);
        let gb = locale(Some("en_GB.UTF-8"), HourCycle::TwentyFour);
        let de = locale(Some("de_DE.UTF-8@euro"), HourCycle::TwentyFour);
        let cases = [
            (ms(zone, 2026, 12, 5, 9, 5), &us, "9:05\u{202f}AM"),
            (ms(zone, 2026, 12, 4, 15, 30), &us, "Yesterday 3:30\u{202f}PM"),
            (ms(zone, 2026, 12, 1, 15, 30), &us, "Tuesday 3:30\u{202f}PM"),
            // six whole days back is still a weekday; seven are a date
            (ms(zone, 2026, 11, 28, 15, 30), &us, "Saturday 3:30\u{202f}PM"),
            (ms(zone, 2026, 11, 28, 9, 30), &us, "11/28 9:30\u{202f}AM"),
            (ms(zone, 2025, 11, 28, 15, 30), &us, "11/28/25 3:30\u{202f}PM"),
            (ms(zone, 2026, 11, 20, 15, 30), &gb, "20/11 15:30"),
            (ms(zone, 2025, 11, 28, 15, 30), &gb, "28/11/25 15:30"),
            (ms(zone, 2026, 12, 1, 15, 30), &de, "Dienstag 15:30"),
            (ms(zone, 2026, 11, 20, 15, 30), &de, "20.11. 15:30"),
            (ms(zone, 2025, 11, 28, 15, 30), &de, "28.11.25 15:30"),
        ];
        let got: Vec<String> = cases
            .iter()
            .map(|(at, locale, _)| copy_time(*at, &now, locale))
            .collect();
        let wanted: Vec<&str> = cases.iter().map(|(_, _, text)| *text).collect();
        assert_eq!(got, wanted);
    }
}
