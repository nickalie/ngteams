//! The kept webhooks and the teams the interceptor bot is on. Each webhook is an app account (`users.kind` `app`,
//! `28:<id>`) that signs in nowhere and is in no chat; its row holds its definition's fields and its HMAC key.

use base64::Engine as _;
use diesel::prelude::*;
use diesel_async::{AsyncConnection as _, RunQueryDsl};

use super::schema::{outgoing_webhook_interceptors, outgoing_webhooks};
use crate::db::schema::users;
use crate::db::{Db, DbError, with_conn};

/// A registered webhook.
#[derive(Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = outgoing_webhooks)]
pub(crate) struct Hook {
    pub id: String,
    pub team_id: String,
    pub name: String,
    pub name_key: String,
    pub description: String,
    pub callback_url: String,
    pub security_key: String,
    /// A picture of the registration that came before the app definitions, kept in the store.
    pub picture_etag: Option<String>,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Its picture: an AMS image URL of this server.
    pub picture_url: Option<String>,
}

impl std::fmt::Debug for Hook {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Hook")
            .field("id", &self.id)
            .field("team_id", &self.team_id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Hook {
    /// The HMAC key its token names.
    pub(crate) fn key(&self) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(&self.security_key)
            .unwrap_or_default()
    }

    /// The store key of a picture from before the app definitions.
    pub(crate) fn old_picture_key(&self) -> Option<String> {
        self.picture_etag.as_ref().map(|etag| {
            if uuid::Uuid::parse_str(etag).is_ok() {
                format!("outgoing-webhooks/{}/pictures/{etag}", self.id)
            } else {
                format!("outgoing-webhooks/{}/picture", self.id)
            }
        })
    }
}

/// Webhook `id`, when one is registered.
pub(crate) async fn hook(db: &Db, id: &str) -> Result<Option<Hook>, DbError> {
    with_conn!(db, |conn| Ok(outgoing_webhooks::table
        .find(id)
        .select(Hook::as_select())
        .first(conn)
        .await
        .optional()?))
}

/// The webhooks of `teams`, by name.
pub(crate) async fn of_teams(db: &Db, teams: &[String]) -> Result<Vec<Hook>, DbError> {
    with_conn!(db, |conn| Ok(outgoing_webhooks::table
        .filter(outgoing_webhooks::team_id.eq_any(teams))
        .order((outgoing_webhooks::name_key.asc(), outgoing_webhooks::id.asc()))
        .select(Hook::as_select())
        .load(conn)
        .await?))
}

/// Keeps `hook` and its account (`28:<id>`, an app's, which signs in nowhere) in one transaction.
pub(crate) async fn insert(db: &Db, hook: &Hook) -> Result<(), DbError> {
    with_conn!(db, |conn| conn
        .transaction::<_, DbError, _>(async |conn| {
            diesel::insert_into(users::table)
                .values((
                    users::id.eq(&hook.id),
                    users::upn.eq(format!("webhook:{}", hook.id)),
                    users::display_name.eq(&hook.name),
                    users::password_hash.eq(""),
                    users::disabled.eq(true),
                    users::created_at.eq(hook.created_at),
                    users::updated_at.eq(hook.created_at),
                    users::kind.eq(crate::db::users::APP),
                ))
                .execute(conn)
                .await?;
            diesel::insert_into(outgoing_webhooks::table)
                .values(hook)
                .execute(conn)
                .await
                .map_err(crate::db::conflict)?;
            Ok(())
        })
        .await)
}

/// Changes the webhook to `hook` only while its row still is `previous`, and its account's name with it; whether it
/// did.
pub(crate) async fn update(db: &Db, hook: &Hook, previous: &Hook) -> Result<bool, DbError> {
    with_conn!(db, |conn| conn
        .transaction::<_, DbError, _>(async |conn| {
            let changed = diesel::update(
                outgoing_webhooks::table
                    .find(&hook.id)
                    .filter(outgoing_webhooks::name.eq(&previous.name))
                    .filter(outgoing_webhooks::description.eq(&previous.description))
                    .filter(outgoing_webhooks::callback_url.eq(&previous.callback_url))
                    .filter(outgoing_webhooks::updated_at.eq(previous.updated_at)),
            )
            .set((
                outgoing_webhooks::name.eq(&hook.name),
                outgoing_webhooks::name_key.eq(&hook.name_key),
                outgoing_webhooks::description.eq(&hook.description),
                outgoing_webhooks::callback_url.eq(&hook.callback_url),
                outgoing_webhooks::picture_etag.eq(&hook.picture_etag),
                outgoing_webhooks::picture_url.eq(&hook.picture_url),
                outgoing_webhooks::updated_at.eq(hook.updated_at),
            ))
            .execute(conn)
            .await
            .map_err(crate::db::conflict)?;
            if changed == 0 {
                return Ok(false);
            }
            diesel::update(users::table.find(&hook.id))
                .set((
                    users::display_name.eq(&hook.name),
                    users::updated_at.eq(hook.updated_at),
                ))
                .execute(conn)
                .await?;
            Ok(true)
        })
        .await)
}

/// Deletes `hook` with its outbox rows, then marks its account deleted but keeps it for its replies; whether it was
/// there.
pub(crate) async fn delete(db: &Db, hook: &Hook, at: i64) -> Result<bool, DbError> {
    with_conn!(db, |conn| conn
        .transaction::<_, DbError, _>(async |conn| {
            diesel::delete(
                super::schema::outgoing_webhook_deliveries::table
                    .filter(super::schema::outgoing_webhook_deliveries::webhook_id.eq(&hook.id)),
            )
            .execute(conn)
            .await?;
            let changed = diesel::delete(outgoing_webhooks::table.find(&hook.id))
                .execute(conn)
                .await?;
            if changed == 0 {
                return Ok(false);
            }
            diesel::update(users::table.find(&hook.id))
                .set((users::deleted_at.eq(Some(at)), users::updated_at.eq(at)))
                .execute(conn)
                .await?;
            Ok(true)
        })
        .await)
}

/// Whether the interceptor bot is on `team`.
pub(crate) async fn intercepted(db: &Db, team: &str) -> Result<bool, DbError> {
    with_conn!(db, |conn| Ok(outgoing_webhook_interceptors::table
        .find(team)
        .select(outgoing_webhook_interceptors::team_id)
        .first::<String>(conn)
        .await
        .optional()?
        .is_some()))
}

/// The interceptor bot put on `team` by `by`; once.
pub(crate) async fn intercept(db: &Db, team: &str, by: &str, at: i64) -> Result<(), DbError> {
    with_conn!(db, |conn| {
        diesel::insert_into(outgoing_webhook_interceptors::table)
            .values((
                outgoing_webhook_interceptors::team_id.eq(team),
                outgoing_webhook_interceptors::added_by.eq(by),
                outgoing_webhook_interceptors::added_at.eq(at),
            ))
            .on_conflict_do_nothing()
            .execute(conn)
            .await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_hook() -> Hook {
        Hook {
            id: "hook".to_owned(),
            team_id: "team".to_owned(),
            name: "Synthetic hook".to_owned(),
            name_key: "synthetic hook".to_owned(),
            description: String::new(),
            callback_url: "https://example.test/private".to_owned(),
            security_key: "synthetic-key".to_owned(),
            picture_etag: None,
            created_by: "author".to_owned(),
            created_at: 0,
            updated_at: 0,
            picture_url: None,
        }
    }

    async fn db() -> Result<(tempfile::TempDir, Db), Box<dyn std::error::Error>> {
        use diesel_async::SimpleAsyncConnection as _;
        let dir = tempfile::tempdir()?;
        let db = Db::connect(&format!("sqlite://{}", dir.path().join("server.sqlite").display()), 1).await?;
        with_conn!(&db, |conn| conn.batch_execute("PRAGMA foreign_keys = OFF").await?);
        Ok((dir, db))
    }

    #[test]
    fn hook_debug_does_not_show_its_key_or_callback_url() {
        let hook = synthetic_hook();
        let text = format!("{hook:?}");
        assert!(text.contains("Synthetic hook"));
        assert!(!text.contains(&hook.security_key));
        assert!(!text.contains(&hook.callback_url));
    }

    #[test]
    fn an_old_picture_has_the_key_of_its_layout() {
        let mut hook = synthetic_hook();
        assert_eq!(hook.old_picture_key(), None);
        hook.picture_etag = Some("legacy".to_owned());
        assert_eq!(
            hook.old_picture_key().as_deref(),
            Some("outgoing-webhooks/hook/picture")
        );
        let etag = uuid::Uuid::nil().to_string();
        hook.picture_etag = Some(etag.clone());
        assert_eq!(
            hook.old_picture_key(),
            Some(format!("outgoing-webhooks/hook/pictures/{etag}"))
        );
    }

    #[tokio::test]
    async fn a_stale_update_cannot_restore_other_webhook_fields() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, db) = db().await?;
        let mut current = synthetic_hook();
        insert(&db, &current).await?;
        for field in ["name", "description", "callback_url", "picture_url"] {
            let previous = current.clone();
            let mut stale = previous.clone();
            match field {
                "name" => {
                    current.name = "Current name".to_owned();
                    current.name_key = current.name.to_lowercase();
                }
                "description" => current.description = "Current description".to_owned(),
                "callback_url" => current.callback_url = "https://example.test/current".to_owned(),
                _ => {
                    current.picture_url = Some("https://example.test/ams/v1/objects/0-x/views/imgo".to_owned());
                    current.updated_at = 1;
                }
            }
            assert!(update(&db, &current, &previous).await?);
            stale.description = "Stale description".to_owned();
            assert!(!update(&db, &stale, &previous).await?);
            let kept = hook(&db, &current.id).await?.unwrap();
            assert_eq!(kept.name, current.name);
            assert_eq!(kept.description, current.description);
            assert_eq!(kept.callback_url, current.callback_url);
            assert_eq!(kept.picture_url, current.picture_url);
            assert_eq!(
                crate::db::users::by_id(&db, &current.id).await?.unwrap().display_name,
                current.name
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_delete_keeps_the_account_and_happens_once() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, db) = db().await?;
        let current = synthetic_hook();
        insert(&db, &current).await?;
        assert!(delete(&db, &current, 2).await?);
        assert!(hook(&db, &current.id).await?.is_none());
        assert_eq!(
            crate::db::users::by_id(&db, &current.id).await?.unwrap().deleted_at,
            Some(2)
        );
        assert!(!delete(&db, &current, 3).await?);
        assert_eq!(
            crate::db::users::by_id(&db, &current.id).await?.unwrap().deleted_at,
            Some(2)
        );
        Ok(())
    }

    #[tokio::test]
    async fn the_interceptor_is_put_on_a_team_once() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, db) = db().await?;
        assert!(!intercepted(&db, "team").await?);
        intercept(&db, "team", "author", 1).await?;
        intercept(&db, "team", "author", 2).await?;
        assert!(intercepted(&db, "team").await?);
        assert!(!intercepted(&db, "other").await?);
        Ok(())
    }
}
