//! QA of task 1188, in the same window: a sent message shows in the chat at once, with Teams' send status beside it,
//! as a user sends one. The mock answers the post late ([`PostTwist::Slow`]), so the status before the answer shows.
//!
//! - **A text**: it shows at once as sending, then sent once the post is answered, with no second copy; b reads it,
//!   and the members' read horizons make it seen. Light and Dark shots of each state.
//! - **A file**: an attached file's message shows at once as sending, its card under its text, while its file is
//!   shared and the post waits; then sent.
//! - **A failed send**: the post is refused; the message stays in the chat, failed, with "Send again". A click on it
//!   sends the message again, and it is sent.

use std::time::{Duration, Instant};

use serde_json::Value;
use teams_mock::{AB_CHAT, LAB_B, PostTwist};
use ui_sandbox::SandboxResult;

use super::{User, WAIT, ensure, say};

/// How late the mock answers a post: long enough for the shots of the sending state.
const SLOW: Duration = Duration::from_secs(12);
/// The longest wait for the post to show as sending after Enter: a frame or two, with the state's round trip.
const AT_ONCE: Duration = Duration::from_secs(2);
/// The longest wait for "Seen": the view reads the horizons again every `SEEN_POLL`.
const SEEN_WAIT: Duration = Duration::from_secs(40);

pub(super) const CHECKS: [super::Check; 3] = [
    ("qa1188_text_status", text_status),
    ("qa1188_file_status", file_status),
    ("qa1188_failed_send", failed_send),
];

/// The newest own message's status in the shown chat: `sending`, `sent`, `seen`, `failed`, or empty.
fn status(state: &Value) -> &str {
    state["status"]["status"].as_str().unwrap_or_default()
}

/// The id the status is shown on: a held message's id, or `pending-<row>` for a post on its way.
fn status_id(state: &Value) -> &str {
    state["status"]["id"].as_str().unwrap_or_default()
}

impl User<'_> {
    /// Sends what the box holds with Enter after a made-up line, the post answered late: the line, once the view showed
    /// it as sending within [`AT_ONCE`].
    fn send_slowly(&mut self) -> SandboxResult<String> {
        self.mock.twist_next_post(PostTwist::Slow(SLOW));
        let line = self.type_and_send()?;
        let sent_at = Instant::now();
        let state = self.until("the post as sending", |state| {
            status(state) == "sending" && status_id(state).starts_with("pending-")
        })?;
        ensure(sent_at.elapsed() < AT_ONCE, || {
            format!("the post showed {:?} after Enter: {state}", sent_at.elapsed())
        })?;
        Ok(line)
    }

    /// Waits for the post of `line` to be held as sent, with one copy in the chat and `posts` posts of it at the mock:
    /// its id.
    fn held_sent(&mut self, line: &str, posts: usize) -> SandboxResult<String> {
        let state = self.until_within("the post as sent", SLOW + WAIT, |state| {
            status(state) == "sent" && !status_id(state).starts_with("pending-")
        })?;
        ensure(state["pending"] == 0, || format!("a copy is still on its way: {state}"))?;
        let got = self.posted_with(line).len();
        ensure(got == posts, || {
            format!("the mock got {got} posts of {line}, not {posts}")
        })?;
        Ok(status_id(&state).to_owned())
    }
}

/// The mock's clock moved to now, so the check's posts are the chat's newest, after the fixtures' messages.
fn after_the_fixtures(user: &User<'_>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
    user.mock.advance_clock_to(now);
}

fn text_status(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.fresh_chat(AB_CHAT)?;
    let line = user.send_slowly()?;
    user.shots_light_and_dark("qa1188-sending")?;
    let id = user.held_sent(&line, 1)?;
    user.shots_light_and_dark("qa1188-sent")?;
    ensure(user.mock.read_as(LAB_B, AB_CHAT, &id), || format!("b can't read {id}"))?;
    user.until_within("the message as seen", SEEN_WAIT, |state| {
        status(state) == "seen" && status_id(state) == id
    })?;
    say(&format!("  {id}: sending, sent, seen"));
    user.shots_light_and_dark("qa1188-seen")
}

fn file_status(user: &mut User<'_>) -> SandboxResult {
    const NAME: &str = "made-up status.txt";
    after_the_fixtures(user);
    user.fresh_chat(AB_CHAT)?;
    let path = user.made_up_of(NAME, 4096)?;
    user.attach_by_button("chat", &path)?;
    user.until("the file ready", |state| {
        state["chat"]["files"].as_array().is_some_and(|files| {
            files
                .iter()
                .any(|file| file["name"] == NAME && file["state"] == "ready")
        })
    })?;
    let line = user.send_slowly()?;
    let state = user.state()?;
    ensure(state["pending_files"] == 1, || {
        format!("no card on the post on its way: {state}")
    })?;
    user.shots_light_and_dark("qa1188-file-sending")?;
    let id = user.held_sent(&line, 1)?;
    say(&format!("  {id}: the file's message sent"));
    Ok(())
}

fn failed_send(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.fresh_chat(AB_CHAT)?;
    user.mock.twist_next_post(PostTwist::Refuse(403));
    let line = user.type_and_send()?;
    let state = user.until("the post as failed", |state| {
        status(state) == "failed" && status_id(state).starts_with("pending-")
    })?;
    ensure(user.posted_with(&line).len() == 1, || {
        format!("the refused post went again: {state}")
    })?;
    user.shots_light_and_dark("qa1188-failed")?;
    let row = status_id(&state).trim_start_matches("pending-").to_owned();
    let asked = user.ask(&format!("send-again {row}"))?;
    ensure(asked == "ok", || format!("send again: {asked}"))?;
    user.held_sent(&line, 2)
        .map_err(|error| format!("after send again: {error}"))?;
    Ok(())
}
