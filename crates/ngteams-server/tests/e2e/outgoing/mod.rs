//! Outgoing webhooks: a team's owner makes one as browser Teams does (a team app definition with `customBots`) with
//! the client's own session, a channel post
//! that @mentions it goes to a test receiver on loopback signed with HMAC-SHA256, and the receiver's answer comes
//! back to the real engine as the webhook's reply in the post's thread. Teams, people, webhooks and messages are
//! synthetic.

mod client;
mod delivery;
pub(crate) mod receiver;
mod registry;

use std::sync::Arc;

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};
use teams_auth::secrets::MemorySecretStore;
use teams_auth::session::Session;
use teams_auth::token::SPACES_RESOURCE;
use teams_core::account::MIDDLE_TIER_GTM;

use crate::bots::Registry;
use crate::support::Backend;
use crate::teams::{ORIGIN, Seat};

/// The chat service's audience, whose token AMS takes.
const IC3: &str = "https://ic3.teams.office.com";

/// A team's webhook definitions, under the middle tier.
pub fn defs_path(team: &str) -> String {
    format!("beta/teams/{team}/apps/definitions")
}

/// A webhook's entitlement on its team, under the middle tier: its removal.
pub fn entitlement_path(team: &str, id: &str) -> String {
    format!("beta/teams/{team}/apps/entitlements/{id}")
}

/// A webhook's manifest as browser Teams sends it: `id` and `secret` empty for a new one.
pub fn manifest(id: &str, name: &str, url: &str, secret: &str, picture: &str) -> Value {
    json!({
        "manifestVersion": "0.4", "id": id, "accentColor": "#ffffff", "version": "1",
        "developerName": "Microsoft", "developerUrl": "https://microsoft.com",
        "privacyUrl": "https://microsoft.com", "termsOfUseUrl": "https://microsoft.com",
        "name": name, "shortDescription": format!("{name} answers"), "longDescription": format!("{name} answers"),
        "smallImageUrl": picture, "largeImageUrl": picture,
        "customBots": [{"endpointUrl": url, "secret": secret}],
    })
}

/// A new webhook's manifest.
pub fn new_manifest(name: &str, url: &str) -> Value {
    manifest("", name, url, "", "")
}

/// The token of a webhook definition, which only the create's answer gives.
pub fn secret_of(definition: &Value) -> String {
    definition["customBots"][0]["secret"].as_str().unwrap().to_owned()
}

/// A server with an administrator (`root`), a team owner Ada, a member Bert and Cora, who is on no team.
pub struct Crew {
    pub registry: Registry,
    pub ada: Seat,
    pub bert: Seat,
    pub cora: Seat,
    pub team: String,
    pub group: String,
    pub channel: String,
    sessions: Vec<(String, Arc<Session<MemorySecretStore>>)>,
}

/// The server's settings for a receiver on loopback over plain HTTP.
pub fn loopback(config: &mut ngteams_server::config::Config) {
    config.public_origin = url::Url::parse(ORIGIN).unwrap();
    config.bots.allow_http_endpoints = true;
    config.bots.allowed_networks = vec!["127.0.0.0/8".parse().unwrap()];
}

impl Crew {
    pub async fn open(backend: Backend) -> Self {
        Self::open_with(backend, |_| {}).await
    }

    pub async fn open_with(backend: Backend, configure: impl FnOnce(&mut ngteams_server::config::Config)) -> Self {
        let registry = Registry::open_with(backend, |config| {
            loopback(config);
            configure(config);
        })
        .await;
        Self::over(registry).await
    }

    async fn over(registry: Registry) -> Self {
        let server = &registry.server;
        let ada = Seat::new(server, "ada@own.test", "Ada Lovelace").await;
        let bert = Seat::new(server, "bert@own.test", "Bert Sample").await;
        let cora = Seat::new(server, "cora@own.test", "Cora Outside").await;
        let (team, group) = ada.make_team("Rocket (synthetic)", false).await;
        ada.add(&team, &group, &[&bert]).await;
        let channel = ada.make_channel(&team, &group, "Launch", true).await;
        let mut sessions = Vec::new();
        for upn in ["ada@own.test", "bert@own.test", "cora@own.test"] {
            sessions.push((upn.to_owned(), Arc::new(server.session(upn).await)));
        }
        Self {
            registry,
            ada,
            bert,
            cora,
            team,
            group,
            channel,
            sessions,
        }
    }

    /// A middle-tier request as `upn` (`root@own.test` for the administrator) with that account's own token; the
    /// answer's status and JSON (null without one).
    pub async fn mt(&self, upn: &str, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let (status, bytes) = self.mt_raw(upn, method, path, body).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub async fn mt_raw(&self, upn: &str, method: Method, path: &str, body: Option<Value>) -> (u16, Vec<u8>) {
        let session = if upn == crate::bots::ROOT {
            Arc::clone(&self.registry.session)
        } else {
            let (_, session) = self.sessions.iter().find(|(name, _)| name == upn).unwrap();
            Arc::clone(session)
        };
        session.skypetoken().await.unwrap();
        let base = session.service_base(MIDDLE_TIER_GTM).unwrap();
        let base = base.replace(ORIGIN, &self.registry.server.origin);
        let token = session.access_token(SPACES_RESOURCE).await.unwrap();
        let mut request = reqwest::Client::new()
            .request(method, format!("{}/{path}", base.trim_end_matches('/')))
            .bearer_auth(token.token.expose());
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.bytes().await.unwrap().to_vec())
    }

    /// Ada makes a webhook for the team; its definition, with the token.
    pub async fn create(&self, name: &str, url: &str) -> Value {
        let (status, answer) = self
            .mt(
                "ada@own.test",
                Method::POST,
                &defs_path(&self.team),
                Some(new_manifest(name, url)),
            )
            .await;
        assert_eq!(status, 201, "{answer}");
        answer["value"].clone()
    }

    /// `upn`'s change of the webhook to `manifest`.
    pub async fn change(&self, upn: &str, id: &str, manifest: Value) -> (u16, Value) {
        self.mt(
            upn,
            Method::PUT,
            &format!("{}/{id}", defs_path(&self.team)),
            Some(manifest),
        )
        .await
    }

    /// `upn`'s removal of the webhook.
    pub async fn remove(&self, upn: &str, id: &str) -> u16 {
        self.mt(upn, Method::DELETE, &entitlement_path(&self.team, id), None)
            .await
            .0
    }

    /// The team's webhooks as `upn` reads the team's apps: each installed definition with `customBots`, by name.
    pub async fn hooks(&self, upn: &str) -> Vec<Value> {
        let path = "beta/teams/apps/aggregatedEntitlements?appbarview=userpinned";
        let (status, answer) = self.mt(upn, Method::POST, path, Some(json!([self.team]))).await;
        assert_eq!(status, 200, "{answer}");
        let value = &answer["value"];
        let mut hooks: Vec<Value> = value["teamsEntitlements"][&self.team]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entitlement| value["definitions"].get(entitlement["id"].as_str()?))
            .filter(|definition| definition.get("customBots").is_some())
            .cloned()
            .collect();
        hooks.sort_by_key(|hook| hook["name"].as_str().unwrap_or_default().to_lowercase());
        hooks
    }

    /// A request to the server's AMS as `upn`, with the chat service's token; the status and the body.
    pub async fn ams(&self, upn: &str, method: Method, path: &str, body: Option<Vec<u8>>) -> (u16, Vec<u8>) {
        let (_, session) = self.sessions.iter().find(|(name, _)| name == upn).unwrap();
        session.skypetoken().await.unwrap();
        let token = session.access_token(IC3).await.unwrap();
        let mut request = reqwest::Client::new()
            .request(method, format!("{}{path}", self.registry.server.origin))
            .bearer_auth(token.token.expose());
        if let Some(body) = body {
            request = request.body(body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.bytes().await.unwrap().to_vec())
    }

    /// `upn`'s picture for a webhook of the team, as browser Teams uploads it; its `imgo` URL.
    pub async fn picture(&self, upn: &str, bytes: Vec<u8>) -> String {
        let object =
            json!({"type": "pish/image", "permissions": {self.team.clone(): ["read"]}, "sharingMode": "Unknown"});
        let (_, session) = self.sessions.iter().find(|(name, _)| name == upn).unwrap();
        let token = session.access_token(IC3).await.unwrap();
        let made: Value = reqwest::Client::new()
            .post(format!("{}/ams/v1/objects/", self.registry.server.origin))
            .bearer_auth(token.token.expose())
            .json(&object)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = made["id"].as_str().unwrap().to_owned();
        let (status, _) = self
            .ams(
                upn,
                Method::PUT,
                &format!("/ams/v1/objects/{id}/content/imgpsh"),
                Some(bytes),
            )
            .await;
        assert_eq!(status, 201);
        format!("{ORIGIN}/ams/v1/objects/{id}/views/imgo")
    }

    pub async fn stop(self) {
        self.ada.stop();
        self.bert.stop();
        self.cora.stop();
        self.registry.server.stop().await;
    }
}

/// The key a webhook's token names.
pub fn key_of(token: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD.decode(token).unwrap()
}
