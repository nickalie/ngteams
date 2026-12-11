//! The Microsoft 365 sign-in of the phone app (`docs/personal-build.md`, "Its sign-in"): the steps are `teams-app`'s
//! ([`signin::add`]), and the window is the app's `SignInActivity`, a `WebView` that this module bounds and guards.
//!
//! - **The bound.** The page's network goes only through the host gate ([`HostGate`]) on loopback, which opens tunnels
//!   only to the hosts of the account's bound ([`SignInHosts::entra_with`]: Entra's sign-in hosts and the account's
//!   identity provider hosts). The app sets the gate as the `WebView`'s proxy while the page shows.
//! - **The page script.** Before the page's own scripts, each frame runs [`PAGE_SCRIPT`], the desktop's, which removes
//!   the APIs that go past the proxy (WebRTC, web sockets, workers). A `WebView` that cannot run it fails the sign-in.
//! - **The guard.** The app asks [`MicrosoftSignIn::decide`] for each request and each navigation of the page. The
//!   desktop's rules decide ([`PageGuard`]), and each decision goes to the diagnostic log, without query values. The
//!   redirect hops of a subresource get only the host gate (`docs/backlog/android-sign-in-guard-redirects.md`).
//! - **The redirect.** The redirect to the request's redirect URI is caught before it loads: its URL goes to the
//!   sign-in, which checks its state and redeems its code. Only the token endpoint and authz of the account's cloud
//!   get the code and the tokens.
//! - **Refusals.** A closed page before the redirect stores nothing. If the page refused to go to an identity
//!   provider's host, the sign-in ends with that host ([`MicrosoftSignInEnd::HostRefused`]): the phone cannot edit
//!   `accounts.toml`, so the app asks the user to add it ([`crate::Mobile::add_idp_host`]) and signs in again. The
//!   host passed the desktop's rule ([`SignInHosts::idp_candidate`]) before the app can name it.
//!
//! A `test-support` build (the `qa` app of the e2e tests) can put a made-up Entra on loopback in place of Microsoft's
//! ([`crate::Mobile::use_test_microsoft`]). Any other build refuses it, so its tokens go only to Microsoft.

use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use teams_app::accounts::PersonalAccount;
use teams_app::signin::{SignInClients, SignInError};
use teams_app::signin_bound::egress::{GateStop, HostGate};
use teams_app::signin_bound::hosts::SignInHosts;
use teams_app::signin_bound::page::{PAGE_SCRIPT, PageGuard, Verdict};
use teams_auth::cloud::Cloud;
use teams_auth::redirect::RedirectUri;
use teams_auth::secrets::Secret;
use teams_auth::signin::{SignInAnswer, SignInRequest};

use crate::error::MobileError;
use crate::mobile::AccountInfo;

/// The page that the app shows: its first URL, and the proxy that is its only way out.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SignInPage {
    /// The authorize URL (it holds no secret: the state and the PKCE challenge only).
    pub authorize: String,
    /// The host gate's proxy URI (`http://127.0.0.1:<port>`).
    pub proxy: String,
    /// The script that the page runs before its own in each frame ([`PAGE_SCRIPT`]).
    pub script: String,
}

/// What the page does with one request or navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PageVerdict {
    /// Let it through.
    Allow,
    /// Refuse it: a request gets an empty 403, a navigation does not start.
    Deny,
    /// The redirect is caught and the sign-in has it: refuse it, and close the page.
    Redirect,
}

impl From<Verdict> for PageVerdict {
    fn from(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Allow => Self::Allow,
            Verdict::Deny => Self::Deny,
            Verdict::Redirect => Self::Redirect,
        }
    }
}

/// How a Microsoft sign-in ended.
#[derive(Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MicrosoftSignInEnd {
    /// The account is signed in and saved: its engine starts on [`crate::Mobile::account`].
    Signed { account: AccountInfo },
    /// The sign-in stored nothing, for `reason` (what the user is told).
    Failed { reason: String },
    /// The sign-in stored nothing: the page went to `host`, an identity provider's host off the account's bound. The
    /// app asks the user to add it ([`crate::Mobile::add_idp_host`]).
    HostRefused { host: String },
}

/// The Microsoft endpoints and the page bound of a sign-in: Microsoft's, or in a `test-support` build a made-up Entra.
#[derive(Clone, Debug, Default)]
pub(crate) struct Target {
    #[cfg(feature = "test-support")]
    test: Option<test_target::TestTarget>,
}

impl Target {
    /// A made-up Entra at `origin` (`https://127.0.0.1:<port>`) with the certificate authority `ca_pem`. Only a
    /// `test-support` build takes one.
    #[cfg_attr(
        not(feature = "test-support"),
        expect(clippy::unused_self, reason = "the same API in each build")
    )]
    pub(crate) fn test(&self, origin: &str, ca_pem: &str) -> Result<Self, MobileError> {
        #[cfg(feature = "test-support")]
        {
            let _ = self;
            Ok(Self {
                test: Some(test_target::TestTarget::new(origin, ca_pem)?),
            })
        }
        #[cfg(not(feature = "test-support"))]
        {
            let _ = (origin, ca_pem);
            Err(MobileError::Refused {
                reason: "this build signs in only at Microsoft".to_owned(),
            })
        }
    }

    /// The clients that redeem the code and ask authz.
    fn clients(&self) -> Result<SignInClients, SignInError> {
        #[cfg(feature = "test-support")]
        if let Some(test) = &self.test {
            return SignInClients::for_cloud(&test.cloud);
        }
        let _ = self;
        SignInClients::live()
    }

    /// The hosts the page of `account` may reach.
    fn hosts(&self, account: &PersonalAccount) -> Result<SignInHosts, SignInError> {
        #[cfg(feature = "test-support")]
        if let Some(test) = &self.test {
            // the hosts that the user added, on the made-up port: the page reaches them, and a close no longer names them
            let mut hosts = vec![test_target::HOST];
            hosts.extend(account.idp_hosts.iter().map(String::as_str));
            return Ok(SignInHosts::for_tests(&hosts, test.port));
        }
        let _ = self;
        Ok(SignInHosts::entra_with(&account.idp_hosts)?)
    }

    fn guard(&self, hosts: Arc<SignInHosts>, redirect: RedirectUri) -> PageGuard {
        let guard = PageGuard::new(hosts, redirect);
        #[cfg(feature = "test-support")]
        if let Some(test) = &self.test {
            return test.guard(guard);
        }
        let _ = self;
        guard
    }

    /// Whether the page may go on over a certificate that the system does not trust: never, except the made-up
    /// Entra's in a `test-support` build.
    pub(crate) fn trusts(&self, certificate: &[u8]) -> bool {
        #[cfg(feature = "test-support")]
        if let Some(test) = &self.test {
            return test.trusts(certificate);
        }
        let _ = (self, certificate);
        false
    }

    /// The cloud of `account`'s engine: its own server's, Microsoft's, or the made-up Entra's in a `test-support`
    /// build (so no made-up token ever goes to Microsoft).
    pub(crate) fn cloud_of(&self, account: &PersonalAccount) -> Result<Cloud, MobileError> {
        #[cfg(feature = "test-support")]
        if let Some(test) = &self.test
            && account.server.is_none()
        {
            return Ok(test.cloud.clone());
        }
        let _ = self;
        Ok(account.cloud()?)
    }
}

/// The state of the page between the app and the sign-in's window.
enum Page {
    /// The sign-in has not asked for the page yet.
    Waiting,
    /// The page shows.
    Open(Box<OpenPage>),
    /// The page closed, or the sign-in ended without one.
    Over,
}

struct OpenPage {
    page: SignInPage,
    guard: Arc<PageGuard>,
    /// Taken by the first answer.
    answer: Option<mpsc::Sender<SignInAnswer>>,
    /// The host of the last navigation that the guard refused and that the user can name in `idp_hosts`.
    refused: Option<String>,
    _gate: GateStop,
}

/// What the app and the sign-in's window share.
pub(crate) struct Shared {
    page: Mutex<Page>,
    /// The host that the close named ([`SignInAnswer::Refused`]).
    refused: Mutex<Option<String>>,
    changed: tokio::sync::watch::Sender<u64>,
    target: Target,
}

impl Shared {
    pub(crate) fn new(target: Target) -> Arc<Self> {
        Arc::new(Self {
            page: Mutex::new(Page::Waiting),
            refused: Mutex::new(None),
            changed: tokio::sync::watch::Sender::new(0),
            target,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Page> {
        self.page.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self) {
        self.changed.send_modify(|count| *count += 1);
    }

    /// The window of `account`'s sign-in: it opens the page for the request and waits for its answer.
    pub(crate) fn window(self: &Arc<Self>, account: &PersonalAccount) -> Result<Window, SignInError> {
        let hosts = Arc::new(self.target.hosts(account)?);
        Ok(Window {
            shared: Arc::clone(self),
            hosts,
        })
    }

    /// Opens the page for `request`: the answer comes on the receiver.
    fn open(
        &self,
        request: &SignInRequest,
        hosts: Arc<SignInHosts>,
    ) -> Result<mpsc::Receiver<SignInAnswer>, SignInAnswer> {
        let failed = |reason: &str| SignInAnswer::Failed(reason.to_owned());
        if !hosts.admits_url(&request.authorize) {
            return Err(failed("the authorize URL isn't on the sign-in window's hosts"));
        }
        let redirect =
            RedirectUri::parse(&request.redirect_uri).map_err(|_| failed("the redirect URI isn't usable"))?;
        let guard = Arc::new(self.target.guard(Arc::clone(&hosts), redirect));
        let (gate, stop) = HostGate::start_stoppable(Arc::clone(&guard), hosts)
            .map_err(|error| failed(&format!("the egress gate can't be bound: {error}")))?;
        let (answer, answered) = mpsc::channel();
        let mut page = self.lock();
        if !matches!(*page, Page::Waiting) {
            return Err(SignInAnswer::Closed);
        }
        *page = Page::Open(Box::new(OpenPage {
            page: SignInPage {
                authorize: request.authorize.clone(),
                proxy: gate.uri(),
                script: PAGE_SCRIPT.to_owned(),
            },
            guard,
            answer: Some(answer),
            refused: None,
            _gate: stop,
        }));
        drop(page);
        self.tell();
        Ok(answered)
    }

    /// The page is over: its gate stops.
    pub(crate) fn over(&self) {
        *self.lock() = Page::Over;
        self.tell();
    }

    /// The page, once the sign-in opened it; `None` when the sign-in ended without one.
    pub(crate) async fn page(&self) -> Option<SignInPage> {
        let mut changed = self.changed.subscribe();
        loop {
            match &*self.lock() {
                Page::Waiting => {}
                Page::Open(open) => return Some(open.page.clone()),
                Page::Over => return None,
            }
            if changed.changed().await.is_err() {
                return None;
            }
        }
    }

    pub(crate) fn decide(&self, method: &str, url: &str, navigation: bool) -> PageVerdict {
        let mut page = self.lock();
        let Page::Open(open) = &mut *page else {
            teams_app::signin_bound::decisions::record(
                method,
                url,
                teams_app::signin_bound::decisions::Outcome::Unclassified,
            );
            return PageVerdict::Deny;
        };
        let verdict = open.guard.decide(method, url);
        match verdict {
            Verdict::Redirect => {
                if let Some(answer) = open.answer.take() {
                    let _ = answer.send(SignInAnswer::Redirect(Secret::new(url)));
                }
            }
            Verdict::Deny if navigation => {
                if let Some(host) = open.guard.hosts().idp_candidate(url) {
                    open.refused = Some(host);
                }
            }
            Verdict::Deny | Verdict::Allow => {}
        }
        verdict.into()
    }

    /// Answers the sign-in, if nothing answered it yet: `answer`, or for a close, the refused host if there is one.
    pub(crate) fn answer(&self, answer: SignInAnswer) {
        let mut page = self.lock();
        let open = match &mut *page {
            Page::Open(open) => open,
            // the app gave up before the page opened: the sign-in's window opens none
            Page::Waiting => {
                *page = Page::Over;
                drop(page);
                self.tell();
                return;
            }
            Page::Over => return,
        };
        let Some(sender) = open.answer.take() else {
            return;
        };
        let answer = match (answer, open.refused.take()) {
            (SignInAnswer::Closed, Some(host)) => {
                *self.refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(host.clone());
                SignInAnswer::Refused(host)
            }
            (answer, _) => answer,
        };
        let _ = sender.send(answer);
    }

    /// The host that the close of the page named, if it named one.
    pub(crate) fn refused_host(&self) -> Option<String> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn trusts(&self, certificate: &[u8]) -> bool {
        self.target.trusts(certificate)
    }
}

/// The sign-in window of one account: the app's page, opened through [`Shared`].
pub(crate) struct Window {
    shared: Arc<Shared>,
    hosts: Arc<SignInHosts>,
}

impl teams_app::signin::SignInWindow for Window {
    fn answer(self, request: SignInRequest) -> SignInAnswer {
        let answer = match self.shared.open(&request, self.hosts) {
            Ok(answered) => answered.recv().unwrap_or(SignInAnswer::Closed),
            Err(answer) => answer,
        };
        self.shared.over();
        answer
    }
}

/// The clients of `target`, as [`signin::add`](teams_app::signin::add) takes them.
pub(crate) fn clients(target: &Target) -> Result<SignInClients, String> {
    target
        .clients()
        .map_err(|error| format!("the sign-in stored nothing: {error}"))
}

/// One Microsoft 365 sign-in that the app shows (see the module docs). The app shows its page
/// ([`MicrosoftSignIn::page`]), asks it for each request ([`MicrosoftSignIn::decide`]), says when the page closes
/// ([`MicrosoftSignIn::close`]) and gets the end ([`MicrosoftSignIn::finish`]).
#[derive(uniffi::Object)]
pub struct MicrosoftSignIn {
    shared: Arc<Shared>,
    ended: Mutex<Option<tokio::task::JoinHandle<MicrosoftSignInEnd>>>,
}

impl MicrosoftSignIn {
    pub(crate) fn new(shared: Arc<Shared>, ended: tokio::task::JoinHandle<MicrosoftSignInEnd>) -> Self {
        Self {
            shared,
            ended: Mutex::new(Some(ended)),
        }
    }
}

#[uniffi::export]
impl MicrosoftSignIn {
    /// The page to show, once the sign-in has it; `None` when the sign-in ended before (then [`MicrosoftSignIn::finish`]
    /// says why).
    pub async fn page(&self) -> Option<SignInPage> {
        self.shared.page().await
    }

    /// What the page does with `method` `url`; `navigation` for a navigation of the page's main frame. A refused
    /// navigation to a host that the user can add to the account's identity provider hosts is kept for the close.
    #[must_use]
    pub fn decide(&self, method: &str, url: &str, navigation: bool) -> PageVerdict {
        self.shared.decide(method, url, navigation)
    }

    /// Whether the page may go on over the certificate `der`, which the system does not trust: never, except the
    /// made-up Entra's in a `test-support` build.
    #[must_use]
    #[expect(clippy::needless_pass_by_value, reason = "UniFFI hands the bytes over by value")]
    pub fn trusts_certificate(&self, der: Vec<u8>) -> bool {
        self.shared.trusts(&der)
    }

    /// The user closed the page before the redirect: the sign-in stores nothing.
    pub fn close_page(&self) {
        self.shared.answer(SignInAnswer::Closed);
    }

    /// The page cannot go on (its web process ended, or the `WebView` cannot keep it in its bound): the sign-in stores
    /// nothing, for `reason`.
    pub fn fail(&self, reason: String) {
        self.shared.answer(SignInAnswer::Failed(reason));
    }

    /// How the sign-in ended, once it did. A second call gives [`MobileError::Stopped`].
    ///
    /// # Errors
    /// [`MobileError::Stopped`] when the facade stopped, or after the first call.
    pub async fn finish(&self) -> Result<MicrosoftSignInEnd, MobileError> {
        let ended = self
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(MobileError::Stopped)?;
        ended.await.map_err(|_| MobileError::Stopped)
    }
}

#[cfg(feature = "test-support")]
mod test_target {
    //! The made-up Entra of the e2e tests: its token endpoint and authz on loopback over TLS, its page in the same
    //! bound as Microsoft's (a host gate and a guard), its sign-in form a rule of its own.

    use std::sync::Arc;

    use rustls::client::WebPkiServerVerifier;
    use rustls::client::danger::ServerCertVerifier as _;
    use rustls::crypto::aws_lc_rs;
    use rustls::pki_types::pem::PemObject as _;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use teams_app::signin_bound::classify::{OwnKind, OwnRule};
    use teams_app::signin_bound::page::PageGuard;
    use teams_auth::cloud::Cloud;

    use crate::error::MobileError;

    /// The made-up Entra's host.
    pub(super) const HOST: &str = "127.0.0.1";

    #[derive(Clone, Debug)]
    pub(super) struct TestTarget {
        pub(super) cloud: Cloud,
        origin: String,
        pub(super) port: u16,
        verifier: Arc<WebPkiServerVerifier>,
    }

    impl TestTarget {
        pub(super) fn new(origin: &str, ca_pem: &str) -> Result<Self, MobileError> {
            let refused = |what: &str| MobileError::Refused {
                reason: format!("the made-up Entra: {what}"),
            };
            let url = url::Url::parse(origin).map_err(|_| refused("not a URL"))?;
            let port = url
                .port()
                .filter(|_| url.host_str() == Some(HOST))
                .ok_or_else(|| refused("not on 127.0.0.1"))?;
            let cloud = Cloud::own(origin)
                .map_err(|_| refused("not an HTTPS origin"))?
                .trusting(ca_pem.as_bytes())
                .map_err(|_| refused("no certificate authority"))?;
            let mut roots = rustls::RootCertStore::empty();
            for certificate in CertificateDer::pem_slice_iter(ca_pem.as_bytes()).flatten() {
                roots
                    .add(certificate)
                    .map_err(|_| refused("the certificate authority"))?;
            }
            let verifier =
                WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::new(aws_lc_rs::default_provider()))
                    .build()
                    .map_err(|_| refused("the certificate authority"))?;
            Ok(Self {
                cloud,
                origin: origin.trim_end_matches('/').to_owned(),
                port,
                verifier,
            })
        }

        /// The made-up sign-in form is a `POST` to `/login`, as Entra's is to `/<tenant>/login`.
        pub(super) fn guard(&self, guard: PageGuard) -> PageGuard {
            guard.with_own(OwnRule::new(OwnKind::EntraSignIn, "POST", &self.origin, "/login"))
        }

        pub(super) fn trusts(&self, certificate: &[u8]) -> bool {
            let Ok(name) = ServerName::try_from(HOST) else {
                return false;
            };
            self.verifier
                .verify_server_cert(&CertificateDer::from(certificate), &[], &name, &[], UnixTime::now())
                .is_ok()
        }
    }
}
