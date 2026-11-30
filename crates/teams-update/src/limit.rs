//! GitHub's rate limits, as ngterm reads them: which answers are a limit, and how long GitHub asks the app to wait.
//!
//! - A 429 is always a limit. A 403 is a limit only when GitHub marks it so: `X-RateLimit-Remaining: 0` (the primary
//!   limit), a `Retry-After` (the secondary limit), or a body that names a rate limit. Any other 403 is a refusal.
//! - The wait is `Retry-After` (seconds, or an HTTP date), else the time until `X-RateLimit-Reset`. Both are read
//!   against GitHub's own clock (the answer's `Date`), so a wrong local clock does not move them. A wait is never
//!   more than [`WAIT_MAX`]. An answer with no wait gives none: the caller picks its own back-off.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ureq::Body;
use ureq::http::Response;

use crate::Error;

/// The longest wait taken from GitHub's headers.
pub const WAIT_MAX: Duration = Duration::from_hours(1);
/// The most of a refusal's body read for its reason.
const BODY_LIMIT: u64 = 64 * 1024;

/// The rate-limit error of `response`, with its wait; `None` when the answer is not a rate limit.
pub(crate) fn rate_limit(response: &mut Response<Body>) -> Option<Error> {
    let limited = match response.status().as_u16() {
        429 => true,
        403 => {
            header(response, "x-ratelimit-remaining") == Some("0")
                || header(response, "retry-after").is_some()
                || names_a_limit(response)
        }
        _ => false,
    };
    limited.then(|| Error::RateLimited {
        retry_after: wait(response),
    })
}

fn header<'a>(response: &'a Response<Body>, name: &str) -> Option<&'a str> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
}

/// A 403 with no limit headers can still be the secondary limit: only its message says so.
fn names_a_limit(response: &mut Response<Body>) -> bool {
    crate::check::bounded(response.body_mut().as_reader(), BODY_LIMIT, "GitHub's answer").is_ok_and(|body| {
        String::from_utf8_lossy(&body)
            .to_ascii_lowercase()
            .contains("rate limit")
    })
}

fn wait(response: &Response<Body>) -> Option<Duration> {
    retry_after(response)
        .or_else(|| until_reset(response))
        .map(|wait| wait.min(WAIT_MAX))
}

/// `Retry-After` in seconds, or as an HTTP date.
fn retry_after(response: &Response<Body>) -> Option<Duration> {
    let value = header(response, "retry-after")?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(server_now(response)).unwrap_or_default())
}

/// The time until `X-RateLimit-Reset`, which is in seconds since the epoch.
fn until_reset(response: &Response<Body>) -> Option<Duration> {
    let reset = Duration::from_secs(header(response, "x-ratelimit-reset")?.parse().ok()?);
    let now = server_now(response).duration_since(UNIX_EPOCH).unwrap_or_default();
    Some(reset.saturating_sub(now))
}

/// GitHub's clock, from the answer's `Date`; the local clock without one.
fn server_now(response: &Response<Body>) -> SystemTime {
    header(response, "date")
        .and_then(|value| httpdate::parse_http_date(value).ok())
        .unwrap_or_else(SystemTime::now)
}
