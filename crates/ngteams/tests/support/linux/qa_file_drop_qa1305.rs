//! QA of task 1305 (round 1): Attach in the post box of each channel of the team, as a user adds a file.
//!
//! - **Another channel** (a `topic` thread, which names no site): a video and a text file go to the channel's folder,
//!   the card shows while each file uploads, and the post names both. No error.
//! - **General** (the team's thread, which names the site): the same, into the General folder.
//! - **The team's thread refused** while the user attaches in another channel: the card says why, the app stays up,
//!   and the next Attach works.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{App, Entity};
use serde_json::Value;
use teams_mock::CHANNEL;
use teams_ui::shell::Shell;
use ui_sandbox::{SandboxResult, wait_until};

use super::{User, WAIT, ensure, problem_of, ready, say, staged};

/// The channel folders of the mock's team, as server-relative paths.
const TOPIC_FOLDER: &str = "/sites/mockteam/Shared Documents/Channel";
const GENERAL_FOLDER: &str = "/sites/mockteam/Shared Documents/General";
/// How long the mock holds the `addStub` answer, so that the user sees the card while the file uploads.
const SLOW_STUB: Duration = Duration::from_millis(2500);
/// The size of the made-up video: some uploads, not one write.
const VIDEO_BYTES: usize = 3 * 1024 * 1024;
const TOPIC_VIDEO: &str = "made-up clip for the channel.mp4";
const TOPIC_TEXT: &str = "made-up notes for the channel.txt";
const GENERAL_VIDEO: &str = "made-up clip for general.mp4";
const GENERAL_TEXT: &str = "made-up notes for general.txt";
const REFUSED: &str = "made-up refused team thread.txt";
const AFTER: &str = "made-up after the refusal.txt";
/// The words the box can show when the folder read fails (`teams-core`'s `channel_files.rs`).
const NO_FOLDER: &str = "This channel has no files folder this app can reach.";
const NO_CONNECTION: &str = "Couldn't open this channel's files folder. Check your connection and try again.";

pub(super) const CHECKS: [super::Check; 3] = [
    ("qa1305_topic_video_and_text", topic_video_and_text),
    ("qa1305_general_video_and_text", general_video_and_text),
    ("qa1305_team_thread_refused", team_thread_refused),
];

/// The verbs of this QA the app's child answers.
pub(super) fn on_shell(shell: &Entity<Shell>, verb: &str, cx: &mut App) -> Option<String> {
    (verb == "open-general").then(|| {
        let list = shell.read(cx).list().clone();
        list.update(cx, |list, cx| list.open(CHANNEL.to_owned(), cx));
        "ok".to_owned()
    })
}

impl User<'_> {
    /// The General channel shown, its post box empty, Teams Light, font 14.
    fn fresh_general(&mut self) -> SandboxResult<Value> {
        self.ask("theme-light")?;
        self.ask("font 14")?;
        self.ask("open-general")?;
        let general = format!("channel:{CHANNEL}");
        self.until("the General channel", |state| {
            state["main"] == general.as_str() && state["post"]["bounds"].is_array()
        })?;
        self.ask("clear")?;
        self.until("the post box empty", |state| {
            state["main"] == general.as_str() && staged(&state["post"]).is_empty()
        })
    }

    /// A made-up video of [`VIDEO_BYTES`] in a new folder of the sandbox.
    fn made_up_video(&mut self, name: &str) -> SandboxResult<PathBuf> {
        let path = self.made_up(&[name])?.remove(0);
        let frame = b"A synthetic video frame, not a real recording.\n";
        let body: Vec<u8> = frame.iter().copied().cycle().take(VIDEO_BYTES).collect();
        std::fs::write(&path, body)?;
        Ok(path)
    }

    /// Attach of `path` on the post box, the mock slow to take the first step: the card while the file uploads, then
    /// the ready card with the files in `all`.
    fn attach_slowly(&mut self, path: &Path, all: &[&str], shot: &str) -> SandboxResult {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("a made-up file has no name")?
            .to_owned();
        self.runtime
            .block_on(self.mock.answer_next_after("POST", "addStub(@fn)", SLOW_STUB));
        self.attach_by_button("post", path)?;
        self.until("the card while the file uploads", |state| {
            file_state(&state["post"], &name) == "uploading"
        })?;
        self.shot(&format!("{shot}-uploading"))?;
        let state = self.until("the ready cards", |state| ready(&state["post"], all))?;
        ensure(problem_of(&state["post"]).is_empty(), || {
            format!("the post box said: {state}")
        })
    }
}

/// The state of the file `name` in `boxed`, or nothing.
fn file_state<'a>(boxed: &'a Value, name: &str) -> &'a str {
    boxed["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["name"] == name))
        .and_then(|file| file["state"].as_str())
        .unwrap_or_default()
}

/// The error of the file `name` in `boxed`, or nothing.
fn file_error<'a>(boxed: &'a Value, name: &str) -> &'a str {
    boxed["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["name"] == name))
        .and_then(|file| file["error"].as_str())
        .unwrap_or_default()
}

/// The files in `folder` of the name `name` that are not in the recycle bin.
fn kept(user: &User<'_>, folder: &str, name: &str) -> usize {
    let path = format!("{folder}/{name}");
    user.mock
        .channel_files()
        .into_iter()
        .filter(|file| file.path == path && !file.recycled)
        .count()
}

/// The two files in `folder`, each once, and the post that names both.
fn sent_both(user: &mut User<'_>, folder: &str, names: [&str; 2], shot: &str) -> SandboxResult {
    for name in names {
        ensure(kept(user, folder, name) == 1, || {
            format!("{folder} does not hold {name} once: {:?}", paths(user))
        })?;
    }
    let mark = user.mark();
    let (path, body) = user.send_from("post", &format!("A made-up post with two files {mark}"))?;
    say(&format!("  the post went to {path}"));
    for name in names {
        ensure(
            body.contains(r#"\"serviceName\":\"teams\""#) && body.contains(name),
            || format!("the post does not name the channel file {name}: {body}"),
        )?;
    }
    user.until("the box empty after Send", |state| staged(&state["post"]).is_empty())?;
    user.shots_light_and_dark(&format!("{shot}-posted"))
}

fn paths(user: &User<'_>) -> Vec<String> {
    user.mock.channel_files().into_iter().map(|file| file.path).collect()
}

/// A video and a text file in the post box of the team's other channel, then Send.
fn topic_video_and_text(user: &mut User<'_>) -> SandboxResult {
    user.fresh_channel(false)?;
    let video = user.made_up_video(TOPIC_VIDEO)?;
    user.attach_slowly(&video, &[TOPIC_VIDEO], "qa1305-topic-video")?;
    let text = user.made_up(&[TOPIC_TEXT])?.remove(0);
    user.attach_slowly(&text, &[TOPIC_VIDEO, TOPIC_TEXT], "qa1305-topic-text")?;
    user.shots_light_and_dark("qa1305-topic-ready")?;
    sent_both(user, TOPIC_FOLDER, [TOPIC_VIDEO, TOPIC_TEXT], "qa1305-topic")
}

/// A video and a text file in the post box of General, then Send.
fn general_video_and_text(user: &mut User<'_>) -> SandboxResult {
    user.fresh_general()?;
    let video = user.made_up_video(GENERAL_VIDEO)?;
    user.attach_slowly(&video, &[GENERAL_VIDEO], "qa1305-general-video")?;
    let text = user.made_up(&[GENERAL_TEXT])?.remove(0);
    user.attach_slowly(&text, &[GENERAL_VIDEO, GENERAL_TEXT], "qa1305-general-text")?;
    user.shots_light_and_dark("qa1305-general-ready")?;
    sent_both(user, GENERAL_FOLDER, [GENERAL_VIDEO, GENERAL_TEXT], "qa1305-general")
}

/// The team's thread refused once while the user attaches in the other channel: the card fails with a clear message,
/// the folder stays empty, the app stays up, and the next Attach works.
fn team_thread_refused(user: &mut User<'_>) -> SandboxResult {
    user.fresh_channel(false)?;
    let refused = user.made_up(&[REFUSED])?.remove(0);
    user.runtime
        .block_on(user.mock.refuse_next("GET", &format!("/threads/{CHANNEL}"), 403));
    user.attach_by_button("post", &refused)?;
    let state = user.until("the failed card", |state| {
        file_state(&state["post"], REFUSED) == "failed"
    })?;
    let error = file_error(&state["post"], REFUSED).to_owned();
    say(&format!("  the card says: {error:?}"));
    user.shots_light_and_dark("qa1305-team-thread-refused")?;
    ensure(error == NO_FOLDER || error == NO_CONNECTION, || {
        format!("the failed card gives no clear reason: {state}")
    })?;
    ensure(kept(user, TOPIC_FOLDER, REFUSED) == 0, || {
        format!("the refused file is in the folder: {:?}", paths(user))
    })?;
    user.ask("clear")?;
    let after = user.made_up(&[AFTER])?.remove(0);
    user.attach_by_button("post", &after)?;
    user.until("the next card ready", |state| ready(&state["post"], &[AFTER]))?;
    wait_until(WAIT, || (kept(user, TOPIC_FOLDER, AFTER) == 1).then_some(()))
        .ok_or_else(|| format!("the next file is not in the folder: {:?}", paths(user)))?;
    user.shot("qa1305-after-refusal")?;
    user.ask("clear")?;
    Ok(())
}
