//! The sign-in guard's decisions in the app's diagnostic log, on every platform: one line for each request that a
//! sign-in page asks for, without its query values, headers or body (`teams_proto::log_url`).

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use teams_proto::log_url;

/// The log target of the decisions, the desktop's since its first sign-in window.
pub const TARGET: &str = "teams_signin::guard";

/// What the guard did with one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A reading method: let through.
    Read,
    /// A request on the own-state list (its kind's name): let through.
    Own(&'static str),
    /// Off the bound or not classified: denied.
    Unclassified,
    /// The redirect to the registered redirect URI: caught, never loaded.
    SignInRedirect,
    /// A tunnel that the host gate opens.
    Tunnel,
}

/// Logs `method` `url` with its `outcome` at `info`, before the guard answers.
pub fn record(method: &str, url: &str, outcome: Outcome) {
    let mut entry = json!({
        "ts_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        "channel": "http",
        "method": method,
        "url": log_url(url),
        "verdict": "allow",
    });
    match outcome {
        Outcome::Read => entry["read"] = true.into(),
        Outcome::Own(kind) => entry["own"] = kind.into(),
        Outcome::Tunnel => entry["tunnel"] = true.into(),
        Outcome::Unclassified => {
            entry["verdict"] = "deny".into();
            entry["reason"] = "unclassified".into();
        }
        Outcome::SignInRedirect => {
            entry["verdict"] = "deny".into();
            entry["reason"] = "sign_in_redirect".into();
        }
    }
    log::info!(target: TARGET, "{entry}");
}
