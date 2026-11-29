//! `ngteamsctl`'s output for what a chat's Shared tab lists: the chat's lines, then a table of its items or a
//! sentence when there is none, and a line when more items remain. Every name, id and link is made up. Times are
//! local, so the checks leave them out.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use teams_ctl::protocol::{Cut, Response, Shared, SharedKind, SharedRow};
use teams_ctl::render::{MORE_SHARED, NOTHING_SHARED, SHARED_CUT, older_shared, text};

fn s(text: &str) -> String {
    text.to_owned()
}

fn read(items: Vec<SharedRow>, cut: Option<Cut>) -> String {
    paged(items, cut, None)
}

fn paged(items: Vec<SharedRow>, cut: Option<Cut>, until: Option<i64>) -> String {
    text(&Response::Shared(Box::new(Shared {
        chat: s("19:x@thread.v2"),
        title: Some(s("Lab plans")),
        items,
        cut,
        until,
    })))
}

#[test]
fn the_items_read_as_a_table_with_the_download_address_of_a_file() {
    let shown = read(
        vec![
            SharedRow {
                kind: SharedKind::File,
                name: s("report.pdf"),
                url: s("https://lab.invalid/f"),
                file_type: Some(s("pdf")),
                sender: Some(s("8:orgid:b")),
                sender_name: Some(s("Lab B")),
                message: s("1700000000000"),
                index: Some(2),
                ..SharedRow::default()
            },
            SharedRow {
                kind: SharedKind::File,
                name: s("odd"),
                url: s("https://lab.invalid/o"),
                message: s("1700000000001"),
                ..SharedRow::default()
            },
            SharedRow {
                kind: SharedKind::Link,
                name: s("the wiki"),
                url: s("https://lab.invalid/w"),
                message: s("1700000000002"),
                ..SharedRow::default()
            },
        ],
        None,
    );
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[0], "title: Lab plans");
    assert_eq!(lines[1], "chat:  19:x@thread.v2");
    assert!(lines[3].starts_with("SHARED"), "{shown}");
    for header in ["BY", "TYPE", "NAME", "MESSAGE", "INDEX", "LINK"] {
        assert!(lines[3].contains(header), "{shown}");
    }
    let row = |name: &str| lines.iter().find(|line| line.contains(name)).copied().unwrap();
    let file: Vec<&str> = row("report.pdf").split_whitespace().skip(2).collect();
    assert_eq!(
        file,
        [
            "Lab",
            "B",
            "pdf",
            "report.pdf",
            "1700000000000",
            "2",
            "https://lab.invalid/f"
        ]
    );
    let odd: Vec<&str> = row("odd").split_whitespace().skip(2).collect();
    assert_eq!(odd, ["-", "file", "odd", "1700000000001", "-", "https://lab.invalid/o"]);
    let link: Vec<&str> = row("the wiki").split_whitespace().skip(2).collect();
    assert_eq!(
        link,
        [
            "-",
            "link",
            "the",
            "wiki",
            "1700000000002",
            "-",
            "https://lab.invalid/w"
        ]
    );
    assert!(!shown.contains(MORE_SHARED) && !shown.contains(SHARED_CUT), "{shown}");
}

#[test]
fn nothing_shared_reads_as_the_tab_s_sentence_and_a_cut_as_its_line() {
    let none = read(Vec::new(), None);
    assert!(none.ends_with(&format!("\n{NOTHING_SHARED}\n")), "{none}");
    let limited = read(Vec::new(), Some(Cut::Limit));
    assert!(limited.ends_with(&format!("{MORE_SHARED}\n")), "{limited}");
    let cut = read(Vec::new(), Some(Cut::Line));
    assert!(cut.ends_with(&format!("{SHARED_CUT}\n")), "{cut}");
    let at = |time| SharedRow {
        time,
        ..SharedRow::default()
    };
    let next = paged(
        vec![at(1_700_000_000_500), at(1_700_000_000_250)],
        Some(Cut::Line),
        Some(1_700_000_000_250),
    );
    assert!(
        next.ends_with(&format!("{SHARED_CUT}\n{}\n", older_shared(1_700_000_000_250))),
        "{next}"
    );
    let one_time = paged(vec![at(5), at(5)], Some(Cut::Limit), Some(5));
    assert!(
        one_time.ends_with(&format!("{MORE_SHARED}\n{}\n", older_shared(5))),
        "{one_time}"
    );
    assert_eq!(
        older_shared(1_700_000_000_250),
        "(--until 2023-11-14T22:13:20.250Z gives the older items)"
    );
    let split = read(vec![at(5), at(5)], Some(Cut::Limit));
    assert!(split.ends_with(&format!("{MORE_SHARED}\n")), "{split}");
    assert!(!paged(vec![at(5), at(4)], None, Some(4)).contains("--until"));
    assert_eq!(
        older_shared(i64::MAX),
        format!("(--until {} gives the older items)", i64::MAX)
    );
    let untitled = text(&Response::Shared(Box::new(Shared {
        chat: s("19:y@thread.v2"),
        ..Shared::default()
    })));
    assert!(untitled.starts_with("chat: 19:y@thread.v2\n"), "{untitled}");
}
