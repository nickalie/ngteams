use base64::Engine as _;
use serde_json::json;

use super::receiver::Receiver;
use super::{Fixture, OPEN, call, form, manifest};
use crate::support::{PASSWORD, backends};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owners_make_change_and_remove_webhooks_and_only_the_create_shows_the_token() {
    for backend in backends() {
        let fixture = Fixture::new(backend, "owh-registry", OPEN).await;
        let receiver = Receiver::start().await;
        let (status, made) = fixture.call(0, "POST", "", Some(form(&receiver.url))).await;
        assert_eq!(status, 201, "the owner can make a webhook: {made}");
        let made = &made["value"];
        let hook = made["id"].as_str().unwrap().to_owned();
        let token = made["customBots"][0]["secret"].as_str().unwrap().to_owned();
        assert_eq!(
            base64::engine::general_purpose::STANDARD.decode(&token).unwrap().len(),
            32
        );
        let owner = fixture.hooks(0).await;
        assert_eq!(
            owner[0]["customBots"],
            json!([{"endpointUrl": receiver.url, "secret": "unchanged"}])
        );
        assert!(!owner[0].to_string().contains(&token));
        let member = fixture.hooks(1).await;
        assert_eq!(member[0]["customBots"], json!([{}]));
        assert!(!member[0].to_string().contains(&token));
        assert!(fixture.hooks(2).await.is_empty());

        assert_eq!(fixture.call(1, "POST", "", Some(form(&receiver.url))).await.0, 403);
        assert_eq!(fixture.call(2, "POST", "", Some(form(&receiver.url))).await.0, 404);
        assert_eq!(fixture.call(0, "POST", "", Some(form(&receiver.url))).await.0, 409);
        let change = manifest(&hook, &receiver.url, &token);
        let suffix = format!("/{hook}");
        assert_eq!(fixture.call(1, "PUT", &suffix, Some(change.clone())).await.0, 403);
        let wrong = manifest(&hook, &receiver.url, "not the token");
        assert_eq!(fixture.call(0, "PUT", &suffix, Some(wrong)).await.0, 403);
        assert_eq!(fixture.call(0, "PUT", &suffix, Some(change)).await.0, 200);

        assert_eq!(fixture.remove(1, &hook).await, 403);
        assert_eq!(fixture.remove(2, &hook).await, 404);
        assert_eq!(fixture.remove(0, &hook).await, 200);
        assert!(fixture.hooks(0).await.is_empty());
        fixture.stop(&[token, PASSWORD.into()]).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authz_and_the_address_guard_follow_the_server_settings() {
    for backend in backends() {
        let fixture = Fixture::new(backend, "owh-guard", "\n[bots]\nallow_http_endpoints = true\n").await;
        let receiver = Receiver::start().await;
        for url in [
            &receiver.url,
            "http://10.1.2.3/hook",
            "http://169.254.169.254/hook",
            "http://[::1]/hook",
        ] {
            assert_eq!(fixture.call(0, "POST", "", Some(form(url))).await.0, 400);
        }
        let session = fixture.rig.first.sign_in("a@own.test", PASSWORD).await;
        session.skypetoken().await.unwrap();
        assert!(session.service_base("outgoingWebhookService").is_some());
        let name_url = receiver.url.replace("127.0.0.1", "localhost");
        let (status, made) = fixture.call(0, "POST", "", Some(form(&name_url))).await;
        assert_eq!(status, 201);
        let made = &made["value"];
        let hook = made["id"].as_str().unwrap();
        let token = made["customBots"][0]["secret"].as_str().unwrap().to_owned();
        let post = super::mention(
            &fixture.rig.seats[0],
            &fixture.channel,
            hook,
            "the guard refuses DNS loopback",
        )
        .await;
        let reply = super::replies(&fixture.rig.seats[1], &fixture.channel, &post, hook, 1).await;
        assert_eq!(reply.len(), 1);
        assert!(reply[0].content.contains(super::APOLOGY));
        assert!(!receiver.gets_within(std::time::Duration::from_secs(2)).await);
        fixture.stop(&[token]).await;

        let strict = Fixture::new(backend, "owh-strict", "").await;
        let plain = form("http://hooks.example.test/hook");
        assert_eq!(strict.call(0, "POST", "", Some(plain)).await.0, 400);
        strict.stop(&[]).await;

        let off = Fixture::new(backend, "owh-off", "\n[outgoing_webhooks]\nenabled = false\n").await;
        let session = off.rig.first.sign_in("a@own.test", PASSWORD).await;
        session.skypetoken().await.unwrap();
        assert!(session.service_base("outgoingWebhookService").is_none());
        assert_eq!(off.call(0, "POST", "", Some(form(&receiver.url))).await.0, 404);
        let interceptor = format!("{{CHAT}}/threads/{}/members/{}", off.team, teams_proto::INTERCEPTOR_BOT);
        assert_eq!(call(&off.rig.seats[0], "GET", &interceptor, None).await.0, 404);
        off.stop(&[]).await;
    }
}

/// QA of task 1000: the store keeps the webhook and the interceptor bot, so both stay after a restart of the nodes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_keeps_the_webhook_its_token_and_its_delivery() {
    for backend in backends() {
        let mut fixture = Fixture::new(backend, "owh-restart", OPEN).await;
        let receiver = Receiver::start().await;
        let add = format!(
            "{{MT}}/teams/{}/bulkUpdateRoledMembers?allowBotsInChannel=true",
            fixture.team
        );
        let body = json!({"users": [{"mri": teams_proto::INTERCEPTOR_BOT, "role": 1}], "groupId": fixture.group});
        assert_eq!(call(&fixture.rig.seats[0], "PUT", &add, Some(body)).await.0, 200);
        let (hook, token) = fixture.create(&receiver).await;
        let before = fixture.hooks(0).await;
        assert_eq!(before.len(), 1);

        fixture.rig.restart_nodes().await;

        let after = fixture.hooks(0).await;
        assert_eq!(after, before, "the same definition after the restart");
        assert_eq!(after[0]["id"], hook.as_str());
        assert_eq!(fixture.hooks(1).await.len(), 1, "the member still sees it");
        let interceptor = format!(
            "{{CHAT}}/threads/{}/members/{}",
            fixture.team,
            teams_proto::INTERCEPTOR_BOT
        );
        assert_eq!(
            call(&fixture.rig.seats[0], "GET", &interceptor, None).await.0,
            200,
            "the interceptor bot stays on the team"
        );

        receiver.answer(super::receiver::Reply::json(
            &json!({"type": "message", "text": "QA after restart"}),
        ));
        let [_, member, _] = &fixture.rig.seats;
        let post = super::mention(member, &fixture.channel, &hook, "still there?").await;
        let got = receiver.next().await;
        assert!(got.signed, "the token from before the restart signs it");
        assert_eq!(got.activity["id"], post);
        let reply = super::replies(member, &fixture.channel, &post, &hook, 1).await;
        assert_eq!(reply.len(), 1);
        assert!(reply[0].content.contains("QA after restart"));
        fixture.stop(&[token]).await;
    }
}
