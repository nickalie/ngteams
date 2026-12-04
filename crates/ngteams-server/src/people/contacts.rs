//! The account's contacts on the middle tier, as "Manage status notifications" uses them
//! (`docs/protocol/notification-settings.md`, "Status notifications"): `GET beta/contactsv3/` lists them,
//! `POST beta/contactsv3/` adds a contact of a person tagged `Tagged` (the follow of their status), and
//! `PATCH beta/contactsv3/<id>?isConcatenatedId=false` deletes the tag. A contact names an account of the server only;
//! it reaches nobody but its owner.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};

use super::repo::{self, Person};
use super::{Caller, unavailable};
use crate::app::App;
use crate::auth::extract::Spaces;
use crate::db::{Db, DbError, now, with_conn};

diesel::table! {
    status_contacts (owner_id, id) {
        owner_id -> Text,
        id -> Text,
        person_id -> Text,
        tagged -> Bool,
        created_at -> BigInt,
    }
}

const TAGGED: &str = "Tagged";

/// One stored contact.
#[derive(Clone, Debug, Queryable, Selectable)]
#[diesel(table_name = status_contacts)]
struct Contact {
    id: String,
    person_id: String,
    tagged: bool,
}

async fn contacts(db: &Db, owner: &str) -> Result<Vec<Contact>, DbError> {
    with_conn!(db, |conn| Ok(status_contacts::table
        .filter(status_contacts::owner_id.eq(owner))
        .order(status_contacts::created_at.asc())
        .select(Contact::as_select())
        .load(conn)
        .await?))
}

async fn contact_of(db: &Db, owner: &str, person: &str) -> Result<Option<Contact>, DbError> {
    with_conn!(db, |conn| Ok(status_contacts::table
        .filter(status_contacts::owner_id.eq(owner))
        .filter(status_contacts::person_id.eq(person))
        .select(Contact::as_select())
        .first(conn)
        .await
        .optional()?))
}

async fn contact(db: &Db, owner: &str, id: &str) -> Result<Option<Contact>, DbError> {
    with_conn!(db, |conn| Ok(status_contacts::table
        .find((owner, id))
        .select(Contact::as_select())
        .first(conn)
        .await
        .optional()?))
}

async fn tag(db: &Db, owner: &str, id: &str, tagged: bool) -> Result<(), DbError> {
    with_conn!(db, |conn| diesel::update(status_contacts::table.find((owner, id)))
        .set(status_contacts::tagged.eq(tagged))
        .execute(conn)
        .await?);
    Ok(())
}

async fn add(db: &Db, owner: &str, contact: &Contact) -> Result<(), DbError> {
    with_conn!(db, |conn| diesel::insert_into(status_contacts::table)
        .values((
            status_contacts::owner_id.eq(owner),
            status_contacts::id.eq(&contact.id),
            status_contacts::person_id.eq(&contact.person_id),
            status_contacts::tagged.eq(contact.tagged),
            status_contacts::created_at.eq(now()),
        ))
        .execute(conn)
        .await?);
    Ok(())
}

/// A contact as the middle tier gives it: its person's MRI and address, and the tag while it is followed.
fn shown(contact: &Contact, people: &HashMap<String, Person>) -> Value {
    let tags = if contact.tagged {
        json!([{"displayName": TAGGED}])
    } else {
        json!([])
    };
    let mut value = json!({
        "id": contact.id,
        "mri": format!("8:orgid:{}", contact.person_id),
        "names": [],
        "systemTags": tags,
    });
    if let Some(person) = people.get(&contact.person_id) {
        value["defaultEmail"] = json!(person.user.upn);
        value["displayName"] = json!(person.user.display_name);
    }
    value
}

async fn people_of(db: &Db, contacts: &[Contact]) -> Result<HashMap<String, Person>, DbError> {
    let ids: Vec<String> = contacts.iter().map(|contact| contact.person_id.clone()).collect();
    Ok(repo::people(db, &ids)
        .await?
        .into_iter()
        .map(|person| (person.user.id.clone(), person))
        .collect())
}

async fn answer(db: &Db, status: StatusCode, contact: &Contact) -> Result<Response, StatusCode> {
    let people = people_of(db, std::slice::from_ref(contact))
        .await
        .map_err(|error| unavailable(&error))?;
    Ok((status, Json(shown(contact, &people))).into_response())
}

/// `GET beta/contactsv3/`: the whole list, with a delta token the server does not read.
pub(super) async fn list(State(app): State<Arc<App>>, caller: Caller<Spaces>) -> Result<Json<Value>, StatusCode> {
    let found = contacts(&app.db, &caller.id)
        .await
        .map_err(|error| unavailable(&error))?;
    let people = people_of(&app.db, &found).await.map_err(|error| unavailable(&error))?;
    let value: Vec<Value> = found.iter().map(|contact| shown(contact, &people)).collect();
    Ok(Json(
        json!({"value": value, "deltaToken": format!("contacts-{}", found.len())}),
    ))
}

fn tagged(body: &Value, action: Option<&str>) -> bool {
    body["systemTags"].as_array().is_some_and(|tags| {
        tags.iter()
            .any(|tag| tag["displayName"] == TAGGED && tag["action"].as_str() == action)
    })
}

/// `POST beta/contactsv3/`: a tagged contact of an account of the server; the one the owner has already is tagged
/// again.
pub(super) async fn follow(
    State(app): State<Arc<App>>,
    caller: Caller<Spaces>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Response, StatusCode> {
    let Json(body) = body.map_err(|_| StatusCode::BAD_REQUEST)?;
    let person = body["mri"]
        .as_str()
        .and_then(|mri| mri.strip_prefix("8:orgid:"))
        .filter(|person| !person.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    if !tagged(&body, None) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let known = crate::db::users::by_id(&app.db, person)
        .await
        .map_err(|error| unavailable(&error))?;
    if known.is_none_or(|user| user.disabled) {
        return Err(StatusCode::NOT_FOUND);
    }
    let existing = contact_of(&app.db, &caller.id, person)
        .await
        .map_err(|error| unavailable(&error))?;
    if let Some(mut contact) = existing {
        tag(&app.db, &caller.id, &contact.id, true)
            .await
            .map_err(|error| unavailable(&error))?;
        contact.tagged = true;
        return answer(&app.db, StatusCode::OK, &contact).await;
    }
    let contact = Contact {
        id: uuid::Uuid::new_v4().to_string(),
        person_id: person.to_owned(),
        tagged: true,
    };
    add(&app.db, &caller.id, &contact)
        .await
        .map_err(|error| unavailable(&error))?;
    answer(&app.db, StatusCode::CREATED, &contact).await
}

/// `PATCH beta/contactsv3/<id>?isConcatenatedId=false`: the tag deleted, as the body asks.
pub(super) async fn unfollow(
    State(app): State<Arc<App>>,
    caller: Caller<Spaces>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Response, StatusCode> {
    let Json(body) = body.map_err(|_| StatusCode::BAD_REQUEST)?;
    if query.get("isConcatenatedId").map(String::as_str) != Some("false")
        || body["id"] != id.as_str()
        || !tagged(&body, Some("Delete"))
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut contact = contact(&app.db, &caller.id, &id)
        .await
        .map_err(|error| unavailable(&error))?
        .ok_or(StatusCode::NOT_FOUND)?;
    tag(&app.db, &caller.id, &id, false)
        .await
        .map_err(|error| unavailable(&error))?;
    contact.tagged = false;
    answer(&app.db, StatusCode::OK, &contact).await
}
