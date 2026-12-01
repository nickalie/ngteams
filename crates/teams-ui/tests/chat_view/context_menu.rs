//! A right click on a message opens Teams' context menu at the pointer, on GPUI's test context over the fake engine:
//! the quick reactions in a row, then the message's actions in Teams' order (Edit and Delete only on the account's
//! own), each doing what its row of "More options" does; Escape, a click outside or a row closes it, and the keys move
//! through it. It stays in the window. A right click on a link or on selected text opens their menus instead. The
//! messages and ids are made up.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Bounds, Entity, Modifiers, MouseButton, Pixels, Point, VisualTestContext, point, px, size};
use teams_core::Action;
use teams_ui::ViewTrace;
use teams_ui::chat_view::{ChatView, ChatViewEvent, MessageAction};
use teams_ui::settings::Settings;

use super::common::{LAB_A, LAB_B, Rig};
use super::{AB, MINUTE, NOON, draw, message, parts, rig_with};

/// The made-up link of message "3".
const LINK: &str = "https://example.test/made-up";

/// A chat of someone else's message ("1"), the account's own ("2") and someone else's link ("3").
fn three() -> Rig {
    rig_with(vec![
        message("1", LAB_B, "<p>theirs, made up</p>", NOON),
        message("2", LAB_A, "<p>mine, made up</p>", NOON + MINUTE),
        message(
            "3",
            LAB_B,
            &format!("<p><a href=\"{LINK}\">{LINK}</a></p>"),
            NOON + 2 * MINUTE,
        ),
    ])
}

fn window(rig: &Rig) -> (Entity<ChatView>, &'static mut VisualTestContext) {
    let parts = parts::parts(rig, Settings::default(), Arc::new(ViewTrace::off()));
    let app: &'static mut gpui::TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (view, cx) = app.add_window_view(|window, cx| ChatView::new(parts, AB.to_owned(), window, cx));
    cx.simulate_resize(size(px(800.0), px(600.0)));
    draw(cx);
    (view, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}

fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
    bounds(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let at = bounds(cx, selector).unwrap_or_else(|| panic!("{selector} is shown"));
    cx.simulate_click(at.center(), Modifiers::none());
    draw(cx);
}

fn right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    draw(cx);
}

/// A right click on the bubble of message `id`, a little in from its left edge; where it was.
fn right_click_bubble(cx: &mut VisualTestContext, id: &str) -> Point<Pixels> {
    let bubble = bounds(cx, &format!("bubble-{id}")).unwrap_or_else(|| panic!("bubble {id} is shown"));
    let at = point(bubble.left() + px(4.0), bubble.center().y);
    right_click(cx, at);
    at
}

/// A key down and up: a focused row's click comes on the key's release.
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    draw(cx);
}

fn open(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| view.read(cx).options().map(str::to_owned))
}

/// The actions the view tells from now on.
fn told(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> Rc<RefCell<Vec<(MessageAction, String)>>> {
    let told: Rc<RefCell<Vec<(MessageAction, String)>>> = Rc::default();
    let seen = Rc::clone(&told);
    cx.update(|_, cx| {
        cx.subscribe(view, move |_, event: &ChatViewEvent, _| {
            if let ChatViewEvent::Action { action, message } = event {
                seen.borrow_mut().push((*action, message.clone()));
            }
        })
        .detach();
    });
    told
}

fn reactions(rig: &Rig) -> Vec<(String, String)> {
    rig.core
        .actions
        .lock()
        .unwrap()
        .iter()
        .filter_map(|action| match action {
            Action::React { message_id, key, .. } => Some((message_id.clone(), key.clone())),
            _ => None,
        })
        .collect()
}

/// Each of `selectors` is drawn under the one before it.
fn in_order(cx: &mut VisualTestContext, selectors: &[&str]) {
    let rows: Vec<Bounds<Pixels>> = selectors
        .iter()
        .map(|selector| bounds(cx, selector).unwrap_or_else(|| panic!("{selector} is in the menu")))
        .collect();
    for (pair, names) in rows.windows(2).zip(selectors.windows(2)) {
        assert!(pair[0].bottom() <= pair[1].top(), "{} over {}", names[0], names[1]);
    }
}

#[test]
fn a_right_click_on_someone_elses_message_opens_teams_menu_at_the_pointer() {
    let rig = three();
    let (view, cx) = window(&rig);
    let told = told(&view, cx);
    let at = right_click_bubble(cx, "1");
    assert_eq!(open(&view, cx).as_deref(), Some("1"));
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    assert!(
        (menu.left() - at.x).abs() < px(1.0) && (menu.top() - at.y).abs() < px(8.0),
        "at the pointer {at:?}: {menu:?}"
    );
    for key in ["like", "heart", "laugh", "surprised", "more"] {
        assert!(shown(cx, &format!("menu-react-{key}")), "{key} in the reactions' row");
    }
    in_order(
        cx,
        &[
            "message-menu-reactions",
            "action-reply",
            "action-copy",
            "action-mark-unread",
        ],
    );
    // Teams hides the hover bar while the menu is open, also with the pointer on the message
    assert!(!shown(cx, "message-actions"), "no hover bar under the menu");
    for hidden in ["action-edit", "action-delete", "action-customize", "action-react"] {
        assert!(!shown(cx, hidden), "{hidden} is not offered on someone else's message");
    }
    click(cx, "action-reply");
    assert_eq!(*told.borrow(), [(MessageAction::Reply, "1".to_owned())]);
    assert_eq!(open(&view, cx), None, "a row closes the menu");
}

#[test]
fn the_accounts_own_message_offers_edit_and_delete_and_a_reaction_closes_the_menu() {
    let rig = three();
    let (view, cx) = window(&rig);
    let told = told(&view, cx);
    right_click_bubble(cx, "2");
    in_order(
        cx,
        &[
            "message-menu-reactions",
            "action-reply",
            "action-edit",
            "action-copy",
            "action-delete",
            "action-mark-unread",
        ],
    );
    click(cx, "menu-react-heart");
    assert_eq!(reactions(&rig), [("2".to_owned(), "heart".to_owned())]);
    assert_eq!(open(&view, cx), None);
    right_click_bubble(cx, "2");
    click(cx, "action-edit");
    assert_eq!(*told.borrow(), [(MessageAction::Edit, "2".to_owned())]);
    // "More reactions" opens every reaction, as React does
    right_click_bubble(cx, "2");
    click(cx, "menu-react-more");
    assert!(cx.update(|_, cx| view.read(cx).more_reactions().is_some()));
}

#[test]
fn escape_or_a_click_outside_closes_the_menu_and_the_keys_move_through_it() {
    let rig = three();
    let (view, cx) = window(&rig);
    right_click_bubble(cx, "1");
    press(cx, "escape");
    assert_eq!(open(&view, cx), None, "Escape closes it");
    right_click_bubble(cx, "1");
    cx.simulate_click(point(px(400.0), px(20.0)), Modifiers::none());
    draw(cx);
    assert_eq!(open(&view, cx), None, "a click outside closes it");
    // the keys are in it: Down goes to its first row, the first quick reaction, and Enter picks it
    right_click_bubble(cx, "1");
    press(cx, "down");
    press(cx, "enter");
    assert_eq!(reactions(&rig), [("1".to_owned(), "like".to_owned())]);
    assert_eq!(open(&view, cx), None);
}

#[test]
fn near_the_windows_corner_the_menu_opens_on_the_other_side_of_the_pointer_and_stays_in_the_window() {
    let rig = three();
    let (_, cx) = window(&rig);
    let bubble = bounds(cx, "bubble-2").unwrap();
    let at = point(bubble.right() - px(4.0), bubble.center().y);
    right_click(cx, at);
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    assert!(menu.right() <= at.x + px(1.0), "left of the pointer: {menu:?} {at:?}");
    assert!(menu.bottom() <= at.y + px(1.0), "over the pointer: {menu:?} {at:?}");
    assert!(
        menu.left() >= px(0.0) && menu.top() >= px(0.0),
        "in the window: {menu:?}"
    );
}

#[test]
fn a_right_click_on_a_link_or_on_selected_text_opens_their_menu_and_not_the_messages() {
    let rig = three();
    let (view, cx) = window(&rig);
    let bubble = bounds(cx, "bubble-3").unwrap();
    let on_link = point(bubble.left() + px(30.0), bubble.center().y);
    right_click(cx, on_link);
    assert_eq!(
        cx.update(|window, cx| teams_ui::selection::link_menu(window, cx))
            .as_deref(),
        Some(LINK)
    );
    assert_eq!(open(&view, cx), None, "the message's menu does not open");
    // Teams' order: open, then copy
    in_order(cx, &["link-menu-open", "link-menu-copy"]);
    press(cx, "escape");
    cx.simulate_click(point(px(400.0), px(20.0)), Modifiers::none());
    draw(cx);
    // a word of message 1 selected, then a right click on it: "Copy"
    let text = bounds(cx, "bubble-1").unwrap();
    let word = point(text.left() + px(20.0), text.center().y);
    cx.simulate_mouse_down(word, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(word, MouseButton::Left, Modifiers::none());
    cx.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: word,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_mouse_up(word, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(
        !cx.update(|_, cx| view.read(cx).text_selection().is_empty()),
        "a word is selected"
    );
    right_click(cx, word);
    assert!(shown(cx, "selection-menu"), "the selection's menu opens");
    assert_eq!(open(&view, cx), None, "the message's menu does not open");
}
