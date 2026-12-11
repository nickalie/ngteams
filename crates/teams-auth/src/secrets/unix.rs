//! Secret Service backend on Unix.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{Secret, SecretError, SecretKey, SecretStore};

/// A store in the Secret Service's default collection (gnome-keyring), through `oo7`.
///
/// Every item carries the attributes `application`, `account` and `audience`; `application` namespaces the store, so
/// tests use their own and never touch the lab's items.
#[derive(Debug)]
pub struct KeyringSecretStore {
    /// The connection the calls go over; another one in its place once it failed ([`KeyringSecretStore::over`]).
    keyring: Mutex<Arc<oo7::Keyring>>,
    application: String,
    /// The longest wait for one call, the connection's too.
    limit: Duration,
}

/// The longest wait for one Secret Service call: an unlock prompt answered by a person fits in it, a service that never
/// answers is given up on (it held every token renewal, and with them the whole engine).
pub const KEYRING_CALL_LIMIT: Duration = Duration::from_secs(60);

impl KeyringSecretStore {
    /// Connects to the Secret Service. `application` is the namespace for this store's items (the lab uses
    /// `teams-lab`).
    ///
    /// # Errors
    /// When the Secret Service can't be reached, or doesn't answer within [`KEYRING_CALL_LIMIT`].
    pub async fn new(application: impl Into<String>) -> Result<Self, SecretError> {
        Self::with_call_limit(application, KEYRING_CALL_LIMIT).await
    }

    /// [`KeyringSecretStore::new`] with each call's wait limited to `limit` (a short one in tests).
    ///
    /// # Errors
    /// As [`KeyringSecretStore::new`], within `limit`.
    pub async fn with_call_limit(application: impl Into<String>, limit: Duration) -> Result<Self, SecretError> {
        Ok(Self {
            keyring: Mutex::new(Arc::new(connect(limit).await?)),
            application: application.into(),
            limit,
        })
    }

    fn attributes<'a>(&'a self, key: &'a SecretKey) -> [(&'static str, &'a str); 3] {
        [
            ("application", self.application.as_str()),
            ("account", key.account()),
            ("audience", key.audience()),
        ]
    }

    /// `call` over the connection, within the limit. A connection the service no longer knows (a Secret Service
    /// restarted: gnome-keyring crashed and was started again, and answers the old connection's session and objects
    /// as unknown) is replaced and the call made once more over the new one; an object gone for another reason (an
    /// item deleted meanwhile) costs that one call more. A call that got no answer (within the limit, or within
    /// D-Bus' own method timeout) isn't made again: it may be an unlock prompt still open, which a second call would
    /// show twice. Its connection is replaced for the next call, which a restarted service then answers. An answer
    /// of the user's (a dismissed prompt) or of the store's (locked, not found) stands, over the same connection.
    async fn over<T, F, Fut>(&self, call: F) -> Result<T, SecretError>
    where
        F: Fn(Arc<oo7::Keyring>) -> Fut,
        Fut: Future<Output = Result<T, SecretError>>,
    {
        let used = Arc::clone(&lock(&self.keyring));
        let error = match within(self.limit, call(Arc::clone(&used))).await {
            Err(error) if unanswered(&error) => {
                log::warn!(
                    "keyring: a Secret Service call got no answer ({error}): the next goes over a new connection"
                );
                if let Ok(fresh) = connect(self.limit).await {
                    self.replace(&used, Arc::new(fresh));
                }
                return Err(error);
            }
            Err(SecretError::Keyring(error)) if stale(&error) => error,
            done => return done,
        };
        log::warn!("keyring: the Secret Service didn't take the connection's call ({error}): it goes over a new one");
        let fresh = Arc::new(connect(self.limit).await?);
        let current = self.replace(&used, fresh);
        within(self.limit, call(current)).await
    }

    /// The connection in use once `fresh` replaced `used`: `fresh`, or the one another call put in its place meanwhile.
    fn replace(&self, used: &Arc<oo7::Keyring>, fresh: Arc<oo7::Keyring>) -> Arc<oo7::Keyring> {
        let mut held = lock(&self.keyring);
        if Arc::ptr_eq(&held, used) {
            *held = fresh;
        }
        Arc::clone(&held)
    }
}

/// Whether `error` is a call that got no answer: past the limit, or past D-Bus' own method timeout (oo7's 30 s).
fn unanswered(error: &SecretError) -> bool {
    match error {
        SecretError::KeyringTimeout(_) => true,
        SecretError::Keyring(error) => matches!(
            &**error,
            oo7::Error::DBus(oo7::dbus::Error::ZBus(oo7::zbus::Error::InputOutput(io))
                | oo7::dbus::Error::Service(oo7::dbus::ServiceError::ZBus(oo7::zbus::Error::InputOutput(io))))
                if io.kind() == std::io::ErrorKind::TimedOut
        ),
        _ => false,
    }
}

/// Whether `error` says the connection is the service's no longer (its session or objects unknown, the bus refusing
/// the call), so a new connection may succeed; not an answer of the user's or of the store's.
fn stale(error: &oo7::Error) -> bool {
    use oo7::dbus::{Error, ServiceError};
    match error {
        oo7::Error::DBus(
            Error::Service(ServiceError::NoSession(_) | ServiceError::NoSuchObject(_) | ServiceError::ZBus(_))
            | Error::ZBus(_)
            | Error::Crypto(_),
        ) => true,
        oo7::Error::DBus(
            Error::Service(ServiceError::IsLocked(_))
            | Error::Deleted
            | Error::Dismissed
            | Error::NotFound(_)
            | Error::IO(_),
        )
        | oo7::Error::File(_) => false,
    }
}

/// A connection to the Secret Service, within `limit`.
async fn connect(limit: Duration) -> Result<oo7::Keyring, SecretError> {
    within(limit, async { Ok(oo7::Keyring::new().await?) }).await
}

/// `call`'s answer, or [`SecretError::KeyringTimeout`] once `limit` has passed. The timer is `async-io`'s, as oo7's
/// D-Bus is: it runs on any executor (tokio's or GPUI's).
async fn within<T>(limit: Duration, call: impl Future<Output = Result<T, SecretError>>) -> Result<T, SecretError> {
    tokio::select! {
        biased;
        answer = call => answer,
        _ = async_io::Timer::after(limit) => Err(SecretError::KeyringTimeout(limit)),
    }
}

/// Unlocks the keyring's default collection when it is locked (the service then shows its prompt).
async fn unlocked(keyring: &oo7::Keyring) -> Result<(), SecretError> {
    if keyring.is_locked().await? {
        keyring.unlock().await?;
    }
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SecretStore for KeyringSecretStore {
    async fn put(&self, key: &SecretKey, secret: &Secret) -> Result<(), SecretError> {
        let label = format!("{}: {} for {}", self.application, key.audience(), key.account());
        let attributes = self.attributes(key);
        self.over(|keyring| {
            let label = label.as_str();
            let value = oo7::Secret::text(secret.expose());
            async move {
                unlocked(&keyring).await?;
                keyring.create_item(label, &attributes, value, true).await?;
                Ok(())
            }
        })
        .await
    }

    async fn get(&self, key: &SecretKey) -> Result<Option<Secret>, SecretError> {
        let attributes = self.attributes(key);
        self.over(|keyring| async move {
            unlocked(&keyring).await?;
            let items = keyring.search_items(&attributes).await?;
            let Some(item) = items.first() else {
                return Ok(None);
            };
            if item.is_locked().await? {
                item.unlock().await?;
            }
            let value = item.secret().await?;
            let text = std::str::from_utf8(&value).map_err(|_| SecretError::NotUtf8)?;
            Ok(Some(Secret::new(text)))
        })
        .await
    }

    async fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
        let attributes = self.attributes(key);
        self.over(|keyring| async move {
            unlocked(&keyring).await?;
            keyring.delete(&attributes).await?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use oo7::dbus::{Error, ServiceError};

    use super::{SecretError, stale, unanswered};

    fn timed_out() -> oo7::zbus::Error {
        oo7::zbus::Error::InputOutput(Arc::new(std::io::Error::from(std::io::ErrorKind::TimedOut)))
    }

    #[test]
    fn only_a_connection_the_service_no_longer_knows_is_made_again() {
        let unknown = |text: &str| text.to_owned();
        for again in [
            Error::Service(ServiceError::NoSession(unknown("no session"))),
            Error::Service(ServiceError::NoSuchObject(unknown("no object"))),
            Error::ZBus(oo7::zbus::Error::Unsupported),
        ] {
            assert!(stale(&oo7::Error::DBus(again)));
        }
        // the user's answer, the store's: they stand, nothing is shown or asked twice
        for stands in [
            Error::Dismissed,
            Error::Deleted,
            Error::NotFound(unknown("missing")),
            Error::Service(ServiceError::IsLocked(unknown("locked"))),
            Error::IO(std::io::Error::other("io")),
        ] {
            assert!(!stale(&oo7::Error::DBus(stands)));
        }
    }

    #[test]
    fn a_call_without_an_answer_is_told_apart_from_one_answered() {
        assert!(unanswered(&SecretError::KeyringTimeout(
            std::time::Duration::from_secs(60)
        )));
        assert!(unanswered(&SecretError::from(oo7::Error::DBus(Error::ZBus(
            timed_out()
        )))));
        assert!(!unanswered(&SecretError::from(oo7::Error::DBus(Error::Dismissed))));
        assert!(!unanswered(&SecretError::from(oo7::Error::DBus(Error::ZBus(
            oo7::zbus::Error::Unsupported
        )))));
    }
}
