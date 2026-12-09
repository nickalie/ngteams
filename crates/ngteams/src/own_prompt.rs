//! What the sign-in screen asks about an own server (`teams_ui::account_prompt`), done the same wherever the screen
//! is open: the first run, the rail's "+" and an account signed out.
//!
//! - **The server's address entered**: the server is asked whether it still needs its first administrator
//!   ([`crate::own_admin::needs_admin`]); if so the screen shows the form that creates one. A server that can't be
//!   asked says nothing here: the sign-in says why.
//! - **A sign-in**: the same question first for an account being added (a person who filled in the sign-in form on a
//!   new server gets the form, not "wrong password"), then the sign-in with the password, on that server alone. A
//!   password the server takes only to have it replaced ([`crate::signin::OwnRefused::PasswordMustChange`]) turns the screen to
//!   its new-password form.
//! - **The first administrator**: created ([`crate::own_admin::create_first_admin`]), then signed in as any account.
//! - **A new password**: replaced on the server ([`crate::own_admin::change_password`]) the account's entry names
//!   (its CA file too), then the sign-in with it from the screen's sign-in form.
//!
//! The steps themselves are [`teams_app::own_prompt`]'s, shared with the phone app; this module runs them off GPUI's
//! foreground. A sign-in that went through is handed to [`OwnPrompt::signed`]; whatever
//! didn't is said on the screen. Nothing here asks a Microsoft host: a Microsoft 365 sign-in isn't this module's.

use std::rc::Rc;

use gpui::{App, AppContext as _, AsyncApp, Entity};
use teams_app::accounts::AccountFiles;
use teams_app::own_prompt::{Ended, OwnAccounts, OwnSteps};
use teams_auth::secrets::Secret;
use teams_ui::account_prompt::{AccountPrompt, AccountPromptEvent, NewAdmin, OwnSignIn};

use crate::accounts;
use crate::accounts_file::{OwnServer, PersonalAccount};
use crate::own_admin;
use crate::setup::Setup;
use crate::signin::OwnRefused;

pub use teams_app::own_prompt::PASSWORD_CHANGED;

/// What follows a sign-in that went through: the account, and the screen it was typed on (for what still keeps the
/// account from showing).
pub type Signed = Rc<dyn Fn(PersonalAccount, Entity<AccountPrompt>, &mut App)>;

/// What signs an own server's account in and asks a server about its administrator: the app's own
/// ([`SignIns::app`]), or a test's stand-ins.
#[derive(Clone, Copy, Debug)]
pub struct SignIns {
    /// [`accounts::add_own`].
    pub add_own: fn(&Setup, &str, &OwnServer, &Secret) -> Result<PersonalAccount, OwnRefused>,
    /// [`accounts::sign_in_own`].
    pub sign_in_own: fn(&Setup, &PersonalAccount, &Secret) -> Result<PersonalAccount, OwnRefused>,
    /// [`own_admin::needs_admin`].
    pub needs_admin: fn(&OwnServer) -> Result<Option<bool>, String>,
}

impl SignIns {
    /// The app's own.
    #[must_use]
    pub fn app() -> Self {
        Self {
            add_own: accounts::add_own,
            sign_in_own: accounts::sign_in_own,
            needs_admin: own_admin::needs_admin,
        }
    }
}

/// The own-server side of one sign-in screen.
#[derive(Clone)]
pub struct OwnPrompt {
    pub setup: Setup,
    pub sign_ins: SignIns,
    /// The account the screen asks again (signed out, or never signed in); `None` where an account is added.
    pub again: Option<PersonalAccount>,
    pub signed: Signed,
}

impl OwnPrompt {
    /// Does what `event` asks when it is about an own server; `false` for a Microsoft 365 sign-in, which the caller
    /// keeps.
    pub fn handle(&self, event: &AccountPromptEvent, prompt: Entity<AccountPrompt>, cx: &mut App) -> bool {
        match event {
            AccountPromptEvent::SignIn(_) => return false,
            AccountPromptEvent::ServerEntered { server, ca_file } => self.ask_server(server, ca_file, prompt, cx),
            AccountPromptEvent::SignInOwn(own) => self.sign_in(own.clone(), prompt, cx),
            AccountPromptEvent::CreateAdmin(new) => self.create_admin(new.clone(), prompt, cx),
            AccountPromptEvent::ChangePassword { own, new } => {
                self.change_password(own.clone(), Secret::new(new.as_str()), prompt, cx);
            }
        }
        true
    }

    fn ask_server(&self, typed: &str, ca_file: &str, prompt: Entity<AccountPrompt>, cx: &mut App) {
        let Ok(server) = OwnServer::parse(typed, ca_file) else {
            return;
        };
        let typed = typed.to_owned();
        let needs_admin = self.sign_ins.needs_admin;
        let asking = cx.background_spawn(async move { needs_admin(&server) });
        cx.spawn(async move |cx: &mut AsyncApp| {
            if let Ok(Some(code_required)) = asking.await {
                cx.update(|cx| prompt.update(cx, |prompt, cx| prompt.needs_admin(&typed, code_required, cx)));
            }
        })
        .detach();
    }

    /// Shows how a sign-in ended on `prompt` (`typed`: the server's address as the screen holds it).
    fn end(&self, ended: Ended, typed: &str, prompt: Entity<AccountPrompt>, cx: &mut App) {
        match ended {
            Ended::Signed(account) => (self.signed)(account, prompt, cx),
            Ended::NeedsAdmin(code_required) => {
                prompt.update(cx, |prompt, cx| prompt.needs_admin(typed, code_required, cx));
            }
            Ended::MustChangePassword => prompt.update(cx, AccountPrompt::must_change_password),
            Ended::Failed(error) => {
                eprintln!("teams: {error}");
                prompt.update(cx, |prompt, cx| prompt.failed(error, cx));
            }
        }
    }

    fn sign_in(&self, own: OwnSignIn, prompt: Entity<AccountPrompt>, cx: &mut App) {
        let steps = self.steps();
        let server = match steps.server(&own.server, &own.ca_file) {
            Ok(server) => server,
            Err(error) => {
                prompt.update(cx, |prompt, cx| prompt.failed(error, cx));
                return;
            }
        };
        let typed = own.server.clone();
        let signing =
            cx.background_spawn(async move { steps.sign_in(&server, &own.user, &Secret::new(own.password.as_str())) });
        let this = self.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let ended = signing.await;
            cx.update(|cx| this.end(ended, &typed, prompt, cx));
        })
        .detach();
    }

    fn create_admin(&self, new: NewAdmin, prompt: Entity<AccountPrompt>, cx: &mut App) {
        let server = match OwnServer::parse(&new.server, &new.ca_file) {
            Ok(server) => server,
            Err(error) => {
                prompt.update(cx, |prompt, cx| {
                    prompt.setup_failed(error.to_string(), false, false, cx);
                });
                return;
            }
        };
        let steps = self.steps();
        let creating = cx.background_spawn(async move {
            let password = Secret::new(new.password.as_str());
            let code = new.code.as_ref().map(|code| Secret::new(code.as_str()));
            let admin = own_admin::NewAdmin {
                code: code.as_ref(),
                upn: &new.user,
                display_name: &new.name,
                password: &password,
            };
            steps.create_admin(&server, admin)
        });
        let signed = Rc::clone(&self.signed);
        cx.spawn(async move |cx: &mut AsyncApp| {
            let created = creating.await;
            cx.update(|cx| match created {
                Ok(account) => signed(account, prompt, cx),
                Err(failed) => prompt.update(cx, |prompt, cx| {
                    prompt.setup_failed(failed.words, failed.code, failed.admin_exists, cx);
                }),
            });
        })
        .detach();
    }

    /// Replaces the password that must change, then signs in with the new one ([`OwnSteps::change_password`]); once
    /// the change went through the screen is back on its sign-in form, so whatever keeps the sign-in after it from
    /// going through asks for the new password.
    fn change_password(&self, own: OwnSignIn, new: Secret, prompt: Entity<AccountPrompt>, cx: &mut App) {
        let (steps, typed) = (self.steps(), own.server.clone());
        let changing = cx.background_spawn(async move {
            let current = Secret::new(own.password.as_str());
            let server = steps.change_password(&own.server, &own.ca_file, &own.user, &current, &new)?;
            Ok::<_, String>((server, own.user, new))
        });
        let this = self.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let (server, user, new) = match changing.await {
                Ok(changed) => changed,
                Err(error) => {
                    cx.update(|cx| this.end(Ended::Failed(error), &typed, prompt, cx));
                    return;
                }
            };
            cx.update(|cx| prompt.update(cx, AccountPrompt::password_changed));
            let steps = this.steps();
            let ended = cx
                .background_executor()
                .spawn(async move { steps.signed_in_after_change(&server, &user, &new) })
                .await;
            cx.update(|cx| this.end(ended, &typed, prompt, cx));
        })
        .detach();
    }

    /// The steps off the foreground: the setup and the account asked again (the `signed` callback stays on the
    /// foreground).
    fn steps(&self) -> OwnSteps<Work> {
        OwnSteps {
            accounts: Work {
                setup: self.setup.clone(),
                sign_ins: self.sign_ins,
            },
            again: self.again.clone(),
        }
    }
}

/// The part of [`OwnPrompt`] that crosses to a background thread.
struct Work {
    setup: Setup,
    sign_ins: SignIns,
}

impl OwnAccounts for Work {
    fn files(&self) -> &AccountFiles {
        &self.setup
    }

    fn needs_admin(&self, server: &OwnServer) -> Result<Option<bool>, String> {
        (self.sign_ins.needs_admin)(server)
    }

    fn add_own(&self, user: &str, server: &OwnServer, password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        (self.sign_ins.add_own)(&self.setup, user, server, password)
    }

    fn sign_in_own(&self, account: &PersonalAccount, password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        (self.sign_ins.sign_in_own)(&self.setup, account, password)
    }
}
