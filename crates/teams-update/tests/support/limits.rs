//! GitHub's rate limits on the check and on the release's files, against the fake feed: which answers are a limit,
//! and the wait each one carries.

use std::time::{Duration, UNIX_EPOCH};

use super::flows::refused;
use super::{archive_installation, version};
use crate::fakes::{Feed, Reply};
use crate::limit::WAIT_MAX;
use crate::{Error, Source};

const DATE: &str = "Wed, 21 Oct 2026 07:28:00 GMT";

/// What the check gets for a `/latest` that answers `reply`.
fn checked(reply: Reply) -> Error {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let feed = Feed::start().unwrap();
    feed.serve("/latest", reply);
    Source::local(&feed.base)
        .check(&installation, version("0.1.0.5"))
        .unwrap_err()
}

fn wait(error: &Error) -> Option<Duration> {
    assert!(matches!(error, Error::RateLimited { .. }), "{error:?}");
    error.retry_after()
}

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// `DATE` in seconds since the epoch, plus `later`.
fn epoch(later: u64) -> u64 {
    httpdate::parse_http_date(DATE)
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + later
}

#[test]
fn a_429_waits_for_its_retry_after_in_seconds_or_as_a_date() {
    let limited = Reply::status("429 Too Many Requests");
    let error = checked(limited.clone().with_headers("Retry-After: 120\r\n"));
    assert_eq!(wait(&error), Some(seconds(120)));
    let at = "Wed, 21 Oct 2026 07:30:30 GMT";
    let error = checked(
        limited
            .clone()
            .with_headers(&format!("Date: {DATE}\r\nRetry-After: {at}\r\n")),
    );
    assert_eq!(wait(&error), Some(seconds(150)), "against GitHub's own clock");
    let past = "Wed, 21 Oct 2026 07:00:00 GMT";
    let error = checked(
        limited
            .clone()
            .with_headers(&format!("Date: {DATE}\r\nRetry-After: {past}\r\n")),
    );
    assert_eq!(wait(&error), Some(seconds(0)), "a date gone by");
    let error = checked(limited.with_headers(&format!("Date: {DATE}\r\nX-RateLimit-Reset: {}\r\n", epoch(42))));
    assert_eq!(wait(&error), Some(seconds(42)), "no Retry-After: the reset");
}

#[test]
fn a_403_with_no_requests_left_waits_for_its_reset() {
    let error = checked(Reply::status("403 Forbidden").with_headers(&format!(
        "Date: {DATE}\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n",
        epoch(600)
    )));
    assert_eq!(wait(&error), Some(seconds(600)));
    let error = checked(Reply::status("403 Forbidden").with_headers(&format!(
        "X-RateLimit-Remaining: 0\r\nRetry-After: 30\r\nX-RateLimit-Reset: {}\r\n",
        epoch(600)
    )));
    assert_eq!(wait(&error), Some(seconds(30)), "Retry-After first");
    let error = checked(Reply::status("403 Forbidden").with_headers(&format!(
        "Date: {DATE}\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n",
        epoch(0) - 5
    )));
    assert_eq!(wait(&error), Some(seconds(0)), "a reset gone by");
}

#[test]
fn a_reset_with_no_date_is_read_against_the_local_clock() {
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let error = checked(Reply::status("403 Forbidden").with_headers(&format!(
        "X-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n",
        now + 100
    )));
    let waited = wait(&error).unwrap();
    assert!((seconds(98)..=seconds(100)).contains(&waited), "{waited:?}");
}

#[test]
fn a_403_marked_as_the_secondary_limit_is_one_too() {
    let error = checked(Reply::status("403 Forbidden").with_headers("Retry-After: 60\r\n"));
    assert_eq!(wait(&error), Some(seconds(60)));
    let error =
        checked(Reply::status("403 Forbidden").with_body(r#"{"message":"You have exceeded a secondary rate limit."}"#));
    assert_eq!(wait(&error), None, "no wait given: the caller's back-off");
}

#[test]
fn a_403_that_is_not_a_rate_limit_is_an_error() {
    for reply in [
        Reply::status("403 Forbidden"),
        Reply::status("403 Forbidden").with_headers("X-RateLimit-Remaining: 59\r\n"),
        Reply::status("403 Forbidden").with_body(r#"{"message":"Resource not accessible"}"#),
    ] {
        let error = checked(reply);
        assert_eq!(error.to_string(), "GitHub answered 403. Try again later.");
        assert_eq!(error.retry_after(), None);
    }
}

#[test]
fn a_limit_with_no_wait_or_an_unreadable_one_carries_none() {
    for headers in ["", "Retry-After: soon\r\n", "X-RateLimit-Reset: never\r\n"] {
        let error = checked(Reply::status("429 Too Many Requests").with_headers(headers));
        assert_eq!(wait(&error), None, "{headers:?}");
    }
}

#[test]
fn a_very_long_wait_is_capped() {
    let error = checked(Reply::status("429 Too Many Requests").with_headers("Retry-After: 86400\r\n"));
    assert_eq!(wait(&error), Some(WAIT_MAX));
    let error = checked(Reply::status("403 Forbidden").with_headers(&format!(
        "Date: {DATE}\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n",
        epoch(5 * 3600)
    )));
    assert_eq!(wait(&error), Some(WAIT_MAX));
}

#[test]
fn the_asset_and_sha256sums_carry_their_wait_and_a_plain_403_fails() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let limited = Reply::status("429 Too Many Requests").with_headers("Retry-After: 90\r\n");
    let sums = refused(&installation, |feed, _| {
        feed.serve("/download/v0.1.0.6/SHA256SUMS", limited.clone());
    });
    assert_eq!(wait(&sums), Some(seconds(90)));
    let asset = refused(&installation, |feed, asset| {
        feed.serve(
            &format!("/download/v0.1.0.6/{asset}"),
            Reply::status("403 Forbidden").with_headers("X-RateLimit-Remaining: 0\r\nRetry-After: 45\r\n"),
        );
    });
    assert_eq!(wait(&asset), Some(seconds(45)));
    let refusal = refused(&installation, |feed, asset| {
        feed.serve(&format!("/download/v0.1.0.6/{asset}"), Reply::status("403 Forbidden"));
    });
    assert!(refusal.to_string().contains("GitHub answered 403"), "{refusal}");
}
