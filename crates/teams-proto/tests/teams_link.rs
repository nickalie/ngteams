//! Teams' chat, channel and message links read by their shape (`teams_proto::TeamsLink`), over the synthetic fixture
//! of each captured shape (`tests/fixtures/links/copy-links.json`) and made-up links that are not one.

use serde_json::Value;
use teams_proto::{LinkTarget, TeamsLink};

const FIXTURE: &str = include_str!("../../../tests/fixtures/links/copy-links.json");

/// The fixture's placeholders and the made-up values the test puts in their place.
const FILLED: [(&str, &str); 5] = [
    ("<guid:a>", "00000000-0000-4000-8000-00000000000a"),
    ("<guid:b>", "00000000-0000-4000-8000-00000000000b"),
    ("<guid:tenant>", "00000000-0000-4000-8000-0000000000f1"),
    ("<guid:TENANT>", "00000000-0000-4000-8000-0000000000F1"),
    ("<guid:group>", "00000000-0000-4000-8000-0000000000e1"),
];

fn filled(text: &str) -> String {
    FILLED.iter().fold(text.to_owned(), |text, (placeholder, value)| {
        text.replace(placeholder, value)
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// What a fixture entry's `opens` names.
fn expected(opens: &Value) -> Option<LinkTarget> {
    if let Some(chat) = text(opens, "chat") {
        return Some(LinkTarget::Chat { chat });
    }
    if let Some(channel) = text(opens, "channel") {
        return Some(LinkTarget::Channel { channel });
    }
    Some(LinkTarget::Message {
        conversation: text(opens, "conversation")?,
        message: text(opens, "message")?,
        post: text(opens, "post"),
        created: opens.get("created").and_then(Value::as_i64),
    })
}

#[test]
fn every_captured_shape_reads_as_what_it_opens() {
    let fixture: Value = serde_json::from_str(&filled(FIXTURE)).unwrap();
    let links = fixture["links"].as_array().unwrap();
    assert!(links.len() >= 7);
    for link in links {
        let url = link["url"].as_str().unwrap();
        let read = TeamsLink::read(url).unwrap_or_else(|| panic!("{}: not read", link["shape"]));
        assert_eq!(Some(read.target), expected(&link["opens"]), "{}", link["shape"]);
        assert_eq!(read.tenant, text(link, "tenant"), "{}", link["shape"]);
    }
}

#[test]
fn spaces_around_a_link_and_the_hosts_case_do_not_matter() {
    let link = "  HTTPS://Teams.Microsoft.COM/l/chat/19%3Aabc%40thread.v2/0 \n";
    assert_eq!(
        TeamsLink::read(link).map(|read| read.target),
        Some(LinkTarget::Chat {
            chat: "19:abc@thread.v2".to_owned()
        })
    );
}

#[test]
fn a_chat_link_to_a_channel_opens_the_channel_and_the_notes_chat_is_a_chat() {
    let channel = TeamsLink::read("https://teams.microsoft.com/l/chat/19%3Aabc%40thread.tacv2/0").unwrap();
    assert_eq!(
        channel.target,
        LinkTarget::Channel {
            channel: "19:abc@thread.tacv2".to_owned()
        }
    );
    let notes = TeamsLink::read("msteams:/l/chat/48%3Anotes/conversations").unwrap();
    assert_eq!(
        notes.target,
        LinkTarget::Chat {
            chat: "48:notes".to_owned()
        }
    );
}

#[test]
fn a_channel_message_without_a_parent_is_its_own_post() {
    let read = TeamsLink::read("https://teams.microsoft.com/l/message/19:abc@thread.tacv2/1760000000400?createdTime=x")
        .unwrap();
    assert_eq!(
        read.target,
        LinkTarget::Message {
            conversation: "19:abc@thread.tacv2".to_owned(),
            message: "1760000000400".to_owned(),
            post: Some("1760000000400".to_owned()),
            created: None,
        }
    );
    // a chat has no posts: a parent there is not read
    let chat =
        TeamsLink::read("https://teams.microsoft.com/l/message/19:abc@thread.v2/1760000000400?parentMessageId=17")
            .unwrap();
    assert!(matches!(chat.target, LinkTarget::Message { post: None, .. }));
}

#[test]
fn other_links_are_none() {
    for other in [
        "https://teams.microsoft.com/l/meetup-join/19%3ameeting_Synthetic%40thread.v2/0",
        "https://elsewhere.example.test/l/chat/19%3Aabc%40thread.v2/0",
        "http://teams.microsoft.com/l/chat/19%3Aabc%40thread.v2/0",
        "https://teams.microsoft.com/l/chat/0/0?users=someone@example.test",
        "https://teams.microsoft.com/l/chat/19%3Anot%20an%20id%40thread.v2/0",
        "https://teams.microsoft.com/l/channel/19%3Aabc%40thread.v2/General",
        "https://teams.microsoft.com/l/message/19:abc@thread.v2/not-a-number",
        "https://teams.microsoft.com/l/message/19:abc@thread.v2",
        "https://teams.microsoft.com/l/message/19:abc@thread.v2/123456789012345678901",
        "https://teams.microsoft.com/l/team/19%3Aabc%40thread.tacv2/conversations",
        "https://teams.microsoft.com/l/chat/%FF/0",
        "https://teams.microsoft.com/l/chat/%20/0",
        "https://teams.microsoft.com/x/chat/19%3Aabc%40thread.v2/0",
        "https://teams.microsoft.com/",
        "https://teams.microsoft.com",
        "msteams:l/chat/19%3Aabc%40thread.v2/0",
        "msteams://[/l/chat",
        "msteams",
        "not a link",
        "",
    ] {
        assert_eq!(TeamsLink::read(other), None, "{other:?}");
    }
}

#[test]
fn a_tenant_that_is_no_guid_is_left_out() {
    let read =
        TeamsLink::read("https://teams.microsoft.com/l/channel/19%3Aabc%40thread.tacv2/x?tenantId=nope").unwrap();
    assert_eq!(read.tenant, None);
}
