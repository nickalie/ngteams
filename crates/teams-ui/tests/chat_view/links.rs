//! A link's preview card under a message's text, drawn as Teams draws it (`teams_ui::link_preview`), on GPUI's test
//! context over the fake engine: the card in the bubble under the text, its picture asked of the engine by the entry's
//! `previewurl` and drawn on its left, as high as the card; a click on the card opens the link; a link whose preview is
//! off draws none. The account's own message has "Remove URL preview" (×) on each card, whose click asks the engine to
//! take that preview off; someone else's has none. The message is the synthetic fixture `tests/fixtures/chatsvc/link-preview.json`: every word, link
//! and id is made up.

use std::sync::Arc;

use gpui::{Bounds, Entity, Modifiers, Pixels, VisualTestContext, px};
use serde_json::Value;
use teams_store::{Message, OutboxEntry, OutboxKind, OutboxState};
use teams_ui::link_preview::{CARD_HEIGHT, CARD_MAX_WIDTH, CLOSE_MARK, PICTURE_WIDTH};

use teams_core::Action;
use teams_ui::chat_view::{ChatView, MessageAction};

use super::common::{LAB_A, LAB_B, Rig};
use super::{AB, NOON, chat_window, draw, message, rig_with, trace};

const FIXTURE: &str = include_str!("../../../../tests/fixtures/chatsvc/link-preview.json");
const ID: &str = "401";

/// The fixture's message, from b, as the store keeps it (its `properties` JSON text), and its preview's picture link.
fn link_message() -> (Message, String) {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let read_back = &fixture["read_back"];
    let mut stored = message(ID, LAB_B, read_back["content"].as_str().unwrap(), NOON);
    stored.properties = Some(read_back["properties"].to_string());
    let links: Value = serde_json::from_str(read_back["properties"]["links"].as_str().unwrap()).unwrap();
    let picture = links[0]["preview"]["previewurl"].as_str().unwrap().to_owned();
    (stored, picture)
}

/// A made-up PNG, 32 by 16.
fn png() -> teams_core::PictureBytes {
    let mut bytes = Vec::new();
    image::RgbaImage::from_pixel(32, 16, image::Rgba([200, 160, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    Arc::new(teams_proto::PastedPicture {
        format: teams_proto::PastedFormat::Png,
        bytes,
    })
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    draw(cx);
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}

#[test]
fn a_link_s_preview_is_drawn_as_its_card_under_the_text_and_opens_the_link() {
    let (stored, picture) = link_message();
    let rig = rig_with(vec![stored]);
    rig.core.pictures.lock().unwrap().insert(picture, png());
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    draw(cx);
    cx.run_until_parked();
    let card = bounds(cx, &format!("link-preview-{ID}-0")).expect("the preview's card");
    let bubble = bounds(cx, &format!("bubble-{ID}")).expect("the bubble");
    // under the text's line
    assert!(
        card.top() >= bubble.top() + px(20.0),
        "under the text: {card:?} {bubble:?}"
    );
    assert!(
        card.left() >= bubble.left() && card.right() <= bubble.right() && card.bottom() <= bubble.bottom(),
        "in the bubble: {card:?} {bubble:?}"
    );
    assert_eq!(card.size.height, px(CARD_HEIGHT), "{card:?}");
    // as wide as Teams draws it, however short the text, and the bubble as wide as the card
    assert_eq!(card.size.width, px(CARD_MAX_WIDTH), "{card:?}");
    assert_eq!(
        card.left() - bubble.left(),
        bubble.right() - card.right(),
        "{card:?} {bubble:?}"
    );
    let shown = bounds(cx, &format!("link-preview-picture-{ID}-0")).expect("its picture, asked of the engine");
    assert_eq!(
        (shown.size.width, shown.size.height),
        (px(PICTURE_WIDTH), px(CARD_HEIGHT))
    );
    assert_eq!(shown.left(), card.left(), "on the card's left");
    assert!(bounds(cx, &format!("link-preview-title-{ID}-0")).is_some());
    // only the preview left on: the second link's is off
    assert!(bounds(cx, &format!("link-preview-{ID}-1")).is_none());

    cx.simulate_click(card.center(), Modifiers::none());
    draw(cx);
    assert_eq!(cx.opened_url().as_deref(), Some("http://made-up.example.test"));
}

#[test]
fn someone_else_s_card_has_no_close_mark() {
    let (stored, _) = link_message();
    let rig = rig_with(vec![stored]);
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    let card = bounds(cx, &format!("link-preview-{ID}-0")).expect("the preview's card");
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
    let title = bounds(cx, &format!("link-preview-title-{ID}-0")).expect("its title");
    assert_eq!(
        card.right() - title.right(),
        px(12.0),
        "with no mark, the title keeps the full width: {title:?} {card:?}"
    );
}

#[test]
fn the_close_mark_on_an_own_card_asks_the_engine_to_take_its_preview_off() {
    let (mut stored, _) = link_message();
    stored.sender = Some(LAB_A.to_owned());
    stored.sender_name = None;
    let rig = rig_with(vec![stored]);
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    let card = bounds(cx, &format!("link-preview-{ID}-0")).expect("the preview's card");
    // shown at all times, with no hover, at the card's top right
    let close = bounds(cx, &format!("link-preview-remove-{ID}-0")).expect("its close mark");
    assert!(
        close.right() <= card.right() && close.left() > card.center().x && close.bottom() < card.center().y,
        "at the card's top right: {close:?} {card:?}"
    );
    assert_eq!(close.size.width, px(CLOSE_MARK), "as big as Teams draws it: {close:?}");
    let title = bounds(cx, &format!("link-preview-title-{ID}-0")).expect("its title");
    assert!(
        title.right() <= close.left(),
        "the title stops before the mark: {title:?} {close:?}"
    );
    assert!(rig.core.actions.lock().unwrap().is_empty());

    cx.simulate_click(close.center(), Modifiers::none());
    draw(cx);
    assert_eq!(
        *rig.core.actions.lock().unwrap(),
        [Action::RemoveLinkPreview {
            conversation: AB.to_owned(),
            message_id: ID.to_owned(),
            url: "http://made-up.example.test".to_owned(),
        }]
    );
    assert_eq!(cx.opened_url(), None, "the click doesn't open the link");
}

#[test]
fn an_own_card_has_no_close_mark_while_an_edit_of_its_message_is_on_its_way() {
    let (mut stored, _) = link_message();
    stored.sender = Some(LAB_A.to_owned());
    stored.sender_name = None;
    let rig = rig_with(vec![stored]);
    let edit = teams_core::Command::Edit {
        conversation: AB.to_owned(),
        message_id: ID.to_owned(),
        text: teams_proto::chat::MessageText::plain("made-up words").unwrap(),
        original: teams_core::Sent {
            client_message_id: "1".to_owned(),
            compose_time_ms: NOON,
            arrival_time_ms: NOON,
            attachment_properties: None,
        },
    };
    let mut row = super::common::outbox_row(1, teams_store::OutboxKind::Edit, teams_store::OutboxState::Pending);
    row.conversation_id = Some(AB.to_owned());
    row.payload = serde_json::to_string(&edit).unwrap();
    *rig.core.unsettled.lock().unwrap() = vec![row];
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    assert!(bounds(cx, &format!("link-preview-{ID}-0")).is_some());
    // the removal sends the stored links, which the edit is about to change
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
}

/// The fixture's message as the account's own, with `rows` in the outbox.
fn own_card(rows: Vec<OutboxEntry>) -> (Rig, Entity<ChatView>, &'static mut VisualTestContext) {
    let (mut stored, _) = link_message();
    stored.sender = Some(LAB_A.to_owned());
    stored.sender_name = None;
    let rig = rig_with(vec![stored]);
    *rig.core.unsettled.lock().unwrap() = rows;
    let (written_trace, _) = trace();
    let (view, cx) = chat_window(&rig, written_trace);
    (rig, view, cx)
}

fn removal_row(id: i64, url: &str, state: OutboxState) -> OutboxEntry {
    let removal = teams_core::Command::RemoveLinkPreview {
        conversation: AB.to_owned(),
        message_id: ID.to_owned(),
        url: url.to_owned(),
        links: serde_json::json!([]),
    };
    let mut row = super::common::outbox_row(id, OutboxKind::RemoveLinkPreview, state);
    row.conversation_id = Some(AB.to_owned());
    row.payload = serde_json::to_string(&removal).unwrap();
    row
}

#[test]
fn an_own_card_has_no_close_mark_while_a_removal_the_message_does_not_show_yet_is_on_its_way() {
    // sent, but the store still shows the preview on: another removal would send it on again
    let (_rig, _view, cx) = own_card(vec![removal_row(1, "http://made-up.example.test", OutboxState::Sent)]);
    assert!(bounds(cx, &format!("link-preview-{ID}-0")).is_some());
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
}

#[test]
fn an_own_card_keeps_its_close_mark_after_a_refused_removal_or_one_the_message_shows() {
    let rows = vec![
        removal_row(1, "http://made-up.example.test", OutboxState::Failed),
        // the fixture's second link, whose preview the message already shows off
        removal_row(2, "https://off.example.test/", OutboxState::Sent),
    ];
    let (_rig, _view, cx) = own_card(rows);
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_some());
}

#[test]
fn an_own_card_has_no_close_mark_while_the_box_edits_its_message() {
    let (_rig, view, cx) = own_card(Vec::new());
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_some());
    cx.update(|window, cx| view.update(cx, |view, cx| view.act(MessageAction::Edit, ID, window, cx)));
    // the edit's send keeps the preview on, so it would undo a removal made now
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
}

#[test]
fn an_own_card_has_no_close_mark_while_a_removal_of_unknown_outcome_may_have_taken_its_preview_off() {
    let mut row = removal_row(1, "http://made-up.example.test", OutboxState::Failed);
    // as the outbox fails a removal whose answer was lost: it has no `clientmessageid` to look for
    row.last_error = Some("made-up error; whether it arrived is unknown, so it isn't sent again".to_owned());
    let (_rig, _view, cx) = own_card(vec![row]);
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
}

#[test]
fn a_removal_queued_in_another_view_turns_the_preview_of_the_box_s_edit_off() {
    let (rig, view, cx) = own_card(Vec::new());
    cx.update(|window, cx| view.update(cx, |view, cx| view.act(MessageAction::Edit, ID, window, cx)));
    let compose = cx.update(|_, cx| view.read(cx).compose().clone());
    assert!(cx.update(|_, cx| compose.read(cx).shown_link_preview().is_some()));
    rig.send(teams_core::Event::Outbox(removal_row(
        1,
        "http://made-up.example.test",
        OutboxState::Pending,
    )));
    draw(cx);
    cx.run_until_parked();
    // the edit's send would else turn the removed preview on again
    assert!(cx.update(|_, cx| compose.read(cx).shown_link_preview().is_none()));
}

#[test]
fn the_read_only_app_draws_an_own_card_without_its_close_mark() {
    let (mut stored, _) = link_message();
    stored.sender = Some(LAB_A.to_owned());
    stored.sender_name = None;
    let rig = rig_with(vec![stored]);
    *rig.core.read_only.lock().unwrap() = true;
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    assert!(bounds(cx, &format!("link-preview-{ID}-0")).is_some());
    assert!(bounds(cx, &format!("link-preview-remove-{ID}-0")).is_none());
}

#[test]
fn a_card_whose_page_has_no_picture_is_drawn_without_one() {
    let links = serde_json::json!([{
        "@type": "http://schema.skype.com/HyperLink",
        "itemid": "0",
        "url": "https://news.example.org",
        "previewenabled": true,
        "preview": {"previewurl": "", "title": "Made-up News", "description": "A made-up page without a picture."}
    }]);
    let mut stored = message(
        ID,
        LAB_B,
        "<p><a href=\"https://news.example.org\">https://news.example.org</a></p>",
        NOON,
    );
    stored.properties = Some(serde_json::json!({"links": links.to_string()}).to_string());
    let rig = rig_with(vec![stored]);
    let (written_trace, _) = trace();
    let (_view, cx) = chat_window(&rig, written_trace);
    let card = bounds(cx, &format!("link-preview-{ID}-0")).expect("the preview's card");
    assert_eq!(card.size.height, px(CARD_HEIGHT), "{card:?}");
    assert!(bounds(cx, &format!("link-preview-title-{ID}-0")).is_some());
    assert!(
        bounds(cx, &format!("link-preview-picture-{ID}-0")).is_none(),
        "no picture"
    );
}
