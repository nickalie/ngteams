//! A right click on a message opens Teams' context menu at the pointer, on GPUI's test context over the fake engine:
//! the quick reactions in a row, then the message's actions in Teams' order (Edit and Delete only on the account's
//! own), each doing what its row of "More options" does; Escape, a click outside or a row closes it, and the keys move
//! through it, and Escape gives them back. It stays in the window, and its open list does not move it when the list
//! fits beside it. A right click on a link or on selected text opens their menus instead; on a system line, nothing.
//! The messages and ids are made up.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Bounds, Entity, Modifiers, MouseButton, Pixels, Point, VisualTestContext, point, px, size};
use teams_core::Action;
use teams_ui::ViewTrace;
use teams_ui::chat_view::{ChatView, ChatViewEvent, MessageAction};
use teams_ui::settings::{BarItem, Settings};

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
    window_with(rig, Settings::default())
}

fn window_with(rig: &Rig, settings: Settings) -> (Entity<ChatView>, &'static mut VisualTestContext) {
    window_sized(rig, settings, 800.0)
}

fn window_sized(rig: &Rig, settings: Settings, width: f32) -> (Entity<ChatView>, &'static mut VisualTestContext) {
    let parts = parts::parts(rig, settings, Arc::new(ViewTrace::off()));
    let app: &'static mut gpui::TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (view, cx) = app.add_window_view(|window, cx| ChatView::new(parts, AB.to_owned(), window, cx));
    cx.simulate_resize(size(px(width), px(600.0)));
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

/// A right click on the text of message `id`, where [`select_word`] clicks; where it was.
fn right_click_text(cx: &mut VisualTestContext, id: &str) -> Point<Pixels> {
    let bubble = bounds(cx, &format!("bubble-{id}")).unwrap_or_else(|| panic!("bubble {id} is shown"));
    let at = point(bubble.left() + px(20.0), bubble.center().y);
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

/// A double click on a word of the bubble of message `id`, which selects it; where it was.
fn select_word(view: &Entity<ChatView>, cx: &mut VisualTestContext, id: &str) -> Point<Pixels> {
    let text = bounds(cx, &format!("bubble-{id}")).unwrap_or_else(|| panic!("bubble {id} is shown"));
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
    word
}

fn compose_focused(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).compose().read(cx).focused(window, cx))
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
    let word = select_word(&view, cx, "1");
    right_click(cx, word);
    assert!(shown(cx, "selection-menu"), "the selection's menu opens");
    assert_eq!(open(&view, cx), None, "the message's menu does not open");
}

#[test]
fn a_right_click_on_another_message_than_the_selected_text_opens_that_messages_menu() {
    let rig = three();
    let (view, cx) = window(&rig);
    select_word(&view, cx, "1");
    right_click_text(cx, "2");
    assert_eq!(open(&view, cx).as_deref(), Some("2"));
    assert!(!shown(cx, "selection-menu"), "the selection's menu does not open");
}

#[test]
fn escape_gives_the_focus_back_to_the_compose_box_and_a_click_outside_to_what_it_hit() {
    let rig = three();
    let (view, cx) = window(&rig);
    cx.update(|window, cx| {
        let compose = view.read(cx).compose().clone();
        compose.update(cx, |compose, cx| compose.focus(window, cx));
    });
    draw(cx);
    assert!(compose_focused(&view, cx));
    right_click_bubble(cx, "1");
    assert!(!compose_focused(&view, cx), "the keys are in the menu");
    press(cx, "escape");
    assert_eq!(open(&view, cx), None);
    assert!(compose_focused(&view, cx), "Escape gives the focus back");
    right_click_bubble(cx, "1");
    cx.simulate_click(point(px(400.0), px(20.0)), Modifiers::none());
    draw(cx);
    assert_eq!(open(&view, cx), None);
    // the click's own target takes the focus, as in Teams: here the message list, not the closed menu
    assert!(
        cx.update(|window, cx| view.read(cx).focus_handle().is_focused(window)),
        "the list the click hit has the focus"
    );
}

#[test]
fn a_right_click_on_a_system_line_opens_nothing() {
    let mut event = message("100", AB, "", NOON - MINUTE);
    event.message_type = "ThreadActivity/AddMember".to_owned();
    event.sender_name = None;
    event.content = format!(
        "<addmember><eventtime>1</eventtime><initiator>{LAB_A}</initiator><target>{LAB_B}</target></addmember>"
    );
    let rig = rig_with(vec![event, message("1", LAB_B, "<p>theirs, made up</p>", NOON)]);
    let (view, cx) = window(&rig);
    let line = bounds(cx, "message-100").expect("the system line is drawn");
    right_click(cx, line.center());
    assert_eq!(open(&view, cx), None);
    assert!(!shown(cx, "message-menu"));
}

#[test]
fn the_translation_list_translates_with_translate_on_the_bar_and_does_not_move_the_menu() {
    let rig = three();
    let mut settings = Settings::default();
    settings.show_bar_item(LAB_A, BarItem::Translate, true);
    let (view, cx) = window_with(&rig, settings);
    right_click_bubble(cx, "1");
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    assert_eq!(view.read_with(cx, |view, _| view.message_side_list_bounds()), None);
    click(cx, "action-translation");
    draw(cx);
    let list = bounds(cx, "message-translation-menu").expect("the list is drawn");
    assert_eq!(
        view.read_with(cx, |view, _| view.message_side_list_bounds()),
        Some(list),
        "the view says where the list is drawn"
    );
    let translate = bounds(cx, "action-translate").expect("the list offers Translate: the bar is hidden");
    assert!(list.contains(&translate.center()));
    assert_eq!(bounds(cx, "message-menu"), Some(menu), "the menu keeps its place");
    assert!(
        list.left() >= menu.right(),
        "the list is on the menu's right: {list:?} {menu:?}"
    );
}

#[test]
fn the_translation_list_of_an_own_message_at_the_right_edge_opens_on_the_menus_left() {
    let rig = three();
    let mut settings = Settings::default();
    settings.show_bar_item(LAB_A, BarItem::Translate, true);
    let (_, cx) = window_with(&rig, settings);
    let bubble = bounds(cx, "bubble-2").expect("bubble 2 is shown");
    right_click(cx, point(bubble.right() - px(4.0), bubble.center().y));
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    click(cx, "action-translation");
    let list = bounds(cx, "message-translation-menu").expect("the list is drawn");
    assert_eq!(bounds(cx, "message-menu"), Some(menu), "the menu keeps its place");
    assert!(
        list.right() <= menu.left(),
        "the list is on the menu's left: {list:?} {menu:?}"
    );
}

#[test]
fn a_list_with_no_space_beside_the_menu_goes_in_one_row_with_it_and_the_menu_moves() {
    let rig = three();
    let mut settings = Settings::default();
    settings.show_bar_item(LAB_A, BarItem::Translate, true);
    let (view, cx) = window_sized(&rig, settings, 500.0);
    let at = right_click_bubble(cx, "1");
    let before = bounds(cx, "message-menu").expect("the menu is drawn");
    assert!(
        before.left() >= at.x - px(1.0),
        "the menu opens at the pointer: {before:?} {at:?}"
    );
    click(cx, "action-translation");
    draw(cx);
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    let list = bounds(cx, "message-translation-menu").expect("the list is drawn");
    assert!(
        menu.left() < before.left(),
        "the row moves the menu: {menu:?} {before:?}"
    );
    assert!(
        list.left() >= menu.right() && list.left() - menu.right() <= px(8.0),
        "the list is next to the menu in its row: {list:?} {menu:?}"
    );
    assert!(list.right() <= px(500.0), "the list stays in the window: {list:?}");
    assert_eq!(
        view.read_with(cx, |view, _| view.message_side_list_bounds()),
        Some(list),
        "the view says where the list in the row is drawn"
    );
}

#[test]
fn with_client_decorations_the_list_does_not_cover_the_menu_near_the_right_edge() {
    let long = "theirs, made up, a long made-up message that goes across most of the chat";
    let rig = rig_with(vec![message("1", LAB_B, &format!("<p>{long}</p>"), NOON)]);
    let mut settings = Settings::default();
    settings.show_bar_item(LAB_A, BarItem::Translate, true);
    let (_, cx) = window_sized(&rig, settings, 650.0);
    cx.update(|window, _| window.set_client_inset(px(20.0)));
    draw(cx);
    let bubble = bounds(cx, "bubble-1").expect("bubble 1 is shown");
    // in the strip where the menu flips only because of the 20 px shadow
    let at = point(px(436.0), bubble.top() + px(4.0));
    assert!(bubble.contains(&at), "the click is on the bubble: {bubble:?}");
    right_click(cx, at);
    click(cx, "action-translation");
    draw(cx);
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    let list = bounds(cx, "message-translation-menu").expect("the list is drawn");
    assert!(
        list.left() >= menu.right() || list.right() <= menu.left(),
        "the list does not cover the menu: {list:?} {menu:?}"
    );
    assert!(list.right() <= px(630.0), "the list stays out of the shadow: {list:?}");
}

#[test]
fn the_flip_of_the_menu_counts_its_border_so_the_list_does_not_cover_it() {
    let long = "theirs, made up, a long made-up message that goes across most of the chat";
    let rig = rig_with(vec![message("1", LAB_B, &format!("<p>{long}</p>"), NOON)]);
    let mut settings = Settings::default();
    settings.show_bar_item(LAB_A, BarItem::Translate, true);
    let (_, cx) = window_sized(&rig, settings, 600.0);
    let bubble = bounds(cx, "bubble-1").expect("bubble 1 is shown");
    // the 200 px panel flips here only because of its 1 px border
    let at = point(px(401.0), bubble.top() + px(4.0));
    assert!(bubble.contains(&at), "the click is on the bubble: {bubble:?}");
    right_click(cx, at);
    click(cx, "action-translation");
    draw(cx);
    let menu = bounds(cx, "message-menu").expect("the menu is drawn");
    let list = bounds(cx, "message-translation-menu").expect("the list is drawn");
    assert!(
        list.left() >= menu.right() || list.right() <= menu.left(),
        "the list does not cover the menu: {list:?} {menu:?}"
    );
}

/// A left drag from `from` to past the right of the message's text; where the selection starts then.
fn drag_start(view: &Entity<ChatView>, cx: &mut VisualTestContext, from: Point<Pixels>, past: Pixels) -> Option<usize> {
    cx.update(|_, cx| view.read(cx).text_selection().clear());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let to = point(past, from.y);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    cx.update(|_, cx| view.read(cx).text_selection().range().map(|(start, _)| start.offset))
}

#[test]
fn a_right_click_on_the_character_before_the_selection_opens_the_messages_menu() {
    let rig = three();
    let (view, cx) = window(&rig);
    let bubble = bounds(cx, "bubble-1").expect("bubble 1 is shown");
    let y = bubble.center().y;
    // the first spot whose nearest gap is after the first character: still on that character
    let at = (0..120_u8)
        .map(|step| point(bubble.left() + px(f32::from(step) * 0.5), y))
        .find(|from| drag_start(&view, cx, *from, bubble.right() + px(40.0)) == Some(1))
        .expect("a drag selects from the second character");
    right_click(cx, at);
    assert!(!shown(cx, "selection-menu"), "the selection's menu does not open");
    assert_eq!(open(&view, cx).as_deref(), Some("1"));
}
