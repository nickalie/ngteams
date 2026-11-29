//! `search` for a person: the tab's rows as a table, then a line when the service's part is missing.
//!
//! A message row gives its chat's id and its place (the chat's title, or `<team> > <channel>`), and its source:
//! `store`, or `service` when only the service found it.

use super::people::people_table;
use super::{message_text, sender, stamp, table};
use crate::protocol::{FileRow, HitSource, MessageRow, PeopleRow, SearchTab, ServiceGap};

pub(super) fn search(
    messages: &[MessageRow],
    people: &[PeopleRow],
    files: &[FileRow],
    tab: SearchTab,
    service: Option<ServiceGap>,
) -> String {
    let mut text = match tab {
        SearchTab::Messages => hit_table(messages),
        SearchTab::People => people_table(people),
        SearchTab::Files => file_table(files),
    };
    match service {
        Some(ServiceGap::Failed) => text.push_str("(the service's search failed: its results are missing)\n"),
        Some(ServiceGap::Timeout) => {
            text.push_str("(the service's search did not answer in time: its results are missing)\n");
        }
        None => {}
    }
    text
}

fn hit_table(messages: &[MessageRow]) -> String {
    let rows = messages.iter().map(|message| {
        vec![
            message.id.clone(),
            message.chat.clone(),
            message.place.clone().unwrap_or_else(|| "-".to_owned()),
            match message.source {
                Some(HitSource::Store) => "store".to_owned(),
                Some(HitSource::Service) => "service".to_owned(),
                None => "-".to_owned(),
            },
            stamp(message.at),
            sender(message),
            message_text(message),
        ]
    });
    table(&["ID", "CHAT", "PLACE", "SOURCE", "TIME", "FROM", "TEXT"], rows)
}

fn file_table(files: &[FileRow]) -> String {
    let rows = files.iter().map(|file| {
        vec![
            file.name.clone(),
            file.kind.clone().unwrap_or_else(|| "-".to_owned()),
            file.modified_at.map_or_else(|| "-".to_owned(), stamp),
            file.modified_by.clone().unwrap_or_else(|| "-".to_owned()),
            file.location.clone().unwrap_or_else(|| "-".to_owned()),
            file.url.clone(),
        ]
    });
    table(&["NAME", "TYPE", "CHANGED", "BY", "LOCATION", "URL"], rows)
}
