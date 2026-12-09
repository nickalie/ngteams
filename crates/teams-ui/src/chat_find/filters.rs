//! Find in chat's filters, as Teams' row has them: the kind (Messages, or Files in a chat), the date (a day, a week, a
//! month or a range of days), the sender (one of the conversation's people), attachments and mentions of the account.
//! A date is a range of local days, as the web client asks it: from the first day's midnight up to the midnight after
//! the last (a week starts on Sunday).

use chrono::{DateTime, Datelike as _, Days, Local, Months, NaiveDate, TimeZone};
use gpui::{AppContext as _, Context, Entity, SharedString, Window};
use gpui_component::date_picker::{DatePickerEvent, DatePickerState};
use gpui_component::input::InputState;

use super::{ChatFind, Found};
use crate::l10n::{tr, trf};
use crate::people::Picture;

/// What the pane finds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Messages,
    Files,
}

impl Kind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Messages => "Messages",
            Self::Files => "Files",
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Messages => "messages",
            Self::Files => "files",
        }
    }
}

/// The date filter: Teams' four ranges, or the days picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateFilter {
    Today,
    Yesterday,
    ThisWeek,
    ThisMonth,
    /// From the first day to the last, both kept.
    Days(NaiveDate, NaiveDate),
}

impl DateFilter {
    /// The four ranges the menu offers.
    pub const PRESETS: [Self; 4] = [Self::Today, Self::Yesterday, Self::ThisWeek, Self::ThisMonth];

    /// Its chip's words: the range's name, or the days (`12/01/2026 - 12/05/2026`).
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Today => tr("Today").to_owned(),
            Self::Yesterday => tr("Yesterday").to_owned(),
            Self::ThisWeek => tr("This week").to_owned(),
            Self::ThisMonth => tr("This month").to_owned(),
            Self::Days(from, to) => format!("{} - {}", from.format(tr("%m/%d/%Y")), to.format(tr("%m/%d/%Y"))),
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Yesterday => "yesterday",
            Self::ThisWeek => "week",
            Self::ThisMonth => "month",
            Self::Days(..) => "days",
        }
    }

    /// Its days: the first and the one after the last.
    #[must_use]
    pub fn days(self, today: NaiveDate) -> (NaiveDate, NaiveDate) {
        let next = |day: NaiveDate| day.checked_add_days(Days::new(1)).unwrap_or(day);
        match self {
            Self::Today => (today, next(today)),
            Self::Yesterday => (today.checked_sub_days(Days::new(1)).unwrap_or(today), today),
            Self::ThisWeek => {
                let back = u64::from(today.weekday().num_days_from_sunday());
                let start = today.checked_sub_days(Days::new(back)).unwrap_or(today);
                (start, start.checked_add_days(Days::new(7)).unwrap_or(start))
            }
            Self::ThisMonth => {
                let start = today.with_day(1).unwrap_or(today);
                (start, start.checked_add_months(Months::new(1)).unwrap_or(start))
            }
            Self::Days(from, to) => (from.min(to), next(from.max(to))),
        }
    }

    /// Its range in ms since the epoch, from midnight to midnight in `now`'s time zone, on the day `now` is. A day
    /// whose midnight a clock change skips starts at its first hour that exists.
    #[must_use]
    pub fn range<Tz: TimeZone>(self, now: &DateTime<Tz>) -> (i64, i64) {
        let zone = now.timezone();
        let (from, to) = self.days(now.date_naive());
        let midnight = |day: NaiveDate| {
            (0..24)
                .find_map(|hour| {
                    day.and_hms_opt(hour, 0, 0)
                        .and_then(|time| zone.from_local_datetime(&time).earliest())
                })
                .map_or(0, |time| time.timestamp_millis())
        };
        (midnight(from), midnight(to))
    }
}

/// One of the conversation's people, as the From filter offers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub mri: String,
    pub name: SharedString,
    /// The account itself: "(You)" after its name.
    pub me: bool,
    pub picture: Option<Picture>,
}

impl Person {
    /// The name the menu shows: "(You)" after the account's.
    #[must_use]
    pub fn listed(&self) -> SharedString {
        if self.me {
            trf("{0} (You)", &[&self.name]).into()
        } else {
            self.name.clone()
        }
    }
}

/// The filters on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub kind: Kind,
    pub date: Option<DateFilter>,
    pub from: Option<Person>,
    pub attachment: bool,
    pub mentions: bool,
}

impl Filters {
    /// Whether the store can answer too: it knows no attachment or mention, nor files.
    #[must_use]
    pub fn store_answers(&self) -> bool {
        self.kind == Kind::Messages && !self.attachment && !self.mentions
    }

    /// The date filter's range now, in ms.
    #[must_use]
    pub fn sent(&self) -> Option<(i64, i64)> {
        self.date.map(|date| date.range(&Local::now()))
    }

    /// Whether a message of `sender` that arrived at `at` (ms) passes the sender's and the date's filters.
    #[must_use]
    pub fn passes(&self, sender: Option<&str>, at: i64) -> bool {
        let from = self
            .from
            .as_ref()
            .is_none_or(|person| sender == Some(person.mri.as_str()));
        let sent = self.sent().is_none_or(|(start, end)| (start..end).contains(&at));
        from && sent
    }
}

/// The popup open over the filters.
pub(crate) enum Popup {
    /// The kind's menu.
    Kind,
    /// The date's menu, with its two day fields.
    Date {
        from: Entity<DatePickerState>,
        to: Entity<DatePickerState>,
        _picked: [gpui::Subscription; 2],
    },
    /// The people of the conversation, a box filtering them.
    From { filter: Entity<InputState> },
}

impl Popup {
    #[must_use]
    pub(crate) fn key(&self) -> &'static str {
        match self {
            Self::Kind => "kind",
            Self::Date { .. } => "date",
            Self::From { .. } => "from",
        }
    }
}

impl ChatFind {
    /// Opens the popup of `key` (`kind`, `date`, `from`), or closes it when it is open.
    pub fn toggle_popup(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.as_ref().is_some_and(|open| open.key() == key) {
            self.popup = None;
            cx.notify();
            return;
        }
        self.popup = match key {
            "kind" => Some(Popup::Kind),
            "date" => Some(self.date_popup(window, cx)),
            "from" => {
                let filter = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Filter by person")));
                filter.update(cx, |filter, cx| filter.focus(window, cx));
                Some(Popup::From { filter })
            }
            _ => None,
        };
        cx.notify();
    }

    fn date_popup(&self, window: &mut Window, cx: &mut Context<Self>) -> Popup {
        let picker = |window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| DatePickerState::new(window, cx).date_format(crate::l10n::trc("date picker", "%A, %B %-d, %Y")))
        };
        let (from, to) = (picker(window, cx), picker(window, cx));
        let (start, end) = match self.filters.date {
            Some(DateFilter::Days(start, end)) => (Some(start), end),
            _ => (None, Local::now().date_naive()),
        };
        if let Some(start) = start.and_then(crate::kit_date::to_kit) {
            from.update(cx, |picker, cx| picker.set_date(start, window, cx));
        }
        if let Some(end) = crate::kit_date::to_kit(end) {
            to.update(cx, |picker, cx| picker.set_date(end, window, cx));
        }
        let notify =
            |_: &mut Self, _: Entity<DatePickerState>, _: &DatePickerEvent, cx: &mut Context<Self>| cx.notify();
        Popup::Date {
            _picked: [cx.subscribe(&from, notify), cx.subscribe(&to, notify)],
            from,
            to,
        }
    }

    /// Closes the popup open, if one is.
    pub fn close_popup(&mut self, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            cx.notify();
        }
    }

    /// Which popup is open (`kind`, `date`, `from`).
    #[must_use]
    pub fn popup(&self) -> Option<&'static str> {
        self.popup.as_ref().map(Popup::key)
    }

    /// The kind's menu: what the pane finds. A channel finds messages only.
    pub fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let kind = if self.searched.is_channel() {
            Kind::Messages
        } else {
            kind
        };
        let changed = self.filters.kind != kind;
        self.filters.kind = kind;
        if kind == Kind::Files {
            self.filters.from = None;
            self.filters.attachment = false;
            self.filters.mentions = false;
        }
        self.highlighted = None;
        if changed {
            self.found = Found::Nothing;
        }
        self.refilter(cx);
    }

    pub fn set_date(&mut self, date: Option<DateFilter>, cx: &mut Context<Self>) {
        self.filters.date = date;
        self.refilter(cx);
    }

    /// The date menu's Apply: the days its two fields hold (the last alone when the first is empty).
    pub fn apply_days(&mut self, cx: &mut Context<Self>) {
        let Some(Popup::Date { from, to, .. }) = &self.popup else {
            return;
        };
        let day = |picker: &Entity<DatePickerState>| crate::kit_date::picked_day(&picker.read(cx).date_time());
        let (start, end) = (day(from), day(to));
        let days = match (start, end) {
            (Some(start), Some(end)) => Some(DateFilter::Days(start, end)),
            (None, Some(end)) => Some(DateFilter::Days(end, end)),
            (Some(start), None) => Some(DateFilter::Days(start, Local::now().date_naive())),
            (None, None) => None,
        };
        self.set_date(days, cx);
    }

    /// Whether the date menu's Apply has days to apply.
    #[must_use]
    pub fn days_picked(&self, cx: &gpui::App) -> bool {
        match &self.popup {
            Some(Popup::Date { from, .. }) => crate::kit_date::picked_day(&from.read(cx).date_time()).is_some(),
            _ => false,
        }
    }

    pub fn set_from(&mut self, person: Option<Person>, cx: &mut Context<Self>) {
        self.filters.from = person;
        self.refilter(cx);
    }

    /// Picks the person of `mri` the From menu lists.
    pub fn pick_sender(&mut self, mri: &str, cx: &mut Context<Self>) {
        let person = self.people.iter().find(|person| person.mri == mri).cloned();
        self.set_from(person, cx);
    }

    pub fn toggle_attachment(&mut self, cx: &mut Context<Self>) {
        self.filters.attachment = !self.filters.attachment;
        self.refilter(cx);
    }

    pub fn toggle_mentions(&mut self, cx: &mut Context<Self>) {
        self.filters.mentions = !self.filters.mentions;
        self.refilter(cx);
    }

    /// The people the From menu lists: those whose names hold what its box holds.
    #[must_use]
    pub fn people_listed(&self, cx: &gpui::App) -> Vec<Person> {
        let typed = match &self.popup {
            Some(Popup::From { filter }) => filter.read(cx).value().trim().to_lowercase(),
            _ => String::new(),
        };
        self.people
            .iter()
            .filter(|person| typed.is_empty() || person.name.to_lowercase().contains(&typed))
            .cloned()
            .collect()
    }
}
