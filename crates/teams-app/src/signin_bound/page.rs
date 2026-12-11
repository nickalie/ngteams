//! The decision for each request of a sign-in page that its host shows in a view of the platform (the phone app's
//! `WebView`): the redirect to the request's redirect URI is caught and never loaded, a request off the host bound is
//! denied, and the rest goes as the personal sign-in window's rules classify it ([`Classifier::personal`]). Each
//! decision goes to the diagnostic log ([`decisions`](super::decisions)) before the guard answers.

use std::sync::Arc;

use teams_auth::redirect::RedirectUri;

use super::classify::{Classification, Classifier};
use super::decisions::{Outcome, record};
use super::egress::GateLog;
use super::hosts::SignInHosts;

/// The script that runs before each frame's own scripts on the Windows, macOS and Android sign-in pages (Linux's WPE
/// window turns these features off as settings): it removes the APIs that reach the network past the proxy and the
/// guard (WebRTC's UDP, web sockets, workers, beacons).
pub const PAGE_SCRIPT: &str = r"(() => {
    for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel', 'WebTransport',
                        'WebSocket', 'WebSocketStream', 'Worker', 'SharedWorker']) {
        Object.defineProperty(globalThis, name, { value: undefined, writable: false, configurable: false });
    }
    if (globalThis.ServiceWorkerContainer) {
        Object.defineProperty(ServiceWorkerContainer.prototype, 'register', { value: undefined, writable: false, configurable: false });
    }
    Object.defineProperty(Navigator.prototype, 'sendBeacon', { value: undefined, writable: false, configurable: false });
})()";

/// What the page does with one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Let it through.
    Allow,
    /// Refuse it.
    Deny,
    /// It is the redirect to the redirect URI: refuse it and give its URL to the sign-in.
    Redirect,
}

/// The guard of one sign-in page: its host bound, its rules and the redirect it catches.
#[derive(Debug)]
pub struct PageGuard {
    classifier: Classifier,
    redirect: RedirectUri,
    hosts: Arc<SignInHosts>,
}

impl PageGuard {
    /// The guard of a page bound to `hosts` that catches `redirect`.
    #[must_use]
    pub fn new(hosts: Arc<SignInHosts>, redirect: RedirectUri) -> Self {
        Self {
            classifier: Classifier::personal(&hosts),
            redirect,
            hosts,
        }
    }

    /// The same guard with one more own-state rule: a test's local page stands in for Entra's sign-in form.
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn with_own(mut self, rule: super::classify::OwnRule) -> Self {
        self.classifier = self.classifier.with_own(rule);
        self
    }

    /// The hosts the page may reach.
    #[must_use]
    pub fn hosts(&self) -> &Arc<SignInHosts> {
        &self.hosts
    }

    /// What the page does with `method` `url`, logged before this returns.
    #[must_use]
    pub fn decide(&self, method: &str, url: &str) -> Verdict {
        if self.redirect.matches(url) {
            record(method, url, Outcome::SignInRedirect);
            return Verdict::Redirect;
        }
        if !self.hosts.admits_url(url) {
            record(method, url, Outcome::Unclassified);
            return Verdict::Deny;
        }
        let outcome = match self.classifier.classify(method, url) {
            Classification::Read => Outcome::Read,
            Classification::Own(kind) => Outcome::Own(kind.as_str()),
            Classification::Unknown => Outcome::Unclassified,
        };
        record(method, url, outcome);
        if outcome == Outcome::Unclassified {
            Verdict::Deny
        } else {
            Verdict::Allow
        }
    }
}

impl GateLog for PageGuard {
    fn refuse(&self, method: &str, target: &str) {
        record(method, target, Outcome::Unclassified);
    }

    fn tunnel(&self, host: &str, port: u16) {
        record("CONNECT", &format!("https://{host}:{port}/"), Outcome::Tunnel);
    }
}
