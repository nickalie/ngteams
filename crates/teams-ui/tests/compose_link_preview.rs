//! The preview of a link in the compose box (`teams_ui::compose`'s `link_preview`), on GPUI's test context and the fake
//! core: a typed link is read once its space makes it a link, its card is drawn in the box with "Remove URL preview",
//! and the send carries the preview on, off once removed, or as read for a page with a title alone (no card). An edit
//! reads no preview: it shows and sends again the one its message was sent with. A sent box forgets what was removed;
//! a refused send or the removed link typed again keeps it off. Every site, title and id is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared stand-ins hold more than this test uses")]
mod common;
#[path = "common/parts.rs"]
mod parts;

use std::sync::Arc;

use common::{LAB_A, LAB_B, Rig, outbox_row};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use teams_core::{Action, Command};
use teams_proto::UrlPreview;
use teams_proto::chat::MessageText;
use teams_store::{Member, Message, OutboxKind, OutboxState};
use teams_ui::ViewTrace;
use teams_ui::chat_view::{ChatView, MessageAction};
use teams_ui::compose::Compose;
use teams_ui::settings::Settings;

const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
/// 2026-01-01T12:00:00Z, ms.
const NOON: i64 = 1_767_268_800_000;
const SITE: &str = "https://www.example.org";
const DOCS: &str = "https://docs.example.org";
const NEWS: &str = "https://news.example.org";
const THUMBNAIL: &str = "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/image/Thumbnail?url=https%3a%2f%2fwww.example.org%2fstatic%2fmade-up-social.jpg";

fn site_preview() -> UrlPreview {
    UrlPreview {
        url: SITE.to_owned(),
        title: "\n   A Made-up Example Site\n  ".to_owned(),
        description: Some("A made-up description of a made-up site.".to_owned()),
        picture: Some(THUMBNAIL.to_owned()),
    }
}

fn docs_preview() -> UrlPreview {
    UrlPreview {
        url: DOCS.to_owned(),
        title: "Made-up Documentation".to_owned(),
        description: None,
        picture: None,
    }
}

fn news_preview() -> UrlPreview {
    UrlPreview {
        url: NEWS.to_owned(),
        title: "Made-up News".to_owned(),
        description: Some("A made-up page without a picture.".to_owned()),
        picture: None,
    }
}

/// The rig with the a–b chat, its members a and b, and the made-up sites' previews.
fn rig() -> Rig {
    let rig = Rig::start();
    rig.core
        .messages
        .lock()
        .unwrap()
        .insert(AB.to_owned(), vec![own_message()]);
    rig.core
        .members
        .lock()
        .unwrap()
        .insert(AB.to_owned(), vec![Member::new(LAB_A, None), Member::new(LAB_B, None)]);
    let mut previews = rig.core.link_previews.lock().unwrap();
    previews.insert(SITE.to_owned(), site_preview());
    previews.insert(DOCS.to_owned(), docs_preview());
    previews.insert(NEWS.to_owned(), news_preview());
    drop(previews);
    rig.cx.update(teams_ui::window::init);
    rig
}

/// a's own earlier message, for an edit.
fn own_message() -> Message {
    Message {
        conversation_id: AB.to_owned(),
        id: NOON.to_string(),
        version: 1,
        client_message_id: Some("9000000000000000001".to_owned()),
        sender: Some(LAB_A.to_owned()),
        sender_name: None,
        message_type: "RichText/Html".to_owned(),
        content: "<p>an earlier word</p>".to_owned(),
        properties: None,
        arrival_time: NOON,
        compose_time: Some(NOON),
        edit_time: None,
        delete_time: None,
    }
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }
    cx.run_until_parked();
}

/// The chat view of the a–b chat in an 800×600 window, the compose box focused.
fn chat_window(rig: &Rig) -> (Entity<ChatView>, &'static mut VisualTestContext) {
    let parts = parts::parts(rig, Settings::default(), Arc::new(ViewTrace::off()));
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (view, cx) = app.add_window_view(|window, cx| ChatView::new(parts, AB.to_owned(), window, cx));
    cx.simulate_resize(size(px(800.0), px(600.0)));
    cx.update(|window, _| window.activate_window());
    draw(cx);
    let compose = compose(&view, cx);
    cx.update(|window, cx| compose.update(cx, |compose, cx| compose.focus(window, cx)));
    draw(cx);
    (view, cx)
}

fn compose(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> Entity<Compose> {
    cx.update(|_, cx| view.read(cx).compose().clone())
}

fn shown(compose: &Entity<Compose>, cx: &mut VisualTestContext) -> Option<UrlPreview> {
    cx.update(|_, cx| compose.read(cx).shown_link_preview().cloned())
}

fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    draw(cx);
}

fn keys(cx: &mut VisualTestContext, keystrokes: &str) {
    cx.simulate_keystrokes(keystrokes);
    draw(cx);
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    draw(cx);
}

fn asked(rig: &Rig) -> Vec<String> {
    rig.core.link_previews_asked.lock().unwrap().clone()
}

/// The one message the box sent.
fn sent(rig: &Rig) -> MessageText {
    let actions = std::mem::take(&mut *rig.core.actions.lock().unwrap());
    assert_eq!(actions.len(), 1, "{actions:?}");
    match &actions[0] {
        Action::Send { text, .. } => text.clone(),
        other => panic!("not a post: {other:?}"),
    }
}

/// The box's card as Teams draws it: 460 px wide, its close mark 28 px at its top right, and the toolbar on the text's
/// line, the card under it.
fn card_as_teams_draws_it(cx: &mut VisualTestContext) {
    let card = cx.debug_bounds("compose-link-preview").expect("the card in the box");
    assert_eq!(card.size.height, px(teams_ui::link_preview::CARD_HEIGHT));
    assert_eq!(card.size.width, px(teams_ui::link_preview::CARD_MAX_WIDTH));
    assert!(cx.debug_bounds("link-preview-title-compose").is_some());
    let close = cx.debug_bounds("compose-link-preview-remove").expect("its close mark");
    assert_eq!(close.size.width, px(teams_ui::link_preview::CLOSE_MARK));
    assert!(
        close.right() <= card.right() && close.top() >= card.top(),
        "{close:?} {card:?}"
    );
    let title = cx.debug_bounds("link-preview-title-compose").expect("its title");
    assert!(
        title.right() <= close.left(),
        "the title stops before the mark: {title:?} {close:?}"
    );
    // the toolbar stays on the text's line, the card under it
    let toolbar = cx.debug_bounds("compose-toolbar").expect("the toolbar");
    let surface = cx.debug_bounds("compose-box").expect("the box");
    assert!(toolbar.bottom() <= card.top(), "{toolbar:?} {card:?}");
    assert!(
        toolbar.top() < surface.top() + px(16.0),
        "on the box's first line: {toolbar:?} {surface:?}"
    );
}

#[test]
fn a_typed_link_shows_its_preview_in_the_box_and_the_send_carries_it() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "Made-up check https://www.example.org");
    assert!(asked(&rig).is_empty(), "no preview before the address is a link");
    keys(cx, "space");
    assert_eq!(asked(&rig), [SITE]);
    assert_eq!(shown(&compose, cx), Some(site_preview()));
    card_as_teams_draws_it(cx);
    assert!(
        rig.core.asked.lock().unwrap().contains(&"message_picture"),
        "its picture is asked of the engine"
    );

    type_text(cx, "and more words");
    assert_eq!(asked(&rig), [SITE], "the same link is not read again");
    keys(cx, "enter");
    let text = sent(&rig);
    assert_eq!(text.link_preview(), Some((&site_preview(), true)));
    assert!(shown(&compose, cx).is_none(), "the box is emptied");
    assert!(cx.debug_bounds("compose-link-preview").is_none());
}

#[test]
fn the_close_mark_removes_the_card_and_the_send_carries_the_preview_turned_off() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    click(cx, "compose-link-preview-remove");
    assert!(shown(&compose, cx).is_none());
    assert!(cx.debug_bounds("compose-link-preview").is_none());
    assert_eq!(cx.opened_url(), None, "the card under the mark opens nothing");
    type_text(cx, "more");
    assert_eq!(asked(&rig), [SITE], "a removed preview isn't read again");
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&site_preview(), false)));

    // the emptied box forgets the removal: the same link shows its card again
    type_text(cx, "again https://www.example.org");
    keys(cx, "space");
    assert_eq!(shown(&compose, cx), Some(site_preview()));
}

#[test]
fn a_narrow_box_stacks_and_draws_the_card_inside_it_over_the_toolbar() {
    let rig = rig();
    let (_view, cx) = chat_window(&rig);
    cx.simulate_resize(size(px(420.0), px(600.0)));
    draw(cx);
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    let card = cx
        .debug_bounds("compose-link-preview")
        .expect("the card in the stacked box");
    let surface = cx.debug_bounds("compose-box").expect("the box");
    let toolbar = cx.debug_bounds("compose-toolbar").expect("the toolbar");
    assert!(card.size.width <= surface.size.width, "{card:?} {surface:?}");
    assert!(card.right() <= surface.right(), "{card:?} {surface:?}");
    assert!(
        card.bottom() <= toolbar.top(),
        "the toolbar under the card: {card:?} {toolbar:?}"
    );
}

#[test]
fn a_page_with_a_title_alone_shows_no_card_but_the_send_carries_its_preview() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://docs.example.org");
    keys(cx, "space");
    assert_eq!(asked(&rig), [DOCS]);
    assert!(shown(&compose, cx).is_none());
    assert!(cx.debug_bounds("compose-link-preview").is_none());
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&docs_preview(), true)));
}

#[test]
fn a_link_without_a_preview_or_taken_out_sends_none() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://nothing.example.org");
    keys(cx, "space");
    assert_eq!(asked(&rig), ["https://nothing.example.org"]);
    assert!(shown(&compose, cx).is_none());
    keys(cx, "enter");
    assert!(sent(&rig).link_preview().is_none());

    // the link taken out of the text takes its card with it
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    assert!(shown(&compose, cx).is_some());
    keys(cx, "ctrl-a backspace");
    assert!(shown(&compose, cx).is_none());
    assert!(cx.debug_bounds("compose-link-preview").is_none());
}

/// a's own earlier message with a link to the made-up site, sent with its preview on or off (`enabled`).
fn own_linked_message(enabled: bool) -> Message {
    let links = serde_json::json!([{
        "@type": "http://schema.skype.com/HyperLink",
        "itemid": "0",
        "url": SITE,
        "previewenabled": enabled,
        "preview": {
            "previewurl": THUMBNAIL,
            "title": "\n   A Made-up Example Site\n  ",
            "description": "A made-up description of a made-up site.",
        },
    }]);
    Message {
        content: format!("<p>see <a href=\"{SITE}\">{SITE}</a></p>"),
        properties: Some(serde_json::json!({"links": links.to_string()}).to_string()),
        ..own_message()
    }
}

/// The rig with `message` as the a–b chat's one message.
fn rig_with(message: Message) -> Rig {
    let rig = rig();
    rig.core.messages.lock().unwrap().insert(AB.to_owned(), vec![message]);
    rig
}

fn start_edit(view: &Entity<ChatView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.act(MessageAction::Edit, &NOON.to_string(), window, cx);
        });
    });
    draw(cx);
}

/// The one edit the box sent.
fn edited(rig: &Rig) -> MessageText {
    let actions = std::mem::take(&mut *rig.core.actions.lock().unwrap());
    assert_eq!(actions.len(), 1, "{actions:?}");
    match &actions[0] {
        Action::Edit { text, .. } => text.clone(),
        other => panic!("not an edit: {other:?}"),
    }
}

#[test]
fn an_edit_shows_the_messages_card_reads_none_and_sends_it_on() {
    let rig = rig_with(own_linked_message(true));
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    start_edit(&view, cx);
    assert_eq!(shown(&compose, cx), Some(site_preview()));
    assert!(cx.debug_bounds("compose-link-preview").is_some());
    assert!(cx.debug_bounds("compose-link-preview-remove").is_some());
    type_text(cx, " and more words");
    keys(cx, "enter");
    assert!(asked(&rig).is_empty(), "an edit reads no preview");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), true)));
    assert!(shown(&compose, cx).is_none(), "the box is emptied");
}

#[test]
fn the_close_mark_in_an_edit_sends_the_preview_turned_off() {
    let rig = rig_with(own_linked_message(true));
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    start_edit(&view, cx);
    click(cx, "compose-link-preview-remove");
    assert!(shown(&compose, cx).is_none());
    assert!(cx.debug_bounds("compose-link-preview").is_none());
    keys(cx, "enter");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), false)));
}

#[test]
fn an_edit_of_a_preview_turned_off_shows_no_card_and_keeps_it_off() {
    let rig = rig_with(own_linked_message(false));
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    start_edit(&view, cx);
    assert!(shown(&compose, cx).is_none());
    assert!(cx.debug_bounds("compose-link-preview").is_none());
    keys(cx, "enter");
    assert!(asked(&rig).is_empty());
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), false)));
}

#[test]
fn an_edit_without_its_link_sends_no_preview_and_reads_none_for_a_new_link() {
    let rig = rig_with(own_linked_message(true));
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    start_edit(&view, cx);
    keys(cx, "ctrl-a backspace");
    assert!(
        shown(&compose, cx).is_none(),
        "the link taken out takes its card with it"
    );
    type_text(cx, "https://docs.example.org");
    keys(cx, "space");
    assert!(asked(&rig).is_empty(), "an edit reads no preview");
    assert!(shown(&compose, cx).is_none());
    keys(cx, "enter");
    assert!(edited(&rig).link_preview().is_none());
}

#[test]
fn a_refused_edit_gives_its_card_back_as_the_user_left_it() {
    let rig = rig_with(own_linked_message(true));
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    start_edit(&view, cx);
    // the engine refuses before it makes a row (here: stopped)
    *rig.core.stopped.lock().unwrap() = true;
    keys(cx, "enter");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), true)));
    assert_eq!(shown(&compose, cx), Some(site_preview()), "the card is back");

    click(cx, "compose-link-preview-remove");
    keys(cx, "enter");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), false)));
    assert!(shown(&compose, cx).is_none(), "it stays removed");
    *rig.core.stopped.lock().unwrap() = false;
    keys(cx, "enter");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), false)));
    assert!(asked(&rig).is_empty());
}

#[test]
fn a_refused_post_keeps_the_preview_the_user_removed_off() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    click(cx, "compose-link-preview-remove");
    // the engine refuses before it makes a row (here: stopped)
    *rig.core.stopped.lock().unwrap() = true;
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&site_preview(), false)));
    assert!(shown(&compose, cx).is_none(), "it stays removed");
    *rig.core.stopped.lock().unwrap() = false;
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&site_preview(), false)));
    assert_eq!(asked(&rig), [SITE], "a removed preview isn't read again");
}

#[test]
fn a_removed_link_typed_again_sends_its_preview_off() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    click(cx, "compose-link-preview-remove");
    keys(cx, "ctrl-a backspace");
    type_text(cx, "https://www.example.org");
    keys(cx, "space");
    assert!(shown(&compose, cx).is_none());
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&site_preview(), false)));
    assert_eq!(asked(&rig), [SITE]);
}

#[test]
fn an_edit_after_a_removal_on_its_way_keeps_the_preview_off() {
    let rig = rig_with(own_linked_message(true));
    let removal = Command::RemoveLinkPreview {
        conversation: AB.to_owned(),
        message_id: NOON.to_string(),
        url: SITE.to_owned(),
        links: serde_json::json!([]),
    };
    let mut row = outbox_row(1, OutboxKind::RemoveLinkPreview, OutboxState::Pending);
    row.conversation_id = Some(AB.to_owned());
    row.payload = serde_json::to_string(&removal).unwrap();
    *rig.core.unsettled.lock().unwrap() = vec![row];
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    // the stored message still has its preview on: the sync after the removal didn't come yet
    start_edit(&view, cx);
    assert!(shown(&compose, cx).is_none());
    keys(cx, "enter");
    assert_eq!(edited(&rig).link_preview(), Some((&site_preview(), false)));
}

#[test]
fn a_page_without_a_picture_shows_its_card_without_one_and_the_send_carries_it() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "https://news.example.org");
    keys(cx, "space");
    assert_eq!(shown(&compose, cx), Some(news_preview()));
    let card = cx.debug_bounds("compose-link-preview").expect("the card in the box");
    assert_eq!(card.size.height, px(teams_ui::link_preview::CARD_HEIGHT));
    assert!(cx.debug_bounds("link-preview-title-compose").is_some());
    assert!(cx.debug_bounds("link-preview-picture-compose").is_none(), "no picture");
    assert!(cx.debug_bounds("compose-link-preview-remove").is_some());
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&news_preview(), true)));
}

#[test]
fn of_two_links_the_box_reads_shows_and_sends_the_first_link_s_preview_only() {
    let rig = rig();
    let (view, cx) = chat_window(&rig);
    let compose = compose(&view, cx);
    type_text(cx, "Two made-up links https://www.example.org");
    keys(cx, "space");
    type_text(cx, "and https://news.example.org");
    keys(cx, "space");
    assert_eq!(asked(&rig), [SITE], "the second link is not read");
    assert_eq!(shown(&compose, cx), Some(site_preview()));
    keys(cx, "enter");
    assert_eq!(sent(&rig).link_preview(), Some((&site_preview(), true)));
}
