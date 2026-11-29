//! What each error of the layers below becomes for the app, and what the platform's errors become for the sealer.

use std::sync::Arc;

use teams_app::accounts::PersonalError;
use teams_auth::secrets::SecretError;
use teams_auth::secrets::sealed::Sealer as _;
use teams_auth::token::TokenError;
use teams_core::account::AccountError;
use teams_core::engine::EngineError;

use crate::config::{Platform, PlatformError, PlatformSealer};
use crate::error::MobileError;

#[test]
fn each_error_below_becomes_the_error_that_the_app_shows() {
    let failed = |kind: &str| MobileError::Failed { kind: kind.to_owned() };
    assert_eq!(MobileError::from(EngineError::Stopped), MobileError::Stopped);
    assert_eq!(MobileError::from(EngineError::NoEndpoint), failed("no endpoint"));
    assert_eq!(
        MobileError::from(PersonalError::NoAccount),
        MobileError::Refused {
            reason: PersonalError::NoAccount.to_string()
        }
    );
    assert_eq!(MobileError::from(SecretError::NotUtf8), failed("secrets"));
    assert_eq!(
        MobileError::from(AccountError::Engine(EngineError::Stopped)),
        MobileError::Stopped
    );
    assert!(matches!(
        MobileError::from(AccountError::NoChatBase),
        MobileError::Refused { .. }
    ));
    let token = TokenError::NotSignedIn {
        account: "someone@example.test".to_owned(),
    };
    assert_eq!(MobileError::from(AccountError::Token(token)), MobileError::SignedOut);
    for (error, said) in [
        (MobileError::Stopped, "stopped"),
        (MobileError::SignedOut, "signed out"),
        (MobileError::NotFound, "not found"),
        (failed("store"), "failed: store"),
        (
            MobileError::Refused {
                reason: "no".to_owned(),
            },
            "no",
        ),
    ] {
        assert_eq!(error.to_string(), said);
    }
}

/// A platform whose code fails in a way that the facade does not know.
struct Broken;

impl Platform for Broken {
    fn seal(&self, _: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        Err(uniffi::UnexpectedUniFFICallbackError::new("made-up").into())
    }

    fn open(&self, _: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        Err(PlatformError::Key {
            reason: "gone".to_owned(),
        })
    }
}

#[test]
fn a_platform_that_fails_is_a_sealer_that_refuses_without_its_words() {
    let sealer = PlatformSealer(Arc::new(Broken));
    assert!(matches!(sealer.seal(b"secret"), Err(SecretError::Sealer(_))));
    assert!(matches!(sealer.open(b"sealed"), Err(SecretError::Sealer(_))));
    assert_eq!(PlatformError::Unexpected.to_string(), "the platform's code failed");
    assert_eq!(
        PlatformError::Key {
            reason: "gone".to_owned()
        }
        .to_string(),
        "the platform's key: gone"
    );
}
