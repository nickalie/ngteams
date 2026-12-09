//! A copy of text selected with the mouse, as Teams copies it: a selection over several messages puts each message
//! whole on the clipboard after a `[<time>] <name>` line (the account's own messages by its own name), a reply's quote
//! as its sender's name over what it quotes, the reactions, each file's name, then a line of one space; a card copies
//! its message's text and a system line its row's words; a selection inside one message copies only the selected
//! text. Both as plain text and as HTML that keeps the links and marks. Every id, name, link and text is made up.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::Local;
use gpui::VisualTestContext;
use serde_json::Value;
use teams_ui::ViewTrace;
use teams_ui::chat_view::ChatView;
use teams_ui::clock::{self, HourCycle};
use teams_ui::copy_time;
use teams_ui::message_copy::HTML_MIME;
use teams_ui::selection::{MessageKey, Spot};

use super::common::{LAB_A, LAB_B};
use super::{MINUTE, NOON, chat_window, draw, message, reaction, rig_with};

const FILES: &str = include_str!("../../../../tests/fixtures/chatsvc/files.json");

fn spot(id: &str, at: i64, path: &[usize], offset: usize) -> Spot {
    Spot {
        message: MessageKey::new((at, 0), id),
        path: path.to_vec(),
        offset,
    }
}

/// The header Teams' copy puts over a message sent at `at` by `name`, in the locale's formats on the view's clock.
fn header(cx: &mut VisualTestContext, at: i64, name: &str) -> String {
    let cycle: HourCycle = cx.update(|_, cx| clock::cycle(cx));
    let time = copy_time::copy_time(at, &Local::now(), &copy_time::system_locale(cycle));
    format!("[{time}] {name}")
}

/// Teams' plain copy of `messages`, each its lines: a line of one space after each.
fn plain_copy(messages: &[Vec<String>]) -> String {
    messages
        .iter()
        .map(|lines| format!("{}\n ", lines.join("\n")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn copy(view: &gpui::Entity<ChatView>, cx: &mut VisualTestContext) -> (String, String) {
    assert!(cx.update(|_, cx| view.update(cx, |view, cx| view.copy_selection(cx))));
    let item = cx.read_from_clipboard().unwrap();
    let html = item.entries().iter().find_map(|entry| match entry {
        gpui::ClipboardEntry::String(text) => text
            .metadata_json::<std::collections::HashMap<String, String>>()
            .and_then(|mut metadata| metadata.remove(HTML_MIME)),
        _ => None,
    });
    (item.text().unwrap(), html.unwrap())
}

/// b's message, a's reply that quotes it, and b's message with reactions.
fn chat() -> super::common::Rig {
    let first = message(
        "1",
        LAB_B,
        "<p>Hello <b>team</b>, see <a href=\"https://example.com/plan\">the plan</a></p>",
        NOON,
    );
    let mut reply = message(
        "2",
        LAB_A,
        &format!(
            "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{NOON}\">\
             <strong itemprop=\"mri\" itemid=\"{LAB_B}\">Lab Bee</strong>\
             <span itemprop=\"time\" itemid=\"{NOON}\"></span>\
             <p itemprop=\"preview\">Hello team</p></blockquote><p>Thanks &amp; noted</p>"
        ),
        NOON + MINUTE,
    );
    reply.sender_name = Some("Lab Ay".to_owned());
    let last = message(
        "3",
        LAB_B,
        "<p>Last one</p><p>second <i>line</i></p>",
        NOON + 2 * MINUTE,
    );
    let rig = rig_with(vec![first, reply, last]);
    rig.core.reactions.lock().unwrap().insert(
        "3".to_owned(),
        vec![
            reaction("like", LAB_B, NOON + 3 * MINUTE),
            reaction("heart", LAB_A, NOON + 4 * MINUTE),
            reaction("like", LAB_A, NOON + 5 * MINUTE),
        ],
    );
    rig
}

#[test]
fn a_selection_over_several_messages_copies_each_whole_after_its_sender_and_time() {
    let rig = chat();
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    // from the middle of the first message to the middle of the last, as a drag selects
    selection.select(
        spot("1", NOON, &[0], "Hello ".len()),
        spot("3", NOON + 2 * MINUTE, &[1], "sec".len()),
    );
    draw(cx);
    let (plain, html) = copy(&view, cx);
    let expected = plain_copy(&[
        vec![header(cx, NOON, "Lab Bee"), "Hello team, see the plan".to_owned()],
        vec![
            header(cx, NOON + MINUTE, "Lab Ay"),
            "Lab Bee".to_owned(),
            "Hello team".to_owned(),
            "Thanks & noted".to_owned(),
        ],
        vec![
            header(cx, NOON + 2 * MINUTE, "Lab Bee"),
            "Last one".to_owned(),
            "second line".to_owned(),
            "like 2 heart 1".to_owned(),
        ],
    ]);
    assert_eq!(plain, expected);
    let first = html.find("Lab Bee</p>").unwrap();
    assert!(html.starts_with("<span data-teams=\"true\"><span><p>["), "{html}");
    assert!(
        html[first..].contains("<p>Hello <b>team</b>, see <a href=\"https://example.com/plan\">the plan</a></p>"),
        "{html}"
    );
    assert!(
        html.contains("<p><strong>Lab Bee</strong></p><p>Hello team</p><p>Thanks &amp; noted</p>"),
        "{html}"
    );
    assert!(
        html.contains("<p>Last one</p><p>second <i>line</i></p><p>like 2 heart 1</p>&nbsp;</span></span>"),
        "{html}"
    );
    assert_eq!(html.matches("&nbsp;</span>").count(), 3, "{html}");
    // the right-click menu's Copy copies the same
    selection.open_menu(gpui::point(gpui::px(300.), gpui::px(200.)));
    cx.update(|window, _| window.refresh());
    draw(cx);
    let menu = cx.debug_bounds("selection-copy").unwrap();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    cx.simulate_click(menu.center(), gpui::Modifiers::none());
    draw(cx);
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()), Some(expected));
}

#[test]
fn a_selection_inside_one_message_copies_only_the_selected_text_with_its_link_and_marks() {
    let rig = chat();
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    let text = "Hello team, see the plan";
    selection.select(
        spot("1", NOON, &[0], "Hello ".len()),
        spot("1", NOON, &[0], text.find(" plan").unwrap() + 3),
    );
    let (plain, html) = copy(&view, cx);
    assert_eq!(plain, "team, see the pl");
    assert_eq!(
        html,
        "<span data-teams=\"true\"><p><b>team</b>, see <a href=\"https://example.com/plan\">the pl</a></p></span>"
    );
}

#[test]
fn a_message_s_files_are_copied_by_name_and_link_after_its_text() {
    let fixture: Value = serde_json::from_str(FILES).unwrap();
    let read_back = &fixture["read_back"];
    let mut files = message("4", LAB_B, read_back["content"].as_str().unwrap(), NOON + MINUTE);
    files.properties = Some(read_back["properties"].to_string());
    let rig = rig_with(vec![message("1", LAB_B, "<p>before</p>", NOON), files]);
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    selection.select(spot("1", NOON, &[0], 0), spot("4", NOON + MINUTE, &[0], 3));
    let (plain, html) = copy(&view, cx);
    let lines: Vec<&str> = plain.lines().collect();
    assert_eq!(lines[..3], [header(cx, NOON, "Lab Bee").as_str(), "before", " "]);
    assert_eq!(lines[3], header(cx, NOON + MINUTE, "Lab Bee"));
    assert_eq!(
        lines[lines.len() - 3..],
        ["02-made-up-rehearsal-cut-v3.mp4", "01-made-up-stage-plan.pdf", " "]
    );
    assert!(
        html.contains("<a href=\"https://contoso-my.sharepoint.com/")
            && html.contains(">01-made-up-stage-plan.pdf</a></p>"),
        "{html}"
    );
}

#[test]
fn nothing_selected_copies_nothing() {
    let rig = chat();
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    assert!(!cx.update(|_, cx| view.update(cx, |view, cx| view.copy_selection(cx))));
}

/// A call that ended: a minute and three seconds, a and b.
fn call_ended(id: &str, at: i64) -> teams_store::Message {
    let part = |mri: &str| {
        format!("<part identity=\"{mri}\"><name>{mri}</name><displayName>x</displayName><duration>63</duration></part>")
    };
    let mut call = message(id, LAB_B, "", at);
    call.message_type = "Event/Call".to_owned();
    call.content = format!(
        "<ended/><partlist alt=\"\" count=\"2\">{}{}</partlist><callEventType>callEnded</callEventType>",
        part(LAB_B),
        part(LAB_A)
    );
    call
}

/// A card the Workflows bot posted, as the chat service gives it: Teams' words for a card, then the card.
fn card(id: &str, at: i64) -> teams_store::Message {
    let activity = serde_json::json!({"type": "message/card", "attachments": [{
        "contentType": "application/vnd.microsoft.card.adaptive",
        "content": {"type": "AdaptiveCard", "version": "1.5", "body": [
            {"type": "TextBlock", "text": "Made-up build finished", "wrap": true}
        ]}
    }]});
    let b64 = STANDARD.encode(serde_json::to_vec(&activity).unwrap());
    let mut card = message(
        id,
        "28:00000000-0000-0000-0000-00000000c0de",
        &format!(
            "<URIObject type=\"SWIFT.1\">Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
             https://go.skype.com/cards.unsupported</a>. <Title>Card</Title><Swift b64=\"{b64}\"></Swift></URIObject>"
        ),
        at,
    );
    card.message_type = "RichText/Media_Card".to_owned();
    card.sender_name = Some("Workflows".to_owned());
    card
}

/// a adding b: a system line of the thread's.
fn added(id: &str, at: i64) -> teams_store::Message {
    let mut event = message(id, LAB_A, "", at);
    event.message_type = "ThreadActivity/AddMember".to_owned();
    event.sender_name = None;
    event.content = format!(
        "<addmember><eventtime>1</eventtime><initiator>{LAB_A}</initiator><target>{LAB_B}</target></addmember>"
    );
    event
}

#[test]
fn a_call_s_end_a_card_and_a_member_added_copy_as_teams_copies_them() {
    let rig = rig_with(vec![
        message("1", LAB_B, "<p>before</p>", NOON),
        call_ended("2", NOON + MINUTE),
        card("3", NOON + 2 * MINUTE),
        added("4", NOON + 150_000),
        message("5", LAB_B, "<p>after</p>", NOON + 3 * MINUTE),
    ]);
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    selection.select(spot("1", NOON, &[0], 2), spot("5", NOON + 3 * MINUTE, &[0], 2));
    let (plain, html) = copy(&view, cx);
    let cycle: HourCycle = cx.update(|_, cx| clock::cycle(cx));
    let call_time = chrono::DateTime::from_timestamp_millis(NOON + MINUTE)
        .unwrap()
        .with_timezone(&Local)
        .format(cycle.time_of_day())
        .to_string();
    let expected = plain_copy(&[
        vec![header(cx, NOON, "Lab Bee"), "before".to_owned()],
        vec![
            header(cx, NOON + MINUTE, "Lab Bee"),
            format!("{call_time} Call ended 1m 3s\r\n"),
        ],
        vec![
            header(cx, NOON + 2 * MINUTE, "Workflows"),
            "Card - access it on https://go.skype.com/cards.unsupported.".to_owned(),
        ],
        vec![
            header(cx, NOON + 150_000, ""),
            "You added Lab Bee to the chat.\r\n".to_owned(),
        ],
        vec![header(cx, NOON + 3 * MINUTE, "Lab Bee"), "after".to_owned()],
    ]);
    assert_eq!(plain, expected);
    assert!(
        html.contains(&format!("<p>{call_time} Call ended 1m 3s\r\n</p>&nbsp;</span>")),
        "{html}"
    );
    assert!(
        html.contains(
            "<p>Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
             https://go.skype.com/cards.unsupported</a>.</p>"
        ),
        "{html}"
    );
    assert!(!html.contains("Swift") && !html.contains("b64"), "{html}");
}

/// A message of a kind this build can't show: from b (`unsupported`), or from the thread itself (`unsupported-event`).
fn unsupported(id: &str, at: i64, kind: &str) -> teams_store::Message {
    let mut unsupported = message(id, LAB_B, "", at);
    unsupported.message_type = kind.to_owned();
    unsupported
}

#[test]
fn the_rows_with_no_selectable_text_show_as_selected_while_all_of_them_is() {
    let mut deleted = message("5", LAB_B, "<p>gone</p>", NOON + 4 * MINUTE);
    deleted.delete_time = Some(NOON + 5 * MINUTE);
    let rig = rig_with(vec![
        message("1", LAB_B, "<p>before</p>", NOON),
        call_ended("2", NOON + MINUTE),
        card("3", NOON + 2 * MINUTE),
        added("4", NOON + 3 * MINUTE),
        deleted,
        unsupported("6", NOON + 5 * MINUTE, "Event/MadeUpKind"),
        unsupported("7", NOON + 6 * MINUTE, "ThreadActivity/MadeUpKind"),
        message("8", LAB_B, "<p>after</p>", NOON + 7 * MINUTE),
    ]);
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    let shown = |cx: &mut VisualTestContext| {
        draw(cx);
        [
            "selected-words-2",
            "selected-over-3",
            "selected-words-4",
            "selected-words-5",
            "selected-over-6",
            "selected-over-7",
        ]
        .map(|selector| cx.debug_bounds(selector).is_some())
    };
    assert_eq!(shown(cx), [false; 6]);
    selection.select(spot("1", NOON, &[0], 2), spot("8", NOON + 7 * MINUTE, &[0], 2));
    assert_eq!(shown(cx), [true; 6]);
    selection.select(spot("1", NOON, &[0], 2), spot("3", NOON + 2 * MINUTE, &[], 0));
    assert_eq!(shown(cx), [true, false, false, false, false, false]);
}

#[test]
fn a_list_copies_as_a_list_in_the_html() {
    let rig = rig_with(vec![
        message("1", LAB_B, "<p>before</p>", NOON),
        message(
            "2",
            LAB_B,
            "<p>Steps:</p><ul><li>one</li><li><b>two</b></li></ul><ol start=\"3\"><li>three</li><li>four</li></ol>",
            NOON + MINUTE,
        ),
    ]);
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    selection.select(spot("1", NOON, &[0], 2), spot("2", NOON + MINUTE, &[2, 1, 0], 2));
    let (plain, html) = copy(&view, cx);
    assert!(
        html.contains(
            "<p>Steps:</p><ul><li>one</li><li><b>two</b></li></ul><ol start=\"3\"><li>three</li><li>four</li></ol>\
             &nbsp;</span>"
        ),
        "{html}"
    );
    assert!(plain.ends_with("Steps:\none\ntwo\nthree\nfour\n "), "{plain:?}");
    // inside the message: the selected items only, the numbers kept from the first of them
    selection.select(
        spot("2", NOON + MINUTE, &[1, 1, 0], 1),
        spot("2", NOON + MINUTE, &[2, 1, 0], 2),
    );
    let (plain, html) = copy(&view, cx);
    assert_eq!(plain, "wo\nthree\nfo");
    assert_eq!(
        html,
        "<span data-teams=\"true\"><ul><li><b>wo</b></li></ul><ol start=\"3\"><li>three</li><li>fo</li></ol></span>"
    );
}

#[test]
fn an_item_with_no_text_keeps_the_numbers_after_it() {
    let rig = rig_with(vec![
        message("1", LAB_B, "<p>before</p>", NOON),
        message(
            "2",
            LAB_B,
            "<ol><li>a</li><li><hr></li><li>c</li><li><hr></li></ol>",
            NOON + MINUTE,
        ),
    ]);
    let (view, cx) = chat_window(&rig, std::sync::Arc::new(ViewTrace::off()));
    let selection = cx.update(|_, cx| view.read(cx).text_selection().clone());
    selection.select(spot("1", NOON, &[0], 2), spot("2", NOON + MINUTE, &[0, 2, 0], 1));
    let (_, html) = copy(&view, cx);
    assert!(
        html.contains("<ol><li>a</li><li></li><li>c</li></ol>&nbsp;</span>"),
        "{html}"
    );
}
