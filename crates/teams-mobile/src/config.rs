//! What the app gives the facade at start: its directories and the platform's hooks.

use std::path::PathBuf;
use std::sync::Arc;

use teams_auth::secrets::SecretError;
use teams_auth::secrets::sealed::Sealer;
use zeroize::Zeroizing;

/// The app's directories and hooks, given once to [`crate::Mobile::start`].
#[derive(uniffi::Record)]
pub struct Config {
    /// The app's private files directory (Android's `Context.filesDir`): the accounts, their stores, the settings
    /// and the sealed secrets.
    pub files_dir: String,
    /// The diagnostic log's directory.
    pub log_dir: String,
    pub platform: Arc<dyn Platform>,
}

impl Config {
    pub(crate) fn config_dir(&self) -> PathBuf {
        PathBuf::from(&self.files_dir).join("config")
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        PathBuf::from(&self.files_dir).join("data")
    }

    pub(crate) fn secrets_dir(&self) -> PathBuf {
        PathBuf::from(&self.files_dir).join("secrets")
    }
}

/// What the platform does for the facade. Kotlin implements it.
#[uniffi::export(with_foreign)]
pub trait Platform: Send + Sync {
    /// The sealed form of a secret's bytes (the Android Keystore's AES-GCM key).
    ///
    /// # Errors
    /// The key is gone or cannot seal now.
    fn seal(&self, plain: Vec<u8>) -> Result<Vec<u8>, PlatformError>;

    /// The plain bytes of a sealed secret.
    ///
    /// # Errors
    /// The bytes are not this key's, or the key is gone.
    fn open(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PlatformError>;
}

/// Why the platform did not do what the facade asked.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum PlatformError {
    /// The platform's key cannot seal or open now.
    #[error("the platform's key: {reason}")]
    Key { reason: String },
    /// The platform's code failed in a way that the facade does not know.
    #[error("the platform's code failed")]
    Unexpected,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unexpected
    }
}

/// The platform's key as the sealed-file store's sealer.
pub(crate) struct PlatformSealer(pub(crate) Arc<dyn Platform>);

impl Sealer for PlatformSealer {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, SecretError> {
        self.0
            .seal(plain.to_vec())
            .map_err(|_| SecretError::Sealer("the platform cannot seal"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        self.0
            .open(sealed.to_vec())
            .map(Zeroizing::new)
            .map_err(|_| SecretError::Sealer("the platform cannot open"))
    }
}
