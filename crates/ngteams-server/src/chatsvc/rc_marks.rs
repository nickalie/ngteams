//! `PUT v1/users/ME/conversations/<channel>/rcmetadata/<post>` with `{"chb": <arrival>}`: the caller's own mark of a
//! post's thread, as Teams' "Mark as unread" in a thread sets it and its next opening ends it (`{"chb": 0}`). Only the
//! caller's row changes, and nobody is told (`docs/protocol/chat.md`, "Mark as unread"). `GET
//! v1/users/<mri>/conversations/<channel>/rcmetadata` gives the caller's marks of the channel back.

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State, rejection::JsonRejection};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use serde_json::{Value, json};

use super::schema::reply_chain_marks;
use super::{Caller, Error, member_of, reads, wire};
use crate::app::App;
use crate::db::{Db, DbError, with_conn};

pub(super) async fn set(
    State(app): State<Arc<App>>,
    caller: Caller,
    Path(path): Path<HashMap<String, String>>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, Error> {
    let chat = reads::target(&path)?;
    let root = path
        .get("post")
        .and_then(|post| post.parse::<i64>().ok())
        .filter(|post| *post > 0)
        .ok_or(Error::BadRequest)?;
    let Json(body) = body.map_err(|_| Error::BadRequest)?;
    let chb = body
        .as_object()
        .filter(|body| body.len() == 1)
        .and_then(|body| body.get("chb")?.as_i64())
        .filter(|chb| *chb >= 0)
        .ok_or(Error::BadRequest)?;
    let (found, _) = member_of(&app, &caller, chat).await?;
    let at = wire::now();
    store(&app.db, &found.id, &caller.id, root, chb, at).await?;
    Ok(Json(entry(chat, root, chb, at)))
}

/// The caller's marks of the channel's threads set since `startTime`, at most `pageSize` of them.
pub(super) async fn list(
    State(app): State<Arc<App>>,
    caller: Caller,
    Path(path): Path<HashMap<String, String>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, Error> {
    if !path
        .get("owner")
        .is_some_and(|owner| owner == "ME" || *owner == caller.mri())
    {
        return Err(Error::Denied);
    }
    let chat = reads::target(&path)?;
    let since = reads::number(&query, "startTime", 0)?;
    let size = reads::number(&query, "pageSize", PAGE_MOST)?.clamp(1, PAGE_MOST);
    let (found, _) = member_of(&app, &caller, chat).await?;
    let mut rows = kept(&app.db, &found.id, &caller.id, since, size + 1).await?;
    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > size;
    rows.truncate(usize::try_from(size).unwrap_or(usize::MAX));
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|(root, chb, at)| entry(chat, root, chb, at))
        .collect();
    Ok(Json(json!({
        "conversationId": chat,
        "_metadata": {"totalCount": entries.len(), "hasMore": more},
        "rcMetadataList": entries,
    })))
}

/// The most marks one read gives, as the web client asks for.
const PAGE_MOST: i64 = 6000;

fn entry(chat: &str, root: i64, chb: i64, at: i64) -> Value {
    json!({
        "conversationId": chat,
        "rootMessageId": root,
        "rcMetadata": {"lu": at, "chb": chb, "chbv": at},
    })
}

/// `user`'s marks of `chat`'s threads set at `since` or later, by thread, at most `most`: the post, mark and time.
async fn kept(db: &Db, chat: &str, user: &str, since: i64, most: i64) -> Result<Vec<(i64, i64, i64)>, DbError> {
    Ok(with_conn!(db, |conn| reply_chain_marks::table
        .filter(reply_chain_marks::chat_id.eq(chat))
        .filter(reply_chain_marks::user_id.eq(user))
        .filter(reply_chain_marks::set_at.ge(since))
        .order(reply_chain_marks::root_id)
        .limit(most)
        .select((
            reply_chain_marks::root_id,
            reply_chain_marks::chb,
            reply_chain_marks::set_at
        ))
        .load(conn)
        .await?))
}

/// Keeps `user`'s mark `chb` of the thread of `root` in `chat`, set at `at`.
async fn store(db: &Db, chat: &str, user: &str, root: i64, chb: i64, at: i64) -> Result<(), DbError> {
    with_conn!(db, |conn| diesel::insert_into(reply_chain_marks::table)
        .values((
            reply_chain_marks::chat_id.eq(chat),
            reply_chain_marks::user_id.eq(user),
            reply_chain_marks::root_id.eq(root),
            reply_chain_marks::chb.eq(chb),
            reply_chain_marks::set_at.eq(at),
        ))
        .on_conflict((
            reply_chain_marks::chat_id,
            reply_chain_marks::user_id,
            reply_chain_marks::root_id,
        ))
        .do_update()
        .set((reply_chain_marks::chb.eq(chb), reply_chain_marks::set_at.eq(at)))
        .execute(conn)
        .await?);
    Ok(())
}
