//! The own-server sign-in of the phone app: its form's records, and `teams-app`'s steps ([`OwnSteps`]) over the
//! facade's accounts file and sealed secrets. The steps block, so the facade runs them on a blocking thread.

use std::path::PathBuf;
use std::sync::Arc;

use teams_app::accounts::{AccountFiles, OwnServer, PersonalAccount};
use teams_app::own_admin::{self, NewAdmin, SetupFailed};
use teams_app::own_prompt::{Ended, OwnAccounts, OwnSteps};
use teams_app::signin::{self, OwnRefused};
use teams_auth::secrets::Secret;
use teams_auth::secrets::sealed::{SealedFileStore, Sealer};

use crate::error::MobileError;
use crate::mobile::AccountInfo;

/// The name the account's items are kept under in the sealed store: the desktop's keyring application.
pub(crate) const APPLICATION: &str = "ngteams";

/// The server as the sign-in form holds it.
#[derive(Clone, Debug, uniffi::Record)]
pub struct OwnServerForm {
    /// The server's address as typed (`chat.example.com` or `https://chat.example.com`).
    pub address: String,
    /// The certificate authority's PEM file (absolute) of a self-signed server; empty for none.
    pub ca_file: String,
}

impl OwnServerForm {
    /// The id that a sign-in of `user` on this server gives its account; `None` when the form or `user` is not valid.
    pub(crate) fn account_id(&self, user: &str) -> Option<String> {
        let server = OwnServer::parse(&self.address, &self.ca_file).ok()?;
        Some(PersonalAccount::pending_on(user, &server).ok()?.id())
    }
}

/// Whether the server `form` names needs its first administrator: `Some(code_required)` when it does; `None` when it
/// has one, or when the form names no server or the server does not answer.
pub(crate) fn needs_admin(form: &OwnServerForm) -> Option<bool> {
    let server = OwnServer::parse(&form.address, &form.ca_file).ok()?;
    own_admin::needs_admin(&server).ok().flatten()
}

/// The first administrator as the setup form holds it.
#[derive(uniffi::Record)]
pub struct NewAdminForm {
    /// The server's setup code, when it asks for one.
    pub code: Option<String>,
    pub user: String,
    pub display_name: String,
    pub password: String,
}

/// How a step of the own-server sign-in ended.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum OwnSignInEnd {
    /// The account is signed in and saved: its engine starts on [`crate::Mobile::account`].
    Signed { account: AccountInfo },
    /// The server has no administrator yet: the app shows the setup form (with the setup code when `code_required`).
    NeedsAdmin { code_required: bool },
    /// The server took the password only to have it replaced: the app shows the new-password form.
    MustChangePassword,
    /// The sign-in stored nothing, for `reason` (what the user is told).
    Failed { reason: String },
    /// The password that had to change is replaced, but the sign-in with the new one stored nothing, for `reason`: the
    /// app shows the sign-in form again, which asks for the new password.
    PasswordChanged { reason: String },
    /// The first administrator was not created: `reason` is what the user is told, `code` says the setup code was
    /// wrong, and `admin_exists` says the server has an administrator now (the setup form no longer applies).
    SetupFailed {
        reason: String,
        code: bool,
        admin_exists: bool,
    },
}

impl OwnSignInEnd {
    fn of(ended: Ended) -> Self {
        match ended {
            Ended::Signed(account) => Self::Signed {
                account: AccountInfo::of(&account, false),
            },
            Ended::NeedsAdmin(code_required) => Self::NeedsAdmin { code_required },
            Ended::MustChangePassword => Self::MustChangePassword,
            Ended::Failed(reason) => Self::Failed { reason },
        }
    }

    /// How the sign-in after a password change ended.
    fn after_change(ended: Ended) -> Self {
        match ended {
            Ended::Failed(reason) => Self::PasswordChanged { reason },
            ended => Self::of(ended),
        }
    }

    fn setup_failed(failed: SetupFailed) -> Self {
        Self::SetupFailed {
            reason: failed.words,
            code: failed.code,
            admin_exists: failed.admin_exists,
        }
    }
}

/// The facade's own-server sign-ins, for [`OwnSteps`].
pub(crate) struct Own {
    pub(crate) files: AccountFiles,
    pub(crate) secrets_dir: PathBuf,
    pub(crate) sealer: Arc<dyn Sealer>,
}

impl Own {
    pub(crate) fn store(&self) -> Result<SealedFileStore, MobileError> {
        Ok(SealedFileStore::new(
            self.secrets_dir.clone(),
            APPLICATION,
            Arc::clone(&self.sealer),
        )?)
    }

    fn blocking<T, E: From<String>>(&self, run: impl AsyncFnOnce(&SealedFileStore) -> Result<T, E>) -> Result<T, E> {
        let store = self.store().map_err(|error| error.to_string())?;
        signin::runtime()?.block_on(run(&store))
    }

    /// Signs in on the form's server: as `again` (an account that signs in again) or a new account.
    pub(crate) fn sign_in(
        self,
        again: Option<PersonalAccount>,
        form: &OwnServerForm,
        user: &str,
        password: &Secret,
    ) -> OwnSignInEnd {
        let steps = OwnSteps { accounts: self, again };
        match steps.server(&form.address, &form.ca_file) {
            Ok(server) => OwnSignInEnd::of(steps.sign_in(&server, user, password)),
            Err(reason) => OwnSignInEnd::Failed { reason },
        }
    }

    /// Creates the server's first administrator, then signs it in.
    pub(crate) fn create_admin(self, form: &OwnServerForm, admin: &NewAdminForm) -> OwnSignInEnd {
        let server = match OwnServer::parse(&form.address, &form.ca_file) {
            Ok(server) => server,
            Err(error) => {
                return OwnSignInEnd::Failed {
                    reason: error.to_string(),
                };
            }
        };
        let code = admin.code.as_deref().map(Secret::new);
        let password = Secret::new(admin.password.as_str());
        let new = NewAdmin {
            code: code.as_ref(),
            upn: &admin.user,
            display_name: &admin.display_name,
            password: &password,
        };
        let steps = OwnSteps {
            accounts: self,
            again: None,
        };
        match steps.create_admin(&server, new) {
            Ok(account) => OwnSignInEnd::Signed {
                account: AccountInfo::of(&account, false),
            },
            Err(failed) => OwnSignInEnd::setup_failed(failed),
        }
    }

    /// Replaces a password that must change, then signs in with the new one.
    pub(crate) fn change_password(
        self,
        again: Option<PersonalAccount>,
        form: &OwnServerForm,
        user: &str,
        current: &Secret,
        new: &Secret,
    ) -> OwnSignInEnd {
        let steps = OwnSteps { accounts: self, again };
        match steps.change_password(&form.address, &form.ca_file, user, current, new) {
            Ok(server) => OwnSignInEnd::after_change(steps.signed_in_after_change(&server, user, new)),
            Err(reason) => OwnSignInEnd::Failed { reason },
        }
    }
}

impl OwnAccounts for Own {
    fn files(&self) -> &AccountFiles {
        &self.files
    }

    fn needs_admin(&self, server: &OwnServer) -> Result<Option<bool>, String> {
        own_admin::needs_admin(server)
    }

    fn add_own(&self, user: &str, server: &OwnServer, password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        self.blocking(async |store| signin::add_own(&self.files, user, server, password, store).await)
    }

    fn sign_in_own(&self, account: &PersonalAccount, password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        self.blocking(async |store| signin::sign_in_own_again(&self.files, account, password, store).await)
    }
}

#[cfg(test)]
mod tests {
    use teams_app::own_prompt::{Ended, PASSWORD_CHANGED};

    use super::OwnSignInEnd;

    #[test]
    fn a_sign_in_that_fails_after_the_change_says_that_the_password_is_set() {
        let reason = format!("x can't be reached. {PASSWORD_CHANGED}");
        assert_eq!(
            OwnSignInEnd::after_change(Ended::Failed(reason.clone())),
            OwnSignInEnd::PasswordChanged { reason }
        );
        assert_eq!(
            OwnSignInEnd::after_change(Ended::MustChangePassword),
            OwnSignInEnd::MustChangePassword
        );
    }
}
