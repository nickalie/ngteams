//! A team's outgoing webhooks as browser Teams keeps them (`docs/protocol/bots.md`, "Outgoing webhooks"): a webhook is
//! a custom app of the team, an app definition with `customBots`, on the middle tier's team app routes.
//!
//! - **The list** is the team's apps read ([`crate::TeamApps`]): each installed app whose definition has `customBots`
//!   ([`OutgoingWebhook::team_apps_answer`]).
//! - **A create** ([`crate::TeamWrite::CreateOutgoingWebhook`]) is four steps: the interceptor bot's membership read
//!   ([`InterceptorMember`]), its add when it is not on the team ([`crate::TeamWrite::AddWebhookInterceptor`]), the
//!   picture's AMS object and bytes ([`crate::CreateWebhookPicture`], [`crate::UploadPicture`]), and the definition
//!   ([`crate::TeamWrite::WebhookDefinition`] with an empty id). The answer gives the definition under `value`, with
//!   the id and, this one time, the security token.
//! - **An edit** ([`crate::TeamWrite::ChangeOutgoingWebhook`]) puts the whole definition again. The list gives an owner
//!   the address and an empty token, and the edit sends the token back as the list gave it. The answer has no body.
//! - **A remove** is the team app's removal ([`crate::TeamWrite::RemoveApp`]).
//! - **A mention** names the webhook by its bare id, on behalf of the interceptor bot ([`crate::MessageText`]).

use serde_json::{Map, Value, json};

use crate::endpoint::{Endpoint, Service};
use crate::read::Read;
use crate::{AppDefinition, InstalledApp, PastedFormat, StoreApp};

/// The interceptor bot that web Teams puts on a team before it makes the team's first outgoing webhook: one Microsoft
/// bot for all of production, from the web client's settings.
pub const INTERCEPTOR_BOT: &str = "28:22e50a9b-80cc-4eab-a092-ce64796d28d7";

/// The largest picture a webhook takes, in bytes: Teams' dialog says "30kb max, png only".
pub const WEBHOOK_PICTURE_LIMIT: usize = 30 * 1024;

/// The code of the refusal of a picture that is not a PNG or is larger than [`WEBHOOK_PICTURE_LIMIT`].
pub const WEBHOOK_PICTURE_REFUSED: &str = "WebhookPictureRefused";

/// Whether `bytes` are a picture a webhook takes: a PNG of at most [`WEBHOOK_PICTURE_LIMIT`] bytes.
#[must_use]
pub fn webhook_picture_fits(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= WEBHOOK_PICTURE_LIMIT && PastedFormat::sniff(bytes) == Some(PastedFormat::Png)
}

/// The picture URL of a webhook whose picture is in the AMS `object`: the object's inline view (`views/imgo`), as a
/// sent picture's ([`crate::sent_picture_in`]). `None` for an id that is not an object's.
#[must_use]
pub fn webhook_picture_url(cloud: &crate::Cloud, object: &str) -> Option<String> {
    crate::sent_picture_in(cloud, object, (1, 1)).map(|image| image.src)
}

/// Who the apps list names as an outgoing webhook's maker.
pub const OUTGOING_WEBHOOK_MAKER: &str = "Outgoing webhook";

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The first of a definition's `customBots`, when it has a non-empty list of them.
pub(crate) fn custom_bot(definition: &Value) -> Option<&Value> {
    definition.get("customBots")?.as_array()?.first()
}

/// A team's outgoing webhook as the team's apps read gives it. `Debug` leaves out its address and its token.
#[derive(Clone, PartialEq, Eq)]
pub struct OutgoingWebhook {
    pub id: String,
    /// `28:<id>`: who its replies come from on an own server. On Microsoft's cloud they come from [`INTERCEPTOR_BOT`].
    pub mri: String,
    /// The team's thread.
    pub team: String,
    pub name: String,
    pub description: String,
    /// Whether the account may change it: the read gave its address.
    pub can_manage: bool,
    /// Its address (`customBots[0].endpointUrl`), when the read gave it.
    pub callback_url: Option<String>,
    /// Its picture as listed (`largeImageUrl`): an AMS image URL, or Teams' placeholder on the static host for a webhook
    /// without one.
    pub picture_url: Option<String>,
    /// Its security token (`customBots[0].secret`), when the read gave it: an edit sends it back. Microsoft's cloud
    /// gives an empty one, read as none; an own server gives an owner words that keep the token.
    pub token: Option<SecurityToken>,
}

impl std::fmt::Debug for OutgoingWebhook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutgoingWebhook")
            .field("id", &self.id)
            .field("can_manage", &self.can_manage)
            .finish_non_exhaustive()
    }
}

impl OutgoingWebhook {
    /// The webhook of `team` that `definition` stands for; `None` without an id, a name or `customBots`.
    #[must_use]
    pub fn of_definition(team: &str, definition: &Value) -> Option<Self> {
        let bot = custom_bot(definition)?;
        let id = text(definition, "id")?;
        let name = text(definition, "name")?;
        let callback_url = text(bot, "endpointUrl");
        let token = text(bot, "secret").map(SecurityToken);
        Some(Self {
            mri: format!("28:{id}"),
            team: team.to_owned(),
            description: text(definition, "longDescription")
                .or_else(|| text(definition, "shortDescription"))
                .unwrap_or_default(),
            can_manage: callback_url.is_some(),
            picture_url: text(definition, "largeImageUrl").or_else(|| text(definition, "smallImageUrl")),
            callback_url,
            token,
            id,
            name,
        })
    }

    /// The webhooks of `team` in its apps read's answer `body` ([`crate::TeamApps`]): each app installed on it whose
    /// definition has `customBots`, by name.
    #[must_use]
    pub fn team_apps_answer(team: &str, body: &[u8]) -> Vec<Self> {
        let Ok(answer) = serde_json::from_slice::<Value>(body) else {
            return Vec::new();
        };
        let value = answer.get("value").unwrap_or(&answer);
        let definitions = value.get("definitions");
        let mut hooks: Vec<Self> = value
            .pointer("/teamsEntitlements")
            .and_then(|teams| teams.get(team))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entitlement| entitlement.get("state").and_then(Value::as_str) == Some("Installed"))
            .filter_map(|entitlement| {
                let id = entitlement.get("id")?.as_str()?;
                Self::of_definition(team, definitions?.get(id)?)
            })
            .collect();
        hooks.sort_by_key(|hook| hook.name.to_lowercase());
        hooks
    }

    /// It as an app whose bot (`28:<id>`) answers in the team's channels; its definition keeps
    /// `customBots` without the address or the token ([`AppDefinition::is_outgoing_webhook`]) and its picture.
    #[must_use]
    pub fn app(&self) -> StoreApp {
        let mut definition = Map::new();
        definition.insert("id".to_owned(), json!(self.id));
        definition.insert("name".to_owned(), json!(self.name));
        definition.insert("shortDescription".to_owned(), json!(self.description));
        definition.insert("longDescription".to_owned(), json!(self.description));
        definition.insert("developerName".to_owned(), json!(OUTGOING_WEBHOOK_MAKER));
        if let Some(url) = &self.picture_url {
            definition.insert("smallImageUrl".to_owned(), json!(url));
            definition.insert("largeImageUrl".to_owned(), json!(url));
        }
        let bot = self.mri.strip_prefix("28:").unwrap_or(&self.id);
        definition.insert("bots".to_owned(), json!([{"id": bot, "scopes": ["team"]}]));
        definition.insert("customBots".to_owned(), json!([{}]));
        StoreApp {
            app: InstalledApp {
                id: self.id.clone(),
                name: self.name.clone(),
                developer: OUTGOING_WEBHOOK_MAKER.to_owned(),
                description: self.description.clone(),
                accent: None,
            },
            definition: AppDefinition::made(definition),
            has_bot: true,
        }
    }
}

impl AppDefinition {
    /// Whether it is an outgoing webhook's: it has a non-empty `customBots`. Its picture
    /// ([`AppDefinition::large_image_url`]) is an AMS image or Teams' placeholder.
    #[must_use]
    pub fn is_outgoing_webhook(&self) -> bool {
        self.field("customBots")
            .and_then(Value::as_array)
            .is_some_and(|bots| !bots.is_empty())
    }
}

/// A webhook's security token: its HMAC key in base64. `Debug` leaves it out.
#[derive(Clone, PartialEq, Eq)]
pub struct SecurityToken(String);

impl SecurityToken {
    /// A token as a read gave it.
    #[must_use]
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// The token's text, for the dialog that shows it and its Copy.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecurityToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecurityToken(..)")
    }
}

/// A new webhook and its token, as the create answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedWebhook {
    pub webhook: OutgoingWebhook,
    pub token: SecurityToken,
}

/// What a create or an edit does with the picture.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum WebhookPicture {
    #[default]
    Keep,
    /// A PNG of at most [`WEBHOOK_PICTURE_LIMIT`] bytes ([`webhook_picture_fits`]).
    Set(Vec<u8>),
}

/// What the dialog gives a create or an edit: every field, each time. `Debug` leaves out the address and the picture.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WebhookForm {
    pub name: String,
    pub callback_url: String,
    pub description: String,
    pub picture: WebhookPicture,
}

impl std::fmt::Debug for WebhookForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let picture = match self.picture {
            WebhookPicture::Keep => "keep",
            WebhookPicture::Set(_) => "set",
        };
        f.debug_struct("WebhookForm")
            .field("name", &self.name)
            .field("picture", &picture)
            .finish_non_exhaustive()
    }
}

impl WebhookForm {
    /// Whether its picture is one a webhook takes: none, or [`webhook_picture_fits`].
    #[must_use]
    pub fn picture_fits(&self) -> bool {
        match &self.picture {
            WebhookPicture::Set(bytes) => webhook_picture_fits(bytes),
            WebhookPicture::Keep => true,
        }
    }
}

/// A webhook's app definition as the create and the edit send it: the whole manifest each time. An empty `id` and an
/// empty `secret` make a new webhook; the service makes both. `Debug` leaves out the address and the token.
#[derive(Clone, PartialEq, Eq)]
pub struct WebhookManifest {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The picture's AMS image URL, or empty.
    pub picture_url: String,
    pub callback_url: String,
    pub secret: String,
}

impl std::fmt::Debug for WebhookManifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookManifest")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl WebhookManifest {
    /// The manifest of a new webhook from `form`, its picture at `picture_url` (empty for none).
    #[must_use]
    pub fn new_webhook(form: &WebhookForm, picture_url: &str) -> Self {
        Self {
            id: String::new(),
            name: form.name.clone(),
            description: form.description.clone(),
            picture_url: picture_url.to_owned(),
            callback_url: form.callback_url.clone(),
            secret: String::new(),
        }
    }

    /// The manifest of `hook` changed to `form`, its picture at `picture_url` (empty for none). Its secret is the
    /// token as the read gave it, empty for none.
    #[must_use]
    pub fn changed(hook: &OutgoingWebhook, form: &WebhookForm, picture_url: &str) -> Self {
        Self {
            id: hook.id.clone(),
            secret: hook
                .token
                .as_ref()
                .map(|token| token.as_str().to_owned())
                .unwrap_or_default(),
            ..Self::new_webhook(form, picture_url)
        }
    }

    /// The body, as the web client sends it.
    #[must_use]
    pub fn body(&self) -> Value {
        json!({
            "manifestVersion": "0.4",
            "id": self.id,
            "accentColor": "#ffffff",
            "version": "1",
            "developerName": "Microsoft",
            "developerUrl": "https://microsoft.com",
            "privacyUrl": "https://microsoft.com",
            "termsOfUseUrl": "https://microsoft.com",
            "name": self.name,
            "shortDescription": self.description,
            "longDescription": self.description,
            "smallImageUrl": self.picture_url,
            "largeImageUrl": self.picture_url,
            "customBots": [{"endpointUrl": self.callback_url, "secret": self.secret}],
        })
    }

    /// The webhook of `team` that the create's answer `body` makes, with its token: the answer's definition under
    /// `value`, or at the top level as an older own server gives it, a field it leaves out taken from this manifest. `None` without an id or a token.
    #[must_use]
    pub fn created(&self, team: &str, body: &[u8]) -> Option<CreatedWebhook> {
        let answer = serde_json::from_slice::<Value>(body).ok()?;
        let definition = match answer.get("value") {
            Some(value) if value.is_object() => value,
            _ => &answer,
        };
        let id = text(definition, "id")?;
        let bot = custom_bot(definition);
        let token = SecurityToken(bot.and_then(|bot| text(bot, "secret"))?);
        let callback_url = bot
            .and_then(|bot| text(bot, "endpointUrl"))
            .unwrap_or_else(|| self.callback_url.clone());
        let picture_url = text(definition, "largeImageUrl")
            .or_else(|| (!self.picture_url.is_empty()).then(|| self.picture_url.clone()));
        let webhook = OutgoingWebhook {
            mri: format!("28:{id}"),
            team: team.to_owned(),
            name: text(definition, "name").unwrap_or_else(|| self.name.clone()),
            description: text(definition, "longDescription").unwrap_or_else(|| self.description.clone()),
            can_manage: true,
            callback_url: Some(callback_url),
            picture_url,
            token: Some(token.clone()),
            id,
        };
        Some(CreatedWebhook { webhook, token })
    }
}

/// Whether the interceptor bot ([`INTERCEPTOR_BOT`]) is on a team: `GET v1/threads/<team>/members/<bot>` on the chat
/// service. A `404` says that it is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterceptorMember {
    pub team: String,
}

impl Read for InterceptorMember {
    fn service(&self) -> Service {
        Service::ChatService
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::new(["v1", "threads", self.team.as_str(), "members", INTERCEPTOR_BOT])
    }
}
