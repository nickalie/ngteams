//! Text in a channel selected with the mouse and copied with the keyboard, through the whole shell: a post's text, its
//! subject, its list, quote, code and link, a bot's card, and the replies in an open thread. Every word is made up.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui::{Entity, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, VisualTestContext, point, px};
use serde_json::{Value, json};
use teams_store::Message;
use teams_ui::ViewTrace;
use teams_ui::shell::Shell;

use super::{CHANNEL, LAB_B, LAB_C, POST, bounds, click, draw, message, rig, shell_window, teams, thread};

const WORKFLOWS: &str = "28:358f0194-6b0e-4dd3-af35-c24fe8a9ec87";
const REPLY: &str = "1760000300100";

/// A channel of `posts` and `replies` (each to [`POST`]), opened.
fn channel(posts: Vec<Message>, replies: Vec<Message>) -> (super::Rig, Entity<Shell>, &'static mut VisualTestContext) {
    let rig = rig();
    *rig.core.teams.lock().unwrap() = Some(teams());
    let own = posts.iter().map(|post| (post.id.clone(), post.id.clone()));
    let roots = own
        .chain(replies.iter().map(|reply| (reply.id.clone(), POST.to_owned())))
        .collect();
    let mut messages: Vec<Message> = posts.into_iter().chain(replies).collect();
    messages.sort_by_key(|message| std::cmp::Reverse(message.arrival_time));
    rig.core.messages.lock().unwrap().insert(CHANNEL.to_owned(), messages);
    rig.core.roots.lock().unwrap().insert(CHANNEL.to_owned(), roots);
    let (shell, cx) = shell_window(&rig, Arc::new(ViewTrace::off()));
    click(cx, "channel-row-1");
    (rig, shell, cx)
}

fn with_subject(mut post: Message, subject: &str) -> Message {
    post.properties = Some(json!({"subject": subject}).to_string());
    post
}

fn card_post(id: &str, card: &Value) -> Message {
    let activity = json!({"type": "message/card", "attachments": [
        {"contentType": "application/vnd.microsoft.card.adaptive", "content": card}
    ]});
    let b64 = STANDARD.encode(serde_json::to_vec(&activity).unwrap());
    let mut post = message(
        id,
        WORKFLOWS,
        &format!("<URIObject type=\"SWIFT.1\">Card<Swift b64=\"{b64}\"></Swift></URIObject>"),
    );
    post.message_type = "RichText/Media_Card".to_owned();
    post.sender_name = Some("Workflows".to_owned());
    post
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
}

/// Drags over all of `selector`, from its first line's start to its last line's end.
fn drag_over(cx: &mut VisualTestContext, selector: &str) {
    let drawn = bounds(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    drag(
        cx,
        drawn.origin + point(px(1.0), px(6.0)),
        point(drawn.right() - px(1.0), drawn.bottom() - px(6.0)),
    );
}

fn press(cx: &mut VisualTestContext, at: Point<Pixels>, clicks: usize) {
    for click_count in 1..=clicks {
        cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    }
    draw(cx);
}

/// What Ctrl+C puts on the clipboard; nothing when it copies nothing.
fn copied(cx: &mut VisualTestContext) -> String {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    cx.simulate_keystrokes("ctrl-c");
    draw(cx);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

/// Inside the bubble of `id`, past its padding.
fn drag_over_bubble(cx: &mut VisualTestContext, id: &str) {
    let drawn = bounds(cx, &format!("bubble-{id}")).unwrap_or_else(|| panic!("{id} is drawn"));
    drag(
        cx,
        drawn.origin + point(px(17.0), px(14.0)),
        point(drawn.right() - px(17.0), drawn.bottom() - px(14.0)),
    );
}

#[test]
fn a_drag_over_each_kind_of_a_post_s_text_copies_it() {
    for (content, text) in [
        ("<p>plain words</p>", "plain words"),
        ("<p>one</p><p>two <b>bold</b></p>", "one\ntwo bold"),
        ("<ul><li>first</li><li>second</li></ul>", "first\nsecond"),
        (
            "<p>see <a href=\"https://example.com/\">the link</a></p>",
            "see the link",
        ),
        (
            "<blockquote>quoted words</blockquote><p>after</p>",
            "quoted words\nafter",
        ),
    ] {
        let (_rig, _shell, cx) = channel(vec![message(POST, LAB_B, content)], vec![]);
        if content.contains("<ul>") || content.contains("<blockquote>") {
            let row = bounds(cx, &format!("bubble-{POST}")).unwrap();
            drag(
                cx,
                row.origin + point(px(60.0), px(22.0)),
                point(row.right() - px(17.0), row.bottom() - px(14.0)),
            );
            let copy = copied(cx);
            let (first, last) = copy.split_once('\n').unwrap_or_default();
            let (whole_first, whole_last) = text.split_once('\n').unwrap();
            assert!(!first.is_empty() && whole_first.ends_with(first), "{content}: {copy}");
            assert_eq!(last, whole_last, "{content}");
            continue;
        }
        drag_over_bubble(cx, POST);
        assert_eq!(copied(cx), text, "{content}");
        assert!(cx.opened_url().is_none());
    }
}

#[test]
fn the_text_of_a_reply_in_an_open_thread_is_selected_and_copied() {
    let (_rig, shell, cx) = channel(
        vec![message(POST, LAB_B, "<p>first post</p>")],
        vec![message(REPLY, LAB_C, "<p>a made-up reply</p>")],
    );
    click(cx, &format!("replies-{POST}"));
    assert!(thread(&shell, cx).is_some());
    drag_over_bubble(cx, REPLY);
    assert_eq!(copied(cx), "a made-up reply");
}

#[test]
fn a_post_s_subject_is_selected_by_a_drag_a_double_click_and_a_triple_click() {
    let post = with_subject(message(POST, LAB_B, "<p>body words</p>"), "Subject words");
    let (_rig, _shell, cx) = channel(vec![post], vec![]);
    let selector = format!("post-subject-{POST}");
    let at = bounds(cx, &selector).expect("the subject").origin + point(px(3.0), px(6.0));
    press(cx, at, 2);
    assert_eq!(copied(cx), "Subject");
    press(cx, at, 3);
    assert_eq!(copied(cx), "Subject words");
    // on into the text under it
    drag_over_bubble(cx, POST);
    assert_eq!(copied(cx), "Subject words\nbody words");
}

#[test]
fn a_card_s_text_is_selected_and_copied() {
    let card = json!({"type": "AdaptiveCard", "body": [
        {"type": "TextBlock", "text": "Made-up alert", "wrap": true},
        {"type": "FactSet", "facts": [{"title": "State", "value": "All good"}]},
        {"type": "Container", "items": [{"type": "TextBlock", "text": "Last line", "wrap": true}]}
    ]});
    let (_rig, _shell, cx) = channel(vec![card_post(POST, &card)], vec![]);
    let title = format!("card-{POST}-c0b0.");
    drag_over(cx, &title);
    assert_eq!(copied(cx), "Made-up alert");
    let from = bounds(cx, &title).unwrap().origin + point(px(1.0), px(6.0));
    let last = bounds(cx, &format!("card-{POST}-c0b2.")).unwrap();
    drag(cx, from, point(last.right() - px(1.0), last.bottom() - px(6.0)));
    assert_eq!(copied(cx), "Made-up alert\nState\nAll good\nLast line");
}

#[test]
fn a_drag_inside_one_cell_of_a_table_stays_in_its_column() {
    let table = "<p>a line over the table, wide enough that no cell wraps</p><table><tr><td>left</td><td>right</td></tr></table>";
    let (_rig, _shell, cx) = channel(vec![message(POST, LAB_B, table)], vec![]);
    for (cell, text) in [("rich-table-cell-0-0", "left"), ("rich-table-cell-0-1", "right")] {
        let drawn = bounds(cx, cell).unwrap();
        let line = drawn.top() + px(14.0);
        drag(
            cx,
            point(drawn.left() + px(9.0), line),
            point(drawn.right() - px(2.0), line),
        );
        assert_eq!(copied(cx), text);
    }
}

#[test]
fn a_code_block_in_a_post_is_selected_and_copied() {
    let (_rig, _shell, cx) = channel(vec![message(POST, LAB_B, "<pre>let x = 1;</pre>")], vec![]);
    let lines = bounds(cx, "rich-code-lines").expect("the code");
    let rem = cx.update(|window, _| window.rem_size());
    let y = lines.top() + rem + px(4.0);
    press(cx, point(lines.left() + rem * 3.15 + px(2.0), y), 3);
    assert_eq!(copied(cx), "let x = 1;");
}

#[test]
fn a_shift_click_extends_a_selection_and_one_over_two_posts_takes_both_whole() {
    let second = "1760000400000";
    let (_rig, _shell, cx) = channel(
        vec![
            with_subject(message(POST, LAB_B, "<p>body words</p>"), "Subject words"),
            message(second, LAB_C, "<p>second post</p>"),
        ],
        vec![],
    );
    let subject = bounds(cx, &format!("post-subject-{POST}")).unwrap();
    let body = bounds(cx, &format!("bubble-{POST}")).unwrap();
    press(cx, subject.origin + point(px(1.0), px(6.0)), 1);
    cx.simulate_click(
        point(body.right() - px(17.0), body.bottom() - px(14.0)),
        Modifiers::shift(),
    );
    draw(cx);
    assert_eq!(copied(cx), "Subject words\nbody words");
    let last = bounds(cx, &format!("bubble-{second}")).unwrap();
    drag(cx, subject.origin + point(px(30.0), px(6.0)), last.center());
    let copy = copied(cx);
    assert!(copy.contains("\nSubject words\nbody words\n \n["), "{copy}");
    assert!(copy.ends_with("\nsecond post\n "), "{copy}");
}

#[test]
fn a_right_click_on_a_selected_subject_offers_copy() {
    let post = with_subject(message(POST, LAB_B, "<p>body words</p>"), "Subject words");
    let (_rig, _shell, cx) = channel(vec![post], vec![]);
    let at = bounds(cx, &format!("post-subject-{POST}")).unwrap().origin + point(px(3.0), px(6.0));
    press(cx, at, 3);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    click(cx, "selection-copy");
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("Subject words")
    );
}

#[test]
fn a_drag_in_a_card_that_opens_a_link_selects_and_a_click_still_opens_it() {
    let card = json!({"type": "AdaptiveCard", "body": [{"type": "Container",
        "selectAction": {"type": "Action.OpenUrl", "url": "https://example.com/card"},
        "items": [{"type": "TextBlock", "text": "Open the item", "wrap": true}]}]});
    let (_rig, _shell, cx) = channel(vec![card_post(POST, &card)], vec![]);
    let text = format!("card-{POST}-c0b0.0.");
    drag_over(cx, &text);
    assert_eq!(copied(cx), "Open the item");
    assert!(cx.opened_url().is_none(), "a drag opens nothing");
    click(cx, &text);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/card"));
}

#[test]
fn a_card_s_shown_parts_alone_are_copied_in_their_order() {
    let card = json!({"type": "AdaptiveCard",
        "body": [
            {"type": "TextBlock", "text": "Hidden words", "isVisible": false},
            {"type": "ColumnSet", "columns": [
                {"type": "Column", "width": "stretch", "items": [{"type": "TextBlock", "text": "Left"}]},
                {"type": "Column", "width": "stretch", "items": [{"type": "TextBlock", "text": "Right"}]}
            ]},
            {"type": "RichTextBlock", "inlines": [{"type": "TextRun", "text": "Rich words"}]},
            {"type": "Table", "columns": [{"width": 1}], "rows": [{"type": "TableRow", "cells": [
                {"type": "TableCell", "items": [{"type": "TextBlock", "text": "Cell words"}]}]}]}
        ],
        "actions": [{"type": "Action.ShowCard", "title": "More", "card": {"type": "AdaptiveCard", "body": [
            {"type": "TextBlock", "text": "Opened words"}]}}]});
    let (_rig, _shell, cx) = channel(vec![card_post(POST, &card)], vec![]);
    click(cx, &format!("card-{POST}-c0a0"));
    let from = bounds(cx, &format!("card-{POST}-c0b1.0.0.")).unwrap();
    let to = bounds(cx, &format!("card-{POST}-c0a0cb0.")).expect("the opened card");
    drag(
        cx,
        from.origin + point(px(1.0), px(6.0)),
        point(to.right() - px(1.0), to.bottom() - px(6.0)),
    );
    assert_eq!(copied(cx), "Left\nRight\nRich words\nCell words\nOpened words");
    drag_over(cx, &format!("card-{POST}-c0b1.0.0."));
    assert_eq!(copied(cx), "Left");
}

#[test]
fn an_email_post_s_subject_and_text_are_selected_and_copied() {
    let rig = rig();
    let (_shell, cx) = super::email_channel(&rig);
    let at = bounds(cx, &format!("post-subject-{}", super::EMAIL)).unwrap();
    press(cx, at.origin + point(px(3.0), px(6.0)), 3);
    assert_eq!(copied(cx), "Made-up alert: memory use - test cluster");
}

#[test]
fn a_selection_back_into_one_card_post_copies_its_drawn_text_alone() {
    let card = json!({"type": "AdaptiveCard", "body": [
        {"type": "TextBlock", "text": "Made-up alert", "wrap": true},
        {"type": "TextBlock", "text": "Last line", "wrap": true}
    ]});
    let second = "1760000400000";
    let (_rig, _shell, cx) = channel(
        vec![card_post(POST, &card), message(second, LAB_C, "<p>second post</p>")],
        vec![],
    );
    let title = bounds(cx, &format!("card-{POST}-c0b0.")).unwrap();
    let into = bounds(cx, &format!("bubble-{second}")).unwrap().center();
    drag(cx, title.origin + point(px(1.0), px(6.0)), into);
    let last = bounds(cx, &format!("card-{POST}-c0b1.")).unwrap();
    cx.simulate_click(
        point(last.right() - px(1.0), last.bottom() - px(6.0)),
        Modifiers::shift(),
    );
    draw(cx);
    assert_eq!(copied(cx), "Made-up alert\nLast line");
}

#[test]
fn a_drag_past_the_end_of_a_cut_card_text_selects_all_of_it() {
    let long = "made-up words ".repeat(40);
    let long = long.trim_end();
    let card = json!({"type": "AdaptiveCard", "body": [{"type": "TextBlock", "text": long}]});
    let (_rig, _shell, cx) = channel(vec![card_post(POST, &card)], vec![]);
    drag_over(cx, &format!("card-{POST}-c0b0."));
    assert_eq!(copied(cx), long);
}

#[test]
fn a_double_click_on_the_ellipsis_of_a_cut_card_text_selects_all_of_it() {
    let long = "made-up words ".repeat(40) + "hidden";
    let card = json!({"type": "AdaptiveCard", "body": [{"type": "TextBlock", "text": long}]});
    let (_rig, _shell, cx) = channel(vec![card_post(POST, &card)], vec![]);
    let drawn = bounds(cx, &format!("card-{POST}-c0b0.")).unwrap();
    press(cx, point(drawn.right() - px(1.0), drawn.top() + px(6.0)), 2);
    assert_eq!(copied(cx), long);
}
