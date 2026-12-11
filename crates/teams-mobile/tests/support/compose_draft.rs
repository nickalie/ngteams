//! The unit tests of `compose.rs`: a draft as the message it sends, a reply's quote, a message loaded back for an edit,
//! and the mention that is typed. Made-up names and ids only.

use std::collections::HashMap;

use teams_app::compose::PREVIEW_MAX;
use teams_proto::chat::parse_html;
use teams_store::Message;

use super::*;

const SAM: &str = "8:orgid:00000000-0000-0000-0000-00000000000a";

fn draft(text: &str) -> Draft {
    Draft {
        text: text.to_owned(),
        ..Draft::default()
    }
}

fn html(draft: &Draft) -> String {
    message_of(draft, &[])
        .ok()
        .flatten()
        .map(|text| text.html().to_owned())
        .unwrap_or_default()
}

fn stored(id: &str, content: &str, properties: Option<&str>) -> Message {
    Message {
        conversation_id: "19:made-up@thread.v2".to_owned(),
        id: id.to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(SAM.to_owned()),
        sender_name: Some("Sam Example".to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: content.to_owned(),
        properties: properties.map(str::to_owned),
        arrival_time: 1_700_000_000_000,
        compose_time: None,
        edit_time: None,
        delete_time: None,
    }
}

#[test]
fn each_line_is_a_paragraph_without_the_blank_ones_at_either_end() {
    assert_eq!(
        html(&draft("\n  \nHello\n\nworld\n\n")),
        "<p>Hello</p><p>&nbsp;</p><p>world</p>"
    );
    assert_eq!(html(&draft("a\r\nb")), "<p>a</p><p>b</p>");
    assert!(message_of(&draft(" \n\t\n"), &[]).ok().flatten().is_none());
    assert!(message_of(&Draft::default(), &[]).ok().flatten().is_none());
}

#[test]
fn a_space_at_an_edge_or_after_a_space_is_a_no_break_space() {
    assert_eq!(html(&draft(" a  b ")), "<p>&nbsp;a &nbsp;b&nbsp;</p>");
}

#[test]
fn the_marks_cover_their_utf16_ranges() {
    // the emoji takes two UTF-16 units
    let mut marked = draft("\u{1f389} bold and both");
    marked.marks = vec![
        MarkRange {
            start: 3,
            end: 7,
            mark: Mark::Bold,
        },
        MarkRange {
            start: 12,
            end: 16,
            mark: Mark::Bold,
        },
        MarkRange {
            start: 12,
            end: 16,
            mark: Mark::Italic,
        },
        MarkRange {
            start: 8,
            end: 11,
            mark: Mark::Underline,
        },
        MarkRange {
            start: 0,
            end: 2,
            mark: Mark::Strike,
        },
        MarkRange {
            start: 2,
            end: 3,
            mark: Mark::Code,
        },
    ];
    let html = html(&marked);
    assert!(html.contains("<s>\u{1f389}</s>"), "{html}");
    assert!(html.contains("<code> </code>"), "{html}");
    assert!(html.contains("<strong>bold</strong>"), "{html}");
    assert!(html.contains("<u>and</u>"), "{html}");
    assert!(html.contains("<i><strong>both</strong></i>"), "{html}");
}

#[test]
fn a_mention_names_its_mri_and_shows_its_name() {
    let mut mention = draft("Hi Sam Example, see this");
    mention.mentions = vec![MentionRange {
        start: 3,
        end: 14,
        mri: SAM.to_owned(),
        kind: MentionTarget::Person,
    }];
    let text = message_of(&mention, &[])
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert!(text.html().contains("Sam Example</span>"), "{}", text.html());
    assert_eq!(text.mentioned().get("0").map(Mri::as_str), Some(SAM));
    assert!(text.participants().iter().any(|mri| mri.as_str() == SAM));
    mention.marks = vec![MarkRange {
        start: 0,
        end: 6,
        mark: Mark::Bold,
    }];
    let marked = message_of(&mention, &[])
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(marked.mentioned().len(), 1, "{}", marked.html());
    assert!(marked.html().contains("Sam Example</span>"), "{}", marked.html());
}

#[test]
fn a_link_and_a_typed_web_address_are_links() {
    let mut linked = draft("the plan and www.example.test/made-up.");
    linked.links = vec![LinkRange {
        start: 4,
        end: 8,
        href: "https://example.test/plan".to_owned(),
    }];
    linked.marks = vec![MarkRange {
        start: 6,
        end: 8,
        mark: Mark::Bold,
    }];
    let html = html(&linked);
    assert!(html.contains(r#"href="https://example.test/plan""#), "{html}");
    assert!(html.contains("pl<strong>an</strong></a>"), "{html}");
    assert!(html.contains(r#"href="https://www.example.test/made-up""#), "{html}");
    assert!(html.ends_with("</a>.</p>"), "{html}");
}

#[test]
fn a_link_that_is_not_http_https_or_mailto_is_refused() {
    let mut linked = draft("click");
    linked.links = vec![LinkRange {
        start: 0,
        end: 5,
        href: "javascript:alert(1)".to_owned(),
    }];
    assert_eq!(message_of(&linked, &[]).err(), Some(ComposeError::LinkScheme));
}

#[test]
fn an_overlapping_mention_or_link_is_left_out() {
    let mut overlap = draft("abcdef");
    overlap.mentions = vec![
        MentionRange {
            start: 0,
            end: 3,
            mri: SAM.to_owned(),
            kind: MentionTarget::Person,
        },
        MentionRange {
            start: 2,
            end: 5,
            mri: SAM.to_owned(),
            kind: MentionTarget::Person,
        },
    ];
    overlap.links = vec![LinkRange {
        start: 1,
        end: 4,
        href: "https://example.test".to_owned(),
    }];
    let text = message_of(&overlap, &[])
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(text.mentioned().len(), 1);
    assert!(!text.html().contains("href"), "{}", text.html());
}

#[test]
fn a_reply_quotes_the_message_by_its_id_sender_and_time() {
    let message = stored("1700000000123", "<p>The made-up <b>plan</b></p>", None);
    let quote = quote_of(&message, "Sam Example").unwrap_or_else(|| unreachable!());
    let text = message_of(&draft("Thanks"), &[quote])
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    let html = text.html();
    assert!(html.contains(r#"itemid="1700000000123""#), "{html}");
    assert!(html.contains("Sam Example"), "{html}");
    assert!(html.contains("The made-up plan"), "{html}");
    assert!(html.ends_with("<p>Thanks</p>"), "{html}");
    let mut unnamed = message.clone();
    unnamed.sender = None;
    assert!(quote_of(&unnamed, "Sam").is_none());
    let mut lettered = message;
    lettered.id = "made-up".to_owned();
    let Some(Node::Quote(quote)) = quote_of(&lettered, "Sam") else {
        unreachable!()
    };
    assert_eq!(quote.time.as_deref(), Some("1700000000000"));
}

#[test]
fn a_preview_is_one_line_without_quotes_and_a_withheld_text_is_quoted_by_its_notice() {
    let long = stored("1", &format!("<p>{}</p>", "word ".repeat(100)), None);
    let preview = preview_of(&long);
    assert_eq!(preview.chars().count(), PREVIEW_MAX + 1);
    assert!(preview.ends_with('…'));
    let reply = stored(
        "2",
        r#"<blockquote itemscope itemtype="http://schema.skype.com/Reply" itemid="1"><strong itemprop="mri" itemid="8:orgid:x">X</strong><span itemprop="time" itemid="1"></span><p itemprop="preview">old</p></blockquote><p>new
text</p>"#,
        None,
    );
    assert_eq!(preview_of(&reply), "new text");
    let mut plain = stored("3", "a <b>\nb", None);
    plain.message_type = "Text".to_owned();
    assert_eq!(preview_of(&plain), "a <b> b");
    let withheld = stored(
        "4",
        "",
        Some(r#"{"policyViolation":{"state":1,"violationType":"dlp"}}"#),
    );
    assert_eq!(
        preview_of(&withheld),
        "This message was blocked due to organization policy."
    );
}

#[test]
fn a_sent_message_loads_back_as_the_same_draft() {
    let mut sent = draft("Hi Sam Example\nthe plan is bold");
    sent.mentions = vec![MentionRange {
        start: 3,
        end: 14,
        mri: SAM.to_owned(),
        kind: MentionTarget::Person,
    }];
    sent.links = vec![LinkRange {
        start: 19,
        end: 23,
        href: "https://example.test/plan".to_owned(),
    }];
    sent.marks = vec![MarkRange {
        start: 27,
        end: 31,
        mark: Mark::Bold,
    }];
    let text = message_of(&sent, &[]).ok().flatten().unwrap_or_else(|| unreachable!());
    let mentioned: HashMap<String, (String, MentionTarget)> = text
        .mentioned()
        .iter()
        .map(|(id, mri)| (id.clone(), (mri.as_str().to_owned(), MentionTarget::Person)))
        .collect();
    let (loaded, quotes) = draft_of(&parse_html(text.html()), &mentioned).unwrap_or_else(|| unreachable!());
    assert_eq!(loaded, sent);
    assert!(quotes.is_empty());
}

#[test]
fn a_draft_does_not_load_what_the_box_cannot_hold() {
    let none = HashMap::new();
    assert!(draft_of(&parse_html("<ul><li>a<ul><li>b</li></ul></li></ul>"), &none).is_none());
    assert!(draft_of(&parse_html("<p><span style=\"color:#ff0000\">red</span></p>"), &none).is_none());
    let mention = r#"<p><span itemscope itemtype="http://schema.skype.com/Mention" itemid="0">Sam</span></p>"#;
    assert!(draft_of(&parse_html(mention), &none).is_none());
    let truncated = RichText {
        truncated: true,
        ..RichText::plain("a")
    };
    assert!(draft_of(&truncated, &none).is_none());
    let (loaded, _) = draft_of(&parse_html("<p>a<br>b&nbsp; c</p><p>d</p>"), &none).unwrap_or_else(|| unreachable!());
    assert_eq!(loaded.text, "a\nb  c\nd");
}

#[test]
fn a_reply_keeps_its_quote_when_it_loads() {
    let message = stored("1", "<p>old</p>", None);
    let quote = quote_of(&message, "Sam Example").unwrap_or_else(|| unreachable!());
    let text = message_of(&draft("new"), std::slice::from_ref(&quote))
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    let (loaded, quotes) = draft_of(&parse_html(text.html()), &HashMap::new()).unwrap_or_else(|| unreachable!());
    assert_eq!(loaded.text, "new");
    assert_eq!(quotes.len(), 1);
}

#[test]
fn the_mentions_of_a_message_come_from_its_properties() {
    let properties = format!(
        r#"{{"mentions":"[{{\"@type\":\"http://schema.skype.com/Mention\",\"itemid\":0,\"mri\":\"{SAM}\",\"mentionType\":\"person\",\"displayName\":\"Sam\"}}]"}}"#
    );
    assert_eq!(
        mentioned(Some(&properties)).get("0").map(|(mri, _)| mri.as_str()),
        Some(SAM)
    );
    assert!(mentioned(None).is_empty());
    assert!(mentioned(Some("not json")).is_empty());
    assert!(mentioned(Some(r#"{"mentions":7}"#)).is_empty());
}

#[test]
fn an_at_that_starts_a_word_opens_the_picker() {
    let query = |text: &str, cursor: u32| mention_query(&draft(text), cursor).map(|found| (found.at, found.query));
    assert_eq!(query("@sa", 3), Some((0, "sa".to_owned())));
    assert_eq!(query("hi @", 4), Some((3, String::new())));
    assert_eq!(query("\u{1f389} @sam", 8), Some((3, "sam".to_owned())));
    assert_eq!(query("a@b", 3), None);
    assert_eq!(query("@ sam", 5), None);
    assert_eq!(query("@sa\nm", 5), None);
    assert_eq!(query("no at", 5), None);
    let far = format!("@{}", "a".repeat(MENTION_QUERY_MAX + 1));
    assert_eq!(query(&far, u32::try_from(far.len()).unwrap_or_default()), None);
    let mut crossed = draft("@Sam Example @x");
    crossed.mentions = vec![MentionRange {
        start: 0,
        end: 12,
        mri: SAM.to_owned(),
        kind: MentionTarget::Person,
    }];
    assert_eq!(mention_query(&crossed, 5), None);
    assert_eq!(mention_query(&crossed, 15).map(|found| found.at), Some(13));
}

fn kinded(text: &str, kinds: &[LineKind]) -> Draft {
    Draft {
        kinds: kinds.to_vec(),
        ..draft(text)
    }
}

#[test]
fn next_lines_of_a_list_kind_are_one_list_and_quote_lines_one_quote() {
    use LineKind::{Bullet, Numbered, Paragraph, Quote};
    assert_eq!(
        html(&kinded(
            "Plan\none\ntwo\nfirst\n\nsaid\nso",
            &[Paragraph, Bullet, Bullet, Numbered, Numbered, Quote, Quote]
        )),
        "<p>Plan</p><ul><li>one</li><li>two</li></ul><ol><li>first</li><li>&nbsp;</li></ol>\
         <blockquote><p>said</p><p>so</p></blockquote>"
    );
    // a line past the kinds is a paragraph, and blank lines at either end are left out, also of a list
    assert_eq!(
        html(&kinded("\na\nb", &[Bullet, Bullet])),
        "<ul><li>a</li></ul><p>b</p>"
    );
}

#[test]
fn a_list_and_a_quote_load_back_as_the_same_draft() {
    use LineKind::{Bullet, Numbered, Paragraph, Quote};
    let mut sent = kinded(
        "Plan\none\ntwo\nfirst\nsaid\nso\nend",
        &[Paragraph, Bullet, Bullet, Numbered, Quote, Quote],
    );
    sent.marks = vec![MarkRange {
        start: 5,
        end: 8,
        mark: Mark::Bold,
    }];
    let text = message_of(&sent, &[]).ok().flatten().unwrap_or_else(|| unreachable!());
    let (loaded, _) = draft_of(&parse_html(text.html()), &HashMap::new()).unwrap_or_else(|| unreachable!());
    assert_eq!(loaded, sent);
}

#[test]
fn a_list_item_or_a_quote_in_another_form_loads_as_one_line_or_not_at_all() {
    use LineKind::{Bullet, Quote};
    let none = HashMap::new();
    let (item, _) = draft_of(&parse_html("<ul><li><p>a</p></li></ul>"), &none).unwrap_or_else(|| unreachable!());
    assert_eq!(item, kinded("a", &[Bullet]));
    let (quote, _) = draft_of(&parse_html("<blockquote>said</blockquote>"), &none).unwrap_or_else(|| unreachable!());
    assert_eq!(quote, kinded("said", &[Quote]));
    for html in [
        "<ul><li>a<ul><li>b</li></ul></li></ul>",
        "<ol start=\"3\"><li>a</li></ol>",
        "<ul><li>a<br>b</li></ul>",
        "<blockquote><ul><li>a</li></ul></blockquote>",
        "<blockquote>a<br>b</blockquote>",
        "<ul><li><a href=\"https://x.test\">a<br>b</a></li></ul>",
        "<blockquote><a href=\"https://x.test\">a<br>b</a></blockquote>",
    ] {
        assert!(draft_of(&parse_html(html), &none).is_none(), "{html}");
    }
}

#[test]
fn a_typed_link_address_gets_the_desktop_s_scheme() {
    assert_eq!(
        link_address(" example.test/a ").as_deref(),
        Some("https://example.test/a")
    );
    assert_eq!(link_address("javascript:alert(1)"), None);
}
