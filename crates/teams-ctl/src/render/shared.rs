//! What a chat's Shared tab lists, for a person: the chat as `key: value` lines, then a table of the items, or a
//! sentence when there is none. A file's row gives its type, its message and its index for `download`; a link's
//! type is `link`. A line under the table says when more items remain, and the exact `--until` of the next page when
//! the rows span more than one time (a cut page ends on a whole time).

use std::fmt::Write as _;

use chrono::{DateTime, SecondsFormat};

use super::{record, stamp, table};
use crate::protocol::{Cut, Shared, SharedKind, SharedRow};

/// What `shared` says when the chat shared nothing that the request keeps (the tab's own words).
pub const NOTHING_SHARED: &str = "Nothing has been shared in this chat yet.";
/// What `shared` says when it stopped at its limit.
pub const MORE_SHARED: &str = "(more items remain: a larger --limit gives them)";
/// What `shared` says when the next row did not fit on the answer's line.
pub const SHARED_CUT: &str = "(the answer was too large to give all items)";

/// The line under a cut answer that gives the next page: the items older than `at`, the last row's time.
#[must_use]
pub fn older_shared(at: i64) -> String {
    let until = DateTime::from_timestamp_millis(at)
        .map_or_else(|| at.to_string(), |at| at.to_rfc3339_opts(SecondsFormat::Millis, true));
    format!("(--until {until} gives the older items)")
}

pub(super) fn shared(shared: &Shared) -> String {
    let mut fields = Vec::new();
    if let Some(title) = &shared.title {
        fields.push(("title", title.clone()));
    }
    fields.push(("chat", shared.chat.clone()));
    let mut text = record(&fields);
    text.push('\n');
    if shared.items.is_empty() {
        let _ = writeln!(text, "{NOTHING_SHARED}");
    } else {
        text.push_str(&table(
            &["SHARED", "BY", "TYPE", "NAME", "MESSAGE", "INDEX", "LINK"],
            shared.items.iter().map(row),
        ));
    }
    match shared.cut {
        Some(Cut::Limit) => {
            let _ = writeln!(text, "{MORE_SHARED}");
        }
        Some(Cut::Line) => {
            let _ = writeln!(text, "{SHARED_CUT}");
        }
        None => {}
    }
    if let (Some(_), Some(first), Some(last)) = (shared.cut, shared.items.first(), shared.items.last())
        && first.time != last.time
    {
        let _ = writeln!(text, "{}", older_shared(last.time));
    }
    text
}

fn row(item: &SharedRow) -> Vec<String> {
    let kind = match item.kind {
        SharedKind::File => item.file_type.clone().unwrap_or_else(|| "file".to_owned()),
        SharedKind::Link => "link".to_owned(),
    };
    vec![
        stamp(item.time),
        item.sender_name.clone().unwrap_or_else(|| "-".to_owned()),
        kind,
        item.name.clone(),
        item.message.clone(),
        item.index.map_or_else(|| "-".to_owned(), |index| index.to_string()),
        item.url.clone(),
    ]
}
