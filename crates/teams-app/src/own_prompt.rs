//! What the sign-in screen asks about an own server, without the screen: the desktop's `ngteams::own_prompt` shows
//! each step's end on its window, the phone app on its own.
//!
//! - **A sign-in** ([`OwnSteps::sign_in`]): for an account being added, the server is asked first whether it still
//!   needs its first administrator (a person who filled in the sign-in form on a new server gets the form, not "wrong
//!   password"); then the sign-in with the password, on that server alone. A password the server takes only to have
//!   it replaced ([`crate::signin::PASSWORD_MUST_CHANGE`]) ends in [`Ended::MustChangePassword`].
//! - **The first administrator** ([`OwnSteps::create_admin`]): created, then signed in as any account.
//! - **A new password** ([`OwnSteps::change_password`]): replaced on the server the account's entry names (its CA file
//!   too), then the sign-in with it ([`OwnSteps::signed_in_after_change`]).
//!
//! Each step blocks: the host runs it off its UI thread. Nothing here asks a Microsoft host.

use teams_auth::secrets::Secret;
use teams_l10n::tr;

use crate::accounts::{AccountFiles, OwnServer, PersonalAccount};
use crate::own_admin::{self, ADMIN_EXISTS, NewAdmin, SetupFailed};
use crate::signin::PASSWORD_MUST_CHANGE;

/// Said after what kept the sign-in from going through once a password that had to change was replaced.
pub const PASSWORD_CHANGED: &str = "Your new password is set: sign in with it.";

/// What signs an own server's account in and asks a server about its administrator: the host's own, or a test's
/// stand-ins.
pub trait OwnAccounts {
    /// The accounts file the sign-ins keep.
    fn files(&self) -> &AccountFiles;
    /// Whether `server` still needs its first administrator ([`own_admin::needs_admin`]).
    ///
    /// # Errors
    /// What kept the server from answering.
    fn needs_admin(&self, server: &OwnServer) -> Result<Option<bool>, String>;
    /// Adds `user` of `server`, signed in with `password`.
    ///
    /// # Errors
    /// Why it wasn't, as the user is told it.
    fn add_own(&self, user: &str, server: &OwnServer, password: &Secret) -> Result<PersonalAccount, String>;
    /// Signs `account` in again with `password`.
    ///
    /// # Errors
    /// Why it wasn't, as the user is told it.
    fn sign_in_own(&self, account: &PersonalAccount, password: &Secret) -> Result<PersonalAccount, String>;
}

/// How a sign-in from the screen ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    Signed(PersonalAccount),
    /// The server has no administrator yet; whether creating one takes the setup code.
    NeedsAdmin(bool),
    MustChangePassword,
    Failed(String),
}

/// The own-server steps of one sign-in screen.
#[derive(Clone, Debug)]
pub struct OwnSteps<A> {
    pub accounts: A,
    /// The account the screen asks again (signed out, or never signed in); `None` where an account is added.
    pub again: Option<PersonalAccount>,
}

impl<A: OwnAccounts> OwnSteps<A> {
    /// The server the screen names: the account's own when one is asked again, else as typed.
    ///
    /// # Errors
    /// The typed address or CA file can't be used.
    pub fn server(&self, typed: &str, ca_file: &str) -> Result<OwnServer, String> {
        match self.again.as_ref().and_then(PersonalAccount::own_server) {
            Some(server) => Ok(server),
            None => OwnServer::parse(typed, ca_file).map_err(|error| error.to_string()),
        }
    }

    /// Signs `user` in on `server` with `password`; a new server is told apart from a wrong password first.
    pub fn sign_in(&self, server: &OwnServer, user: &str, password: &Secret) -> Ended {
        if self.again.is_none()
            && let Ok(Some(code_required)) = self.accounts.needs_admin(server)
        {
            return Ended::NeedsAdmin(code_required);
        }
        self.signed_in(server, user, password)
    }

    /// Signs `user` in on `server` with `password`: the account asked again, else one added.
    pub fn signed_in(&self, server: &OwnServer, user: &str, password: &Secret) -> Ended {
        let signed = match &self.again {
            Some(account) => self.accounts.sign_in_own(account, password),
            None => self.accounts.add_own(user, server, password),
        };
        match signed {
            Ok(account) => Ended::Signed(account),
            Err(error) if error == tr(PASSWORD_MUST_CHANGE) => Ended::MustChangePassword,
            Err(error) => Ended::Failed(error),
        }
    }

    /// Creates the first administrator of `server`, then signs it in.
    ///
    /// # Errors
    /// [`SetupFailed`], as the user is told it. Once the account exists, it says the server has an administrator: a
    /// sign-in that fails then leaves the sign-in form, not the setup form.
    pub fn create_admin(&self, server: &OwnServer, new: NewAdmin<'_>) -> Result<PersonalAccount, SetupFailed> {
        own_admin::create_first_admin(server, new)?;
        match self.signed_in(server, new.upn, new.password) {
            Ended::Signed(account) => Ok(account),
            Ended::Failed(words) => Err(SetupFailed {
                words,
                code: false,
                admin_exists: true,
            }),
            Ended::NeedsAdmin(_) | Ended::MustChangePassword => Err(SetupFailed {
                words: tr(ADMIN_EXISTS).to_owned(),
                code: false,
                admin_exists: true,
            }),
        }
    }

    /// Replaces the password of `user` that must change, on the server the account's entry in `accounts.toml` names
    /// now (its CA file too, which the new-password form has no field for); that server.
    ///
    /// # Errors
    /// Why it wasn't replaced, as the user is told it.
    pub fn change_password(
        &self,
        typed: &str,
        ca_file: &str,
        user: &str,
        current: &Secret,
        new: &Secret,
    ) -> Result<OwnServer, String> {
        let server = self.held_server(typed, ca_file, user)?;
        own_admin::change_password(&server, user, current, new)?;
        Ok(server)
    }

    /// The sign-in with the password just set: what keeps it from going through says the password is set, and the
    /// server asking the same of it again is said, not asked.
    pub fn signed_in_after_change(&self, server: &OwnServer, user: &str, new: &Secret) -> Ended {
        match self.signed_in(server, user, new) {
            Ended::Failed(error) => Ended::Failed(format!("{error} {}", tr(PASSWORD_CHANGED))),
            Ended::MustChangePassword | Ended::NeedsAdmin(_) => Ended::Failed(tr(PASSWORD_CHANGED).to_owned()),
            signed @ Ended::Signed(_) => signed,
        }
    }

    /// The server `user` was typed for as its entry in `accounts.toml` names it now: the account asked again's entry
    /// read again, else the address typed with the CA file typed, or the one an entry of that server and user names
    /// when none was typed (as [`AccountFiles::ask_for_on`] takes it up).
    fn held_server(&self, typed: &str, ca_file: &str, user: &str) -> Result<OwnServer, String> {
        let files = self.accounts.files();
        if let Some(account) = &self.again {
            let held = files.as_held(account).map_err(|error| error.to_string())?;
            return held
                .own_server()
                .ok_or_else(|| format!("{} isn't an own server's account", held.upn));
        }
        let mut server = OwnServer::parse(typed, ca_file).map_err(|error| error.to_string())?;
        if server.ca_file.is_none() {
            server.ca_file = files
                .accounts()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|held| {
                    held.server.as_deref() == Some(server.origin.as_str()) && held.upn.eq_ignore_ascii_case(user)
                })
                .and_then(|held| held.ca_file);
        }
        Ok(server)
    }
}
