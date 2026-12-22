//! A team's webhooks on the middle tier, as browser Teams makes them (`docs/protocol/bots.md`, "Outgoing webhooks"):
//! each is a custom app definition of one team with `customBots`, made (`POST beta/teams/<team>/apps/definitions`),
//! changed (`PUT …/apps/definitions/<id>`, the whole manifest) and removed (`DELETE
//! beta/teams/<team>/apps/entitlements/<id>`) by the team's owners, and listed with the team's apps
//! (`beta/teams/apps/aggregatedEntitlements`). Only an owner gets the address in the list, and
//! [`KEPT_TOKEN`] in place of the token.

use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post, put};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::registry::{self, Hook};
use crate::app::App;
use crate::auth::extract::Spaces;
use crate::db::{Db, DbError};
use crate::teams::Actor;
use crate::teams::repo::{self, Team};

/// The longest name: Teams' own limit is not documented.
const NAME_LIMIT: usize = 100;
const DESCRIPTION_LIMIT: usize = 1024;
const URL_LIMIT: usize = 2048;

/// The `secret` of an owner's list. Teams gives an empty one there, but released native clients offer Edit and Remove
/// only with a `secret` in the list, and send it back in the change.
const KEPT_TOKEN: &str = "unchanged";

type Me = Actor<Spaces>;

pub(super) fn routes(config: &crate::config::Config) -> Router<Arc<App>> {
    let mt = crate::services::middle_tier_prefix(config);
    let base = format!("{mt}/beta/teams/{{team}}/apps/definitions");
    let routes = Router::new()
        .route(&base, post(create))
        .route(&format!("{base}/{{id}}"), put(change));
    if config.apps.enabled {
        return routes;
    }
    routes
        .route(&format!("{mt}/beta/teams/apps/aggregatedEntitlements"), post(listed))
        .route(
            &format!("{mt}/beta/teams/{{team}}/apps/entitlements/{{id}}"),
            delete(remove_alone),
        )
}

/// A refusal, in the shape of the middle tier's.
#[derive(Debug)]
pub(super) enum Refusal {
    Code(StatusCode, &'static str),
    Database(DbError),
    Random,
}

impl Refusal {
    const BAD: Self = Self::Code(StatusCode::BAD_REQUEST, "BadRequest");
    const FORBIDDEN: Self = Self::Code(StatusCode::FORBIDDEN, "Forbidden");
    const MISSING: Self = Self::Code(StatusCode::NOT_FOUND, "NotFound");
    const ARCHIVED: Self = Self::Code(StatusCode::FORBIDDEN, "OperationNotAllowedOnArchivedTeam");
    const TAKEN: Self = Self::Code(StatusCode::CONFLICT, "OutgoingWebhookNameAlreadyExists");
    const CHANGED: Self = Self::Code(StatusCode::CONFLICT, "OutgoingWebhookChanged");
}

impl From<DbError> for Refusal {
    fn from(error: DbError) -> Self {
        match error {
            DbError::Conflict => Self::TAKEN,
            error => Self::Database(error),
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self {
            Self::Code(status, code) => (status, Json(json!({"errorCode": code, "message": code}))).into_response(),
            Self::Database(error) => unavailable(&error),
            Self::Random => unavailable(&"no random bytes for a token"),
        }
    }
}

fn unavailable(error: &dyn std::fmt::Display) -> Response {
    tracing::error!(%error, "outgoing webhook failure");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

type Answer<T = Response> = Result<T, Refusal>;

/// The team, when `user` owns it and it is not archived. Someone not on it learns only that it is not there.
async fn owned(db: &Db, user: &str, team: &str) -> Answer<Team> {
    let team = repo::team(db, team).await?.ok_or(Refusal::MISSING)?;
    let member = repo::membership(db, &team.id, user).await?.ok_or(Refusal::MISSING)?;
    if !member.owner {
        return Err(Refusal::FORBIDDEN);
    }
    if team.archived {
        return Err(Refusal::ARCHIVED);
    }
    Ok(team)
}

/// Who a webhook's definition is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// The create's answer: the address and, this one time, the token.
    Created,
    /// An owner's list: the address, [`KEPT_TOKEN`] for the token.
    Owner,
    /// A member's list: neither.
    Member,
}

/// The webhook's definition as `shown`.
pub(super) fn definition(hook: &Hook, shown: Shown) -> Value {
    let picture = hook.picture_url.as_deref().unwrap_or_default();
    let bot = match shown {
        Shown::Created => json!({"endpointUrl": hook.callback_url, "secret": hook.security_key}),
        Shown::Owner => json!({"endpointUrl": hook.callback_url, "secret": KEPT_TOKEN}),
        Shown::Member => json!({}),
    };
    json!({
        "manifestVersion": "0.4", "id": hook.id, "accentColor": "#ffffff", "version": "1",
        "developerName": "Microsoft", "developerUrl": "https://microsoft.com",
        "privacyUrl": "https://microsoft.com", "termsOfUseUrl": "https://microsoft.com",
        "name": hook.name, "shortDescription": hook.description, "longDescription": hook.description,
        "smallImageUrl": picture, "largeImageUrl": picture, "customBots": [bot],
    })
}

/// The fields of a manifest that a create or a change sends, checked.
struct Manifest {
    name: String,
    description: String,
    picture_url: Option<String>,
    callback_url: String,
    secret: String,
}

fn text(value: &Value, key: &str, max: usize) -> Answer<Option<String>> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let text = text.trim();
            if text.chars().count() > max {
                return Err(Refusal::BAD);
            }
            Ok((!text.is_empty()).then(|| text.to_owned()))
        }
        Some(_) => Err(Refusal::BAD),
    }
}

fn manifest(app: &App, input: Result<Json<Value>, JsonRejection>) -> Answer<Manifest> {
    let Json(input) = input.map_err(|_| Refusal::BAD)?;
    let name = text(&input, "name", NAME_LIMIT)?.ok_or(Refusal::BAD)?;
    let description = match text(&input, "longDescription", DESCRIPTION_LIMIT)? {
        Some(description) => description,
        None => text(&input, "shortDescription", DESCRIPTION_LIMIT)?.ok_or(Refusal::BAD)?,
    };
    let picture_url = match text(&input, "largeImageUrl", URL_LIMIT)? {
        Some(url) => Some(url),
        None => text(&input, "smallImageUrl", URL_LIMIT)?,
    };
    let bot = input
        .pointer("/customBots/0")
        .filter(|bot| bot.is_object())
        .ok_or(Refusal::BAD)?;
    let callback_url = text(bot, "endpointUrl", URL_LIMIT)?.ok_or(Refusal::BAD)?;
    Ok(Manifest {
        name,
        description,
        picture_url,
        callback_url: address(app, &callback_url)?,
        secret: text(bot, "secret", URL_LIMIT)?.unwrap_or_default(),
    })
}

/// A callback address the server may send to, as the address guard reads it now: HTTPS, as Teams asks; plain HTTP
/// only while `bots.allow_http_endpoints` (development) lets the guard send to it.
fn address(app: &App, url: &str) -> Answer<String> {
    let parsed = url::Url::parse(url).map_err(|_| Refusal::BAD)?;
    app.outbound.check(&parsed).map_err(|_| Refusal::BAD)?;
    Ok(parsed.to_string())
}

/// A picture `user` may give the webhook of `team`: the `imgo` view of a PNG AMS object of this server that `user`
/// made for the team, within `outgoing_webhooks.max_picture_bytes`.
async fn picture_checked(app: &App, user: &str, team: &str, url: &str) -> Answer<()> {
    let object = url
        .strip_prefix(&format!("{}/ams/v1/objects/", app.config.origin()))
        .and_then(|rest| rest.strip_suffix("/views/imgo"))
        .filter(|object| !object.is_empty() && !object.contains('/'))
        .ok_or(Refusal::BAD)?;
    let limit = i64::try_from(app.config.outgoing_webhooks.max_picture_bytes).unwrap_or(i64::MAX);
    match crate::media::team_picture(&app.db, user, team, object).await? {
        Some((content_type, size)) if content_type == "image/png" && size <= limit => Ok(()),
        _ => Err(Refusal::BAD),
    }
}

/// The `type` of the create's answer, as Teams names it.
const DEFINITION_TYPE: &str = "Microsoft.Teams.MiddleTier.Apps.Contracts.Models.AppDefinition";

/// A new HMAC key, as the token shows it: 32 random bytes in base64.
fn new_key() -> Answer<String> {
    let mut bytes = [0_u8; 32];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| Refusal::Random)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// `POST beta/teams/<team>/apps/definitions`: a new webhook from the manifest; the server makes its id and its
/// token. The answer has the definition under `value`, with the token: the one time it shows.
async fn create(
    State(app): State<Arc<App>>,
    actor: Me,
    Path(team): Path<String>,
    input: Result<Json<Value>, JsonRejection>,
) -> Answer<(StatusCode, Json<Value>)> {
    let team = owned(&app.db, &actor.id, &team).await?;
    let manifest = manifest(&app, input)?;
    if let Some(url) = &manifest.picture_url {
        picture_checked(&app, &actor.id, &team.id, url).await?;
    }
    let at = crate::chatsvc::now();
    let hook = Hook {
        id: uuid::Uuid::new_v4().to_string(),
        team_id: team.id,
        name_key: manifest.name.to_lowercase(),
        name: manifest.name,
        description: manifest.description,
        callback_url: manifest.callback_url,
        security_key: new_key()?,
        picture_etag: None,
        created_by: actor.id,
        created_at: at,
        updated_at: at,
        picture_url: manifest.picture_url,
    };
    registry::insert(&app.db, &hook).await?;
    let answer = json!({"value": definition(&hook, Shown::Created), "type": DEFINITION_TYPE});
    Ok((StatusCode::CREATED, Json(answer)))
}

/// The team's webhook `id`.
async fn of_team(db: &Db, team: &str, id: &str) -> Answer<Hook> {
    registry::hook(db, id)
        .await?
        .filter(|hook| hook.team_id == team)
        .ok_or(Refusal::MISSING)
}

/// `PUT beta/teams/<team>/apps/definitions/<id>`: the whole manifest again, its `secret` empty, [`KEPT_TOKEN`] or the
/// webhook's current token (any other is refused with 403). The token stays; the answer has no body.
async fn change(
    State(app): State<Arc<App>>,
    actor: Me,
    Path((team, id)): Path<(String, String)>,
    input: Result<Json<Value>, JsonRejection>,
) -> Answer<StatusCode> {
    let team = owned(&app.db, &actor.id, &team).await?;
    let hook = of_team(&app.db, &team.id, &id).await?;
    let manifest = manifest(&app, input)?;
    let current = || {
        aws_lc_rs::constant_time::verify_slices_are_equal(manifest.secret.as_bytes(), hook.security_key.as_bytes())
            .is_ok()
    };
    if !matches!(manifest.secret.as_str(), "" | KEPT_TOKEN) && !current() {
        return Err(Refusal::FORBIDDEN);
    }
    if let Some(url) = manifest
        .picture_url
        .as_ref()
        .filter(|url| hook.picture_url.as_ref() != Some(url))
    {
        picture_checked(&app, &actor.id, &team.id, url).await?;
    }
    let changed = Hook {
        name_key: manifest.name.to_lowercase(),
        name: manifest.name,
        description: manifest.description,
        callback_url: manifest.callback_url,
        picture_url: manifest.picture_url,
        picture_etag: None,
        updated_at: crate::chatsvc::now().max(hook.updated_at + 1),
        ..hook.clone()
    };
    if !registry::update(&app.db, &changed, &hook).await? {
        return Err(Refusal::CHANGED);
    }
    drop_old_picture(&app, &hook).await;
    Ok(StatusCode::OK)
}

async fn drop_old_picture(app: &App, hook: &Hook) {
    let Some(key) = hook.old_picture_key() else {
        return;
    };
    if let Err(error) = app.storage.delete(&key).await {
        tracing::warn!(%error, "an outgoing webhook's old picture was not dropped");
    }
}

/// `DELETE beta/teams/<team>/apps/entitlements/<id>` when `id` is a webhook of `team`: its removal by an owner, which
/// also drops its unsent mentions. `None` when `id` is no webhook of the team.
pub(crate) async fn remove(app: &App, user: &str, team: &str, id: &str) -> Option<Response> {
    if !app.config.outgoing_webhooks.enabled {
        return None;
    }
    let hook = match registry::hook(&app.db, id).await {
        Ok(hook) => hook.filter(|hook| hook.team_id == team)?,
        Err(error) => return Some(Refusal::from(error).into_response()),
    };
    Some(match removed(app, user, &hook).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(refusal) => refusal.into_response(),
    })
}

async fn removed(app: &App, user: &str, hook: &Hook) -> Answer<()> {
    owned(&app.db, user, &hook.team_id).await?;
    if !registry::delete(&app.db, hook, crate::chatsvc::now()).await? {
        return Err(Refusal::MISSING);
    }
    drop_old_picture(app, hook).await;
    Ok(())
}

async fn remove_alone(State(app): State<Arc<App>>, actor: Me, Path((team, id)): Path<(String, String)>) -> Response {
    remove(&app, &actor.id, &team, &id)
        .await
        .unwrap_or_else(|| Refusal::MISSING.into_response())
}

/// Puts the webhooks of each team of `teams` that `user` is on into a team apps answer (`teamsEntitlements` and
/// `definitions`): an installed entitlement and the definition of each.
pub(crate) async fn list_into(app: &App, user: &str, teams: &[String], answer: &mut Value) -> Result<(), DbError> {
    if !app.config.outgoing_webhooks.enabled {
        return Ok(());
    }
    let mut owners = Vec::new();
    let mut seated = Vec::new();
    for team in teams {
        if let Some(member) = repo::membership(&app.db, team, user).await? {
            seated.push(team.clone());
            if member.owner {
                owners.push(team.clone());
            }
        }
    }
    for hook in registry::of_teams(&app.db, &seated).await? {
        let entitlement = json!({
            "id": hook.id, "state": "Installed", "installedVersion": "1",
            "createdTime": crate::chatsvc::iso(hook.created_at),
        });
        push(answer, "teamsEntitlements", &hook.team_id, entitlement, true);
        let shown = if owners.contains(&hook.team_id) {
            Shown::Owner
        } else {
            Shown::Member
        };
        push(answer, "definitions", &hook.id, definition(&hook, shown), false);
    }
    Ok(())
}

/// `value` under `answer[map][key]`: added to a list there (`list`), or as the entry.
fn push(answer: &mut Value, map: &str, key: &str, value: Value, list: bool) {
    if !answer.get(map).is_some_and(Value::is_object) {
        answer[map] = Value::Object(Map::new());
    }
    let entry = &mut answer[map][key];
    if !list {
        *entry = value;
    } else if let Some(entries) = entry.as_array_mut() {
        entries.push(value);
    } else {
        *entry = json!([value]);
    }
}

/// `POST beta/teams/apps/aggregatedEntitlements` while the server serves no apps: the teams' webhooks alone.
async fn listed(State(app): State<Arc<App>>, actor: Me, body: axum::body::Bytes) -> Answer<Json<Value>> {
    let teams: Vec<String> = serde_json::from_slice(&body).map_err(|_| Refusal::BAD)?;
    let mut answer = json!({"teamsEntitlements": {}, "definitions": {}});
    list_into(&app, &actor.id, &teams, &mut answer).await?;
    Ok(Json(json!({ "value": answer })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_create_s_definition_has_the_token_and_a_member_s_has_no_address() {
        let hook = Hook {
            id: "hook".to_owned(),
            team_id: "team".to_owned(),
            name: "Synthetic hook".to_owned(),
            name_key: "synthetic hook".to_owned(),
            description: "Says it back".to_owned(),
            callback_url: "https://example.test/private".to_owned(),
            security_key: "synthetic-key".to_owned(),
            picture_etag: None,
            created_by: "author".to_owned(),
            created_at: 0,
            updated_at: 0,
            picture_url: None,
        };
        let created = definition(&hook, Shown::Created);
        assert_eq!(created["customBots"][0]["secret"], "synthetic-key");
        let owner = definition(&hook, Shown::Owner);
        assert_eq!(owner["customBots"][0]["secret"], KEPT_TOKEN);
        assert!(!owner.to_string().contains("synthetic-key"));
        assert_eq!(owner["customBots"][0]["endpointUrl"], "https://example.test/private");
        assert_eq!(owner["largeImageUrl"], "");
        let member = definition(&hook, Shown::Member);
        assert_eq!(member["customBots"], json!([{}]));
        assert!(!member.to_string().contains("synthetic-key"));
    }

    #[test]
    fn entries_go_into_a_list_or_a_map() {
        let mut answer = json!({"teamsEntitlements": {"team": [{"id": "app"}]}});
        push(&mut answer, "teamsEntitlements", "team", json!({"id": "hook"}), true);
        push(&mut answer, "teamsEntitlements", "other", json!({"id": "second"}), true);
        push(&mut answer, "definitions", "hook", json!({"id": "hook"}), false);
        assert_eq!(
            answer,
            json!({
                "teamsEntitlements": {"team": [{"id": "app"}, {"id": "hook"}], "other": [{"id": "second"}]},
                "definitions": {"hook": {"id": "hook"}},
            })
        );
    }
}
