//! The account's contacts on the middle tier, made up and kept per account (`docs/protocol/notification-settings.md`,
//! "Status notifications"): `GET beta/contactsv3/?pageSize=200` lists them, `POST beta/contactsv3/` adds a tagged
//! contact (the follow of a person's status) and `PATCH beta/contactsv3/<id>?isConcatenatedId=false` deletes the tag.

use std::collections::BTreeMap;

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use wiremock::{Request, ResponseTemplate};

use crate::chatsvc::{json, status};
use crate::world::State;

/// The contacts of each account, by account MRI, and how many the mock made.
#[derive(Debug, Default)]
pub(crate) struct Contacts {
    kept: BTreeMap<String, Vec<Value>>,
    made: u64,
}

/// The answer to `request` when it is one of these; `None` for any other path.
pub(crate) fn serve(state: &mut State, request: &Request) -> Option<ResponseTemplate> {
    let segments: Vec<String> = request
        .url
        .path_segments()?
        .map(|segment| percent_decode_str(segment).decode_utf8().ok().map(String::from))
        .collect::<Option<_>>()?;
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let ["api", "mt", "part", _, "beta", "contactsv3", rest @ ..] = segments.as_slice() else {
        return None;
    };
    let Some(caller) = caller(state, request) else {
        return Some(status(401));
    };
    let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    let contacts = &mut state.contacts;
    Some(match (request.method.as_str(), rest) {
        ("GET", [""]) => {
            let listed = contacts.kept.get(&caller).cloned().unwrap_or_default();
            json(200, &json!({"value": listed, "deltaToken": "mock-delta-token"}))
        }
        ("POST", [""]) => follow(contacts, &caller, body),
        ("PATCH", [id]) if query(request, "isConcatenatedId") == Some("false".to_owned()) => {
            unfollow(contacts, &caller, id, &body)
        }
        _ => status(404),
    })
}

fn caller(state: &State, request: &Request) -> Option<String> {
    let token = request
        .headers
        .get("authorization")?
        .to_str()
        .ok()?
        .split_once(' ')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))?
        .1;
    state.account_by_token(token).map(|account| account.mri.clone())
}

fn query(request: &Request, name: &str) -> Option<String> {
    request
        .url
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn tagged(contact: &Value) -> bool {
    contact["systemTags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|tag| tag["displayName"] == "Tagged"))
}

/// A tagged contact of the person the body names: the existing one tagged again, or a new one.
fn follow(contacts: &mut Contacts, caller: &str, body: Value) -> ResponseTemplate {
    let Some(mri) = body["mri"]
        .as_str()
        .filter(|mri| mri.starts_with("8:orgid:"))
        .map(str::to_owned)
    else {
        return status(400);
    };
    if !tagged(&body) || body["webAccounts"].as_array().is_none_or(Vec::is_empty) {
        return status(400);
    }
    let kept = contacts.kept.entry(caller.to_owned()).or_default();
    if let Some(contact) = kept.iter_mut().find(|contact| contact["mri"] == mri.as_str()) {
        contact["systemTags"] = json!([{"displayName": "Tagged"}]);
        return json(200, contact);
    }
    contacts.made += 1;
    let mut contact = body;
    contact["id"] = json!(format!("mock-contact-{}", contacts.made));
    contact["defaultEmail"] = json!(format!("{}@lab.example.invalid", mri.trim_start_matches("8:orgid:")));
    kept.push(contact.clone());
    json(201, &contact)
}

/// The tag of the contact `id` deleted, as the body asks.
fn unfollow(contacts: &mut Contacts, caller: &str, id: &str, body: &Value) -> ResponseTemplate {
    let deletes = body["systemTags"].as_array().is_some_and(|tags| {
        tags.iter()
            .any(|tag| tag["displayName"] == "Tagged" && tag["action"] == "Delete")
    });
    if !deletes || body["id"] != id {
        return status(400);
    }
    let Some(contact) = contacts
        .kept
        .get_mut(caller)
        .and_then(|kept| kept.iter_mut().find(|contact| contact["id"] == id))
    else {
        return status(404);
    };
    contact["systemTags"] = json!([]);
    json(200, contact)
}
