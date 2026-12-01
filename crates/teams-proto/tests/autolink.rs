//! The web addresses found in plain text (`teams_proto::chat::find_links`), as Teams' box makes links of them (the
//! team-manage capture of 2026-12-01, `docs/protocol/chat.md`, "Lines and links").

use teams_proto::chat::{FoundLink, find_links};

fn found(text: &str) -> Vec<(&str, String)> {
    find_links(text)
        .into_iter()
        .map(|FoundLink { range, href }| (&text[range], href))
        .collect()
}

fn one(text: &str, href: &str) -> Vec<(String, String)> {
    vec![(text.to_owned(), href.to_owned())]
}

fn owned(found: Vec<(&str, String)>) -> Vec<(String, String)> {
    found.into_iter().map(|(text, href)| (text.to_owned(), href)).collect()
}

#[test]
fn each_form_teams_links_is_found_as_written() {
    assert_eq!(
        owned(found("https://example.test/a")),
        one("https://example.test/a", "https://example.test/a")
    );
    assert_eq!(
        owned(found("http://example.test")),
        one("http://example.test", "http://example.test")
    );
    assert_eq!(
        owned(found("HTTPS://Example.test/x?q=1&r=2")),
        one("HTTPS://Example.test/x?q=1&r=2", "HTTPS://Example.test/x?q=1&r=2")
    );
    assert_eq!(
        owned(found("WWW.example.test/p")),
        one("WWW.example.test/p", "https://WWW.example.test/p")
    );
}

#[test]
fn the_end_of_a_sentence_and_closing_brackets_are_left_out() {
    for (text, address) in [
        ("see https://example.test/a.", "https://example.test/a"),
        ("(see www.example.test)", "www.example.test"),
        ("x?https://example.test/x?r=(2), then", "https://example.test/x?r=(2"),
        ("https://example.test/a!?;:'", "https://example.test/a"),
        ("[https://example.test/b]", "https://example.test/b"),
        ("{https://example.test/c}.", "https://example.test/c"),
        ("<https://example.test/d>", "https://example.test/d"),
        ("\"https://example.test/e\"", "https://example.test/e"),
        ("https://example.test/f\u{a0}next", "https://example.test/f"),
    ] {
        let all = found(text);
        assert_eq!(all.len(), 1, "{text}: {all:?}");
        assert_eq!(all[0].0, address, "{text}");
    }
}

#[test]
fn several_addresses_are_found_in_order() {
    let text = "one https://example.test/1, two http://example.test/2\nthree www.example.test/3.";
    let all: Vec<&str> = found(text).into_iter().map(|(text, _)| text).collect();
    assert_eq!(
        all,
        ["https://example.test/1", "http://example.test/2", "www.example.test/3"]
    );
}

#[test]
fn no_other_scheme_and_no_part_of_a_word_is_a_link() {
    for text in [
        "javascript:alert(1)",
        "javascript://example.test/%0aalert(1)",
        "data:text/html,<b>x</b>",
        "file:///etc/passwd",
        "mailto:lab@example.test",
        "ftp://example.test",
        "https://",
        "http:// x",
        "www.",
        "www. x",
        "https://.",
        "xhttps://example.test",
        "a.www.example.test",
        "lab@www.example.test",
        "/www.example.test",
        "under_www.example.test",
        "-https://example.test",
        "httpsx://example.test",
        "",
    ] {
        assert!(find_links(text).is_empty(), "{text}: {:?}", find_links(text));
    }
}

#[test]
fn a_bad_start_is_passed_and_the_next_address_still_found() {
    assert_eq!(
        owned(found("https:// then https://example.test/x")),
        one("https://example.test/x", "https://example.test/x")
    );
    assert_eq!(
        owned(found("ü https://example.test/ü")),
        one("https://example.test/ü", "https://example.test/ü")
    );
}

#[test]
fn a_too_long_address_is_no_link() {
    let long = format!("https://example.test/{}", "a".repeat(5000));
    assert!(find_links(&long).is_empty());
}

#[test]
fn many_address_starts_in_one_word_cost_linear_time() {
    // a scan to the word's end for each start would take hours here
    let starts = "|www.".repeat(200_000);
    assert!(find_links(&starts).is_empty());

    let tail = format!("{}|https://example.test/end", "|http://".repeat(200_000));
    assert_eq!(
        owned(found(&tail)),
        one("https://example.test/end", "https://example.test/end"),
        "an address at a long word's end is still found"
    );

    let trailing = format!("{}{}", "|www.".repeat(200_000), ")".repeat(1_000_000));
    assert!(
        find_links(&trailing).is_empty(),
        "the punctuation at a word's end is trimmed once, not once for each start"
    );
}
