//! A channel's email address on the own server, through the real engine as the dialog sends it: a channel without
//! one reads as no address, any member gives it one, and only the team's owners change or remove it.

use reqwest::Method;
use serde_json::json;
use teams_proto::{ChannelChange, ChannelEmail, ChannelRead, EmailSenders, MIDDLE_TIER_AUDIENCE};

use super::security::{call, token};
use super::{Seat, channel_write, refusal, server};
use crate::support::backends;

const MT: &str = "/api/mt/part/own-01/beta";

async fn address(seat: &Seat, channel: &str) -> Option<ChannelEmail> {
    let read = seat
        .engine
        .channel_data(ChannelRead::Email {
            channel: channel.to_owned(),
        })
        .await
        .unwrap();
    ChannelEmail::read(&read.0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_gets_an_address_that_only_owners_change_or_remove() {
    for backend in backends() {
        let server = server(backend).await;
        let ada = Seat::new(&server, "ada@own.test", "Ada").await;
        let bert = Seat::new(&server, "bert@own.test", "Bert").await;
        let (team, group) = ada.make_team("Rocket", false).await;
        ada.add(&team, &group, &[&bert]).await;
        let channel = ada.make_channel(&team, &group, "Launch", false).await;
        let write = |action| channel_write(&team, &group, &channel, action);
        let path = format!("{MT}/channels/{channel}/email");
        let ada_token = token(&server, "ada@own.test", MIDDLE_TIER_AUDIENCE).await;
        let bert_token = token(&server, "bert@own.test", MIDDLE_TIER_AUDIENCE).await;

        assert_eq!(address(&ada, &channel).await, None);
        let (status, answer) = call(&server, &ada_token, Method::GET, &path, None).await;
        assert_eq!((status, &answer["errorCode"]), (404, &json!("NotFound")));

        bert.engine
            .team_write(write(ChannelChange::CreateEmail), None)
            .await
            .unwrap();
        let made = address(&ada, &channel).await.unwrap();
        assert!(made.address.ends_with("@own.example.test"), "{made:?}");
        assert_eq!(made.senders, EmailSenders::Members);
        assert_eq!(address(&bert, &channel).await, Some(made.clone()));
        let again = json!({"allowedDomains": null, "allowedSenderType": "members"});
        let (status, answer) = call(&server, &bert_token, Method::POST, &path, Some(again)).await;
        assert_eq!(status, 200);
        assert_eq!(answer["emailAddressDetails"]["emailId"], made.address.as_str());

        let anyone = json!({"allowedDomains": null, "allowedSenderType": "anyone"});
        assert_eq!(
            refusal(
                bert.engine
                    .team_write(write(ChannelChange::UpdateEmail(EmailSenders::Anyone)), None)
                    .await
            ),
            Some("ChannelPermissionChanged".to_owned())
        );
        for method in [Method::PUT, Method::DELETE] {
            let (status, _) = call(&server, &bert_token, method, &path, Some(anyone.clone())).await;
            assert_eq!(status, 403);
        }
        for wrong in [
            json!({"allowedDomains": ["bad domain"], "allowedSenderType": "domains"}),
            json!({"allowedDomains": [], "allowedSenderType": "domains"}),
            json!({"allowedDomains": null, "allowedSenderType": "domains"}),
            json!({"allowedDomains": [1], "allowedSenderType": "domains"}),
            json!({"allowedSenderType": "nobody"}),
            json!({}),
        ] {
            let (status, _) = call(&server, &ada_token, Method::PUT, &path, Some(wrong.clone())).await;
            assert_eq!(status, 400, "{wrong}");
        }

        let domains = EmailSenders::Domains(vec!["example.com".into(), "example.org".into()]);
        ada.engine
            .team_write(write(ChannelChange::UpdateEmail(domains.clone())), None)
            .await
            .unwrap();
        assert_eq!(address(&bert, &channel).await.unwrap().senders, domains);
        ada.engine
            .team_write(write(ChannelChange::UpdateEmail(EmailSenders::Anyone)), None)
            .await
            .unwrap();
        assert_eq!(address(&ada, &channel).await.unwrap().senders, EmailSenders::Anyone);

        ada.engine
            .team_write(write(ChannelChange::RemoveEmail), None)
            .await
            .unwrap();
        assert_eq!(address(&bert, &channel).await, None);
        let (status, _) = call(&server, &ada_token, Method::PUT, &path, Some(anyone)).await;
        assert_eq!(status, 404);
        ada.stop();
        bert.stop();
        server.stop().await;
    }
}
