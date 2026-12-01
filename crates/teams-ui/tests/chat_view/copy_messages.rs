//! A copy of text selected with the mouse, as Teams copies it: a selection over several messages puts each message
//! whole on the clipboard after a `[<time>] <name>` line (the account's own messages by its own name), a reply's quote
//! as its sender's name over what it quotes, the reactions, each file's name, with a blank line between the messages;
//! a selection inside one message copies only the selected text. Both as plain text and as HTML that keeps the links
//! and marks. Every id, name, link and text is made up.

use chrono::Local;
use gpui::VisualTestContext;
use serde_json::Value;
use teams_ui::ViewTrace;
use teams_ui::chat_view::ChatView;
use teams_ui::clock::{self, HourCycle};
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

/// The header Teams' copy puts over a message sent at `at` by `name`, on the clock the view shows.
fn header(cx: &mut VisualTestContext, at: i64, name: &str) -> String {
    let cycle: HourCycle = cx.update(|_, cx| clock::cycle(cx));
    let time = clock::message_time(at, &Local::now(), cycle);
    format!("[{time}] {name}")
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
    let expected = [
        header(cx, NOON, "Lab Bee"),
        "Hello team, see the plan".to_owned(),
        String::new(),
        header(cx, NOON + MINUTE, "Lab Ay"),
        "Lab Bee".to_owned(),
        "Hello team".to_owned(),
        "Thanks & noted".to_owned(),
        String::new(),
        header(cx, NOON + 2 * MINUTE, "Lab Bee"),
        "Last one".to_owned(),
        "second line".to_owned(),
        "like 2 heart 1".to_owned(),
    ]
    .join("\n");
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
    assert_eq!(lines[..3], [header(cx, NOON, "Lab Bee").as_str(), "before", ""]);
    assert_eq!(lines[3], header(cx, NOON + MINUTE, "Lab Bee"));
    assert_eq!(
        lines[lines.len() - 2..],
        ["02-made-up-rehearsal-cut-v3.mp4", "01-made-up-stage-plan.pdf"]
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
