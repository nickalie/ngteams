//! A link's preview taken off a sent message (`PUT …/messages/<id>/properties?name=links`): the author's message
//! takes the new list, its readers get the update, and nobody else may set it. Every link and word is made up.

use std::time::Duration;

use serde_json::{Value, json};
use teams_proto::chat::{ChatReads, MessageText};
use teams_proto::{Author, Mri, RemoveLinkPreview, SendMessage};

use super::{client, messages::Pair};
use crate::support::backends;

fn links() -> Value {
    json!([{
        "@type": "http://schema.skype.com/HyperLink",
        "itemid": "0",
        "url": "https://www.example.org",
        "previewenabled": true,
        "preview": {"previewurl": "", "title": "A made-up page", "description": "A made-up description"}
    }])
}

#[tokio::test(flavor = "multi_thread")]
async fn the_author_takes_a_link_preview_off_and_the_reader_gets_the_new_list() {
    for backend in backends() {
        let pair = Pair::start(backend).await;
        let a = client(&pair.server, "a@own.test", &pair.a_id).await;
        let b = client(&pair.server, "b@own.test", &pair.b_id).await;
        let send = SendMessage::new(
            &pair.chat,
            Author::new(Mri::new(format!("8:orgid:{}", pair.a_id)), "Ada"),
            MessageText::plain("a made-up link https://www.example.org").unwrap(),
        );
        let posted = a.write(send).await.unwrap();
        assert_eq!(posted.status(), 201);
        let page = ChatReads::new(&b).messages(&pair.chat, 200).await.unwrap();
        let id = page.messages[0].id.clone();
        let mut events = pair
            .server
            .app
            .fanout
            .subscribe(&format!("push:8:orgid:{}", pair.b_id))
            .await
            .unwrap();
        let remove = RemoveLinkPreview::new(&pair.chat, &id, Some(&links()), "https://www.example.org").unwrap();

        let theirs = b.write(remove.clone()).await.unwrap();
        assert_ne!(theirs.status(), 200, "only the author sets it");
        assert_eq!(a.write(remove.clone()).await.unwrap().status(), 200);

        let event: Value = serde_json::from_slice(
            &tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(event["resourceType"], "MessageUpdate");
        assert_eq!(event["resource"]["properties"]["links"], remove.links());
        let page = ChatReads::new(&b).messages(&pair.chat, 200).await.unwrap();
        assert_eq!(page.messages[0].properties["links"], remove.links());
        let read: Value = serde_json::from_str(remove.links()).unwrap();
        assert_eq!(read[0]["previewenabled"], json!(false));
        pair.stop().await;
    }
}
