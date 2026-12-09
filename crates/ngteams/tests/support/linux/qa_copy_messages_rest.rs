//! The QA flows of task 1204 ("copy of several messages: the rest of Teams") in the walk of
//! [`super`]: each runs in the app's window in the UI sandbox, with the sandbox's pointer and keyboard.
//!
//! - **The kinds of a message**: a text, a bot card, a call that ended, a member added, an app added with its
//!   button, a deleted message, a recording and an own message, copied in one drag, light and dark.
//! - **The header times**: today, yesterday, a weekday, a date this year and an older date, on both clocks, with
//!   `LANG` set to en-US, en-GB and de-DE (a new app for each).
//! - **Lists**: a message with a bulleted and a numbered list copies as lists in the HTML and as lines in the text.
//! - **More than 30 messages**: a drag down and a drag up keep the 30 nearest to the press.
//! - **One selection**: a drag in the posts, then in the thread, leaves only the second.
//!
//! Every name, id, link and text is made up.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Datelike as _, Local, TimeZone as _, Timelike as _};
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};
use teams_mock::{AppPlace, ChatServiceMock, LAB_A, LAB_B, LAB_C};
use teams_ui::clock::HourCycle;
use teams_ui::settings::TimeFormat;
use ui_sandbox::SandboxResult;

use super::{AppRun, B_NAME, C_NAME, Copy, OWN_NAME, Placed, Seeded, Walk, check, iso, save, say, step};

/// The file in the app's directory that the child reads the theme from (`light` or `dark`).
pub(super) const THEME_FILE: &str = "theme";
/// The locales that the times flow runs in, the first for the whole walk.
pub(super) const LOCALES: [&str; 3] = ["en_US.UTF-8", "en_GB.UTF-8", "de_DE.UTF-8"];
/// The made-up Finder app of the fixtures, and its one search command's title.
const FINDER_APP: &str = "00000000-0000-4000-8000-00000000e001";
const FINDER_COMMAND: &str = "Find records";
const WORKFLOWS_BOT: &str = "28:00000000-0000-0000-0000-00000000c0de";
const CARD_WORDS: &str = "Card - access it on https://go.skype.com/cards.unsupported.";
const RECORDING_LINK: &str = "https://contoso-my.sharepoint.com/personal/made_up_user_contoso_test/Recording1204.mp4";
const KINDS_FIRST: &str = "Start of the made-up kinds";
const KINDS_LAST: &str = "End of the made-up kinds";
/// The lists message as the service sends it, and the lists that its HTML copy must keep.
const LISTS_HTML: &str = "<p>Made-up steps:</p><ul><li>Bring the made-up plan</li><li><b>Check</b> the made-up \
                          notes</li></ul><ol><li>First made-up step</li><li>Second made-up step</li></ol>";
const LISTS_KEPT: &str = "<ul><li>Bring the made-up plan</li><li><b>Check</b> the made-up notes</li></ul><ol><li>First \
                          made-up step</li><li>Second made-up step</li></ol>";
/// The lines of the lists message in a plain copy: one line for each item, with no bullet or number.
const LISTS_LINES: &str =
    "Made-up steps:\nBring the made-up plan\nCheck the made-up notes\nFirst made-up step\nSecond made-up step";
/// The count of messages of the long chat.
const MANY: usize = 35;
/// The most messages that a drag takes whole (Teams' limit).
const MOST: usize = 30;

/// The locale that the running app has, from [`LOCALES`].
static LOCALE: Mutex<&str> = Mutex::new(LOCALES[0]);

/// The locale that the running app has.
pub(super) fn locale() -> &'static str {
    *LOCALE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn set_locale(name: &'static str) {
    *LOCALE.lock().unwrap_or_else(PoisonError::into_inner) = name;
}

// --- Teams' words for a time ---

/// The time of `ms` as Teams' copy words it in `locale` on clock `cycle`: its date part (none today, "Yesterday", the
/// weekday within six whole days, a numeric day and month this year, else with a 2-digit year), then its time of day.
/// Written from the rule and the locales' formats, not from the app's code.
pub(super) fn teams_time(ms: i64, locale: &str, cycle: HourCycle) -> String {
    let Some(at) = DateTime::from_timestamp_millis(ms).map(|at| at.with_timezone(&Local)) else {
        return String::new();
    };
    let now = Local::now();
    let german = locale.starts_with("de");
    let british = locale.starts_with("en_GB");
    let (hour, minute) = (at.hour(), at.minute());
    let time = if matches!(cycle, HourCycle::TwentyFour) {
        format!("{hour}:{minute:02}")
    } else {
        let half = if hour < 12 { "AM" } else { "PM" };
        let half = if british { half.to_lowercase() } else { half.to_owned() };
        format!("{}:{minute:02}\u{202f}{half}", (hour + 11) % 12 + 1)
    };
    let (day, today) = (at.date_naive(), now.date_naive());
    let (d, m, y) = (day.day(), day.month(), day.year() % 100);
    let date = if day == today {
        String::new()
    } else if today.pred_opt() == Some(day) {
        "Yesterday".to_owned()
    } else if (0..7).contains(&now.signed_duration_since(at).num_days()) {
        weekday(day.weekday().num_days_from_monday(), german).to_owned()
    } else if day.year() == today.year() {
        match (german, british) {
            (true, _) => format!("{d}.{m}."),
            (_, true) => format!("{d}/{m}"),
            _ => format!("{m}/{d}"),
        }
    } else {
        match (german, british) {
            (true, _) => format!("{d}.{m}.{y:02}"),
            (_, true) => format!("{d}/{m}/{y:02}"),
            _ => format!("{m}/{d}/{y:02}"),
        }
    };
    if date.is_empty() {
        time
    } else {
        format!("{date} {time}")
    }
}

fn weekday(from_monday: u32, german: bool) -> &'static str {
    const EN: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    const DE: [&str; 7] = [
        "Montag",
        "Dienstag",
        "Mittwoch",
        "Donnerstag",
        "Freitag",
        "Samstag",
        "Sonntag",
    ];
    let names = if german { DE } else { EN };
    names.get(from_monday as usize).copied().unwrap_or_default()
}

/// `text` with each kind of space as a plain space and no leading zero on a number: CLDR versions differ in these,
/// and the check is on the words, the order of the fields, their separators and the year's digits.
pub(super) fn loose(text: &str) -> String {
    let text = text.replace(['\u{202f}', '\u{a0}'], " ");
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter(|(index, c)| {
            let before = index.checked_sub(1).and_then(|at| chars.get(at));
            let after = chars.get(index + 1);
            !(**c == '0' && !before.is_some_and(char::is_ascii_digit) && after.is_some_and(char::is_ascii_digit))
        })
        .map(|(_, c)| *c)
        .collect()
}

// --- what is put on the mock ---

/// A message put on the mock at `arrival`.
fn put_at(
    mock: &ChatServiceMock,
    conversation: &str,
    (from, name): (&str, &str),
    (message_type, content): (&str, &str),
    (arrival, properties): (i64, Value),
) -> SandboxResult<Placed> {
    let id = mock
        .add_message_with(conversation, (from, name), message_type, content, |message| {
            message["originalarrivaltime"] = iso(arrival);
            message["composetime"] = iso(arrival);
            message["properties"] = properties;
        })
        .ok_or_else(|| format!("no conversation {conversation} on the mock"))?;
    Ok(Placed { id, arrival })
}

/// One row of the kinds chat and the lines that its copy must give, after its header.
pub(super) struct Kind {
    pub(super) id: String,
    pub(super) time: i64,
    /// The name that its header shows.
    pub(super) name: &'static str,
    /// What it is, for the results.
    pub(super) what: &'static str,
    /// Its lines; `None` where only a loose check applies (the recording).
    pub(super) lines: Option<Vec<String>>,
    /// A call's time of day goes before the row's words.
    pub(super) timed: bool,
}

/// What the walk of task 1204 seeds.
pub(super) struct Seeds {
    pub(super) kinds: (String, Vec<Kind>),
    pub(super) times: (String, Vec<Seeded>),
    pub(super) lists: (String, Vec<Seeded>),
    pub(super) many: (String, Vec<Seeded>),
}

fn card_html() -> String {
    let activity = json!({"type": "message/card", "attachments": [{
        "contentType": "application/vnd.microsoft.card.adaptive",
        "content": {"type": "AdaptiveCard", "version": "1.5", "body": [
            {"type": "TextBlock", "text": "Made-up build finished", "wrap": true}
        ]}
    }]});
    let b64 = STANDARD.encode(activity.to_string());
    format!(
        "<URIObject type=\"SWIFT.1\">Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
         https://go.skype.com/cards.unsupported</a>. <Title>Card</Title><Swift b64=\"{b64}\"></Swift></URIObject>"
    )
}

fn call_ended_html() -> String {
    let part = |mri: &str| {
        format!("<part identity=\"{mri}\"><name>{mri}</name><displayName>x</displayName><duration>63</duration></part>")
    };
    format!(
        "<ended/><partlist alt=\"\" count=\"2\">{}{}</partlist><callEventType>callEnded</callEventType>",
        part(LAB_B),
        part(LAB_A)
    )
}

fn recording_html() -> String {
    format!(
        "<URIObject type=\"Video.2/CallRecording.1\"><RecordingStatus status=\"Success\" code=\"200\" />\
         <Title>Made-up kinds call</Title><a href=\"{RECORDING_LINK}\">Play</a>\
         <OriginalName v=\"Made-up kinds call-20260101_120100-Meeting Recording.mp4\" />\
         <MeetingOrganizerId value=\"\" /><RecordingInitiatorId value=\"{LAB_C}\" isAutoRecording=\"False\" />\
         <Identifiers><Id type=\"callId\" value=\"made-up-call-1204\" /></Identifiers>\
         <RecordingContent contentTypes=\"Recording\" timestamp=\"2026-01-01T12:01:00.0000000Z\" duration=\"0:00:03.0\">\
         <item type=\"onedriveForBusinessVideo\" uri=\"{RECORDING_LINK}\" />\
         </RecordingContent></URIObject>"
    )
}

pub(super) fn seed(mock: &ChatServiceMock) -> SandboxResult<Seeds> {
    for (definition, _) in teams_mock::extension_apps() {
        mock.add_app(definition);
    }
    Ok(Seeds {
        kinds: kinds(mock)?,
        times: times(mock)?,
        lists: lists(mock)?,
        many: many(mock)?,
    })
}

/// One row that the kinds chat gets: who posts it, its type and content, what it is, and its lines in a copy.
struct Row {
    from: &'static str,
    name: &'static str,
    message_type: &'static str,
    content: String,
    what: &'static str,
    lines: Option<Vec<String>>,
}

impl Row {
    fn new(
        (from, name): (&'static str, &'static str),
        (message_type, content): (&'static str, String),
        what: &'static str,
        lines: Option<Vec<String>>,
    ) -> Self {
        Self {
            from,
            name,
            message_type,
            content,
            what,
            lines,
        }
    }
}

/// Each kind of row, in the order of the chat.
fn kind_rows() -> Vec<Row> {
    let added_app = format!(
        "<AddCustomApp><eventtime>1</eventtime><initiator>{LAB_B}</initiator><target>{FINDER_APP}</target>\
         <targetName>Made-up Finder</targetName><initiatorType>User</initiatorType></AddCustomApp>"
    );
    let added_member = format!(
        "<addmember><eventtime>1</eventtime><initiator>{LAB_A}</initiator><target>{LAB_C}</target></addmember>"
    );
    let html = |text: &str| ("RichText/Html", format!("<p>{text}</p>"));
    let app_line =
        format!("{B_NAME} added Made-up Finder here. Try an action below to see how it works.{FINDER_COMMAND}\r\n");
    vec![
        Row::new(
            (LAB_B, B_NAME),
            html(KINDS_FIRST),
            "text",
            Some(vec![KINDS_FIRST.to_owned()]),
        ),
        Row::new(
            (WORKFLOWS_BOT, "Workflows"),
            ("RichText/Media_Card", card_html()),
            "bot card",
            Some(vec![CARD_WORDS.to_owned()]),
        ),
        Row::new(
            (LAB_B, B_NAME),
            ("Event/Call", call_ended_html()),
            "call ended",
            Some(vec!["Call ended 1m 3s\r\n".to_owned()]),
        ),
        Row::new(
            (LAB_A, ""),
            ("ThreadActivity/AddMember", added_member),
            "member added",
            Some(vec![format!("You added {C_NAME} to the chat.\r\n")]),
        ),
        Row::new(
            (LAB_B, ""),
            ("ThreadActivity/AddCustomApp", added_app),
            "app added",
            Some(vec![app_line]),
        ),
        Row::new(
            (LAB_B, B_NAME),
            ("RichText/Html", String::new()),
            "deleted",
            Some(Vec::new()),
        ),
        Row::new(
            (LAB_C, C_NAME),
            ("RichText/Media_CallRecording", recording_html()),
            "recording",
            None,
        ),
        Row::new(
            (LAB_A, OWN_NAME),
            html(KINDS_LAST),
            "own text",
            Some(vec![KINDS_LAST.to_owned()]),
        ),
    ]
}

/// Each kind of row, a minute apart, two days ago.
fn kinds(mock: &ChatServiceMock) -> SandboxResult<(String, Vec<Kind>)> {
    let id = mock
        .add_group("Made-up kinds group", &[LAB_A, LAB_B, LAB_C])
        .ok_or("no kinds group made")?;
    mock.install_app(AppPlace::Chat(id.clone()), FINDER_APP);
    let base = (Local::now() - chrono::Duration::days(2)).timestamp_millis() / 60_000 * 60_000;
    let mut kinds = Vec::new();
    for (n, row) in kind_rows().into_iter().enumerate() {
        let arrival = base + i64::try_from(n)? * 60_000;
        let properties = if row.what == "deleted" {
            json!({"deletetime": arrival + 30_000})
        } else {
            json!({})
        };
        let placed = put_at(
            mock,
            &id,
            (row.from, row.name),
            (row.message_type, &row.content),
            (arrival, properties),
        )?;
        kinds.push(Kind {
            id: placed.id,
            time: arrival,
            name: row.name,
            what: row.what,
            lines: row.lines,
            timed: row.what == "call ended",
        });
    }
    Ok((id, kinds))
}

/// b's messages at an older date, a date this year, a weekday, yesterday and today.
fn times(mock: &ChatServiceMock) -> SandboxResult<(String, Vec<Seeded>)> {
    let id = mock
        .add_group("Made-up times group", &[LAB_A, LAB_B])
        .ok_or("no times group made")?;
    let now = Local::now();
    let day_at = |days: i64, hour: u32, minute: u32| {
        let day = (now - chrono::Duration::days(days)).date_naive();
        day.and_hms_opt(hour, minute, 0)
            .and_then(|at| Local.from_local_datetime(&at).earliest())
            .map_or(0, |at| at.timestamp_millis())
    };
    let today = (now - chrono::Duration::minutes(3)).timestamp_millis() / 60_000 * 60_000;
    let texts: [(i64, &'static str); 5] = [
        (day_at(400, 8, 15), "An older made-up note"),
        (day_at(20, 21, 40), "A made-up note this year"),
        (day_at(3, 9, 5), "A made-up note this week"),
        (day_at(1, 15, 30), "A made-up note yesterday"),
        (today, "A made-up note today"),
    ];
    let mut seeded = Vec::new();
    for (arrival, text) in texts {
        let placed = put_at(
            mock,
            &id,
            (LAB_B, B_NAME),
            ("RichText/Html", &format!("<p>{text}</p>")),
            (arrival, json!({})),
        )?;
        seeded.push(Seeded::new(placed, B_NAME, text));
    }
    Ok((id, seeded))
}

/// b's text, b's lists message and b's text, a minute apart, two days ago.
fn lists(mock: &ChatServiceMock) -> SandboxResult<(String, Vec<Seeded>)> {
    let id = mock
        .add_group("Made-up lists group", &[LAB_A, LAB_B])
        .ok_or("no lists group made")?;
    let base = (Local::now() - chrono::Duration::days(2)).timestamp_millis() / 60_000 * 60_000;
    let rows = [
        ("<p>Start of the made-up lists</p>", "Start of the made-up lists"),
        (LISTS_HTML, LISTS_LINES),
        ("<p>End of the made-up lists</p>", "End of the made-up lists"),
    ];
    let mut seeded = Vec::new();
    for (n, (content, text)) in rows.into_iter().enumerate() {
        let arrival = base + i64::try_from(n)? * 60_000;
        let placed = put_at(
            mock,
            &id,
            (LAB_B, B_NAME),
            ("RichText/Html", content),
            (arrival, json!({})),
        )?;
        seeded.push(Seeded::new(placed, B_NAME, text));
    }
    Ok((id, seeded))
}

/// Text of the long chat's message `n`.
fn many_text(n: usize) -> &'static str {
    const TEXTS: [&str; MANY] = [
        "Made-up line 01",
        "Made-up line 02",
        "Made-up line 03",
        "Made-up line 04",
        "Made-up line 05",
        "Made-up line 06",
        "Made-up line 07",
        "Made-up line 08",
        "Made-up line 09",
        "Made-up line 10",
        "Made-up line 11",
        "Made-up line 12",
        "Made-up line 13",
        "Made-up line 14",
        "Made-up line 15",
        "Made-up line 16",
        "Made-up line 17",
        "Made-up line 18",
        "Made-up line 19",
        "Made-up line 20",
        "Made-up line 21",
        "Made-up line 22",
        "Made-up line 23",
        "Made-up line 24",
        "Made-up line 25",
        "Made-up line 26",
        "Made-up line 27",
        "Made-up line 28",
        "Made-up line 29",
        "Made-up line 30",
        "Made-up line 31",
        "Made-up line 32",
        "Made-up line 33",
        "Made-up line 34",
        "Made-up line 35",
    ];
    TEXTS.get(n).copied().unwrap_or_default()
}

/// 35 short messages of b's, 20 seconds apart, so that the chat groups them under one header.
fn many(mock: &ChatServiceMock) -> SandboxResult<(String, Vec<Seeded>)> {
    let id = mock
        .add_group("Made-up long group", &[LAB_A, LAB_B])
        .ok_or("no long group made")?;
    let base = (Local::now() - chrono::Duration::days(2)).timestamp_millis() / 60_000 * 60_000;
    let mut seeded = Vec::new();
    for n in 0..MANY {
        let text = many_text(n);
        let arrival = base + i64::try_from(n)? * 20_000;
        let placed = put_at(
            mock,
            &id,
            (LAB_B, B_NAME),
            ("RichText/Html", &format!("<p>{text}</p>")),
            (arrival, json!({})),
        )?;
        seeded.push(Seeded::new(placed, B_NAME, text));
    }
    Ok((id, seeded))
}

// --- the child ---

fn show_theme(settings: &mut teams_ui::Settings, key: &'static str) {
    settings.appearance.follow_system = false;
    settings.appearance.theme = key;
}

/// Shows the theme that `file` names (`light` or `dark`) once it changes, and says `theme <name>` once applied.
pub(super) fn follow_theme_file(settings: &Entity<teams_ui::SettingsModel>, file: PathBuf, cx: &mut App) {
    let settings = settings.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut applied = String::new();
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(wanted) = fs::read_to_string(&file) else {
                continue;
            };
            if wanted == applied {
                continue;
            }
            let key = if wanted == "dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            };
            let changed =
                cx.update(|cx| settings.update(cx, |model, cx| model.change(|chosen| show_theme(chosen, key), cx)));
            if changed.is_err() {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(300)).await;
            say(&format!("theme {wanted}"));
            applied = wanted;
        }
    })
    .detach();
}

// --- the walk ---

impl AppRun {
    pub(super) fn theme(&mut self, dark: bool) -> SandboxResult {
        let key = if dark { "dark" } else { "light" };
        fs::write(self.dir.join(THEME_FILE), key)?;
        let applied = format!("theme {key}");
        self.running
            .line_where(super::WAIT, |line| line == applied)
            .map_err(|error| format!("{applied} never applied: {error:?}"))?;
        thread::sleep(super::SETTLE);
        Ok(())
    }
}

fn is_empty_selection(selected: &Value) -> bool {
    selected.as_object().is_some_and(serde_json::Map::is_empty)
}

impl Walk<'_> {
    /// The flows of task 1204 in the first app, after those of task 1192.
    pub(super) fn rest(&mut self) -> SandboxResult {
        self.one_selection()?;
        self.kinds()?;
        self.lists()?;
        self.times()?;
        self.many()
    }

    /// The kinds chat copied in one drag, light then dark.
    fn kinds(&mut self) -> SandboxResult {
        let (id, kinds) = &self.service.seeds.kinds;
        let (first, last) = (kinds[0].id.clone(), kinds[kinds.len() - 1].id.clone());
        self.open_chat(id, &last)?;
        let copy = self.copy("chat", &first, &last, "kinds-light")?;
        self.kinds_checks(&copy);
        self.run.theme(true)?;
        let dark = self.copy("chat", &first, &last, "kinds-dark")?;
        check(
            "kinds: the copy in the dark theme is the same",
            dark.plain == copy.plain,
            || format!("light:\n{}\ndark:\n{}", copy.plain, dark.plain),
        );
        self.run.theme(false)
    }

    fn kinds_checks(&self, copy: &Copy) {
        let (_, kinds) = &self.service.seeds.kinds;
        let cycle = HourCycle::Twelve;
        let blocks: Vec<&str> = copy.plain.split("\n \n").collect();
        check(
            "kinds: one block for each row, each closed by a line of one space",
            blocks.len() == kinds.len() && copy.plain.ends_with("\n "),
            || format!("{} blocks in\n{}", blocks.len(), copy.plain),
        );
        for (kind, block) in kinds.iter().zip(&blocks) {
            let block = block.strip_suffix("\n ").unwrap_or(block);
            let header = format!("[{}] {}", teams_time(kind.time, super::LOCALES[0], cycle), kind.name);
            let Some(lines) = &kind.lines else {
                check(
                    &format!("kinds: the {} has its header and no recap link", kind.what),
                    block.starts_with(&header) && !block.contains(RECORDING_LINK) && !block.contains("Play"),
                    || format!("the block is {block:?}"),
                );
                save("kinds-recording-block.txt", block).ok();
                continue;
            };
            let mut wanted = vec![header];
            wanted.extend(lines.iter().map(|line| {
                if kind.timed {
                    let at = DateTime::from_timestamp_millis(kind.time).map(|at| at.with_timezone(&Local));
                    let time = at
                        .map(|at| at.format(cycle.time_of_day()).to_string())
                        .unwrap_or_default();
                    format!("{time} {line}")
                } else {
                    line.clone()
                }
            }));
            let wanted = wanted.join("\n");
            check(
                &format!("kinds: the {} copies as Teams copies it", kind.what),
                block == wanted,
                || format!("the block is {block:?}, not {wanted:?}"),
            );
        }
        for (what, wanted) in [
            ("the card's link", "<a href=\"https://go.skype.com/cards.unsupported\">"),
            ("the closing no-break space", "&nbsp;</span>"),
        ] {
            check(&format!("kinds HTML: {what}"), copy.html.contains(wanted), || {
                copy.html.clone()
            });
        }
        check(
            "kinds HTML: no card payload",
            !copy.html.contains("Swift") && !copy.html.contains("b64"),
            || copy.html.clone(),
        );
    }

    /// The lists chat copied in one drag: the lists stay lists in the HTML, and each item is a line in the text.
    fn lists(&mut self) -> SandboxResult {
        let (id, seeded) = &self.service.seeds.lists;
        let (first, last) = (seeded[0].id.clone(), seeded[seeded.len() - 1].id.clone());
        self.open_chat(id, &last)?;
        let copy = self.copy("chat", &first, &last, "lists")?;
        let wanted = super::expected(&seeded.iter().collect::<Vec<_>>(), HourCycle::Twelve);
        check(
            "lists: each item is a line of the text, with no bullet or number",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        check(
            "lists HTML: the bulleted list is a ul and the numbered list an ol, each item an li",
            copy.html.contains(&format!("<p>Made-up steps:</p>{LISTS_KEPT}")),
            || copy.html.clone(),
        );
        Ok(())
    }

    /// The times chat on both clocks, in the app's locale.
    pub(super) fn times(&mut self) -> SandboxResult {
        let (id, seeded) = &self.service.seeds.times;
        let (first, last) = (seeded[0].id.clone(), seeded[seeded.len() - 1].id.clone());
        let label = locale().split('.').next().unwrap_or_default().to_owned();
        self.open_chat(id, &last)?;
        for (format, cycle, clock) in [
            (TimeFormat::Twelve, HourCycle::Twelve, "12h"),
            (TimeFormat::TwentyFour, HourCycle::TwentyFour, "24h"),
        ] {
            self.clock(format)?;
            let name = format!("times-{label}-{clock}");
            let copy = self.copy("chat", &first, &last, &name)?;
            let headers: Vec<&str> = copy.plain.lines().filter(|line| line.starts_with('[')).collect();
            for (message, got) in seeded.iter().zip(headers.iter().chain(std::iter::repeat(&""))) {
                let wanted = message.header(cycle);
                check(
                    &format!("{name}: the header of \"{}\"", message.text),
                    loose(got) == loose(&wanted),
                    || {
                        format!(
                            "the header is {got:?}, not {wanted:?} (the check ignores leading zeros and space kinds)"
                        )
                    },
                );
            }
            check(
                &format!("{name}: the whole copy"),
                loose(&copy.plain) == loose(&super::expected(&seeded.iter().collect::<Vec<_>>(), cycle)),
                || copy.plain.clone(),
            );
        }
        self.clock(TimeFormat::Twelve)
    }

    /// A drag down and a drag up over the 35 messages: each keeps the 30 nearest to the press.
    fn many(&mut self) -> SandboxResult {
        let (id, seeded) = &self.service.seeds.many;
        let last = seeded[MANY - 1].id.clone();
        self.open_chat(id, &last)?;
        let cases = [
            ("many-down", 1, MANY - 1, false, (1, MOST)),
            ("many-up", MANY - 1, 0, true, (MANY - MOST, MANY - 1)),
        ];
        for (name, press, release, up, (from, to)) in cases {
            let copy = self.copy_drag("chat", (&seeded[press].id, &seeded[release].id), up, name)?;
            let selected = self.run.json("selection chat")?;
            check(
                &format!(
                    "{name}: on mouse-up the selection is message {} to {} whole",
                    from + 1,
                    to + 1
                ),
                selected["from"] == seeded[from].id.as_str()
                    && selected["to"] == seeded[to].id.as_str()
                    && selected["whole"] == true,
                || format!("the selection is {selected}"),
            );
            let wanted = super::expected(&seeded[from..=to].iter().collect::<Vec<_>>(), HourCycle::Twelve);
            check(
                &format!("{name}: the copy holds the 30 messages"),
                copy.plain == wanted,
                || format!("{} headers in\n{}", copy.plain.matches("\n[").count() + 1, copy.plain),
            );
        }
        Ok(())
    }

    /// A drag in the posts, then in the thread beside them, then in the posts again: one selection at a time.
    fn one_selection(&mut self) -> SandboxResult {
        let post = self.service.posts[0].clone();
        let (second, reply) = (self.service.posts[1].id.clone(), self.service.replies[1].id.clone());
        let posts = self.drag_places("posts", (&post.id, &second), false, "one-selection posts")?;
        let thread = self.drag_places("thread", (&post.id, &reply), false, "one-selection thread")?;
        let state = |walk: &mut Self| -> SandboxResult<(Value, Value)> {
            Ok((walk.run.json("selection posts")?, walk.run.json("selection thread")?))
        };
        self.run.drag(posts.0, posts.1)?;
        let (in_posts, in_thread) = state(self)?;
        check(
            "one selection: a drag in the posts selects there and nothing in the thread",
            in_posts["whole"] == true && is_empty_selection(&in_thread),
            || format!("posts {in_posts}, thread {in_thread}"),
        );
        self.run.drag(thread.0, thread.1)?;
        let (in_posts, in_thread) = state(self)?;
        AppRun::shot(self.sandbox, "one-selection-thread")?;
        save(
            "one-selection.json",
            &json!({"posts": in_posts, "thread": in_thread}).to_string(),
        )?;
        check(
            "one selection: a drag in the thread lets the posts' selection go",
            is_empty_selection(&in_posts) && in_thread["whole"] == true,
            || format!("posts {in_posts}, thread {in_thread}"),
        );
        self.run.drag(posts.0, posts.1)?;
        let (in_posts, in_thread) = state(self)?;
        check(
            "one selection: a drag in the posts again lets the thread's selection go",
            in_posts["whole"] == true && is_empty_selection(&in_thread),
            || format!("posts {in_posts}, thread {in_thread}"),
        );
        step("one selection: done");
        Ok(())
    }
}
