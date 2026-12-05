//! The compose box's read of a link's preview (`teams_proto::UrlPreviewRead`, `GET urlp/v1/url/richInfo`) and the
//! preview a message carries in `properties.links` (`MessageText::with_link_preview`), against the synthetic fixture
//! `tests/fixtures/chatsvc/link-preview-compose.json`. Every site, title and id is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use serde_json::{Value, json};
use teams_proto::chat::{MessageText, link_previews, parse_html};
use teams_proto::{Author, Cloud, Mri, Read as _, Request as _, Response, SendMessage, UrlPreview, UrlPreviewRead};

const FIXTURE: &str = include_str!("../../../tests/fixtures/chatsvc/link-preview-compose.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn answer(body: &Value) -> Response {
    Response::new(200, serde_json::to_vec(body).unwrap())
}

/// The fixture's page as the gateway answered it.
fn read_page() -> UrlPreview {
    let fixture = fixture();
    let read = UrlPreviewRead::of("https://www.example.org").unwrap();
    read.read_answer(&Cloud::Microsoft, &answer(&fixture["richInfo"]))
        .unwrap()
}

/// A text of one paragraph with `url` linked in it.
fn text_with(url: &str) -> MessageText {
    let html = format!("<p>Made-up check <a href=\"{url}\">{url}</a> </p>");
    MessageText::new(parse_html(&html), []).unwrap()
}

/// `properties.links` of `text`, as a write sends it, read back from its JSON string.
fn links_of(text: &MessageText) -> Value {
    let request = SendMessage::new(
        "19:made-up@unq.gbl.spaces",
        Author::new(Mri::new("8:orgid:00000000-0000-0000-0000-00000000000a"), "A"),
        text.clone(),
    );
    let body = request.body().unwrap();
    serde_json::from_str(body["properties"]["links"].as_str().unwrap()).unwrap()
}

#[test]
fn the_read_asks_the_gateway_s_rich_info_of_the_link_only() {
    let read = UrlPreviewRead::of(" https://www.example.org/a?b=1&c=2 ").unwrap();
    assert_eq!(read.url(), "https://www.example.org/a?b=1&c=2");
    assert_eq!(read.service(), teams_proto::Service::Ams);
    let endpoint = read.endpoint();
    assert_eq!(endpoint.segments(), ["urlp", "v1", "url", "richInfo"]);
    assert_eq!(
        endpoint.query(),
        [("url".to_owned(), "https://www.example.org/a?b=1&c=2".to_owned())]
    );
    for refused in [
        "javascript:alert(1)",
        "ftp://example.org/f",
        "mailto:a@example.org",
        "https://",
        "not a link",
    ] {
        assert!(UrlPreviewRead::of(refused).is_none(), "{refused}");
    }
    assert!(UrlPreviewRead::of(&format!("https://example.org/{}", "a".repeat(2100))).is_none());
}

#[test]
fn the_answer_gives_the_title_description_and_the_gateway_s_thumbnail() {
    let preview = read_page();
    assert_eq!(preview.url, "https://www.example.org");
    assert_eq!(preview.title, "\n            A Made-up Example Site\n        ");
    assert_eq!(
        preview.description.as_deref(),
        Some("A made-up description of a made-up site.")
    );
    assert_eq!(
        preview.picture.as_deref(),
        Some(
            "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/image/Thumbnail?url=https%3a%2f%2fwww.example.org%2fstatic%2fmade-up-social.jpg"
        )
    );
    assert_eq!(preview.site(), "www.example.org");
    assert!(preview.has_card());
    assert!(preview.is_in(&Cloud::Microsoft));
}

#[test]
fn a_page_with_a_title_alone_is_a_preview_without_a_card() {
    let fixture = fixture();
    let read = UrlPreviewRead::of("https://docs.example.org").unwrap();
    let preview = read
        .read_answer(&Cloud::Microsoft, &answer(&fixture["titleOnly"]))
        .unwrap();
    assert_eq!(preview.title, "Made-up Documentation");
    assert_eq!(
        (preview.description.as_deref(), preview.picture.as_deref()),
        (None, None)
    );
    assert!(!preview.has_card());
    let described = UrlPreview {
        description: Some("Made-up words".to_owned()),
        ..preview
    };
    assert!(described.has_card());
}

#[test]
fn a_failed_read_or_an_answer_of_another_shape_is_no_preview() {
    let fixture = fixture();
    let read = UrlPreviewRead::of("https://www.example.org").unwrap();
    let microsoft = Cloud::Microsoft;
    assert!(
        read.read_answer(&microsoft, &Response::new(404, b"{}".to_vec()))
            .is_none()
    );
    assert!(
        read.read_answer(&microsoft, &Response::new(200, b"not json".to_vec()))
            .is_none()
    );
    assert!(read.read_answer(&microsoft, &answer(&json!({"urlInfo": []}))).is_none());
    let mut untitled = fixture["richInfo"].clone();
    untitled["urlInfo"]["title"] = json!("   ");
    assert!(read.read_answer(&microsoft, &answer(&untitled)).is_none());
}

#[test]
fn a_thumbnail_off_the_gateway_is_left_out() {
    let fixture = fixture();
    let read = UrlPreviewRead::of("https://www.example.org").unwrap();
    for picture in [
        "https://www.example.org/static/made-up-social.jpg",
        "https://evil.example/urlp/v1/url/image/Thumbnail?url=https%3a%2f%2fexample.org%2fa.jpg",
        "javascript:alert(1)",
    ] {
        let mut changed = fixture["richInfo"].clone();
        changed["urlInfo"]["thumbnail"] = json!(picture);
        let preview = read.read_answer(&Cloud::Microsoft, &answer(&changed)).unwrap();
        assert_eq!(preview.picture, None, "{picture}");
    }
    // an own server's account takes only its own server's thumbnail
    let own = Cloud::own("https://teams.example:8443").unwrap();
    let preview = read.read_answer(&own, &answer(&fixture["richInfo"])).unwrap();
    assert_eq!(preview.picture, None);
    let mut on_own = fixture["richInfo"].clone();
    on_own["urlInfo"]["thumbnail"] =
        json!("https://teams.example:8443/ams/urlp/v1/url/image/Thumbnail?url=https%3A%2F%2Fexample.org%2Fa.jpg");
    assert!(read.read_answer(&own, &answer(&on_own)).unwrap().picture.is_some());
}

#[test]
fn a_send_carries_the_preview_as_teams_box_sends_it() {
    let fixture = fixture();
    let preview = read_page();
    let on = text_with("https://www.example.org").with_link_preview(preview.clone(), true);
    assert_eq!(links_of(&on), fixture["sent"]["on"]);
    let removed = text_with("https://www.example.org").with_link_preview(preview, false);
    assert_eq!(links_of(&removed), fixture["sent"]["removed"]);

    let read = UrlPreviewRead::of("https://docs.example.org").unwrap();
    let title_only = read
        .read_answer(&Cloud::Microsoft, &answer(&fixture["titleOnly"]))
        .unwrap();
    let sent = text_with("https://docs.example.org").with_link_preview(title_only, true);
    assert_eq!(links_of(&sent), fixture["sent"]["titleOnly"]);
}

#[test]
fn a_preview_of_another_link_than_the_first_is_not_carried() {
    let text = text_with("https://other.example.org").with_link_preview(read_page(), true);
    assert!(text.link_preview().is_none());
    assert_eq!(
        links_of(&text),
        json!([{"@type": "http://schema.skype.com/HyperLink", "itemid": "0", "url": "https://other.example.org",
                "previewenabled": true, "preview": {"previewurl": ""}}])
    );
}

#[test]
fn the_reader_draws_the_sent_preview_and_none_for_a_removed_or_title_only_one() {
    let fixture = fixture();
    let on = link_previews(Some(&json!(fixture["sent"]["on"].to_string())));
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].title, "A Made-up Example Site");
    assert_eq!(on[0].site, "www.example.org");
    for none in ["removed", "titleOnly"] {
        assert!(link_previews(Some(&fixture["sent"][none])).is_empty(), "{none}");
    }
}

#[test]
fn the_outbox_keeps_the_preview_and_refuses_one_off_the_account_s_cloud() {
    let text = text_with("https://www.example.org").with_link_preview(read_page(), false);
    let stored = serde_json::to_value(&text).unwrap();
    let back: MessageText = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(back.link_preview(), Some((&read_page(), false)));
    assert_eq!(links_of(&back), links_of(&text));

    let mut forged = stored;
    forged["link_preview"][0]["picture"] = json!("https://evil.example/a.jpg");
    assert!(serde_json::from_value::<MessageText>(forged).is_err());

    // a text moved to an own server's cloud keeps no Microsoft thumbnail
    let own = Cloud::own("https://teams.example:8443").unwrap();
    let moved = text.for_cloud(&own).unwrap();
    assert!(moved.link_preview().is_none());
}
