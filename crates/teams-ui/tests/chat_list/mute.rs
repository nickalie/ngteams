//! A chat muted and unmuted (`teams_ui::chat_list`, `docs/protocol/chat.md`, "Mute"): the row's "More chat options"
//! and the chat header's "..." offer "Mute" on a chat that notifies and "Unmute" on a muted one; a muted chat shows a
//! crossed-out bell in its avatar's place, in the list and in the header. The chats are the made-up ones of the list's
//! other tests.

use gpui::{Entity, Modifiers, VisualTestContext};
use teams_core::Action;
use teams_ui::chat_list::{MUTE, UNMUTE};
use teams_ui::shell::Shell;

use super::common::Rig;
use super::{AB, GROUP, NOTES, drawn, list_of, seeded, shell_window};

fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn row_of(shell: &Entity<Shell>, cx: &mut VisualTestContext, id: &str) -> &'static str {
    let list = list_of(shell, cx);
    let at = cx
        .update(|_, cx| list.read(cx).rows().iter().position(|row| row.id == id))
        .expect("the chat is listed");
    selector(format!("chat-row-{at}"))
}

fn mutes(rig: &Rig) -> Vec<Action> {
    rig.core
        .actions
        .lock()
        .unwrap()
        .iter()
        .filter(|action| matches!(action, Action::MuteChat { .. }))
        .cloned()
        .collect()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    assert!(drawn(cx, selector), "{selector} drawn");
    let bounds = cx.debug_bounds(selector).unwrap();
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Points at the row `row` and clicks its "...".
fn row_more(cx: &mut VisualTestContext, row: &'static str) {
    let bounds = cx.debug_bounds(row).unwrap_or_else(|| panic!("{row} drawn"));
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    cx.run_until_parked();
    click(cx, selector(format!("{row}-more")));
}

fn mute(conversation: &str, muted: bool) -> Action {
    Action::MuteChat {
        conversation: conversation.to_owned(),
        muted,
    }
}

#[test]
fn a_chat_that_notifies_is_muted_and_a_muted_one_unmuted_from_its_rows_menu() {
    let rig = seeded();
    rig.core.listing.lock().unwrap().muted = vec![GROUP.to_owned()];
    let (shell, cx) = shell_window(&rig);
    let list = list_of(&shell, cx);
    let muted = |cx: &mut VisualTestContext, id: &str| cx.update(|_, cx| list.read(cx).row(id).map(|row| row.muted));
    assert_eq!((muted(cx, AB), muted(cx, GROUP)), (Some(false), Some(true)));
    let (ab, group) = (row_of(&shell, cx, AB), row_of(&shell, cx, GROUP));
    row_more(cx, ab);
    assert!(!drawn(cx, "chat-row-unmute"), "a chat that notifies offers no Unmute");
    click(cx, "chat-row-mute");
    assert_eq!(mutes(&rig), [mute(AB, true)]);
    assert_eq!(
        cx.update(|_, cx| list.read(cx).row_menu_open().map(str::to_owned)),
        None
    );
    row_more(cx, group);
    assert!(!drawn(cx, "chat-row-mute"), "a muted chat offers no Mute");
    click(cx, "chat-row-unmute");
    assert_eq!(mutes(&rig), [mute(AB, true), mute(GROUP, false)]);
    assert_eq!((MUTE, UNMUTE), ("Mute", "Unmute"));
}

#[test]
fn a_muted_chat_shows_a_crossed_out_bell_in_the_list_and_its_header_whose_menu_unmutes_it() {
    let rig = seeded();
    rig.core.listing.lock().unwrap().muted = vec![AB.to_owned()];
    let (shell, cx) = shell_window(&rig);
    assert!(drawn(cx, "avatar-muted"), "the row's bell");
    let row = row_of(&shell, cx, AB);
    click(cx, row);
    assert!(drawn(cx, "chat-header-avatar-muted"), "the header's bell");
    click(cx, "chat-header-more");
    assert!(
        drawn(cx, "chat-header-mark-unread"),
        "the header's menu marks too, as Teams' does"
    );
    assert!(!drawn(cx, "chat-header-mute"));
    click(cx, "chat-header-unmute");
    assert_eq!(mutes(&rig), [mute(AB, false)]);
}

#[test]
fn the_header_menu_mutes_a_chat_that_notifies_and_its_avatar_stays_until_the_engine_says() {
    let rig = seeded();
    let (shell, cx) = shell_window(&rig);
    assert!(!drawn(cx, "avatar-muted"));
    let row = row_of(&shell, cx, GROUP);
    click(cx, row);
    click(cx, "chat-header-more");
    click(cx, "chat-header-mute");
    assert_eq!(mutes(&rig), [mute(GROUP, true)]);
    assert!(!drawn(cx, "chat-header-avatar-muted"), "muted once the engine tells it");
}

#[test]
fn tab_and_shift_tab_close_the_header_menu_and_go_on_from_where_the_keys_were() {
    let rig = seeded();
    let (shell, cx) = shell_window(&rig);
    let row = row_of(&shell, cx, GROUP);
    click(cx, row);
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    for key in ["tab", "shift-tab"] {
        let opener = focused(cx).expect("the row has the keys");
        click(cx, "chat-header-more");
        assert!(drawn(cx, "chat-header-mute"), "the header's menu opens");
        cx.simulate_keystrokes(key);
        assert!(!drawn(cx, "chat-header-mute"), "{key} closes it");
        let left = focused(cx);
        cx.update(|window, cx| opener.focus(window, cx));
        cx.simulate_keystrokes(key);
        assert_eq!(left, focused(cx), "{key} goes where it goes from the opener");
        cx.update(|window, cx| opener.focus(window, cx));
    }
}

#[test]
fn the_notes_offer_no_mute_as_the_engine_mutes_only_chats() {
    let rig = seeded();
    rig.core.listing.lock().unwrap().favorites = Some(vec![NOTES.to_owned()]);
    let (_shell, cx) = shell_window(&rig);
    row_more(cx, "favorite-row-0");
    assert!(drawn(cx, "chat-row-mark-unread"), "the menu is open");
    assert!(!drawn(cx, "chat-row-mute") && !drawn(cx, "chat-row-unmute"));
    cx.simulate_keystrokes("escape");
    click(cx, "favorite-row-0");
    click(cx, "chat-header-more");
    assert!(drawn(cx, "chat-header-mark-unread"), "the header's menu is open");
    assert!(!drawn(cx, "chat-header-mute") && !drawn(cx, "chat-header-unmute"));
}

#[test]
fn a_read_only_app_offers_no_mute() {
    let rig = seeded();
    *rig.core.read_only.lock().unwrap() = true;
    let (shell, cx) = shell_window(&rig);
    let row = row_of(&shell, cx, AB);
    click(cx, row);
    assert!(!drawn(cx, "chat-header-more"));
}

#[test]
fn a_muted_chat_with_unread_messages_is_left_out_of_the_rail_s_count() {
    let rig = seeded();
    rig.core.unread.lock().unwrap().insert(AB.to_owned(), 2);
    rig.core.unread.lock().unwrap().insert(GROUP.to_owned(), 3);
    rig.core.listing.lock().unwrap().muted = vec![GROUP.to_owned()];
    let (shell, cx) = shell_window(&rig);
    let list = list_of(&shell, cx);
    assert_eq!(
        cx.update(|_, cx| list.read(cx).unread_chats()),
        1,
        "only the chat that notifies"
    );
    assert_eq!(cx.update(|_, cx| shell.read(cx).unread_chats()), 1);
    assert_eq!(
        cx.update(|_, cx| list.read(cx).row(GROUP).map(|row| (row.unread, row.muted))),
        Some((3, true)),
        "still unread"
    );
}
