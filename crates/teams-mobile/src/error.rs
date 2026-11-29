//! The one error of the facade. No variant carries a token, a code or a URL with a code: a `reason` is what the user
//! is told, a `kind` names what failed: the engine's name of its error ([`teams_core::engine::EngineError::kind`]), or
//! one of the facade's own: `runtime`, `secrets`, `store`, `transport`, `files`, `settings` or `already running`.

use teams_app::accounts::PersonalError;
use teams_auth::secrets::SecretError;
use teams_core::account::AccountError;
use teams_core::engine::EngineError;

#[derive(Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    /// The engine or the facade stopped before it answered.
    #[error("stopped")]
    Stopped,
    /// The account has no tokens: it must sign in again.
    #[error("signed out")]
    SignedOut,
    /// The account or the server refused, as the user is told it.
    #[error("{reason}")]
    Refused { reason: String },
    /// No account has that id.
    #[error("not found")]
    NotFound,
    /// Something failed; `kind` names what.
    #[error("failed: {kind}")]
    Failed { kind: String },
}

impl MobileError {
    pub(crate) fn failed(kind: &str) -> Self {
        Self::Failed { kind: kind.to_owned() }
    }
}

impl From<EngineError> for MobileError {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::Stopped => Self::Stopped,
            other => Self::failed(other.kind()),
        }
    }
}

impl From<PersonalError> for MobileError {
    fn from(error: PersonalError) -> Self {
        Self::Refused {
            reason: error.to_string(),
        }
    }
}

impl From<SecretError> for MobileError {
    fn from(_: SecretError) -> Self {
        Self::failed("secrets")
    }
}

impl From<AccountError> for MobileError {
    fn from(error: AccountError) -> Self {
        match error {
            AccountError::Engine(error) => error.into(),
            AccountError::NoChatBase => Self::Refused {
                reason: "the account's server does not serve chats".to_owned(),
            },
            AccountError::Token(_) | AccountError::Authz(_) => Self::SignedOut,
            AccountError::Transport(_) | AccountError::Push(_) => Self::failed("transport"),
            AccountError::Store(_) => Self::failed("store"),
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/errors.rs"]
mod tests;
