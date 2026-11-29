//! `ngteamsctl`'s output for `search`: each tab's table, a hit's place and source, and the note when the service's
//! part is missing. Every name, id and link is made up. Times are local, so the checks leave them out.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use teams_ctl::protocol::{FileRow, HitSource, MessageRow, Response, SearchTab, ServiceGap};
use teams_ctl::render::text;

fn s(text: &str) -> String {
    text.to_owned()
}

fn answer(tab: SearchTab, service: Option<ServiceGap>) -> Response {
    Response::Search {
        messages: Vec::new(),
        people: Vec::new(),
        files: Vec::new(),
        tab,
        service,
    }
}

#[test]
fn a_hit_without_a_place_or_a_source_shows_dashes() {
    let mut found = answer(SearchTab::Messages, None);
    if let Response::Search { messages, .. } = &mut found {
        messages.push(MessageRow {
            id: s("1"),
            chat: s("19:x@thread.v2"),
            text: s("budget"),
            ..MessageRow::default()
        });
        messages.push(MessageRow {
            id: s("2"),
            chat: s("19:x@thread.v2"),
            text: s("plan"),
            source: Some(HitSource::Store),
            place: Some(s("Lab chat")),
            ..MessageRow::default()
        });
    }
    let shown = text(&found);
    let rows: Vec<Vec<&str>> = shown.lines().map(|line| line.split_whitespace().collect()).collect();
    assert_eq!(
        rows[0],
        ["ID", "CHAT", "PLACE", "SOURCE", "TIME", "FROM", "TEXT"],
        "{shown}"
    );
    assert_eq!(rows[1][..4], ["1", "19:x@thread.v2", "-", "-"], "{shown}");
    assert_eq!(rows[2][..5], ["2", "19:x@thread.v2", "Lab", "chat", "store"], "{shown}");
}

#[test]
fn each_tab_shows_its_own_heading_when_it_found_nothing() {
    assert!(text(&answer(SearchTab::Messages, None)).starts_with("ID "));
    assert!(text(&answer(SearchTab::People, None)).starts_with("MRI "));
    assert!(text(&answer(SearchTab::Files, None)).starts_with("NAME "));
}

#[test]
fn a_missing_service_part_ends_the_table_with_a_note() {
    let failed = text(&answer(SearchTab::People, Some(ServiceGap::Failed)));
    assert!(
        failed.ends_with("(the service's search failed: its results are missing)\n"),
        "{failed}"
    );
    let late = text(&answer(SearchTab::Files, Some(ServiceGap::Timeout)));
    assert!(
        late.ends_with("(the service's search did not answer in time: its results are missing)\n"),
        "{late}"
    );
}

#[test]
fn a_file_without_its_details_shows_dashes() {
    let mut found = answer(SearchTab::Files, None);
    if let Response::Search { files, .. } = &mut found {
        files.push(FileRow {
            name: s("Plan.docx"),
            url: s("https://lab.invalid/Plan.docx"),
            kind: None,
            location: None,
            modified_by: None,
            modified_at: None,
            snippet: String::new(),
        });
    }
    let shown = text(&found);
    let row: Vec<&str> = shown.lines().nth(1).unwrap().split_whitespace().collect();
    assert_eq!(
        row,
        ["Plan.docx", "-", "-", "-", "-", "https://lab.invalid/Plan.docx"],
        "{shown}"
    );
}
