//! Making a team's outgoing webhooks as browser Teams does: the interceptor bot, the picture, the app definition, its
//! change and its removal; who may, what is checked, and that only the create's answer gives the token.

use reqwest::Method;
use serde_json::{Value, json};
use teams_proto::{HttpError, INTERCEPTOR_BOT, InterceptorMember};

use super::{Crew, defs_path, key_of, manifest, new_manifest, secret_of};
use crate::bots::png;
use crate::support::backends;
use crate::teams::Seat;

const ADA: &str = "ada@own.test";
const BERT: &str = "bert@own.test";
const CORA: &str = "cora@own.test";

/// The chat service's answer to whether the interceptor bot is on `team`, for `seat`.
async fn interceptor_status(seat: &Seat, team: &str) -> u16 {
    match seat.client.read(&InterceptorMember { team: team.to_owned() }).await {
        Ok(answer) => answer.status(),
        Err(HttpError::Status(answer)) => answer.status(),
        Err(error) => panic!("{error}"),
    }
}

fn add_interceptor(group: &str, mri: &str) -> Value {
    json!({"users": [{"mri": mri, "role": 1}], "groupId": group})
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_puts_the_interceptor_bot_on_the_team_and_only_that_bot() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let path = format!(
            "beta/teams/{}/bulkUpdateRoledMembers?allowBotsInChannel=true",
            crew.team
        );
        assert_eq!(interceptor_status(&crew.ada, &crew.team).await, 404);
        let other = "28:00000000-0000-4000-8000-00000000b0b0";
        let (status, _) = crew
            .mt(ADA, Method::PUT, &path, Some(add_interceptor(&crew.group, other)))
            .await;
        assert_eq!(status, 400);
        let body = add_interceptor(&crew.group, INTERCEPTOR_BOT);
        let (status, _) = crew.mt(BERT, Method::PUT, &path, Some(body.clone())).await;
        assert_eq!(status, 403);
        assert_eq!(interceptor_status(&crew.ada, &crew.team).await, 404);
        let (status, answer) = crew.mt(ADA, Method::PUT, &path, Some(body.clone())).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["value"]["addedMembers"][0]["mri"], INTERCEPTOR_BOT);
        assert_eq!(crew.mt(ADA, Method::PUT, &path, Some(body)).await.0, 200);
        assert_eq!(interceptor_status(&crew.ada, &crew.team).await, 200);
        assert_eq!(interceptor_status(&crew.bert, &crew.team).await, 200);
        assert_eq!(interceptor_status(&crew.cora, &crew.team).await, 403);
        crew.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_makes_a_webhook_sees_its_token_once_and_only_owners_see_its_address() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let picture = crew.picture(ADA, png(24, 24)).await;
        let body = manifest(
            "",
            "Echo hook (synthetic)",
            "https://hooks.example.test/teams?x=1",
            "",
            &picture,
        );
        let (status, made) = crew.mt(ADA, Method::POST, &defs_path(&crew.team), Some(body)).await;
        assert_eq!(status, 201, "{made}");
        assert_eq!(
            made["type"],
            "Microsoft.Teams.MiddleTier.Apps.Contracts.Models.AppDefinition"
        );
        let made = &made["value"];
        let id = made["id"].as_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok(), "{made}");
        assert_eq!(made["name"], "Echo hook (synthetic)");
        assert_eq!(made["longDescription"], "Echo hook (synthetic) answers");
        assert_eq!(made["largeImageUrl"], picture.as_str());
        let token = secret_of(made);
        assert_eq!(key_of(&token).len(), 32);

        let mine = crew.hooks(ADA).await;
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0]["customBots"][0]["secret"], "unchanged");
        assert!(!mine[0].to_string().contains(&token));
        assert_eq!(
            mine[0]["customBots"][0]["endpointUrl"],
            "https://hooks.example.test/teams?x=1"
        );
        let theirs = crew.hooks(BERT).await;
        assert_eq!(theirs.len(), 1);
        assert_eq!(theirs[0]["customBots"], json!([{}]));
        assert!(!theirs[0].to_string().contains(&token));
        assert!(crew.hooks(CORA).await.is_empty());

        let view = picture.strip_prefix(crate::teams::ORIGIN).unwrap();
        let (status, bytes) = crew.ams(BERT, Method::GET, view, None).await;
        assert_eq!((status, bytes), (200, png(24, 24)));
        assert_eq!(crew.ams(CORA, Method::GET, view, None).await.0, 403);
        crew.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_create_is_refused_to_members_and_for_a_bad_manifest() {
    for backend in backends() {
        let crew = Crew::open_with(backend, |config| config.bots.allow_http_endpoints = false).await;
        let path = defs_path(&crew.team);
        crew.create("Status (synthetic)", "https://hooks.example.test/status")
            .await;
        let good = new_manifest("Fresh (synthetic)", "https://hooks.example.test/a");
        assert_eq!(crew.mt(BERT, Method::POST, &path, Some(good.clone())).await.0, 403);
        assert_eq!(crew.mt(CORA, Method::POST, &path, Some(good)).await.0, 404);
        let mut nameless = new_manifest("x", "https://hooks.example.test/a");
        nameless["name"] = json!(" ");
        let mut undescribed = new_manifest("Plain", "https://hooks.example.test/a");
        undescribed["shortDescription"] = json!("");
        undescribed["longDescription"] = json!("");
        let mut botless = new_manifest("Plain", "https://hooks.example.test/a");
        botless["customBots"] = json!([]);
        let refused = [
            nameless,
            undescribed,
            botless,
            new_manifest(&"x".repeat(101), "https://hooks.example.test/a"),
            new_manifest("Plain", "http://hooks.example.test/a"),
            new_manifest("Plain", "ftp://hooks.example.test/a"),
            new_manifest("Plain", "not a url"),
            new_manifest("Plain", "https://user:pw@hooks.example.test/a"),
            new_manifest("Plain", "https://169.254.169.254/latest"),
            manifest(
                "",
                "Plain",
                "https://hooks.example.test/a",
                "",
                "https://elsewhere.test/a.png",
            ),
        ];
        for body in refused {
            let (status, answer) = crew.mt(ADA, Method::POST, &path, Some(body.clone())).await;
            assert_eq!(status, 400, "{body} {answer}");
        }
        let twin = new_manifest("status (SYNTHETIC)", "https://hooks.example.test/b");
        let (status, answer) = crew.mt(ADA, Method::POST, &path, Some(twin)).await;
        assert_eq!(status, 409, "{answer}");
        assert_eq!(answer["errorCode"], "OutgoingWebhookNameAlreadyExists");
        assert_eq!(crew.hooks(ADA).await.len(), 1);
        crew.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_must_be_a_png_of_at_most_30_kb_made_for_the_team() {
    for backend in backends() {
        let crew = Crew::open(backend).await;
        let path = defs_path(&crew.team);
        let mut large = png(8, 8);
        large.extend(std::iter::repeat_n(0_u8, 31 * 1024));
        let jpeg = {
            let mut bytes = Vec::new();
            image::DynamicImage::new_rgb8(8, 8)
                .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
                .unwrap();
            bytes
        };
        for bytes in [large, jpeg] {
            let picture = crew.picture(ADA, bytes).await;
            let body = manifest("", "Pictured (synthetic)", "https://hooks.example.test/a", "", &picture);
            assert_eq!(crew.mt(ADA, Method::POST, &path, Some(body)).await.0, 400);
        }
        let bert_picture = crew.picture(BERT, png(8, 8)).await;
        let body = manifest(
            "",
            "Pictured (synthetic)",
            "https://hooks.example.test/a",
            "",
            &bert_picture,
        );
        assert_eq!(crew.mt(ADA, Method::POST, &path, Some(body)).await.0, 400);
        let own = crew.picture(ADA, png(8, 8)).await;
        let body = manifest("", "Pictured (synthetic)", "https://hooks.example.test/a", "", &own);
        assert_eq!(crew.mt(ADA, Method::POST, &path, Some(body)).await.0, 201);
        crew.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_changes_a_webhook_and_removes_it() {
    for backend in backends() {
        let crew = Crew::open_with(backend, |config| config.bots.allow_http_endpoints = false).await;
        let made = crew
            .create("Status (synthetic)", "https://hooks.example.test/status")
            .await;
        let id = made["id"].as_str().unwrap().to_owned();
        let token = secret_of(&made);
        let picture = crew.picture(ADA, png(16, 16)).await;
        let change = manifest(
            &id,
            "Status v2 (synthetic)",
            "https://hooks.example.test/v2",
            &token,
            &picture,
        );
        assert_eq!(crew.change(BERT, &id, change.clone()).await.0, 403);
        let wrong = manifest(
            &id,
            "Status v2 (synthetic)",
            "https://hooks.example.test/v2",
            "wrong",
            "",
        );
        assert_eq!(crew.change(ADA, &id, wrong).await.0, 403);
        let plain = manifest(&id, "Status v2 (synthetic)", "http://hooks.example.test/v2", &token, "");
        assert_eq!(crew.change(ADA, &id, plain).await.0, 400);
        let ghost = "4f1c6a3e-0000-4000-8000-000000000000";
        assert_eq!(crew.change(ADA, ghost, change.clone()).await.0, 404);
        assert_eq!(crew.change(ADA, &id, change).await, (200, Value::Null));
        // released native clients refuse an edit without a listed secret, and send back the one they got
        let listed_secret = secret_of(&crew.hooks(ADA).await[0]);
        assert!(!listed_secret.is_empty());
        for secret in ["", listed_secret.as_str()] {
            let kept = manifest(
                &id,
                "Status v2 (synthetic)",
                "https://hooks.example.test/v2",
                secret,
                &picture,
            );
            assert_eq!(crew.change(ADA, &id, kept).await, (200, Value::Null));
        }
        let listed = crew.hooks(ADA).await;
        assert_eq!(listed[0]["name"], "Status v2 (synthetic)");
        assert_eq!(listed[0]["longDescription"], "Status v2 (synthetic) answers");
        assert_eq!(listed[0]["largeImageUrl"], picture.as_str());
        assert_eq!(
            listed[0]["customBots"][0]["endpointUrl"],
            "https://hooks.example.test/v2"
        );

        let second = crew.create("Second (synthetic)", "https://hooks.example.test/b").await;
        let renamed = manifest(
            second["id"].as_str().unwrap(),
            "STATUS V2 (synthetic)",
            "https://hooks.example.test/b",
            &secret_of(&second),
            "",
        );
        assert_eq!(crew.change(ADA, second["id"].as_str().unwrap(), renamed).await.0, 409);

        assert_eq!(crew.remove(BERT, &id).await, 403);
        assert_eq!(crew.remove(CORA, &id).await, 404);
        assert_eq!(crew.remove(ADA, &id).await, 200);
        assert_eq!(crew.remove(ADA, &id).await, 404);
        let left: Vec<Value> = crew.hooks(ADA).await;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["name"], "Second (synthetic)");
        crew.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn webhooks_are_served_without_the_app_catalogue_and_not_while_they_are_off() {
    for backend in backends() {
        let alone = Crew::open_with(backend, |config| config.apps.enabled = false).await;
        let made = alone.create("Alone (synthetic)", "https://hooks.example.test/a").await;
        let id = made["id"].as_str().unwrap();
        assert_eq!(alone.hooks(BERT).await.len(), 1);
        assert_eq!(alone.remove(ADA, id).await, 200);
        assert!(alone.hooks(ADA).await.is_empty());
        alone.stop().await;

        let off = Crew::open_with(backend, |config| config.outgoing_webhooks.enabled = false).await;
        let session = off.registry.server.session(ADA).await;
        session.skypetoken().await.unwrap();
        assert!(session.service_base("outgoingWebhookService").is_none());
        let body = new_manifest("Off (synthetic)", "https://hooks.example.test/off");
        let (status, _) = off.mt(ADA, Method::POST, &defs_path(&off.team), Some(body)).await;
        assert_eq!(status, 404);
        let path = format!("beta/teams/{}/bulkUpdateRoledMembers?allowBotsInChannel=true", off.team);
        let body = add_interceptor(&off.group, INTERCEPTOR_BOT);
        assert_eq!(off.mt(ADA, Method::PUT, &path, Some(body)).await.0, 400);
        off.stop().await;
    }
}
