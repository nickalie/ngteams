//! A team's outgoing webhooks as browser Teams keeps them, made up and kept (`docs/protocol/bots.md`, "Outgoing
//! webhooks"): each is a custom app of its team, an app definition with `customBots`, which the team's apps read lists
//! (`apps.rs`). The routes:
//!
//! - `GET v1/threads/<team>/members/<interceptor bot>` on the chat service: `404` until the add below.
//! - `PUT beta/teams/<team>/bulkUpdateRoledMembers?allowBotsInChannel=true` with the interceptor bot: its add.
//! - `POST beta/teams/<team>/apps/definitions`: a new id and [`MADE_UP_TOKEN`], the definition under `value`.
//! - `PUT beta/teams/<team>/apps/definitions/<id>`: the definition as sent, an empty answer.
//! - `DELETE beta/teams/<team>/apps/entitlements/<id>` of a webhook: its removal.
//! - An AMS object made with the sharing mode `Unknown`, its bytes and its `imgo` view: a webhook's picture.
//!
//! The list never gives a token: a webhook the account manages lists its address and an empty `secret`, another lists
//! `customBots` without them. A webhook without a picture lists Teams' placeholder.

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use crate::chatsvc::json;
use crate::world::State;

/// The interceptor bot that the client puts on a team before its first webhook.
const INTERCEPTOR: &str = "28:22e50a9b-80cc-4eab-a092-ce64796d28d7";

/// Where Teams' placeholders for a webhook without a picture lie.
const PLACEHOLDERS: &str = "https://statics.teams.microsoft.com/evergreen-assets/apps";

/// The host of the AMS image URL a webhook's picture has.
const PICTURE_BASE: &str = "https://us-api.asm.skype.com/v1/objects";

/// One webhook as the mock keeps it: its team, its definition as last sent, and whether the account manages it.
#[derive(Clone, Debug)]
pub(crate) struct Hook {
    team: String,
    definition: Value,
    can_manage: bool,
}

impl Hook {
    fn id(&self) -> &str {
        self.definition.get("id").and_then(Value::as_str).unwrap_or_default()
    }
}

/// The webhooks of every team in the order they were made, the teams the interceptor bot is on, the pictures' AMS
/// objects, how many ids were made, and whether a create is refused.
#[derive(Debug, Default)]
pub(crate) struct Hooks {
    listed: Vec<Hook>,
    intercepted: Vec<String>,
    pictures: Vec<(String, Option<Vec<u8>>)>,
    made: u64,
    pub(crate) refuse_creates: bool,
}

/// The made-up token every created webhook shows: base64, and no real key.
pub const MADE_UP_TOKEN: &str = "TWFkZVVwV2ViaG9va1Rva2VuTm90QVJlYWxLZXk=";

/// The answer to `request` when it is one of these; `None` for any other.
pub(crate) fn serve(state: &mut State, request: &Request) -> Option<ResponseTemplate> {
    let segments: Vec<String> = request
        .url
        .path_segments()?
        .map(|segment| percent_decode_str(segment).decode_utf8().ok().map(String::from))
        .collect::<Option<_>>()?;
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let hooks = &mut state.outgoing_webhooks;
    match (request.method.as_str(), segments.as_slice()) {
        ("GET", [.., "threads", team, "members", INTERCEPTOR]) => Some(interceptor(hooks, team)),
        ("PUT", [.., "teams", team, "bulkUpdateRoledMembers"]) if adds_interceptor(request) => {
            intercept(hooks, team);
            Some(json(200, &json!({})))
        }
        ("POST", [.., "teams", team, "apps", "definitions"]) => Some(create(hooks, team, &request.body)),
        ("PUT", [.., "teams", team, "apps", "definitions", id]) => Some(change(hooks, team, id, &request.body)),
        ("DELETE", [.., "teams", team, "apps", "entitlements", id]) => remove(hooks, team, id),
        ("POST", [.., "v1", "objects"] | [.., "v1", "objects", ""]) if is_webhook_picture(&request.body) => {
            Some(new_object(hooks))
        }
        ("PUT", [.., "v1", "objects", object, "content", "imgpsh"]) => fill_object(hooks, object, &request.body),
        ("GET", [.., "v1", "objects", object, "views", "imgo"]) => object_view(hooks, object),
        _ => None,
    }
}

fn refusal(status: u16, code: &str) -> ResponseTemplate {
    json(status, &json!({"errorCode": code, "message": code}))
}

fn interceptor(hooks: &Hooks, team: &str) -> ResponseTemplate {
    if hooks.intercepted.iter().any(|known| known == team) {
        json(200, &json!({"id": INTERCEPTOR, "role": "Admin"}))
    } else {
        refusal(404, "NotFound")
    }
}

/// The interceptor bot put on `team`.
pub(crate) fn intercept(hooks: &mut Hooks, team: &str) {
    if !hooks.intercepted.iter().any(|known| known == team) {
        hooks.intercepted.push(team.to_owned());
    }
}

fn adds_interceptor(request: &Request) -> bool {
    let allowed = request
        .url
        .query_pairs()
        .any(|(key, value)| key == "allowBotsInChannel" && value == "true");
    let body = serde_json::from_slice::<Value>(&request.body).unwrap_or_default();
    let named = body
        .get("users")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|user| user.get("mri").and_then(Value::as_str) == Some(INTERCEPTOR));
    allowed && named
}

pub(crate) fn is_webhook_picture(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .is_ok_and(|body| body.get("sharingMode").and_then(Value::as_str) == Some("Unknown"))
}

fn made_id(hooks: &mut Hooks) -> String {
    hooks.made += 1;
    format!("00000000-0000-4000-8000-0000000b{:04x}", hooks.made)
}

fn new_object(hooks: &mut Hooks) -> ResponseTemplate {
    hooks.made += 1;
    let object = format!("0-wus-d1-made-up-webhook-picture-{}", hooks.made);
    hooks.pictures.push((object.clone(), None));
    json(201, &json!({"id": object}))
}

fn fill_object(hooks: &mut Hooks, object: &str, body: &[u8]) -> Option<ResponseTemplate> {
    let (_, bytes) = hooks.pictures.iter_mut().find(|(known, _)| known == object)?;
    *bytes = Some(body.to_vec());
    Some(ResponseTemplate::new(201))
}

fn object_view(hooks: &Hooks, object: &str) -> Option<ResponseTemplate> {
    let (_, bytes) = hooks.pictures.iter().find(|(known, _)| known == object)?;
    Some(match bytes {
        Some(bytes) => ResponseTemplate::new(200)
            .insert_header("content-type", "image/png")
            .set_body_bytes(bytes.clone()),
        None => refusal(404, "NotFound"),
    })
}

/// A definition `body` that names a callback and a name, with `id` and `secret` put in.
fn definition_of(body: &[u8], id: &str, secret: &str) -> Option<Value> {
    let mut definition = serde_json::from_slice::<Value>(body).ok()?;
    let named = definition
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|name| !name.trim().is_empty());
    let bot = definition.pointer_mut("/customBots/0")?;
    let https = bot
        .get("endpointUrl")
        .and_then(Value::as_str)
        .is_some_and(|url| url.starts_with("https://"));
    if !(named && https) {
        return None;
    }
    bot["secret"] = json!(secret);
    definition["id"] = json!(id);
    Some(definition)
}

fn create(hooks: &mut Hooks, team: &str, body: &[u8]) -> ResponseTemplate {
    if hooks.refuse_creates {
        return refusal(400, "BadRequest");
    }
    let id = made_id(hooks);
    let Some(definition) = definition_of(body, &id, MADE_UP_TOKEN) else {
        return refusal(400, "BadRequest");
    };
    hooks.listed.push(Hook {
        team: team.to_owned(),
        definition: definition.clone(),
        can_manage: true,
    });
    json(
        201,
        &json!({
            "value": definition,
            "type": "Microsoft.Teams.MiddleTier.Apps.Contracts.Models.AppDefinition",
        }),
    )
}

fn change(hooks: &mut Hooks, team: &str, id: &str, body: &[u8]) -> ResponseTemplate {
    let Some(hook) = hooks
        .listed
        .iter_mut()
        .find(|hook| hook.team == team && hook.id() == id && hook.can_manage)
    else {
        return refusal(404, "NotFound");
    };
    let secret = hook
        .definition
        .pointer("/customBots/0/secret")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let Some(definition) = definition_of(body, id, &secret) else {
        return refusal(400, "BadRequest");
    };
    hook.definition = definition;
    ResponseTemplate::new(200)
}

fn remove(hooks: &mut Hooks, team: &str, id: &str) -> Option<ResponseTemplate> {
    let at = hooks
        .listed
        .iter()
        .position(|hook| hook.team == team && hook.id() == id)?;
    if !hooks.listed[at].can_manage {
        return Some(refusal(403, "Forbidden"));
    }
    hooks.listed.remove(at);
    Some(ResponseTemplate::new(200))
}

/// The entitlements of the webhooks of `team`, for the team's apps read.
pub(crate) fn entitlements(hooks: &Hooks, team: &str) -> Vec<Value> {
    hooks
        .listed
        .iter()
        .filter(|hook| hook.team == team)
        .map(|hook| json!({"id": hook.id(), "state": "Installed"}))
        .collect()
}

/// Every webhook's definition by its id, as the account sees it: no token, and one it does not manage without its
/// address.
pub(crate) fn definitions(hooks: &Hooks) -> Vec<(String, Value)> {
    hooks
        .listed
        .iter()
        .map(|hook| {
            let mut definition = hook.definition.clone();
            if hook.can_manage {
                definition["customBots"][0]["secret"] = json!("");
            } else {
                definition["customBots"] = json!([{}]);
            }
            for (key, file) in [
                ("smallImageUrl", "placeholder_smallimage.png"),
                ("largeImageUrl", "placeholder_largeimage.png"),
            ] {
                if definition[key] == json!("") {
                    definition[key] = json!(format!("{PLACEHOLDERS}/{file}"));
                }
            }
            (hook.id().to_owned(), definition)
        })
        .collect()
}

/// A webhook on `team` named `name` that someone else made, which the account may change only when `can_manage`;
/// its id.
pub(crate) fn add(hooks: &mut Hooks, team: &str, name: &str, can_manage: bool) -> String {
    let id = made_id(hooks);
    hooks.listed.push(Hook {
        team: team.to_owned(),
        definition: json!({
            "manifestVersion": "0.4", "id": id, "accentColor": "#ffffff", "version": "1",
            "developerName": "Microsoft", "developerUrl": "https://microsoft.com",
            "privacyUrl": "https://microsoft.com", "termsOfUseUrl": "https://microsoft.com",
            "name": name, "shortDescription": "A made-up webhook.", "longDescription": "A made-up webhook.",
            "smallImageUrl": "", "largeImageUrl": "",
            "customBots": [{"endpointUrl": "https://hooks.example.test/added", "secret": MADE_UP_TOKEN}],
        }),
        can_manage,
    });
    id
}

/// The webhook `id`'s picture set to `picture`, in a new AMS object.
pub(crate) fn set_picture(hooks: &mut Hooks, id: &str, picture: Vec<u8>) {
    hooks.made += 1;
    let object = format!("0-wus-d1-made-up-webhook-picture-{}", hooks.made);
    let url = format!("{PICTURE_BASE}/{object}/views/imgo");
    hooks.pictures.push((object, Some(picture)));
    if let Some(hook) = hooks.listed.iter_mut().find(|hook| hook.id() == id) {
        hook.definition["smallImageUrl"] = json!(url);
        hook.definition["largeImageUrl"] = json!(url);
    }
}
