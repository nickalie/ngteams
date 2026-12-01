//! Find in chat on GPUI's test context, over the fake engine (`common`, whose store search plays the store's on the
//! messages it holds): Ctrl+F in an open chat opens the pane beside it with the keyboard in its box; Enter searches
//! that chat only, the newest first, with the sender, the time and the matched text; the older hits come as the list
//! reaches its end; a click or Enter on a result goes to the message in the chat; Up and Down move through the
//! results; Escape and Close close the pane; the empty, "no results" and failed states; a channel's hit opens its
//! thread. Every id, name and text is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

pub mod common;
#[expect(dead_code, reason = "this test uses part of the fake tool")]
#[path = "support/fake_translator.rs"]
mod fake_translator;
#[path = "common/parts.rs"]
mod parts;

use std::sync::Arc;

use common::{LAB_A, LAB_B, Rig, Written};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use teams_core::Action;
use teams_store::{ChannelKind, Conversation, ConversationKind, Member, Message, Team, TeamChannel};
use teams_ui::ViewTrace;
use teams_ui::chat_find::{ChatFind, Found, PLACEHOLDER};
use teams_ui::chat_view::ChatView;
use teams_ui::search::{MAX_HITS, YOU};
use teams_ui::settings::Settings;
use teams_ui::shell::{Main, Shell};

const LAB_C: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const TRIO: &str = "19:0000000000000000000000000000trio@thread.v2";
const CHANNEL: &str = "19:channel0001@thread.tacv2";
/// 2026-01-01T12:00:00Z, ms.
const NOON: i64 = 1_767_268_800_000;
const MINUTE: i64 = 60_000;
/// The a–b chat's messages about the zeppelin: more than one page of hits.
const ZEPPELINS: usize = MAX_HITS + 10;

fn chat(id: &str, kind: ConversationKind, topic: Option<&str>, last: i64) -> Conversation {
    Conversation {
        id: id.to_owned(),
        kind,
        topic: topic.map(str::to_owned),
        version: 1,
        last_activity: Some(last),
    }
}

fn message(conversation: &str, id: &str, sender: &str, content: &str, at: i64) -> Message {
    Message {
        conversation_id: conversation.to_owned(),
        id: id.to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(sender.to_owned()),
        sender_name: None,
        message_type: "RichText/Html".to_owned(),
        content: content.to_owned(),
        properties: None,
        arrival_time: at,
        compose_time: Some(at),
        edit_time: None,
        delete_time: None,
    }
}

/// a's store: the a–b chat, [`ZEPPELINS`] messages from b about the zeppelin a minute apart up to `NOON` (ids 1 up),
/// then a's own "a balloon"; the trio with c's zeppelin; a team's channel with a post and a reply about the zeppelin.
fn seeded() -> Rig {
    let rig = Rig::start();
    let core = &rig.core;
    core.conversations.lock().unwrap().extend([
        chat(AB, ConversationKind::OneToOne, None, NOON + MINUTE),
        chat(TRIO, ConversationKind::Group, Some("Lab trio"), NOON + 2 * MINUTE),
        chat(CHANNEL, ConversationKind::Channel, Some("General"), NOON + 3 * MINUTE),
    ]);
    let mut ab: Vec<Message> = (1..=ZEPPELINS)
        .map(|n| {
            let back = i64::try_from(ZEPPELINS - n).unwrap();
            message(
                AB,
                &n.to_string(),
                LAB_B,
                &format!("<p>zeppelin number {n}</p>"),
                NOON - back * MINUTE,
            )
        })
        .collect();
    ab.push(message(AB, "9001", LAB_A, "<p>a balloon from me</p>", NOON + MINUTE));
    let mut messages = core.messages.lock().unwrap();
    messages.insert(AB.to_owned(), ab);
    messages.insert(
        TRIO.to_owned(),
        vec![message(
            TRIO,
            "9002",
            LAB_C,
            "<p>a zeppelin in the trio</p>",
            NOON + 2 * MINUTE,
        )],
    );
    messages.insert(
        CHANNEL.to_owned(),
        vec![
            message(CHANNEL, "9003", LAB_B, "<p>zeppelin post</p>", NOON + 3 * MINUTE),
            message(CHANNEL, "9004", LAB_A, "<p>zeppelin reply</p>", NOON + 4 * MINUTE),
        ],
    );
    drop(messages);
    core.roots.lock().unwrap().insert(
        CHANNEL.to_owned(),
        vec![
            ("9003".to_owned(), "9003".to_owned()),
            ("9004".to_owned(), "9003".to_owned()),
        ],
    );
    let mut stored = core.members.lock().unwrap();
    stored.insert(AB.to_owned(), vec![Member::new(LAB_A, None), Member::new(LAB_B, None)]);
    stored.insert(
        TRIO.to_owned(),
        [LAB_A, LAB_B, LAB_C].iter().map(|mri| Member::new(mri, None)).collect(),
    );
    drop(stored);
    let mut names = core.names.lock().unwrap();
    names.insert(LAB_B.to_owned(), "Lab Bee".to_owned());
    names.insert(LAB_C.to_owned(), "Lab Sea".to_owned());
    drop(names);
    rig.cx.update(teams_ui::window::init);
    rig
}

fn team(rig: &Rig) {
    *rig.core.teams.lock().unwrap() = Some(vec![Team {
        id: CHANNEL.to_owned(),
        name: "Lab rocket".to_owned(),
        archived: false,
        group_id: None,
        mailbox: None,
        owner: false,
        can_add_channel: false,
        can_add_private_channel: false,
        about: teams_store::TeamAbout::default(),
        channels: vec![TeamChannel {
            id: CHANNEL.to_owned(),
            name: "Release notes".to_owned(),
            general: true,
            kind: ChannelKind::Standard,
            about: teams_store::ChannelAbout::default(),
            shown: true,
        }],
    }]);
}

fn trace() -> (Arc<ViewTrace>, Written) {
    let written = Written::default();
    (Arc::new(ViewTrace::new(written.clone())), written)
}

/// Draws the window and lets what it started run.
fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    cx.run_until_parked();
}

/// The shell in a 1200×700 window of its own, `chat` open.
fn shell_on(rig: &Rig, trace: Arc<ViewTrace>, chat: &str) -> (Entity<Shell>, &'static mut VisualTestContext) {
    let parts = parts::parts(rig, Settings::default(), trace);
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (shell, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    cx.simulate_resize(size(px(1200.0), px(700.0)));
    draw(cx);
    let chat = chat.to_owned();
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_chat(chat, window, cx)));
    draw(cx);
    (shell, cx)
}

fn pane(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Entity<ChatFind>> {
    cx.update(|_, cx| shell.read(cx).chat_find().cloned())
}

fn open_find(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Entity<ChatFind> {
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    pane(shell, cx).expect("Ctrl+F opens Find in chat")
}

/// Ctrl+F, `query` typed, Enter.
fn find_for(shell: &Entity<Shell>, cx: &mut VisualTestContext, query: &str) -> Entity<ChatFind> {
    let find = open_find(shell, cx);
    cx.simulate_input(query);
    cx.simulate_keystrokes("enter");
    draw(cx);
    find
}

/// The hits shown: (message, sender, snippet).
fn hits(find: &Entity<ChatFind>, cx: &mut VisualTestContext) -> Vec<(String, String, String)> {
    cx.update(|_, cx| {
        find.read(cx)
            .hits()
            .iter()
            .map(|hit| {
                (
                    hit.target.message.clone(),
                    hit.sender.to_string(),
                    hit.snippet.to_string(),
                )
            })
            .collect()
    })
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let drawn = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(drawn.center(), Modifiers::none());
    draw(cx);
}

fn chat_view(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Entity<ChatView> {
    cx.update(|_, cx| shell.read(cx).chat().cloned())
        .expect("a chat is open")
}

/// The chat is open at `message`: held and selected.
fn opened_at(shell: &Entity<Shell>, cx: &mut VisualTestContext, message: &str) {
    assert_eq!(
        cx.update(|_, cx| shell.read(cx).main().clone()),
        Main::Chat(AB.to_owned())
    );
    let view = chat_view(shell, cx);
    cx.update(|_, cx| {
        let view = view.read(cx);
        assert!(view.message_items().any(|item| item.id == message), "{message} is held");
        assert_eq!(view.selected(), Some(message), "and selected");
    });
}

fn changes(written: &Written, change: &str) -> Vec<serde_json::Value> {
    written
        .lines()
        .into_iter()
        .filter(|line| line["view"] == "chat-find" && line["change"] == change)
        .collect()
}

#[test]
fn ctrl_f_in_a_chat_opens_find_in_chat_beside_it_with_the_keyboard_in_its_box() {
    let rig = seeded();
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    assert!(cx.debug_bounds("chat-find").is_none(), "closed at first");
    let find = open_find(&shell, cx);
    cx.update(|window, cx| {
        let find = find.read(cx);
        assert_eq!(find.conversation(), AB);
        assert_eq!(find.title(), "Find in chat");
        assert_eq!(find.found(), &Found::Nothing);
        assert!(find.holds_focus(window, cx), "the box has the keyboard");
    });
    let drawn = cx.debug_bounds("chat-find").expect("the pane is drawn");
    let conversation = cx.debug_bounds("chat-header").expect("the chat is still drawn");
    assert!(
        drawn.left() >= conversation.right(),
        "beside the conversation, at its right"
    );
    assert!(cx.debug_bounds("chat-find-state").is_some(), "a hint before a search");
    assert!(
        rig.core.searches.lock().unwrap().is_empty(),
        "nothing searched before Enter"
    );
    assert_eq!(changes(&written, "opened")[0]["conversation"], AB);
    assert_eq!(PLACEHOLDER, "Search for messages");
    // Ctrl+F again keeps the pane and gives its box the keyboard back
    let view = chat_view(&shell, cx);
    cx.update(|window, cx| {
        let handle = view.read(cx).focus_handle().clone();
        handle.focus(window, cx);
    });
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    assert_eq!(pane(&shell, cx), Some(find.clone()));
    assert!(cx.update(|window, cx| find.read(cx).holds_focus(window, cx)));
}

#[test]
fn ctrl_f_with_no_conversation_shown_opens_nothing() {
    let rig = seeded();
    let parts = parts::parts(&rig, Settings::default(), Arc::new(ViewTrace::off()));
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (shell, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    draw(cx);
    cx.simulate_keystrokes("ctrl-f");
    draw(cx);
    assert!(pane(&shell, cx).is_none());
}

#[test]
fn enter_searches_this_chat_only_the_newest_first_with_the_sender_and_the_marked_text() {
    let rig = seeded();
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    let find = find_for(&shell, cx, "zeppelin");
    let shown = hits(&find, cx);
    assert_eq!(shown.len(), MAX_HITS, "a page of hits");
    assert_eq!(shown[0].0, ZEPPELINS.to_string(), "the newest first");
    assert!(
        shown.iter().all(|(id, _, _)| id != "9002"),
        "the trio's message left out"
    );
    assert_eq!(shown[0].1, "Lab Bee");
    assert_eq!(shown[0].2, format!("<p>zeppelin number {ZEPPELINS}</p>"));
    let first = cx.update(|_, cx| find.read(cx).hits()[0].clone());
    assert_eq!(
        &first.snippet[first.matched[0].clone()],
        "zeppelin",
        "the matched term marked"
    );
    assert!(cx.debug_bounds("chat-find-result-0").is_some());
    assert_eq!(changes(&written, "shown").len(), 1);
    assert!(!written.text().contains("zeppelin"), "no query or text in the trace");
    // the account's own message is "You"'s
    let find = find_for(&shell, cx, "balloon");
    assert_eq!(
        hits(&find, cx),
        [("9001".to_owned(), YOU.to_owned(), "<p>a balloon from me</p>".to_owned())]
    );
}

#[test]
fn the_older_hits_come_when_the_keyboard_reaches_the_last_one() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.update(|_, cx| {
        find.update(cx, |find, cx| {
            for _ in 0..MAX_HITS {
                find.move_highlight(1, cx);
            }
        });
    });
    draw(cx);
    let shown = hits(&find, cx);
    assert_eq!(shown.len(), ZEPPELINS, "the older ones after the page");
    assert_eq!(shown.last().unwrap().0, "1");
    assert!(rig.core.asked.lock().unwrap().contains(&"search_before"));
    assert!(matches!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Hits { more: false, .. }
    ));
    // nothing more to read: the end stays where it is
    cx.update(|_, cx| find.update(cx, ChatFind::read_more));
    draw(cx);
    assert_eq!(hits(&find, cx).len(), ZEPPELINS);
}

#[test]
fn the_hits_of_the_millisecond_at_a_page_s_end_all_come_with_the_older_ones() {
    let rig = seeded();
    {
        let mut messages = rig.core.messages.lock().unwrap();
        let ab = messages.get_mut(AB).unwrap();
        // the last hit of the first page and the first one after it arrived in the same millisecond
        let last_of_page = ab[ZEPPELINS - MAX_HITS].arrival_time;
        ab[ZEPPELINS - MAX_HITS - 1].arrival_time = last_of_page;
    }
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.update(|_, cx| find.update(cx, ChatFind::read_more));
    draw(cx);
    let mut shown: Vec<String> = hits(&find, cx).into_iter().map(|(id, _, _)| id).collect();
    assert_eq!(shown.len(), ZEPPELINS, "each hit once");
    shown.sort();
    shown.dedup();
    assert_eq!(shown.len(), ZEPPELINS, "none twice");
}

#[test]
fn the_older_hits_come_when_the_list_is_scrolled_to_its_end() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    let list = cx.debug_bounds("chat-find-results").expect("the results are drawn");
    for _ in 0..40 {
        cx.simulate_event(gpui::ScrollEvent {
            position: list.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-400.0))),
            ..Default::default()
        });
        draw(cx);
    }
    assert_eq!(hits(&find, cx).len(), ZEPPELINS);
}

#[test]
fn a_click_on_a_result_goes_to_the_message_in_the_chat_and_the_pane_stays() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-result-3");
    let target = (ZEPPELINS - 3).to_string();
    opened_at(&shell, cx, &target);
    assert_eq!(pane(&shell, cx), Some(find.clone()), "the pane stays open");
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(3));
    assert!(
        cx.update(|window, cx| find.read(cx).holds_focus(window, cx)),
        "the pane's box keeps the keyboard"
    );
}

#[test]
fn up_down_and_enter_open_the_result_highlighted() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.simulate_keystrokes("down down down up");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(1));
    cx.simulate_keystrokes("enter");
    draw(cx);
    opened_at(&shell, cx, &(ZEPPELINS - 1).to_string());
    assert!(
        cx.update(|window, cx| find.read(cx).holds_focus(window, cx)),
        "the pane's box keeps the keyboard, not the chat's box"
    );
    // Up from the first leaves the results: Enter searches again
    cx.simulate_keystrokes("up up");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), None);
}

#[test]
fn a_new_query_typed_after_a_highlight_is_searched_on_enter() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.simulate_keystrokes("down");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(0));
    cx.update(|window, cx| find.update(cx, |find, cx| find.focus(window, cx)));
    cx.simulate_input("balloon");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).highlighted()),
        None,
        "typing drops the highlight"
    );
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        hits(&find, cx),
        [("9001".to_owned(), YOU.to_owned(), "<p>a balloon from me</p>".to_owned())]
    );
    let view = chat_view(&shell, cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).selected().map(str::to_owned)),
        None,
        "no hit opened"
    );
}

#[test]
fn a_word_typed_after_enter_on_a_hit_searches_again_and_sends_nothing() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.simulate_keystrokes("down enter");
    draw(cx);
    opened_at(&shell, cx, &ZEPPELINS.to_string());
    cx.simulate_input("balloon");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        hits(&find, cx),
        [("9001".to_owned(), YOU.to_owned(), "<p>a balloon from me</p>".to_owned())]
    );
    let view = chat_view(&shell, cx);
    let compose = cx.update(|_, cx| view.read(cx).compose().clone());
    assert_eq!(
        cx.update(|_, cx| compose.read(cx).value(cx)).as_ref(),
        "",
        "the chat's box got nothing"
    );
    assert!(
        !rig.core
            .actions
            .lock()
            .unwrap()
            .iter()
            .any(|action| matches!(action, Action::Send { .. })),
        "nothing was sent"
    );
    cx.simulate_keystrokes("down");
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| find.read(cx).highlighted()),
        Some(0),
        "Down moves in the new results"
    );
}

#[test]
fn escape_and_close_close_the_pane_and_the_keyboard_goes_back_to_the_chat() {
    let rig = seeded();
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    open_find(&shell, cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(pane(&shell, cx).is_none());
    assert!(cx.debug_bounds("chat-find").is_none());
    let view = chat_view(&shell, cx);
    let compose = cx.update(|_, cx| view.read(cx).compose().clone());
    assert!(
        cx.update(|window, cx| compose.read(cx).focused(window, cx)),
        "the chat's box has the keyboard"
    );
    assert_eq!(changes(&written, "closed").len(), 1);
    open_find(&shell, cx);
    click(cx, "chat-find-close");
    assert!(pane(&shell, cx).is_none());
}

#[test]
fn no_hits_say_so_and_a_query_too_short_asks_nothing() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "nowhere");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Hits {
            hits: Vec::new(),
            more: false
        }
    );
    assert!(cx.debug_bounds("chat-find-state").is_some());
    let asked = rig.core.searches.lock().unwrap().len();
    cx.update(|window, cx| find.update(cx, |find, cx| find.set_query("z", window, cx)));
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        rig.core.searches.lock().unwrap().len(),
        asked,
        "one letter asks the store nothing"
    );
    assert!(cx.update(|_, cx| find.read(cx).hits().is_empty()));
    // an empty box searches nothing
    cx.update(|window, cx| find.update(cx, |find, cx| find.set_query("  ", window, cx)));
    click(cx, "chat-find-go");
    assert_eq!(rig.core.searches.lock().unwrap().len(), asked);
}

#[test]
fn go_searches_and_a_store_that_does_not_answer_says_so() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = open_find(&shell, cx);
    cx.simulate_input("zeppelin");
    *rig.core.stopped.lock().unwrap() = true;
    click(cx, "chat-find-go");
    assert_eq!(cx.update(|_, cx| find.read(cx).found().clone()), Found::Failed);
    assert!(cx.debug_bounds("chat-find-state").is_some());
}

#[test]
fn another_chat_shown_closes_the_pane() {
    let rig = seeded();
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    open_find(&shell, cx);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_chat(TRIO.to_owned(), window, cx)));
    draw(cx);
    assert!(pane(&shell, cx).is_none());
    assert_eq!(changes(&written, "closed")[0]["conversation"], AB);
    // Ctrl+F there searches the trio
    let find = find_for(&shell, cx, "zeppelin");
    assert_eq!(cx.update(|_, cx| find.read(cx).conversation().to_owned()), TRIO);
    assert_eq!(
        hits(&find, cx),
        [(
            "9002".to_owned(),
            "Lab Sea".to_owned(),
            "<p>a zeppelin in the trio</p>".to_owned()
        )]
    );
}

#[test]
fn in_a_channel_it_finds_the_channel_s_messages_and_a_reply_opens_its_thread() {
    let rig = seeded();
    team(&rig);
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    let find = find_for(&shell, cx, "zeppelin");
    assert_eq!(cx.update(|_, cx| find.read(cx).title()), "Find in channel");
    let threads: Vec<(String, Option<String>)> = cx.update(|_, cx| {
        find.read(cx)
            .hits()
            .iter()
            .map(|hit| (hit.target.message.clone(), hit.target.thread.clone()))
            .collect()
    });
    assert_eq!(
        threads,
        [
            ("9004".to_owned(), Some("9003".to_owned())),
            ("9003".to_owned(), Some("9003".to_owned()))
        ]
    );
    click(cx, "chat-find-result-0");
    assert_eq!(
        cx.update(|_, cx| shell.read(cx).main().clone()),
        Main::Channel(CHANNEL.to_owned())
    );
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel is shown");
    assert_eq!(
        cx.update(|_, cx| channel.read(cx).thread().map(|(post, _)| post.to_owned())),
        Some("9003".to_owned()),
        "the reply's thread is open"
    );
    assert!(pane(&shell, cx).is_some(), "the pane stays");
    assert!(
        cx.update(|window, cx| find.read(cx).holds_focus(window, cx)),
        "the pane's box keeps the keyboard, not the thread's box"
    );
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(pane(&shell, cx).is_none());
    let thread = cx.update(|_, cx| channel.read(cx).thread().map(|(_, view)| view.clone()).unwrap());
    let compose = cx.update(|_, cx| thread.read(cx).compose().clone());
    assert!(
        cx.update(|window, cx| compose.read(cx).focused(window, cx)),
        "the open thread's box has the keyboard"
    );
}

#[test]
fn escape_in_a_channel_gives_the_keyboard_to_its_posts_box() {
    let rig = seeded();
    team(&rig);
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    open_find(&shell, cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel is shown");
    let compose = cx.update(|_, cx| channel.read(cx).posts().read(cx).compose().clone());
    assert!(
        cx.update(|window, cx| compose.read(cx).focused(window, cx)),
        "the posts' box has the keyboard"
    );
}
