//! Find in chat on GPUI's test context, over the fake engine (`common`, whose store search plays the store's on the
//! messages it holds and whose service search answers what a test sets): Ctrl+F or the header's button opens the pane
//! beside the conversation, its box empty and with the keyboard; typing searches once it rests, Enter at once; the
//! store's hits come first, the service's (older ones too) merged in, the newest first, grouped by month; the filters
//! (date, sender, attachments, mentions, files) shape what is asked; Down, Up, Enter and Escape on the results; a
//! result opens its message with the words found marked; another conversation hides the pane and keeps it; a channel's
//! search and its details pane. Every id, name and text is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

pub mod common;
#[expect(dead_code, reason = "this test uses part of the fake tool")]
#[path = "support/fake_translator.rs"]
mod fake_translator;
#[path = "common/parts.rs"]
mod parts;

use std::sync::Arc;

use chrono::{NaiveDate, TimeZone as _, Utc};
use common::{LAB_A, LAB_B, Rig, Written};
use gpui::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size};
use teams_core::{Action, FindIn, SearchScope};
use teams_proto::{FindPlace, FoundFile, FoundMessage};
use teams_store::{ChannelKind, Conversation, ConversationKind, Member, Message, Team, TeamChannel};
use teams_ui::ViewTrace;
use teams_ui::channel_view::{POSTS_MIN, THREAD_WIDTH};
use teams_ui::chat_find::{ChatFind, DateFilter, Found, Kind, PLACEHOLDER, TYPING_REST, month_label};
use teams_ui::chat_view::ChatView;
use teams_ui::search::{MAX_HITS, YOU};
use teams_ui::settings::Settings;
use teams_ui::shell::{Main, Shell};

const LAB_C: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const TRIO: &str = "19:0000000000000000000000000000trio@thread.v2";
const CHANNEL: &str = "19:channel0001@thread.tacv2";
const GROUP: &str = "00000000-0000-4000-8000-0000000000aa";
/// 2026-01-01T12:00:00Z, ms.
const NOON: i64 = 1_767_268_800_000;
const MINUTE: i64 = 60_000;
/// The a–b chat's messages about the zeppelin: more than the store's page of hits.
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
        group_id: Some(GROUP.to_owned()),
        mailbox: None,
        owner: false,
        can_add_channel: false,
        can_add_private_channel: false,
        about: teams_store::TeamAbout {
            people: 3,
            ..teams_store::TeamAbout::default()
        },
        channels: vec![TeamChannel {
            id: CHANNEL.to_owned(),
            name: "Release notes".to_owned(),
            general: true,
            kind: ChannelKind::Standard,
            about: teams_store::ChannelAbout {
                description: "Made-up notes of the lab's releases".to_owned(),
                ..teams_store::ChannelAbout::default()
            },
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
    shell_sized(rig, trace, chat, 700.0)
}

/// The shell in a window 1200 wide and `high` px high, `chat` open.
fn shell_sized(
    rig: &Rig,
    trace: Arc<ViewTrace>,
    chat: &str,
    high: f32,
) -> (Entity<Shell>, &'static mut VisualTestContext) {
    shell_in(rig, trace, chat, (1200.0, high))
}

/// The shell in a window of `(wide, high)` px, `chat` open.
fn shell_in(
    rig: &Rig,
    trace: Arc<ViewTrace>,
    chat: &str,
    (wide, high): (f32, f32),
) -> (Entity<Shell>, &'static mut VisualTestContext) {
    let parts = parts::parts(rig, Settings::default(), trace);
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (shell, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    cx.simulate_resize(size(px(wide), px(high)));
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
                    hit.hit.target.message.clone(),
                    hit.hit.sender.to_string(),
                    hit.hit.snippet.to_string(),
                )
            })
            .collect()
    })
}

fn ids(find: &Entity<ChatFind>, cx: &mut VisualTestContext) -> Vec<String> {
    hits(find, cx).into_iter().map(|(id, _, _)| id).collect()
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

/// The last Find in chat request the service got.
fn last_find(rig: &Rig) -> FindIn {
    rig.core
        .service_searches
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|(_, scope)| match scope {
            SearchScope::InConversation(find) => Some(find.clone()),
            _ => None,
        })
        .expect("the service was asked")
}

/// A message the service finds in the a–b chat, older than the store holds.
fn served(id: &str, sender: &str, text: &str, at: i64) -> FoundMessage {
    FoundMessage {
        conversation: AB.to_owned(),
        id: id.to_owned(),
        parent: Some(id.to_owned()),
        sent_ms: at,
        sender_mri: Some(sender.to_owned()),
        sender_name: Some("Lab Bee".to_owned()),
        to: None,
        snippet: text.to_owned(),
        matched: Vec::new(),
        files: Vec::new(),
    }
}

fn results_focused(find: &Entity<ChatFind>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| find.read(cx).results_focused(window))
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
    assert!((drawn.size.width - px(teams_ui::chat_find::WIDTH)).abs() < px(1.0));
    for pill in [
        "chat-find-kind",
        "chat-find-date",
        "chat-find-from",
        "chat-find-attachment",
        "chat-find-mentions",
    ] {
        assert!(cx.debug_bounds(pill).is_some(), "{pill} is drawn");
    }
    assert!(cx.debug_bounds("chat-find-state").is_some(), "Search in this chat");
    assert!(
        cx.debug_bounds("chat-find-clear").is_none(),
        "no Clear while the box is empty"
    );
    assert!(rig.core.searches.lock().unwrap().is_empty(), "nothing searched yet");
    assert_eq!(changes(&written, "opened")[0]["conversation"], AB);
    assert_eq!(PLACEHOLDER, "Enter a search keyword...");
    // the header's button closes it, and opens it again
    click(cx, "chat-header-find");
    assert!(pane(&shell, cx).is_none());
    assert_eq!(changes(&written, "closed")[0]["conversation"], AB);
    click(cx, "chat-header-find");
    assert!(pane(&shell, cx).is_some());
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
fn enter_searches_this_chat_the_store_first_then_the_service_the_newest_first() {
    let rig = seeded();
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    let find = find_for(&shell, cx, "zeppelin");
    let shown = hits(&find, cx);
    assert_eq!(shown.len(), MAX_HITS, "the store's page");
    assert_eq!(shown[0].0, ZEPPELINS.to_string(), "the newest first");
    assert!(
        shown.iter().all(|(id, _, _)| id != "9002"),
        "the trio's message left out"
    );
    assert_eq!(shown[0].1, "Lab Bee");
    assert_eq!(
        last_find(&rig),
        FindIn {
            thread: AB.to_owned(),
            place: FindPlace::Chat,
            filters: teams_proto::FindFilters::default(),
            from: 0,
        }
    );
    let first = cx.update(|_, cx| find.read(cx).hits()[0].clone());
    assert_eq!(
        &first.hit.snippet[first.hit.matched[0].clone()],
        "zeppelin",
        "the matched word marked"
    );
    assert!(cx.debug_bounds("chat-find-result-0").is_some());
    assert!(cx.debug_bounds("chat-find-month").is_some(), "grouped by month");
    assert!(!changes(&written, "shown").is_empty());
    assert!(!written.text().contains("zeppelin"), "no query or text in the trace");
    assert!(cx.debug_bounds("chat-find-clear").is_some(), "Clear once text is typed");
    let find = find_for(&shell, cx, "balloon");
    assert_eq!(
        hits(&find, cx),
        [("9001".to_owned(), YOU.to_owned(), "<p>a balloon from me</p>".to_owned())]
    );
}

#[test]
fn what_is_typed_is_searched_once_typing_rests() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = open_find(&shell, cx);
    cx.simulate_input("balloon");
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Nothing,
        "not while typing"
    );
    cx.executor().advance_clock(TYPING_REST);
    draw(cx);
    assert_eq!(ids(&find, cx), ["9001"]);
}

#[test]
fn the_service_s_older_hits_are_merged_and_its_next_page_read_at_the_list_s_end() {
    let rig = seeded();
    {
        let mut answer = rig.core.service_answer.lock().unwrap();
        answer.messages = vec![
            served("500", LAB_B, "an older zeppelin", NOON - 200 * MINUTE),
            // the service finds one the store holds too: shown once, with the files the service names
            FoundMessage {
                files: vec!["zeppelin plan.docx".to_owned()],
                ..served(&ZEPPELINS.to_string(), LAB_B, "zeppelin number", NOON)
            },
        ];
        answer.more = true;
    }
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    let shown = ids(&find, cx);
    assert_eq!(shown.len(), MAX_HITS + 1);
    assert_eq!(shown.last().map(String::as_str), Some("500"), "the oldest last");
    let files = cx.update(|_, cx| find.read(cx).hits()[0].files.clone());
    assert_eq!(
        files,
        ["zeppelin plan.docx"],
        "the store's copy takes the service's files"
    );
    let marked = cx.update(|_, cx| find.read(cx).hits().last().unwrap().hit.matched.clone());
    assert_eq!(marked, vec![9..17], "its words marked when the service marked none");
    // the store's older hits first, then the service's next page
    cx.update(|_, cx| find.update(cx, ChatFind::read_more));
    draw(cx);
    assert!(rig.core.asked.lock().unwrap().contains(&"search_before"));
    assert_eq!(ids(&find, cx).len(), ZEPPELINS + 1, "each hit once");
    assert_eq!(last_find(&rig).from, 0);
    rig.core.service_answer.lock().unwrap().more = false;
    cx.update(|_, cx| find.update(cx, ChatFind::read_more));
    draw(cx);
    assert_eq!(last_find(&rig).from, 25, "the service's next page");
    assert!(matches!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Hits { more: false, .. }
    ));
    assert_eq!(ids(&find, cx).len(), ZEPPELINS + 1);
}

#[test]
fn the_list_s_end_waits_for_the_service_s_first_page() {
    let rig = seeded();
    *rig.core.hold_service.lock().unwrap() = true;
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    assert_eq!(
        ids(&find, cx).len(),
        MAX_HITS,
        "the store's page while the service is asked"
    );
    cx.update(|_, cx| find.update(cx, ChatFind::read_more));
    draw(cx);
    assert!(
        !rig.core.asked.lock().unwrap().contains(&"search_before"),
        "nothing more read while the first ask runs"
    );
    let held = rig
        .core
        .held_service
        .lock()
        .unwrap()
        .pop()
        .expect("the service is asked");
    let mut answer = rig.core.service_answer.lock().unwrap().clone();
    answer.messages = vec![served("500", LAB_B, "an older zeppelin", NOON - 200 * MINUTE)];
    held.send(Ok(answer));
    draw(cx);
    assert!(
        ids(&find, cx).contains(&"500".to_owned()),
        "the service's page is merged"
    );
}

#[test]
fn a_sender_s_filter_reads_each_page_once_and_an_empty_list_reads_on() {
    let rig = seeded();
    {
        let mut answer = rig.core.service_answer.lock().unwrap();
        answer.messages = vec![served("500", LAB_A, "an airship", NOON - 200 * MINUTE)];
        answer.more = true;
    }
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = open_find(&shell, cx);
    cx.update(|_, cx| find.update(cx, |find, cx| find.pick_sender(LAB_B, cx)));
    cx.simulate_input("airship");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let froms: Vec<u32> = rig
        .core
        .service_searches
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(_, scope)| match scope {
            SearchScope::InConversation(find) => Some(find.from),
            _ => None,
        })
        .collect();
    let pages: Vec<u32> = (0..40).map(|page| page * teams_proto::PAGE).collect();
    assert_eq!(froms, pages, "each page once, on to the furthest");
    assert!(matches!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Hits { ref hits, more: false } if hits.is_empty()
    ));
}

#[test]
fn a_list_too_short_to_scroll_reads_on_by_itself() {
    let rig = seeded();
    {
        let mut answer = rig.core.service_answer.lock().unwrap();
        answer.messages = vec![served("500", LAB_B, "an airship", NOON - 200 * MINUTE)];
        answer.more = true;
    }
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = open_find(&shell, cx);
    cx.update(|_, cx| find.update(cx, |find, cx| find.pick_sender(LAB_B, cx)));
    cx.simulate_input("airship");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(ids(&find, cx), ["500"], "one hit of the sender's");
    assert!(
        last_find(&rig).from > 0,
        "the service's next pages are read with no scroll"
    );
    assert!(
        last_find(&rig).from < 1000 + teams_proto::PAGE,
        "up to the read-on limit only"
    );
}

/// `count` of the sender's hits from the service, more left each time; Enter on "airship" in a window `high` px high.
/// Returns where the last page asked started, and how many hits show.
fn airships_read_on(count: i64, high: f32) -> (u32, usize) {
    let rig = seeded();
    {
        let mut answer = rig.core.service_answer.lock().unwrap();
        answer.messages = (0..count)
            .map(|at| served(&(500 + at).to_string(), LAB_B, "an airship", NOON - (200 + at) * MINUTE))
            .collect();
        answer.more = true;
    }
    let (shell, cx) = shell_sized(&rig, Arc::new(ViewTrace::off()), AB, high);
    let find = open_find(&shell, cx);
    cx.simulate_input("airship");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let mut from = None;
    while from != Some(last_find(&rig).from) {
        from = Some(last_find(&rig).from);
        draw(cx);
    }
    (last_find(&rig).from, ids(&find, cx).len())
}

#[test]
fn a_list_that_fits_a_tall_pane_reads_on_by_itself() {
    let (from, shown) = airships_read_on(14, 1600.0);
    assert_eq!(shown, 14);
    assert!(from > 0, "14 rows fit 1600 px: the next pages are read with no scroll");
    assert!(from < 1000 + teams_proto::PAGE, "up to the read-on limit only");
}

#[test]
fn a_list_that_scrolls_waits_for_the_wheel() {
    let (from, shown) = airships_read_on(30, 700.0);
    assert_eq!(shown, 30);
    assert_eq!(from, 0, "30 rows overflow 700 px: only the first page is read");
}

#[test]
fn the_store_s_older_hits_come_when_the_keyboard_reaches_the_last_one() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.update(|window, cx| {
        find.update(cx, |find, cx| {
            find.enter_results(window, cx);
            for _ in 0..MAX_HITS {
                find.move_highlight(1, window, cx);
            }
        });
    });
    draw(cx);
    let shown = ids(&find, cx);
    assert_eq!(shown.len(), ZEPPELINS, "the older ones after the page");
    assert_eq!(shown.last().map(String::as_str), Some("1"));
    assert!(
        matches!(
            cx.update(|_, cx| find.read(cx).found().clone()),
            Found::Hits { more: false, .. }
        ),
        "nothing more once the store's last page came and the service has none"
    );
}

#[test]
fn a_click_on_a_result_opens_its_message_with_the_words_found_marked() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-result-3");
    let target = (ZEPPELINS - 3).to_string();
    opened_at(&shell, cx, &target);
    assert_eq!(pane(&shell, cx), Some(find.clone()), "the pane stays open");
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(3));
    assert!(results_focused(&find, cx), "the results keep the keyboard");
    let view = chat_view(&shell, cx);
    assert_eq!(
        cx.update(|_, cx| view
            .read(cx)
            .found_marked()
            .map(|(id, terms)| (id.to_owned(), terms.to_vec()))),
        Some((target, vec!["zeppelin".to_owned()]))
    );
}

#[test]
fn down_up_enter_and_escape_on_the_results() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.simulate_keystrokes("down");
    draw(cx);
    assert!(
        results_focused(&find, cx),
        "Down in the box gives the results the keyboard"
    );
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(0));
    cx.simulate_keystrokes("down down up");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), Some(1));
    cx.simulate_keystrokes("enter");
    draw(cx);
    opened_at(&shell, cx, &(ZEPPELINS - 1).to_string());
    assert!(results_focused(&find, cx), "not the chat's box");
    cx.simulate_keystrokes("up up");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).highlighted()), None);
    assert!(!results_focused(&find, cx), "Up from the first goes back to the box");
    assert!(cx.update(|window, cx| find.read(cx).holds_focus(window, cx)));
    cx.simulate_keystrokes("down escape");
    draw(cx);
    assert!(pane(&shell, cx).is_none(), "Escape on the results closes the pane");
    assert!(
        !rig.core
            .actions
            .lock()
            .unwrap()
            .iter()
            .any(|action| matches!(action, Action::Send { .. })),
        "nothing was sent"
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
fn clear_empties_the_box_and_the_results() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-clear");
    assert_eq!(cx.update(|_, cx| find.read(cx).found().clone()), Found::Nothing);
    assert_eq!(cx.update(|_, cx| find.read(cx).query().to_owned()), "");
    assert!(cx.update(|window, cx| find.read(cx).holds_focus(window, cx)));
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
    let asked = rig.core.service_searches.lock().unwrap().len();
    cx.update(|window, cx| find.update(cx, |find, cx| find.set_query("z", window, cx)));
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        rig.core.service_searches.lock().unwrap().len(),
        asked,
        "one letter asks nothing"
    );
}

#[test]
fn a_search_nothing_answers_says_so() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = open_find(&shell, cx);
    cx.simulate_input("zeppelin");
    *rig.core.stopped.lock().unwrap() = true;
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).found().clone()), Found::Failed);
    assert!(cx.debug_bounds("chat-find-state").is_some());
}

#[test]
fn a_channel_with_no_group_and_no_store_answer_says_the_search_didn_t_answer() {
    let rig = seeded();
    team(&rig);
    if let Some(teams) = rig.core.teams.lock().unwrap().as_mut() {
        teams[0].group_id = None;
    }
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    let find = find_for(&shell, cx, "nowhere");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).found().clone()),
        Found::Hits {
            hits: Vec::new(),
            more: false
        },
        "the store's empty answer stands"
    );
    *rig.core.stopped.lock().unwrap() = true;
    cx.update(|window, cx| find.update(cx, |find, cx| find.set_query("zeppelin", window, cx)));
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(cx.update(|_, cx| find.read(cx).found().clone()), Found::Failed);
}

#[test]
fn another_chat_hides_the_pane_and_back_there_it_shows_with_its_results() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "balloon");
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_chat(TRIO.to_owned(), window, cx)));
    draw(cx);
    assert!(pane(&shell, cx).is_none());
    assert!(cx.debug_bounds("chat-find").is_none());
    let trio = find_for(&shell, cx, "zeppelin");
    assert_eq!(cx.update(|_, cx| trio.read(cx).conversation().to_owned()), TRIO);
    assert_eq!(
        hits(&trio, cx),
        [(
            "9002".to_owned(),
            "Lab Sea".to_owned(),
            "<p>a zeppelin in the trio</p>".to_owned()
        )]
    );
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_chat(AB.to_owned(), window, cx)));
    draw(cx);
    assert_eq!(pane(&shell, cx), Some(find.clone()), "the a–b chat's pane again");
    assert_eq!(cx.update(|_, cx| find.read(cx).query().to_owned()), "balloon");
    assert_eq!(ids(&find, cx), ["9001"]);
}

#[test]
fn the_filters_shape_what_is_asked_and_what_is_shown() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    // a date long past: the store's hits go, the service asks the range
    let day = NaiveDate::from_ymd_opt(2020, 3, 2).unwrap();
    cx.update(|_, cx| find.update(cx, |find, cx| find.set_date(Some(DateFilter::Days(day, day)), cx)));
    draw(cx);
    assert!(ids(&find, cx).is_empty());
    let (start, end) = last_find(&rig).filters.sent.expect("a range");
    assert_eq!(end - start, 24 * 60 * MINUTE, "one day");
    assert!(cx.debug_bounds("chat-find-date-remove").is_some(), "the date's chip");
    click(cx, "chat-find-date-remove");
    assert_eq!(ids(&find, cx).len(), MAX_HITS);
    // From: the people of the chat, the account first with "(You)"
    click(cx, "chat-find-from");
    assert_eq!(cx.update(|_, cx| find.read(cx).popup()), Some("from"));
    let people: Vec<String> = cx.update(|_, cx| {
        find.read(cx)
            .people()
            .iter()
            .map(|person| person.listed().to_string())
            .collect()
    });
    assert_eq!(people.len(), 2);
    assert!(people[0].ends_with("(You)"));
    click(cx, "chat-find-from-0");
    assert_eq!(cx.update(|_, cx| find.read(cx).popup()), None);
    assert!(ids(&find, cx).is_empty(), "the account sent none of them");
    assert!(cx.debug_bounds("chat-find-from-remove").is_some(), "the person's chip");
    click(cx, "chat-find-from-remove");
    // attachments: the service's alone, the store isn't asked
    let stored = rig.core.searches.lock().unwrap().len();
    click(cx, "chat-find-attachment");
    assert!(last_find(&rig).filters.attachment);
    assert_eq!(rig.core.searches.lock().unwrap().len(), stored);
    click(cx, "chat-find-attachment");
    click(cx, "chat-find-mentions");
    assert_eq!(
        last_find(&rig).filters.mentions.as_deref(),
        Some("00000000-0000-4000-8000-00000000000a"),
        "the account's object id"
    );
}

#[test]
fn files_kind_asks_the_chat_s_files_and_opens_one() {
    let rig = seeded();
    rig.core.service_answer.lock().unwrap().files = vec![FoundFile {
        name: "zeppelin plan.docx".to_owned(),
        url: "https://example.invalid/zeppelin-plan.docx".to_owned(),
        kind: Some("docx".to_owned()),
        location: None,
        modified_by: Some("Lab Bee".to_owned()),
        modified_ms: Some(NOON),
        snippet: String::new(),
        matched: Vec::new(),
    }];
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    cx.update(|_, cx| find.update(cx, |find, cx| find.pick_sender(LAB_B, cx)));
    draw(cx);
    click(cx, "chat-find-kind");
    click(cx, "chat-find-kind-files");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).filters().from.clone()),
        None,
        "files aren't filtered by sender"
    );
    assert!(cx.debug_bounds("chat-find-from").is_none(), "no From pill for files");
    assert_eq!(cx.update(|_, cx| find.read(cx).filters().kind), Kind::Files);
    let scope = rig.core.service_searches.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(
        scope,
        SearchScope::FilesInChat {
            chat: AB.to_owned(),
            sent: None,
            from: 0
        }
    );
    assert_eq!(cx.update(|_, cx| find.read(cx).files().len()), 1);
    assert!(cx.debug_bounds("chat-find-file-0").is_some());
    assert!(
        cx.debug_bounds("chat-find-attachment").is_none(),
        "no attachment pill for files"
    );
}

#[test]
fn in_a_channel_it_finds_posts_and_replies_and_a_reply_opens_its_thread() {
    let rig = seeded();
    team(&rig);
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    let find = find_for(&shell, cx, "zeppelin");
    assert_eq!(cx.update(|_, cx| find.read(cx).title()), "Find in channel");
    assert_eq!(
        last_find(&rig).place,
        FindPlace::Channel {
            group_id: GROUP.to_owned()
        }
    );
    let placed: Vec<(String, Option<String>)> = cx.update(|_, cx| {
        find.read(cx)
            .hits()
            .iter()
            .map(|hit| (hit.hit.target.message.clone(), hit.hit.target.thread.clone()))
            .collect()
    });
    assert_eq!(
        placed,
        [
            ("9004".to_owned(), Some("9003".to_owned())),
            ("9003".to_owned(), Some("9003".to_owned()))
        ]
    );
    cx.update(|_, cx| find.update(cx, |find, cx| find.set_kind(Kind::Files, cx)));
    draw(cx);
    assert_eq!(
        cx.update(|_, cx| find.read(cx).filters().kind),
        Kind::Messages,
        "a channel finds messages only"
    );
    click(cx, "chat-find-result-0");
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel is shown");
    assert_eq!(
        cx.update(|_, cx| channel.read(cx).thread().map(|(post, _)| post.to_owned())),
        Some("9003".to_owned()),
        "the reply's thread is open"
    );
    let thread = cx.update(|_, cx| channel.read(cx).thread().map(|(_, view)| view.clone()).unwrap());
    assert_eq!(
        cx.update(|_, cx| thread.read(cx).found_marked().map(|(id, _)| id.to_owned())),
        Some("9004".to_owned())
    );
    assert!(results_focused(&find, cx));
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(pane(&shell, cx).is_none());
    let compose = cx.update(|_, cx| thread.read(cx).compose().clone());
    assert!(
        cx.update(|window, cx| compose.read(cx).focused(window, cx)),
        "the open thread's box"
    );
}

/// Each of `parts` is drawn whole left of the Find pane and inside the window.
fn left_of_find(cx: &mut VisualTestContext, wide: f32, parts: &[&'static str]) {
    let find = cx.debug_bounds("chat-find").expect("the pane is drawn");
    for part in parts {
        let drawn = cx
            .debug_bounds(part)
            .unwrap_or_else(|| panic!("{part} is drawn at {wide} px"));
        assert!(
            drawn.right() <= find.left() && drawn.left() >= px(0.0),
            "{part} at {drawn:?} is whole beside the pane at {find:?}, {wide} px wide"
        );
    }
}

#[test]
fn a_reply_found_in_a_channel_opens_its_whole_thread_beside_the_pane_at_each_width() {
    let mut narrow = 0;
    for wide in [1024.0, 1280.0, 1600.0, 1920.0] {
        let rig = seeded();
        team(&rig);
        let (shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), AB, (wide, 800.0));
        cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
        draw(cx);
        find_for(&shell, cx, "zeppelin");
        click(cx, "chat-find-result-0");
        let channel = cx
            .update(|_, cx| shell.read(cx).channel().cloned())
            .expect("the channel is shown");
        assert!(
            cx.update(|_, cx| channel.read(cx).thread().is_some()),
            "the thread is open"
        );
        left_of_find(cx, wide, &["channel-thread", "channel-thread-close"]);
        let thread = cx.update(|_, cx| channel.read(cx).thread().map(|(_, view)| view.clone()).unwrap());
        let send = cx
            .update(|_, cx| thread.read(cx).compose().read(cx).box_bounds())
            .expect("the thread's box is drawn");
        let find = cx.debug_bounds("chat-find").expect("the pane is drawn");
        assert!(send.right() <= find.left(), "the thread's box is whole at {wide} px");
        let column = cx
            .debug_bounds("channel-view")
            .expect("the channel is drawn")
            .size
            .width;
        let posts = cx.debug_bounds("channel-posts");
        if column >= px(THREAD_WIDTH + POSTS_MIN) {
            assert!(
                posts.is_some(),
                "a wide column shows the posts beside the thread at {wide} px"
            );
        } else {
            assert!(
                posts.is_none(),
                "a narrow column gives the thread all of it at {wide} px"
            );
            narrow += 1;
        }
    }
    assert_eq!(narrow, 2, "1024 and 1280 px are narrow, 1600 and 1920 px are wide");
}

#[test]
fn a_post_found_after_a_reply_in_a_narrow_channel_closes_the_thread_over_the_posts() {
    let rig = seeded();
    team(&rig);
    let (shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), AB, (1280.0, 800.0));
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-result-0");
    assert!(
        cx.debug_bounds("channel-posts").is_none(),
        "the reply's thread has the column"
    );
    click(cx, "chat-find-result-1");
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel is shown");
    assert!(
        cx.update(|_, cx| channel.read(cx).thread().is_none()),
        "the thread is closed"
    );
    left_of_find(cx, 1280.0, &["channel-posts"]);
}

#[test]
fn a_post_found_after_a_reply_in_a_wide_channel_keeps_the_thread_beside_the_posts() {
    let rig = seeded();
    team(&rig);
    let (shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), AB, (1920.0, 800.0));
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-result-0");
    click(cx, "chat-find-result-1");
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel is shown");
    assert!(
        cx.update(|_, cx| channel.read(cx).thread().is_some()),
        "the thread stays open"
    );
    assert!(
        cx.debug_bounds("channel-posts").is_some(),
        "the posts are beside the thread"
    );
}

#[test]
fn a_chat_s_box_and_header_stay_whole_beside_the_pane_at_each_width() {
    for wide in [1024.0, 1280.0] {
        let rig = seeded();
        let (_shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), AB, (wide, 800.0));
        cx.simulate_keystrokes("ctrl-f");
        draw(cx);
        left_of_find(cx, wide, &["chat-header", "compose-send"]);
    }
}

const LONG: &str = "19:00000000000000000000000000000long@thread.v2";

/// The header's name ends before the Find button, and the header's buttons are whole beside the pane.
fn header_whole(cx: &mut VisualTestContext, wide: f32, chat: &str) {
    let parts: Vec<&'static str> = ["chat-translate", "chat-header-find", "chat-header-people"]
        .into_iter()
        .filter(|part| cx.debug_bounds(part).is_some())
        .collect();
    assert!(
        parts.contains(&"chat-header-find"),
        "the Find button of {chat} at {wide} px"
    );
    left_of_find(cx, wide, &parts);
    let title = cx
        .debug_bounds("pane-header-title")
        .unwrap_or_else(|| panic!("the name of {chat} at {wide} px"));
    let button = cx.debug_bounds(parts[0]).expect("the first button");
    assert!(
        title.right() <= button.left() && title.size.width > px(0.0),
        "the name of {chat} at {title:?} ends before the buttons at {button:?}, {wide} px wide"
    );
}

#[test]
fn a_chat_s_header_keeps_its_buttons_and_truncates_its_name_beside_the_pane() {
    for wide in [1024.0, 1280.0] {
        for chat in [AB, TRIO, LONG] {
            let rig = seeded();
            rig.core.conversations.lock().unwrap().push(conversation_long());
            let (_shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), chat, (wide, 800.0));
            cx.simulate_keystrokes("ctrl-f");
            draw(cx);
            header_whole(cx, wide, chat);
        }
    }
}

/// Whether a button of a header's start is whole, or hidden whole below the start.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Whole,
    Hidden,
}

#[test]
fn a_group_chat_s_pencil_and_apps_are_whole_or_hidden_whole_in_a_narrow_header_at_each_font() {
    // at 640 px the open pane leaves the chat no column, so that window is checked with the pane closed; at a 20 px
    // font the header's "..." leaves a 640 px header, and the pane a 1024 px one, room for the face and name only;
    // the apps of the trio, whose people button shows its count, are hidden first beside the pane
    let looks = [
        (640.0, false, 14.0, Shown::Whole, [Shown::Whole, Shown::Whole]),
        (640.0, false, 20.0, Shown::Hidden, [Shown::Hidden, Shown::Hidden]),
        (1024.0, true, 14.0, Shown::Whole, [Shown::Hidden, Shown::Whole]),
        (1024.0, true, 20.0, Shown::Hidden, [Shown::Hidden, Shown::Hidden]),
        (1280.0, true, 14.0, Shown::Whole, [Shown::Whole, Shown::Whole]),
        (1280.0, true, 20.0, Shown::Whole, [Shown::Whole, Shown::Whole]),
    ];
    for (wide, find, font, pencil, apps_of) in looks {
        for (chat, apps) in [TRIO, LONG].into_iter().zip(apps_of) {
            let rig = seeded();
            rig.core.conversations.lock().unwrap().push(conversation_long());
            let (shell, cx) = shell_in(&rig, Arc::new(ViewTrace::off()), chat, (wide, 800.0));
            cx.update(|window, _| window.set_rem_size(px(font)));
            if find {
                cx.simulate_keystrokes("ctrl-f");
            }
            draw(cx);
            let look = format!("{chat} at {wide} px, font {font}");
            let start = cx.debug_bounds("pane-header-start").expect("the header's start");
            assert_eq!(shown(cx, "chat-header-rename", start), pencil, "the pencil of {look}");
            assert_eq!(shown(cx, "chat-apps", start), apps, "the apps of {look}");
            if pencil == Shown::Whole {
                click(cx, "chat-header-rename");
                assert!(
                    cx.update(|_, cx| shell.read(cx).rename().is_some()),
                    "the pencil of {look} opens the popup"
                );
            }
        }
    }
}

/// How far a button's focus ring reaches outside it (`shell::FOCUS_RING_ROOM`).
const FOCUS_RING: f32 = 3.0;

/// Whether a button is whole with its focus ring in the header's start, which clips it, or hidden whole below it.
fn shown(cx: &mut VisualTestContext, button: &'static str, start: Bounds<Pixels>) -> Shown {
    let bounds = cx
        .debug_bounds(button)
        .unwrap_or_else(|| panic!("the bounds of {button}"));
    if bounds.top() >= start.bottom() {
        return Shown::Hidden;
    }
    assert!(
        bounds.size.width > px(20.0)
            && bounds.left() - px(FOCUS_RING) >= start.left()
            && bounds.right() + px(FOCUS_RING) <= start.right()
            && bounds.bottom() <= start.bottom(),
        "{button} at {bounds:?} is whole in the start {start:?}"
    );
    Shown::Whole
}

/// A group chat whose made-up name is much longer than its header.
fn conversation_long() -> Conversation {
    chat(
        LONG,
        ConversationKind::Group,
        Some("A made-up group chat with a very long name that cannot fit in the header beside the pane"),
        NOON + 5 * MINUTE,
    )
}

#[test]
fn a_channel_s_details_show_its_people_description_and_find_in_channel() {
    let rig = seeded();
    team(&rig);
    let (trace, written) = trace();
    let (shell, cx) = shell_on(&rig, trace, AB);
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx)));
    draw(cx);
    click(cx, "channel-header-details");
    assert!(cx.update(|_, cx| shell.read(cx).channel_details_open(CHANNEL)));
    for part in [
        "channel-details-people",
        "channel-details-description-text",
        "channel-details-find",
        "channel-details-manage",
    ] {
        assert!(cx.debug_bounds(part).is_some(), "{part} is drawn");
    }
    click(cx, "channel-details-find");
    assert!(pane(&shell, cx).is_some(), "Find in channel opens");
    assert!(
        !cx.update(|_, cx| shell.read(cx).channel_details_open(CHANNEL)),
        "in the details' place"
    );
    assert!(cx.debug_bounds("channel-details").is_none());
    click(cx, "channel-header-details");
    assert!(pane(&shell, cx).is_none(), "the details close Find in channel");
    assert_eq!(
        changes(&written, "closed")[0]["conversation"],
        CHANNEL,
        "through the pane's own close"
    );
    assert!(cx.update(|_, cx| shell.read(cx).channel_details_open(CHANNEL)));
}

#[test]
fn a_month_s_heading_and_a_date_s_range() {
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 15, 0, 0).unwrap();
    let ms = |y, m, d| Utc.with_ymd_and_hms(y, m, d, 9, 0, 0).unwrap().timestamp_millis();
    assert_eq!(month_label(ms(2026, 12, 1), &now), "This month");
    assert_eq!(month_label(ms(2026, 10, 20), &now), "October 2026");
    let day = |y, m, d| Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap().timestamp_millis();
    assert_eq!(DateFilter::Today.range(&now), (day(2026, 12, 4), day(2026, 12, 5)));
    assert_eq!(DateFilter::Yesterday.range(&now), (day(2026, 12, 3), day(2026, 12, 4)));
    assert_eq!(
        DateFilter::ThisWeek.range(&now),
        (day(2026, 11, 29), day(2026, 12, 6)),
        "from Sunday"
    );
    assert_eq!(DateFilter::ThisMonth.range(&now), (day(2026, 12, 1), day(2027, 1, 1)));
    let (first, last) = (
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
    );
    assert_eq!(
        DateFilter::Days(first, last).range(&now),
        (day(2026, 12, 1), day(2026, 12, 6))
    );
    assert_eq!(DateFilter::Days(first, last).label(), "12/01/2026 - 12/05/2026");
}

#[test]
fn a_day_whose_midnight_a_clock_change_skips_starts_at_its_first_hour() {
    let havana = chrono_tz::America::Havana;
    let now = havana.with_ymd_and_hms(2026, 3, 8, 12, 0, 0).unwrap();
    let utc = |d, h| Utc.with_ymd_and_hms(2026, 3, d, h, 0, 0).unwrap().timestamp_millis();
    assert_eq!(
        DateFilter::Today.range(&now),
        (utc(8, 5), utc(9, 4)),
        "from 01:00, to the next midnight"
    );
    let before = havana.with_ymd_and_hms(2026, 3, 7, 12, 0, 0).unwrap();
    assert_eq!(DateFilter::Today.range(&before), (utc(7, 5), utc(8, 5)), "up to 01:00");
}

/// The user opens the Date menu and clicks `row`: the menu closes, the chip shows and the service is asked the range.
fn pick_date(
    rig: &Rig,
    find: &Entity<ChatFind>,
    cx: &mut VisualTestContext,
    (row, picked): (&'static str, DateFilter),
) {
    click(cx, "chat-find-date");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).popup()),
        Some("date"),
        "the Date pill opens its menu"
    );
    assert!(cx.debug_bounds("chat-find-date-from").is_some(), "the From field");
    assert!(cx.debug_bounds("chat-find-date-to").is_some(), "the To field");
    click(cx, row);
    assert_eq!(cx.update(|_, cx| find.read(cx).filters().date), Some(picked), "{row}");
    assert_eq!(cx.update(|_, cx| find.read(cx).popup()), None, "{row} closes the menu");
    assert!(
        cx.debug_bounds("chat-find-date-remove").is_some(),
        "{row}: the chip with its ×"
    );
    let asked = last_find(rig).filters.sent.expect("the service is asked the range");
    assert_eq!(asked, picked.range(&chrono::Local::now()), "{row}: the range asked");
}

#[test]
fn the_date_menu_s_clear_waits_for_a_day() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    click(cx, "chat-find-date");
    click(cx, "chat-find-date-clear");
    assert_eq!(
        cx.update(|_, cx| find.read(cx).popup()),
        Some("date"),
        "Clear does nothing while no day is set"
    );
}

/// QA of task 1195: the user picks the date's ranges in its menu, removes the chip, and uses Clear and Apply.
#[test]
fn qa_the_date_menu_s_rows_chip_clear_and_apply_by_clicks() {
    let rig = seeded();
    let (shell, cx) = shell_on(&rig, Arc::new(ViewTrace::off()), AB);
    let find = find_for(&shell, cx, "zeppelin");
    let date = |cx: &mut VisualTestContext| cx.update(|_, cx| find.read(cx).filters().date);
    let popup = |cx: &mut VisualTestContext| cx.update(|_, cx| find.read(cx).popup());
    for row in [
        ("chat-find-date-today", DateFilter::Today),
        ("chat-find-date-yesterday", DateFilter::Yesterday),
        ("chat-find-date-week", DateFilter::ThisWeek),
        ("chat-find-date-month", DateFilter::ThisMonth),
    ] {
        pick_date(&rig, &find, cx, row);
    }
    // Apply has no days while From is empty: the menu stays and the date stays
    click(cx, "chat-find-date");
    click(cx, "chat-find-date-apply");
    assert_eq!(popup(cx), Some("date"));
    assert_eq!(date(cx), Some(DateFilter::ThisMonth));
    click(cx, "chat-find-date-clear");
    assert_eq!(date(cx), None, "Clear removes the date");
    assert_eq!(popup(cx), None);
    assert!(cx.debug_bounds("chat-find-date-remove").is_none(), "no chip");
    assert_eq!(
        last_find(&rig).filters.sent,
        None,
        "the search runs again without the range"
    );
    // the chip's × removes a range
    pick_date(&rig, &find, cx, ("chat-find-date-yesterday", DateFilter::Yesterday));
    click(cx, "chat-find-date-remove");
    assert_eq!(date(cx), None);
    assert_eq!(ids(&find, cx).len(), MAX_HITS, "the store's hits again");
}
