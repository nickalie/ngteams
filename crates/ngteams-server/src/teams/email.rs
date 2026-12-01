//! A standard channel's email address (`beta/channels/<channel>/email`), as the middle tier answers browser Teams:
//! a channel without one reads `404` `NotFound`, any member gives it one, and the team's owners change who may send
//! to it or remove it. The server takes no mail, so the address is only shown and copied.

use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};

use super::schema::channel_emails;
use super::{Actor, Answer, Error, body, channel_of};
use crate::app::App;
use crate::auth::extract::Spaces;
use crate::db::{Db, DbError, with_conn};

type Me = Actor<Spaces>;

/// The most domains one address takes.
const MAX_DOMAINS: usize = 100;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route(
        "/beta/channels/{channel}/email",
        get(read).post(create).put(change).delete(remove),
    )
}

#[derive(Queryable, Selectable, Insertable)]
#[diesel(table_name = channel_emails)]
struct Row {
    channel_id: String,
    address: String,
    senders: String,
    domains: String,
}

impl Row {
    fn answer(&self) -> Value {
        let mut senders = json!({"allowedSenderType": self.senders});
        if self.senders == "domains" {
            senders["allowedDomains"] = serde_json::from_str(&self.domains).unwrap_or_else(|_| json!([]));
        }
        json!({"emailAddressDetails": {"emailId": self.address}, "allowedSenders": senders})
    }
}

async fn stored(db: &Db, channel: &str) -> Result<Option<Row>, DbError> {
    with_conn!(db, |conn| Ok(channel_emails::table
        .find(channel)
        .select(Row::as_select())
        .first(conn)
        .await
        .optional()?))
}

/// A standard channel of an active team the caller is on.
async fn standard(app: &App, user: &str, channel: &str) -> Answer<super::Seat> {
    let (seat, channel) = channel_of(&app.db, user, channel).await?;
    if channel.private {
        return Err(Error::BAD_REQUEST);
    }
    seat.active()?;
    Ok(seat)
}

async fn read(State(app): State<Arc<App>>, actor: Me, Path(channel): Path<String>) -> Answer<Json<Value>> {
    channel_of(&app.db, &actor.id, &channel).await?;
    let row = stored(&app.db, &channel).await?.ok_or(Error::NOT_FOUND)?;
    Ok(Json(row.answer()))
}

/// Who may send, as a change names it: `anyone`, `members`, or `domains` with a valid list.
fn senders(input: &Value) -> Answer<(String, Vec<String>)> {
    let kind = input["allowedSenderType"].as_str().ok_or(Error::BAD_REQUEST)?;
    match kind {
        "anyone" | "members" => Ok((kind.to_owned(), Vec::new())),
        "domains" => {
            let domains: Vec<String> = input["allowedDomains"]
                .as_array()
                .ok_or(Error::BAD_REQUEST)?
                .iter()
                .map(|domain| domain.as_str().map(str::to_ascii_lowercase))
                .collect::<Option<_>>()
                .ok_or(Error::BAD_REQUEST)?;
            if domains.is_empty() || domains.len() > MAX_DOMAINS || !domains.iter().all(|domain| valid(domain)) {
                return Err(Error::BAD_REQUEST);
            }
            Ok((kind.to_owned(), domains))
        }
        _ => Err(Error::BAD_REQUEST),
    }
}

fn valid(domain: &str) -> bool {
    domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Gives the channel an address, or answers the one it has.
async fn create(
    State(app): State<Arc<App>>,
    actor: Me,
    Path(channel): Path<String>,
    input: Result<Json<Value>, JsonRejection>,
) -> Answer<Json<Value>> {
    let (kind, domains) = senders(&body(input)?)?;
    standard(&app, &actor.id, &channel).await?;
    let host = app.config.public_origin.host_str().unwrap_or("localhost").to_owned();
    let local: String = uuid::Uuid::new_v4().simple().to_string().chars().take(8).collect();
    let row = Row {
        channel_id: channel.clone(),
        address: format!("{local}.{}@{host}", actor.tenant),
        senders: kind,
        domains: json!(domains).to_string(),
    };
    insert(&app.db, &row).await?;
    let row = stored(&app.db, &channel).await?.ok_or(Error::NOT_FOUND)?;
    Ok(Json(row.answer()))
}

async fn change(
    State(app): State<Arc<App>>,
    actor: Me,
    Path(channel): Path<String>,
    input: Result<Json<Value>, JsonRejection>,
) -> Answer<StatusCode> {
    let (kind, domains) = senders(&body(input)?)?;
    standard(&app, &actor.id, &channel).await?.owner()?;
    let domains = json!(domains).to_string();
    if set(&app.db, &channel, &kind, &domains).await? == 0 {
        return Err(Error::NOT_FOUND);
    }
    Ok(StatusCode::OK)
}

async fn remove(State(app): State<Arc<App>>, actor: Me, Path(channel): Path<String>) -> Answer<Json<Value>> {
    standard(&app, &actor.id, &channel).await?.owner()?;
    delete(&app.db, &channel).await?;
    Ok(Json(json!(true)))
}

async fn insert(db: &Db, row: &Row) -> Result<(), DbError> {
    with_conn!(db, |conn| {
        diesel::insert_into(channel_emails::table)
            .values(row)
            .on_conflict(channel_emails::channel_id)
            .do_nothing()
            .execute(conn)
            .await?;
        Ok(())
    })
}

async fn set(db: &Db, channel: &str, kind: &str, domains: &str) -> Result<usize, DbError> {
    with_conn!(db, |conn| Ok(diesel::update(channel_emails::table.find(channel))
        .set((channel_emails::senders.eq(kind), channel_emails::domains.eq(domains)))
        .execute(conn)
        .await?))
}

async fn delete(db: &Db, channel: &str) -> Result<(), DbError> {
    with_conn!(db, |conn| {
        diesel::delete(channel_emails::table.find(channel))
            .execute(conn)
            .await?;
        Ok(())
    })
}
