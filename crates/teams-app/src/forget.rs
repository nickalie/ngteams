//! Signs out and forgets one account: the desktop's `ngteams --forget <UPN>` and the phone app's account removal. An
//! own server's account is named `<server>/<UPN>`, or its bare UPN while no other account has it. The account's items
//! go (the refresh token, the skypetoken and its expiry, each under its id, [`PersonalAccount::id`]), then its region
//! (`regions/<oid>.json`) and its entry in `accounts.toml`; the other accounts stay as they are. On the desktop its
//! store stays (`store/<oid>.sqlite`, never another account's), to delete by hand. The phone app deletes it too, with
//! its side files and its picture cache ([`StoreFile::Delete`], [`teams_store::remove_files`]), as a phone user can't reach the app's private directory.
//!
//! Refused while the account's engine runs (an `ngteams` open, in the tray too, or the phone app's engine): that
//! engine's session keeps the tokens it holds and a renewal of its would store them again, so the account's engine
//! lock (`teams_store::EngineLock`) is taken first, without waiting, and held until everything is deleted, so no
//! engine starts on the account meanwhile.
//! Its entry goes last, so a forget that fails part way can be run again.

use std::path::PathBuf;

use crate::accounts::{AccountFiles, PersonalAccount, PersonalError};
use teams_auth::authz::{skypetoken_expiry_key, skypetoken_key};
use teams_auth::refresh::refresh_token_key;
use teams_auth::secrets::{SecretError, SecretStore};
use teams_store::{EngineLock, StoreError};

/// What a forget did.
#[derive(Debug, PartialEq, Eq)]
pub enum Forgot {
    /// No account of that UPN.
    Nothing,
    /// The account `upn` is forgotten; its store, if a sign-in ever named its object id and the forget kept it, stays
    /// at `store`.
    Account { upn: String, store: Option<PathBuf> },
}

/// What a forget does with the account's store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreFile {
    /// The store stays, to delete by hand (the desktop).
    Keep,
    /// The store, its side files and its picture cache go (the phone app).
    Delete,
}

/// Why the account wasn't forgotten (or not all of it).
#[derive(Debug, thiserror::Error)]
pub enum ForgetError {
    #[error(transparent)]
    Personal(#[from] PersonalError),
    /// The account's engine runs: nothing was deleted.
    #[error("Teams is running for {upn} (its engine lock {} is held): quit it, the tray icon too, then forget it", lock.display())]
    Running { upn: String, lock: PathBuf },
    #[error("the account's engine lock can't be taken: {0}")]
    Lock(StoreError),
    #[error(transparent)]
    Secrets(#[from] SecretError),
    /// A file of the store can't be deleted: the entry stays.
    #[error(transparent)]
    Store(StoreError),
    #[error("{}: {source}", path.display())]
    Remove { path: PathBuf, source: std::io::Error },
}

/// Forgets the account `upn` names (case aside, as [`PersonalAccount::find`] reads a name) of `files`'
/// `accounts.toml`, its items deleted from `secrets` (see the
/// module docs).
///
/// # Errors
/// [`ForgetError::Running`] while the account's engine runs (nothing deleted); otherwise when `accounts.toml` can't be
/// read or written, or an item or a file can't be deleted.
pub async fn forget<S: SecretStore>(files: &AccountFiles, upn: &str, secrets: &S) -> Result<Forgot, ForgetError> {
    forget_with(files, upn, secrets, StoreFile::Keep).await
}

/// Forgets the account `upn` names as [`forget`] does, and does `store_file` with its store while its engine lock is
/// held. A deleted store is not in the [`Forgot::Account`] it gives.
///
/// # Errors
/// As [`forget`]; also when a file of the store can't be deleted (the entry stays then).
pub async fn forget_with<S: SecretStore>(
    files: &AccountFiles,
    upn: &str,
    secrets: &S,
    store_file: StoreFile,
) -> Result<Forgot, ForgetError> {
    let Some(account) = PersonalAccount::find(&files.paths, upn)? else {
        return Ok(Forgot::Nothing);
    };
    let store = files.paths.store_file(&account);
    // an account no sign-in named has no store, so no engine ran on it
    let _lock = match &store {
        Some(store) => Some(EngineLock::hold(store).map_err(|error| match error {
            StoreError::EngineRunning { path } => ForgetError::Running {
                upn: account.upn.clone(),
                lock: path,
            },
            other => ForgetError::Lock(other),
        })?),
        None => None,
    };
    let id = account.id();
    delete_tokens(&id, secrets).await?;
    if let Some(path) = files.paths.region_file(&account) {
        remove_if_there(path)?;
    }
    let store = match (store, store_file) {
        (Some(store), StoreFile::Delete) => {
            teams_store::remove_files(&store).map_err(ForgetError::Store)?;
            None
        }
        (store, _) => store,
    };
    PersonalAccount::remove(&files.paths, &id)?;
    Ok(Forgot::Account {
        upn: account.upn,
        store,
    })
}

/// Deletes the items of the account `id` ([`PersonalAccount::id`]): its refresh token, its skypetoken and the
/// skypetoken's expiry. Its entry, region and store stay, so the account shows signed out until it signs in again.
///
/// # Errors
/// An item can't be deleted.
pub async fn delete_tokens<S: SecretStore>(id: &str, secrets: &S) -> Result<(), SecretError> {
    for key in [refresh_token_key(id), skypetoken_key(id), skypetoken_expiry_key(id)] {
        secrets.delete(&key).await?;
    }
    Ok(())
}

fn remove_if_there(path: PathBuf) -> Result<(), ForgetError> {
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ForgetError::Remove { path, source }),
    }
}
