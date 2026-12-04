//! The client's own requests for outgoing webhooks against the server, as browser Teams sends them: Manage team's
//! create (the interceptor bot, the picture, the definition), list (the team's apps read), change and remove through
//! the engine (`TeamWrite`, `outgoing_webhooks`), and a channel post the composer makes with the webhook's bot mention
//! (`MessageText::new_with_bots`), whose replies the engine syncs. Teams, people, webhooks and messages are synthetic.

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::Method;
use serde_json::json;
use teams_core::EngineError;
use teams_core::engine::Action;
use teams_proto::chat::{Marks, MessageText, Node, RichText};
use teams_proto::{
    INTERCEPTOR_BOT, Mri, OutgoingWebhook, TeamWrite, WEBHOOK_PICTURE_REFUSED, WebhookForm, WebhookPicture,
    reply_chain_id,
};
use teams_store::OutboxState;

use super::receiver::{Receiver, Reply, hmac};
use super::{Crew, key_of};
use crate::bots::png;
use crate::support::backends;
use crate::teams::{ORIGIN, Seat};

fn form(name: &str, url: &str, picture: WebhookPicture) -> WebhookForm {
    WebhookForm {
        name: name.to_owned(),
        callback_url: url.to_owned(),
        description: format!("{name} answers"),
        picture,
    }
}

fn create(crew: &Crew, form: WebhookForm) -> TeamWrite {
    TeamWrite::CreateOutgoingWebhook {
        team: crew.team.clone(),
        group: crew.group.clone(),
        form,
    }
}

async fn write(seat: &Seat, write: TeamWrite) -> Result<teams_core::TeamWritten, EngineError> {
    seat.engine.team_write(write, None).await
}

/// The refusal code of a team write the server or the engine refused.
fn refusal(result: Result<teams_core::TeamWritten, EngineError>) -> Option<String> {
    match result {
        Err(EngineError::TeamNotChanged { code }) => code,
        other => panic!("not refused: {other:?}"),
    }
}

async fn listed(seat: &Seat, team: &str) -> Vec<OutgoingWebhook> {
    seat.engine.outgoing_webhooks(team).await.unwrap()
}

fn only(hooks: &[OutgoingWebhook]) -> &OutgoingWebhook {
    assert_eq!(hooks.len(), 1, "{hooks:?}");
    &hooks[0]
}

/// The webhook's picture as `upn` reads it from AMS.
async fn picture(crew: &Crew, upn: &str, hook: &OutgoingWebhook) -> Option<Vec<u8>> {
    let url = hook.picture_url.as_deref()?;
    let (status, bytes) = crew
        .ams(upn, Method::GET, url.strip_prefix(ORIGIN).unwrap(), None)
        .await;
    (status == 200).then_some(bytes)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_manages_a_webhook_through_the_client_engine_and_a_member_sees_it() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let team = crew.team.clone();
        assert!(listed(&crew.ada, &team).await.is_empty());
        let first = png(16, 16);
        let made = write(
            &crew.ada,
            create(
                &crew,
                form(
                    "Build bot",
                    "https://hooks.example.test/build",
                    WebhookPicture::Set(first.clone()),
                ),
            ),
        )
        .await
        .unwrap();
        let created = made.created_webhook.expect("the create answer's webhook and token");
        assert_eq!(created.webhook.name, "Build bot");
        assert_eq!(key_of(created.token.as_str()).len(), 32);
        let id = created.webhook.id.clone();
        let interceptor = crew
            .ada
            .client
            .read(&teams_proto::InterceptorMember { team: team.clone() })
            .await
            .unwrap();
        assert_eq!(
            interceptor.status(),
            200,
            "the create put {INTERCEPTOR_BOT} on the team"
        );

        let hooks = listed(&crew.ada, &team).await;
        let hook = only(&hooks);
        assert_eq!(hook.id, id);
        assert_eq!(hook.mri, format!("28:{id}"));
        assert_eq!(hook.description, "Build bot answers");
        assert!(hook.can_manage);
        assert_eq!(hook.callback_url.as_deref(), Some("https://hooks.example.test/build"));
        assert_eq!(hook.token.as_ref(), Some(&created.token));
        assert_eq!(picture(&crew, "ada@own.test", hook).await, Some(first));
        let mentionable = hook.app().definition.mentionable_bot(true);
        assert_eq!(mentionable, Some(Mri::new(&hook.mri)));

        refusals(&crew).await;

        let second = png(20, 20);
        let change = TeamWrite::ChangeOutgoingWebhook {
            team: team.clone(),
            webhook: Box::new(hook.clone()),
            form: WebhookForm {
                description: "Builds and their tests".to_owned(),
                picture: WebhookPicture::Set(second.clone()),
                ..form("Build bot", "https://hooks.example.test/build", WebhookPicture::Keep)
            },
        };
        write(&crew.ada, change).await.unwrap();
        let hooks = listed(&crew.ada, &team).await;
        let hook = only(&hooks).clone();
        assert_eq!(hook.description, "Builds and their tests");
        assert_eq!(picture(&crew, "ada@own.test", &hook).await, Some(second.clone()));

        member_view(&crew, &team, &second).await;

        let change = TeamWrite::ChangeOutgoingWebhook {
            team: team.clone(),
            webhook: Box::new(hook.clone()),
            form: form("Build bot", "https://hooks.example.test/build", WebhookPicture::Remove),
        };
        write(&crew.ada, change).await.unwrap();
        assert_eq!(only(&listed(&crew.ada, &team).await).picture_url, None);
        let removed = TeamWrite::RemoveApp {
            team: team.clone(),
            app: id.clone(),
        };
        write(&crew.ada, removed).await.unwrap();
        assert!(listed(&crew.ada, &team).await.is_empty());
        assert!(listed(&crew.bert, &team).await.is_empty());
        crew.stop().await;
    }
}

/// A name the team has, in other letters, and a picture the client refuses before any request.
async fn refusals(crew: &Crew) {
    let taken = write(
        &crew.ada,
        create(
            crew,
            form("BUILD BOT", "https://hooks.example.test/other", WebhookPicture::Keep),
        ),
    )
    .await;
    assert_eq!(refusal(taken).as_deref(), Some("OutgoingWebhookNameAlreadyExists"));
    let gif = form(
        "Gif bot",
        "https://hooks.example.test/gif",
        WebhookPicture::Set(b"GIF89a synthetic".to_vec()),
    );
    assert_eq!(
        refusal(write(&crew.ada, create(crew, gif)).await).as_deref(),
        Some(WEBHOOK_PICTURE_REFUSED)
    );
    assert_eq!(listed(&crew.ada, &crew.team).await.len(), 1);
}

/// What the member sees and may do: the webhook and its picture, no address, no token, no write.
async fn member_view(crew: &Crew, team: &str, current: &[u8]) {
    let seen = listed(&crew.bert, team).await;
    let hook = only(&seen);
    assert!(!hook.can_manage);
    assert_eq!(hook.callback_url, None);
    assert_eq!(hook.token, None);
    assert_eq!(picture(crew, "bert@own.test", hook).await.as_deref(), Some(current));
    let removed = TeamWrite::RemoveApp {
        team: team.to_owned(),
        app: hook.id.clone(),
    };
    assert_eq!(refusal(write(&crew.bert, removed).await).as_deref(), Some("Forbidden"));
    let made = create(
        crew,
        form("Member bot", "https://hooks.example.test/member", WebhookPicture::Keep),
    );
    assert_eq!(refusal(write(&crew.bert, made).await).as_deref(), Some("Forbidden"));
    assert!(listed(&crew.cora, team).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_archived_team_takes_no_new_webhook_but_still_lists_its_own() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let team = crew.team.clone();
        let made = form("Kept bot", "https://hooks.example.test/kept", WebhookPicture::Keep);
        write(&crew.ada, create(&crew, made)).await.unwrap();
        let archive = TeamWrite::Archive {
            group: crew.group.clone(),
            site_read_only: false,
        };
        write(&crew.ada, archive).await.unwrap();
        let again = form("Late bot", "https://hooks.example.test/late", WebhookPicture::Keep);
        assert_eq!(
            refusal(write(&crew.ada, create(&crew, again)).await).as_deref(),
            Some("OperationNotAllowedOnArchivedTeam")
        );
        assert_eq!(only(&listed(&crew.ada, &team).await).name, "Kept bot");
        crew.stop().await;
    }
}

/// `seat`'s message to `conversation` that mentions `hook`, as the composer makes it from the picker's choice: the
/// webhook's bot with the webhook's id as its app.
async fn mention(seat: &Seat, conversation: &str, hook: &OutgoingWebhook, words: &str) -> String {
    let app = hook.app();
    let bot = app.definition.mentionable_bot(true).expect("a webhook is a team's bot");
    let text = RichText {
        nodes: vec![Node::Paragraph(vec![
            Node::Mention {
                item_id: "0".into(),
                text: hook.name.clone(),
            },
            Node::Text {
                text: format!(" {words}"),
                marks: Marks::NONE,
            },
        ])],
        truncated: false,
    };
    let apps = BTreeMap::from([(bot.clone(), app.app.id.clone())]);
    let text = MessageText::new_with_bots(text, [("0".to_owned(), bot)], &apps).unwrap();
    let row = seat
        .engine
        .write(Action::Send {
            conversation: conversation.to_owned(),
            text,
        })
        .await
        .unwrap();
    assert_eq!(row.state, OutboxState::Sent, "{row:?}");
    row.message_id.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_post_the_composer_makes_reaches_the_webhook_and_its_replies_show_under_its_name() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let receiver = Receiver::start().await;
        let made = write(
            &crew.ada,
            create(&crew, form("Echo bot", &receiver.url, WebhookPicture::Set(png(8, 8)))),
        )
        .await
        .unwrap()
        .created_webhook
        .unwrap();
        let key = key_of(made.token.as_str());
        receiver.trust(key.clone());
        // the member's composer offers the webhook from the list it reads
        let hooks = listed(&crew.bert, &crew.team).await;
        let hook = only(&hooks).clone();

        receiver.answer(Reply::json(
            &json!({"type": "message", "text": "**Pong** from the echo"}),
        ));
        let post = mention(&crew.bert, &crew.channel, &hook, "status please").await;
        let got = receiver.next().await;
        assert!(got.signed, "{:?}", got.authorization);
        assert_eq!(got.authorization.as_deref(), Some(hmac(&key, &got.body).as_str()));
        assert_eq!(got.activity["id"], post.as_str());
        assert_eq!(got.activity["text"], "<at>Echo bot</at> status please");
        assert_eq!(got.activity["from"]["name"], "Bert Sample");
        let replies = super::delivery::replies_from(&crew.ada, &crew.channel, &post, &hook.id, 1).await;
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0].sender_name.as_deref(), Some("Echo bot"));
        assert!(
            replies[0].content.contains("<strong>Pong</strong>"),
            "{}",
            replies[0].content
        );

        // a card answer to a mention in the post's thread: a card reply under the same post
        let card = json!({"type": "AdaptiveCard", "version": "1.4",
            "body": [{"type": "TextBlock", "text": "Build 7 passed (synthetic)"}],
            "actions": [{"type": "Action.OpenUrl", "title": "Open the build", "url": "https://ci.example.test/7"}]});
        receiver.answer(Reply::json(&json!({"type": "message", "attachments": [
            {"contentType": "application/vnd.microsoft.card.adaptive", "content": card}]})));
        let chain = reply_chain_id(&crew.channel, &post).unwrap();
        let reply = mention(&crew.ada, &chain, &hook, "and the build?").await;
        let got = receiver.next().await;
        assert!(got.signed);
        assert_eq!(got.activity["id"], reply.as_str());
        assert_eq!(got.activity["from"]["name"], "Ada Lovelace");
        let replies = super::delivery::replies_from(&crew.bert, &crew.channel, &post, &hook.id, 2).await;
        assert_eq!(replies.len(), 2, "{replies:?}");
        assert_eq!(replies[1].sender_name.as_deref(), Some("Echo bot"));
        assert_eq!(replies[1].message_type, "RichText/Media_Card");

        // the webhook removed: a mention reaches nothing more
        write(
            &crew.ada,
            TeamWrite::RemoveApp {
                team: crew.team.clone(),
                app: hook.id.clone(),
            },
        )
        .await
        .unwrap();
        let _ = mention(&crew.bert, &crew.channel, &hook, "still there?").await;
        assert!(!receiver.gets_within(Duration::from_secs(3)).await);
        crew.stop().await;
    }
}
