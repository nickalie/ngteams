//! The process's facade: the account set, the Microsoft 365 sign-in and the own-server sign-in.
//!
//! The account set is the desktop's: the accounts file (`teams-app`) names the accounts, one engine runs per account,
//! and all of them run side by side on one call floor. An engine starts on the first [`Mobile::account`] of a
//! signed-in account and runs until the account signs out, is removed, signs in again, or the process ends.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use teams_app::accounts::{AccountFiles, PersonalAccount, PersonalPaths};
use teams_app::forget::{self, ForgetError, Forgot, StoreFile};
use teams_app::settings::{Settings, SettingsFile};
use teams_app::signin;
use teams_app::signin_bound::hosts::SignInHosts;
use teams_auth::authz::Region;
use teams_auth::secrets::Secret;
use teams_auth::secrets::sealed::{SealedFileStore, Sealer};
use teams_auth::session::SignedOut;
use teams_core::CallFloor;
use teams_core::account::{self, Account};
use teams_theme::SystemMode;

use crate::config::{Config, PlatformSealer};
use crate::error::MobileError;
use crate::first_run::{FirstRun, FirstRunChoices, FirstRunStatus};
use crate::microsoft::{self, MicrosoftSignIn, MicrosoftSignInEnd, Shared, Target};
use crate::own::{self, NewAdminForm, Own, OwnServerForm, OwnSignInEnd};
use crate::session::AccountSession;
use crate::theme::ThemeRecord;

/// One account of the accounts file.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct AccountInfo {
    /// The account's id in the account set: its UPN, and for an own server's account `<server>/<UPN>`.
    pub id: String,
    pub upn: String,
    /// The display name that its last sign-in gave.
    pub name: Option<String>,
    /// The own server's origin; `None` for Microsoft 365.
    pub server: Option<String>,
    /// A sign-in named the account (it can start once its tokens are there).
    pub signed_in: bool,
    /// Its engine runs.
    pub running: bool,
}

impl AccountInfo {
    pub(crate) fn of(account: &PersonalAccount, running: bool) -> Self {
        Self {
            id: account.id(),
            upn: account.upn.clone(),
            name: account.name.clone(),
            server: account.server.clone(),
            signed_in: account.is_signed_in(),
            running,
        }
    }
}

/// The process's facade (see the module docs).
#[derive(uniffi::Object)]
pub struct Mobile {
    runtime: tokio::runtime::Runtime,
    inner: Arc<Inner>,
}

/// What the facade's tasks share.
struct Inner {
    files: AccountFiles,
    secrets_dir: PathBuf,
    sealer: Arc<dyn Sealer>,
    floor: CallFloor,
    sessions: Mutex<BTreeMap<String, Arc<AccountSession>>>,
    /// One lock per account, held while its engine starts or stops: two calls never run two engines of one account,
    /// and a slow start holds back no other account.
    starting: Mutex<BTreeMap<String, Arc<Mutex<()>>>>,
    first_run: FirstRun,
    /// Where a Microsoft 365 account signs in and its engine goes: Microsoft, or a test's made-up Entra.
    target: Mutex<Target>,
    /// The identity provider's host that the last sign-in of each account refused: the only host that
    /// [`Mobile::add_idp_host`] adds to it.
    refused: Mutex<BTreeMap<String, String>>,
}

static STARTED: Mutex<Option<Arc<Mobile>>> = Mutex::new(None);

impl Mobile {
    /// A facade over `config` that is not the process's: for tests, which open several in one process. It installs no
    /// logger.
    ///
    /// # Errors
    /// [`MobileError::Failed`] when the runtime cannot start.
    pub fn open(config: &Config) -> Result<Arc<Self>, MobileError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("teams-mobile")
            .enable_all()
            .build()
            .map_err(|_| MobileError::failed("runtime"))?;
        let paths = PersonalPaths::new(config.config_dir(), config.data_dir());
        let first_run = FirstRun::new(SettingsFile::new(paths.settings_file()));
        Ok(Arc::new(Self {
            runtime,
            inner: Arc::new(Inner {
                files: AccountFiles::new(paths),
                secrets_dir: config.secrets_dir(),
                sealer: Arc::new(PlatformSealer(Arc::clone(&config.platform))),
                floor: CallFloor::new(),
                sessions: Mutex::new(BTreeMap::new()),
                starting: Mutex::new(BTreeMap::new()),
                first_run,
                target: Mutex::new(Target::default()),
                refused: Mutex::new(BTreeMap::new()),
            }),
        }))
    }

    /// Runs the blocking `work` on a blocking thread of the runtime: it runs to its end even when the caller stops
    /// waiting.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Arc<Inner>, &tokio::runtime::Handle) -> Result<T, MobileError> + Send + 'static,
    ) -> Result<T, MobileError> {
        let inner = Arc::clone(&self.inner);
        let runtime = self.runtime.handle().clone();
        let task = self.runtime.spawn_blocking(move || work(&inner, &runtime));
        task.await.unwrap_or(Err(MobileError::Stopped))
    }

    /// Runs the blocking own-server `work` (see [`Mobile::blocking`]) for the account `again`, or for a new sign-in
    /// whose account gets the id `new`; after a sign-in, the session that ran on the account's old tokens stops.
    async fn own(
        &self,
        again: Option<String>,
        new: Option<String>,
        work: impl FnOnce(Own, Option<PersonalAccount>) -> OwnSignInEnd + Send + 'static,
    ) -> Result<OwnSignInEnd, MobileError> {
        self.blocking(move |inner, runtime| {
            let again = again
                .map(|id| inner.find(&id).map(|account| account.id()))
                .transpose()?;
            let Some(key) = again.clone().or(new) else {
                return Ok(work(inner.own(), None));
            };
            let lock = inner.start_lock(&key);
            // held across the sign-in: no `account` starts an engine on the tokens that the sign-in replaces
            let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
            // read again under the lock: a removal can have taken the account
            let account = again.map(|key| inner.find(&key)).transpose()?;
            let ended = work(inner.own(), account);
            if matches!(ended, OwnSignInEnd::Signed { .. })
                && let Some(old) = inner.take_session(&key)
            {
                runtime.block_on(old.stop());
            }
            Ok(ended)
        })
        .await
    }
}

#[uniffi::export]
impl Mobile {
    /// The process's facade: the first call makes it from `config` and installs the diagnostic log in its log
    /// directory; each later call gives the same object, whatever its `config`.
    ///
    /// # Errors
    /// [`MobileError::Failed`] when the runtime cannot start.
    #[uniffi::constructor]
    #[expect(clippy::needless_pass_by_value, reason = "UniFFI hands a record over by value")]
    pub fn start(config: Config) -> Result<Arc<Self>, MobileError> {
        let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mobile) = started.as_ref() {
            return Ok(Arc::clone(mobile));
        }
        let mobile = Self::open(&config)?;
        install_log(&config, &mobile.inner.files);
        *started = Some(Arc::clone(&mobile));
        Ok(mobile)
    }

    /// Every account of the accounts file, in the order added.
    ///
    /// # Errors
    /// [`MobileError::Refused`] when the accounts file cannot be read.
    pub async fn accounts(&self) -> Result<Vec<AccountInfo>, MobileError> {
        self.blocking(|inner, _| inner.accounts()).await
    }

    /// The running session of the account `id`; its engine starts on the first call, and again after the last one
    /// stopped.
    ///
    /// # Errors
    /// [`MobileError::NotFound`] for no such account, [`MobileError::SignedOut`] when it has no tokens or its running
    /// session signed out (the tokens go as soon as the service refuses them), or why its engine did not start.
    pub async fn account(&self, id: String) -> Result<Arc<AccountSession>, MobileError> {
        self.blocking(move |inner, runtime| inner.session(&id, runtime)).await
    }

    /// Removes the account `id`: its engine stops, and its tokens, region, store (with its side files and picture
    /// cache) and entry go.
    ///
    /// # Errors
    /// [`MobileError::NotFound`] for no such account, or why something of it did not go.
    pub async fn remove(&self, id: String) -> Result<(), MobileError> {
        self.blocking(move |inner, runtime| inner.remove(&id, runtime)).await
    }

    /// Signs the account `id` out: its engine stops and its tokens go, but its entry, region and store stay. The
    /// account then shows signed out ([`Mobile::account`] gives [`MobileError::SignedOut`]) until it signs in again
    /// ([`Mobile::own_sign_in`] with `again`).
    ///
    /// # Errors
    /// [`MobileError::NotFound`] for no such account, or why its tokens did not go.
    pub async fn sign_out(&self, id: String) -> Result<(), MobileError> {
        self.blocking(move |inner, runtime| inner.sign_out(&id, runtime)).await
    }

    /// Signs in the Microsoft 365 account `upn`: a new account, or one of the list that signs in again (its entry
    /// keeps what an earlier sign-in named). The app shows the page of the sign-in that this gives
    /// ([`MicrosoftSignIn::page`]); the sign-in runs until the page answers or closes. After a sign-in, the session
    /// that ran on the account's old tokens stops.
    ///
    /// # Errors
    /// [`MobileError::Refused`] when `upn` is not an account's name.
    pub fn microsoft_sign_in(&self, upn: String) -> Result<Arc<MicrosoftSignIn>, MobileError> {
        let key = PersonalAccount::pending(&upn)?.id();
        let target = self.inner.target().clone();
        let shared = Shared::new(target.clone());
        let window = Arc::clone(&shared);
        let inner = Arc::clone(&self.inner);
        let runtime = self.runtime.handle().clone();
        let ended = self.runtime.spawn_blocking(move || {
            let ended = inner.microsoft(&key, &upn, &target, &window, &runtime);
            // a sign-in that ended before its page: the app shows no page
            window.over();
            ended
        });
        Ok(Arc::new(MicrosoftSignIn::new(shared, ended)))
    }

    /// Adds `host` to the identity provider hosts of the Microsoft 365 account `upn`, after the user confirmed it: the
    /// next sign-in of `upn` ([`Mobile::microsoft_sign_in`]) may go there. Only the host that the last sign-in of `upn`
    /// refused ([`MicrosoftSignInEnd::HostRefused`]) is added, as the user adds it to `idp_hosts` on the desktop.
    ///
    /// # Errors
    /// [`MobileError::Refused`] when the last sign-in of `upn` refused no such host, or why the entry was not saved.
    pub async fn add_idp_host(&self, upn: String, host: String) -> Result<(), MobileError> {
        self.blocking(move |inner, _| inner.add_idp_host(&upn, &host)).await
    }

    /// Puts a made-up Entra at `origin` (`https://127.0.0.1:<port>`, its certificate signed by `ca_pem`) in place of
    /// Microsoft's for the next Microsoft 365 sign-ins and their engines: the e2e tests' synthetic sign-in page.
    ///
    /// # Errors
    /// [`MobileError::Refused`] in every build without `test-support` (the app's), or for an origin or a PEM that is
    /// not valid.
    pub fn use_test_microsoft(&self, origin: &str, ca_pem: &str) -> Result<(), MobileError> {
        let test = self.inner.target().test(origin, ca_pem)?;
        *self.inner.target.lock().unwrap_or_else(PoisonError::into_inner) = test;
        Ok(())
    }

    /// Whether the own server the form names still needs its first administrator, as the desktop asks once its
    /// address is entered: `Some(code_required)` when it does, `None` when it has one, or when the form names no
    /// server or the server does not answer (the sign-in then says why).
    pub async fn own_needs_admin(&self, server: OwnServerForm) -> Option<bool> {
        let asked = self.runtime.spawn_blocking(move || own::needs_admin(&server));
        asked.await.ok().flatten()
    }

    /// Signs in on an own server with a password: a new account, or `again` (the id of an account that signs in
    /// again; its own server is used, not the form's). A new server is told apart from a wrong password first.
    ///
    /// # Errors
    /// [`MobileError::NotFound`] when `again` names no account, [`MobileError::Stopped`] when the facade stopped.
    pub async fn own_sign_in(
        &self,
        again: Option<String>,
        server: OwnServerForm,
        user: String,
        password: String,
    ) -> Result<OwnSignInEnd, MobileError> {
        let password = Secret::new(password);
        let new = server.account_id(&user);
        self.own(again, new, move |own, again| {
            own.sign_in(again, &server, &user, &password)
        })
        .await
    }

    /// Creates the first administrator of a new own server, then signs it in.
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the facade stopped.
    pub async fn own_create_admin(
        &self,
        server: OwnServerForm,
        admin: NewAdminForm,
    ) -> Result<OwnSignInEnd, MobileError> {
        let new = server.account_id(&admin.user);
        self.own(None, new, move |own, _| own.create_admin(&server, &admin))
            .await
    }

    /// Replaces a password that the own server wants changed (after [`OwnSignInEnd::MustChangePassword`]), then signs
    /// in with the new one; `again` as for [`Mobile::own_sign_in`].
    ///
    /// # Errors
    /// [`MobileError::NotFound`] when `again` names no account, [`MobileError::Stopped`] when the facade stopped.
    pub async fn own_change_password(
        &self,
        again: Option<String>,
        server: OwnServerForm,
        user: String,
        current: String,
        new: String,
    ) -> Result<OwnSignInEnd, MobileError> {
        let id = server.account_id(&user);
        let (current, new) = (Secret::new(current), Secret::new(new));
        self.own(again, id, move |own, again| {
            own.change_password(again, &server, &user, &current, &new)
        })
        .await
    }

    /// The first run's screen as the settings keep it: confirmed or not, and its switches. When the facade stopped,
    /// the screen waits with the defaults of the desktop.
    pub async fn first_run(&self) -> FirstRunStatus {
        let inner = Arc::clone(&self.inner);
        match self.runtime.spawn_blocking(move || inner.first_run.status()).await {
            Ok(status) => status,
            Err(_) => FirstRunStatus::of(&Settings::default(), false),
        }
    }

    /// Saves the switches of the first run's screen while it waits, as each switch on the desktop does; the screen
    /// stays unconfirmed.
    ///
    /// # Errors
    /// [`MobileError::Failed`] (`settings`) when the settings file cannot be written, or cannot be read after it was
    /// read at the start; [`MobileError::Stopped`] when the facade stopped.
    pub async fn choose_first_run(&self, choices: FirstRunChoices) -> Result<(), MobileError> {
        self.blocking(move |inner, _| inner.first_run.choose(choices)).await
    }

    /// Confirms the first run's screen with `choices`, as "Confirm" on the desktop does: from now on typing, read
    /// receipts and the account's availability go as their switches say. A settings file that cannot be read at the start
    /// is not written over: as on the desktop, the confirmation then holds in memory for this run.
    ///
    /// # Errors
    /// [`MobileError::Failed`] (`settings`) when the settings file cannot be written, or cannot be read after it was
    /// read at the start; [`MobileError::Stopped`] when the facade stopped.
    pub async fn confirm_first_run(&self, choices: FirstRunChoices) -> Result<(), MobileError> {
        self.blocking(move |inner, _| inner.first_run.confirm(choices)).await
    }

    /// The theme that the saved appearance shows while the system is dark (`system_dark`) or light.
    pub async fn active_theme(&self, system_dark: bool) -> ThemeRecord {
        let settings = self.inner.settings_file();
        let system = if system_dark {
            SystemMode::Dark
        } else {
            SystemMode::Light
        };
        let active = self
            .runtime
            .spawn_blocking(move || ThemeRecord::of(settings.load().settings.appearance.active(system)));
        match active.await {
            Ok(theme) => theme,
            Err(_) => ThemeRecord::of(teams_theme::find_or("", system_dark)),
        }
    }
}

fn install_log(config: &Config, files: &AccountFiles) {
    let level = SettingsFile::new(files.paths.settings_file()).load().settings.log_level;
    let log = teams_log::Config::from_env(PathBuf::from(&config.log_dir), level);
    // the app runs on without its diagnostic log
    let _ = teams_log::install(&log);
}

impl Inner {
    fn target(&self) -> std::sync::MutexGuard<'_, Target> {
        self.target.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Signs in the Microsoft 365 account `upn` (its id `key`) through the page of `window`.
    fn microsoft(
        &self,
        key: &str,
        upn: &str,
        target: &Target,
        window: &Arc<Shared>,
        runtime: &tokio::runtime::Handle,
    ) -> MicrosoftSignInEnd {
        let lock = self.start_lock(key);
        // held across the sign-in: no `account` starts an engine on the tokens that the sign-in replaces
        let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let signed = (|| {
            let clients = microsoft::clients(target)?;
            let store = self.store().map_err(|error| error.to_string())?;
            signin::runtime()?.block_on(signin::add(&self.files, upn, &clients, &store, |account| {
                window.window(account)
            }))
        })();
        match signed {
            Ok(account) => {
                if let Some(old) = self.take_session(key) {
                    runtime.block_on(old.stop());
                }
                MicrosoftSignInEnd::Signed {
                    account: AccountInfo::of(&account, false),
                }
            }
            Err(reason) => {
                // the phone cannot edit `accounts.toml`: an entry that no sign-in named is of no use
                self.drop_unnamed(key);
                match window.refused_host() {
                    Some(host) => {
                        self.refused_hosts().insert(key.to_owned(), host.clone());
                        MicrosoftSignInEnd::HostRefused { host }
                    }
                    None => MicrosoftSignInEnd::Failed { reason },
                }
            }
        }
    }

    fn refused_hosts(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the Microsoft 365 entry `key` out of the accounts file when no sign-in named it.
    fn drop_unnamed(&self, key: &str) {
        let paths = &self.files.paths;
        let held = PersonalAccount::find(paths, key).ok().flatten();
        if held.is_some_and(|held| held.server.is_none() && !held.is_signed_in())
            && PersonalAccount::remove(paths, key).is_err()
        {
            log::warn!("the entry of a sign-in that stored nothing did not go");
        }
    }

    fn add_idp_host(&self, upn: &str, host: &str) -> Result<(), MobileError> {
        let key = PersonalAccount::pending(upn)?.id();
        let lock = self.start_lock(&key);
        let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if self.refused_hosts().get(&key).map(String::as_str) != Some(host) {
            return Err(MobileError::Refused {
                reason: "the last sign-in of this account refused no such host".to_owned(),
            });
        }
        let mut account = self.files.ask_for(upn)?;
        if !account.idp_hosts.iter().any(|held| held == host) {
            account.idp_hosts.push(host.to_owned());
            SignInHosts::entra_with(&account.idp_hosts).map_err(|error| MobileError::Refused {
                reason: error.to_string(),
            })?;
            account.save(&self.files.paths)?;
        }
        self.refused_hosts().remove(&key);
        Ok(())
    }

    fn settings_file(&self) -> SettingsFile {
        SettingsFile::new(self.files.paths.settings_file())
    }

    fn own(&self) -> Own {
        Own {
            files: self.files.clone(),
            secrets_dir: self.secrets_dir.clone(),
            sealer: Arc::clone(&self.sealer),
        }
    }

    fn store(&self) -> Result<SealedFileStore, MobileError> {
        self.own().store()
    }

    fn running(&self, id: &str) -> Option<Arc<AccountSession>> {
        let sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.get(&id.to_ascii_lowercase()).cloned()
    }

    fn take_session(&self, id: &str) -> Option<Arc<AccountSession>> {
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.remove(&id.to_ascii_lowercase())
    }

    fn accounts(&self) -> Result<Vec<AccountInfo>, MobileError> {
        Ok(self
            .files
            .accounts()?
            .iter()
            .map(|account| AccountInfo::of(account, self.running(&account.id()).is_some()))
            .collect())
    }

    fn find(&self, id: &str) -> Result<PersonalAccount, MobileError> {
        PersonalAccount::find(&self.files.paths, id)?.ok_or(MobileError::NotFound)
    }

    /// The lock of the account `id` (see [`Inner::starting`]).
    fn start_lock(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(locks.entry(id.to_ascii_lowercase()).or_default())
    }

    fn session(
        self: &Arc<Self>,
        id: &str,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Arc<AccountSession>, MobileError> {
        let key = self.find(id)?.id();
        let lock = self.start_lock(&key);
        let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = self.running(&key) {
            if !session.signed_out() && !session.ended() {
                return Ok(session);
            }
            // a new run can come after its one Change::SignedOut was pulled: it must see the account signed out
            self.take_session(&key);
            let signed_out = session.signed_out();
            runtime.block_on(session.stop());
            if signed_out {
                self.delete_refused(&key, runtime);
                return Err(MobileError::SignedOut);
            }
        }
        // read again under the lock: a removal or a sign-in can have changed the entry
        let account = self.find(&key)?;
        let store = self.store()?;
        if !runtime
            .block_on(signin::ready(&self.files, &account, &store))
            .unwrap_or(false)
        {
            return Err(MobileError::SignedOut);
        }
        if account.server.is_some()
            && runtime
                .block_on(signin::region_again(&self.files, &account, &store))
                .is_err()
        {
            log::info!("an own server's region was not asked again: the saved one is used");
        }
        let cloud = self.target().cloud_of(&account)?;
        let started = start_engine(&self.files, &account, &cloud, self.floor.clone(), store)?;
        let inner = Arc::downgrade(self);
        let typing = Arc::downgrade(self);
        let session = Arc::new(
            AccountSession::over(
                AccountInfo::of(&account, true),
                started.handle,
                Some(started.session.watch_signed_out()),
                runtime,
            )
            .with_receipts(Arc::new(move || {
                inner
                    .upgrade()
                    .is_some_and(|inner| inner.first_run.sends_read_receipts())
            }))
            .with_typing(Arc::new(move || {
                typing.upgrade().is_some_and(|inner| inner.first_run.sends_typing())
            })),
        );
        let mut sessions = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.insert(key.to_ascii_lowercase(), Arc::clone(&session));
        self.delete_when_refused(key, &session, started.session.watch_signed_out(), runtime);
        Ok(session)
    }

    /// Deletes the tokens of `session` once its service refuses them, while it is still the account's session: no
    /// later run, also after the process ends, may start on them. The session stays, so the app still pulls its
    /// [`Change::SignedOut`](crate::session::Change::SignedOut).
    fn delete_when_refused(
        self: &Arc<Self>,
        key: String,
        session: &Arc<AccountSession>,
        mut signed_out: tokio::sync::watch::Receiver<Option<SignedOut>>,
        runtime: &tokio::runtime::Handle,
    ) {
        let inner = Arc::downgrade(self);
        let session = Arc::downgrade(session);
        let handle = runtime.clone();
        runtime.spawn(async move {
            if signed_out.wait_for(Option::is_some).await.is_err() {
                return;
            }
            let _ = tokio::task::spawn_blocking(move || {
                let Some(inner) = inner.upgrade() else { return };
                let lock = inner.start_lock(&key);
                // under the lock: a sign-in that replaced these tokens has also taken this session out
                let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
                let current = inner.running(&key).zip(session.upgrade());
                if current.is_some_and(|(current, session)| Arc::ptr_eq(&current, &session)) {
                    inner.delete_refused(&key, &handle);
                }
            })
            .await;
        });
    }

    /// Deletes the tokens of the account `key`, which its service refused. The caller holds its start lock.
    fn delete_refused(&self, key: &str, runtime: &tokio::runtime::Handle) {
        let gone = self
            .store()
            .is_ok_and(|store| runtime.block_on(forget::delete_tokens(key, &store)).is_ok());
        if !gone {
            log::warn!("the tokens that the service refused did not go");
        }
    }

    fn sign_out(&self, id: &str, runtime: &tokio::runtime::Handle) -> Result<(), MobileError> {
        let key = self.find(id)?.id();
        let lock = self.start_lock(&key);
        let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = self.take_session(&key) {
            runtime.block_on(session.stop());
        }
        let store = self.store()?;
        Ok(runtime.block_on(forget::delete_tokens(&key, &store))?)
    }

    fn remove(&self, id: &str, runtime: &tokio::runtime::Handle) -> Result<(), MobileError> {
        let key = self.find(id)?.id();
        let lock = self.start_lock(&key);
        let _starting = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = self.take_session(&key) {
            runtime.block_on(session.stop());
        }
        let store = self.store()?;
        match runtime.block_on(forget::forget_with(&self.files, &key, &store, StoreFile::Delete)) {
            Ok(Forgot::Account { .. }) => Ok(()),
            Ok(Forgot::Nothing) => Err(MobileError::NotFound),
            Err(ForgetError::Running { .. }) => Err(MobileError::failed("already running")),
            Err(ForgetError::Personal(error)) => Err(error.into()),
            Err(ForgetError::Secrets(error)) => Err(error.into()),
            Err(ForgetError::Lock(_) | ForgetError::Store(_) | ForgetError::Remove { .. }) => {
                Err(MobileError::failed("files"))
            }
        }
    }
}

/// Starts `account`'s engine on `cloud` over its saved region and `store`, with its push channel and without calls.
fn start_engine(
    files: &AccountFiles,
    account: &PersonalAccount,
    cloud: &teams_auth::cloud::Cloud,
    floor: CallFloor,
    store: SealedFileStore,
) -> Result<account::AccountEngine<SealedFileStore>, MobileError> {
    let paths = &files.paths;
    let mri = account.mri().ok_or(MobileError::SignedOut)?;
    let store_file = paths.store_file(account).ok_or(MobileError::SignedOut)?;
    let region_file = paths.region_file(account).ok_or(MobileError::SignedOut)?;
    let region = Region::load(&region_file).map_err(|_| MobileError::SignedOut)?;
    let parts = Account {
        upn: account.id(),
        mri: mri.as_str().to_owned(),
        display_name: display_name(account).to_owned(),
        store_file,
        region,
        secrets: store,
        push: true,
        known_names: Vec::new(),
        calls: None,
        read_only: false,
    };
    Ok(account::start_for_cloud(parts, floor, cloud)?)
}

/// The name the account's posts carry: the display name of its sign-in, else its UPN's local part (as the desktop).
fn display_name(account: &PersonalAccount) -> &str {
    account.name.as_deref().unwrap_or_else(|| {
        let upn = account.upn.as_str();
        upn.split_once('@').map_or(upn, |(local, _)| local)
    })
}
