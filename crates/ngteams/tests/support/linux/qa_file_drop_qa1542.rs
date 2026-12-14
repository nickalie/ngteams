//! QA of task 1542 (round 1), in the same window: a file attached in a chat uploads and sends when the account's
//! chat-files folder has grants other than its owner's, as a user attaches one. Teams on the web reads no folder or
//! file permissions before an upload or around a share; the app must not read them either.
//!
//! The mock answers any permissions read with the synthetic fixture `tests/fixtures/graph/chat-files-permissions.json`
//! (an inherited organization link, a site group, a group with an end date and an invitation beside the owner).
//!
//! - **A 1:1 chat** (Attach) and **a group chat** (a drop): the file uploads, the message sends, the file card shows,
//!   the box shows no error, and the app reads no drive owner, folder or file permissions. Light and Dark shots of the
//!   box with the file and of the sent card.
//! - **A pasted picture**: it goes to the media service and the message sends.
//! - **A refused upload** (403, 500, 503): the card shows the usual text, never the old "isn't private" text; Retry
//!   uploads the file and it sends.
//! - **A recipient not in the chat**: the share's recipients that the app read are not the chat's people when it
//!   checks them again before the invite: no invite and no message go, and the message shows failed.

use std::path::PathBuf;
use std::thread;

use serde_json::{Value, json};
use ui_sandbox::{SandboxResult, wait_until};

use super::qa792::{RETRY_FROM_LEFT, RETRY_FROM_TOP, card_of, file_state, png, ready_or_failed};
use super::{SETTLE, User, WAIT, ensure, file_in, problem_of, px, say, staged};
use teams_mock::{AB_CHAT, ABC_CHAT, LAB_A, LAB_B, LAB_C};

/// The synthetic permission list of a chat-files folder that is not private.
const GRANTS: &str = include_str!("../../../../../tests/fixtures/graph/chat-files-permissions.json");
/// The text of the refusal the app gave before task 1542.
const NOT_PRIVATE: &str = "isn't private";
const NOT_UPLOADED: &str = "The file couldn't be uploaded. Try again.";
const UNAVAILABLE: &str = "The file service isn't available now. Try again later.";

pub(super) const CHECKS: [super::Check; 5] = [
    ("qa1542_one_to_one", one_to_one),
    ("qa1542_group", group),
    ("qa1542_pasted_picture", pasted_picture),
    ("qa1542_upload_refused", upload_refused),
    ("qa1542_recipient_not_in_chat", recipient_not_in_chat),
];

impl User<'_> {
    /// The mock answers the next permissions reads with [`GRANTS`].
    fn serve_grants(&self) -> SandboxResult {
        let grants: Value = serde_json::from_str(GRANTS)?;
        self.runtime.block_on(async {
            for _ in 0..4 {
                self.mock
                    .answer_next_containing("GET", "/permissions", 200, &grants)
                    .await;
            }
        });
        Ok(())
    }

    /// The reads of a drive's owner, a folder or a file's permissions the mock got.
    fn permission_reads(&self) -> Vec<String> {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == "GET")
            .map(|request| request.url.path().to_owned())
            .filter(|path| {
                path.contains("/permissions")
                    || path.ends_with("/_api/v2.0/drive")
                    || path.ends_with("Microsoft%20Teams%20Chat%20Files")
            })
            .collect()
    }

    /// Stages a made-up `name` in chat `chat` (Attach, else a drop), sends it, and checks the upload, the message, the
    /// share with `shared_with`, the card, the box and the reads. With `shots`, Light and Dark shots of the box and the
    /// card, named after `look`.
    fn attach_and_send(
        &mut self,
        chat: &str,
        name: &str,
        attach: bool,
        shared_with: &[&str],
        look: &str,
    ) -> SandboxResult {
        self.serve_grants()?;
        let reads_before = self.permission_reads().len();
        let path = self.made_up_of(name, 4096)?;
        self.fresh_chat(chat)?;
        self.stage(&path, attach)?;
        let state = self.until(&format!("{name} ready"), |state| ready_or_failed(&state["chat"], name))?;
        let file = file_in(&state["chat"], name).cloned().unwrap_or_default();
        ensure(file["state"] == "ready" && file["error"].is_null(), || {
            format!("{name} did not upload: {file}")
        })?;
        ensure(problem_of(&state["chat"]).is_empty(), || {
            format!("the box says {}", problem_of(&state["chat"]))
        })?;
        self.input.move_to(3, 400)?;
        self.shots_light_and_dark(&format!("qa1542-{look}-box"))?;
        let line = self.type_and_send()?;
        let entries = self.sent_with(&line)?;
        ensure(entries.len() == 1 && entries[0]["fileName"] == name, || {
            format!("the message posts {entries:?}, not {name}")
        })?;
        let drive = self.drive_file(name)?;
        let mut shared = drive.shared_with.clone();
        shared.sort_unstable();
        ensure(shared == shared_with, || {
            format!("{name} is shared with {shared:?}, not {shared_with:?}")
        })?;
        let state = self.until(&format!("{name}'s card in the chat"), |state| {
            staged(&state["chat"]).is_empty() && card_of(state, name, true).is_some_and(|url| url == drive.path)
        })?;
        ensure(problem_of(&state["chat"]).is_empty(), || {
            format!("the box says {} after Send", problem_of(&state["chat"]))
        })?;
        let reads = self.permission_reads();
        ensure(reads.len() == reads_before, || {
            format!("the app read permissions: {:?}", &reads[reads_before..])
        })?;
        self.park()?;
        self.shots_light_and_dark(&format!("qa1542-{look}-sent"))?;
        say(&format!("  {name}: sent, shared with {shared:?}, no permissions read"));
        Ok(())
    }
}

// --- the checks ---

fn one_to_one(user: &mut User<'_>) -> SandboxResult {
    user.attach_and_send(AB_CHAT, "made-up 1542 one to one.txt", true, &[LAB_B], "one-to-one")
}

fn group(user: &mut User<'_>) -> SandboxResult {
    let mut both = [LAB_B, LAB_C];
    both.sort_unstable();
    user.attach_and_send(ABC_CHAT, "made-up 1542 group.txt", false, &both, "group")
}

/// A picture copied in another program and pasted into the 1:1 chat's box: the media service gets it and it sends.
fn pasted_picture(user: &mut User<'_>) -> SandboxResult {
    const OBJECT: &str = "0-eus-d1-00000000000000000000000000154200";
    user.runtime.block_on(user.mock.serve_picture_sends(OBJECT, png()));
    user.serve_grants()?;
    let reads_before = user.permission_reads().len();
    let state = user.fresh_chat(AB_CHAT)?;
    user.sandbox.set_clipboard(vec![("image/png".to_owned(), png())])?;
    thread::sleep(super::STEP);
    let at = user.on_screen(super::text_line(&state["chat"])?);
    user.click(at)?;
    user.press("ctrl+v")?;
    let put = wait_until(WAIT, || {
        user.runtime
            .block_on(user.mock.received_requests())
            .iter()
            .any(|request| request.method.as_str() == "PUT" && request.url.path().contains(OBJECT))
            .then_some(())
    });
    ensure(put.is_some(), || {
        "the pasted picture never went to the media service".to_owned()
    })?;
    thread::sleep(SETTLE);
    user.shot("qa1542-pasted-picture-box")?;
    user.press("enter")?;
    let sent = wait_until(WAIT, || user.messages_with(OBJECT).into_iter().next());
    ensure(sent.is_some(), || "no message with the pasted picture went".to_owned())?;
    let state = user.state()?;
    ensure(problem_of(&state["chat"]).is_empty(), || {
        format!("the box says {}", problem_of(&state["chat"]))
    })?;
    ensure(user.permission_reads().len() == reads_before, || {
        "the app read permissions for a picture".to_owned()
    })?;
    user.park()?;
    thread::sleep(SETTLE);
    user.shot("qa1542-pasted-picture-sent")?;
    Ok(())
}

/// The drive refuses the upload (403, 500, 503): the usual text and Retry, which uploads it; then it sends.
fn upload_refused(user: &mut User<'_>) -> SandboxResult {
    for (status, text) in [(403, NOT_UPLOADED), (500, NOT_UPLOADED), (503, UNAVAILABLE)] {
        let name = format!("made-up 1542 refused {status}.txt");
        let path: PathBuf = user.made_up_of(&name, 4096)?;
        user.serve_grants()?;
        // a 503 gets one permitted retry after its wait: refuse both
        for _ in 0..if status == 503 { 2 } else { 1 } {
            user.runtime.block_on(user.mock.refuse_next("PUT", ":/content", status));
        }
        user.fresh_chat(AB_CHAT)?;
        user.stage(&path, true)?;
        let state = user.until(&format!("{name}'s upload end"), |state| {
            ready_or_failed(&state["chat"], &name)
        })?;
        let file = file_in(&state["chat"], &name).cloned().unwrap_or_default();
        let error = file["error"].as_str().unwrap_or_default();
        ensure(file["state"] == "failed" && error == text, || {
            format!("HTTP {status}: the card shows {file}, not {text}")
        })?;
        ensure(
            !error.contains(NOT_PRIVATE) && !problem_of(&state["chat"]).contains(NOT_PRIVATE),
            || format!("HTTP {status}: the old text shows: {state}"),
        )?;
        thread::sleep(SETTLE);
        if status == 403 {
            user.shots_light_and_dark("qa1542-refused-403")?;
        } else {
            user.shot(&format!("qa1542-refused-{status}"))?;
        }
        let bounds = &state["chat"]["bounds"];
        let retry = user.on_screen((px(&bounds[0]) + RETRY_FROM_LEFT, px(&bounds[1]) + RETRY_FROM_TOP));
        user.input.move_to(retry.0, retry.1)?;
        thread::sleep(SETTLE);
        user.click(retry)?;
        user.until(&format!("{name} after Retry"), |state| {
            file_state(&state["chat"], &name) == "ready"
        })?;
        let line = user.type_and_send()?;
        let entries = user.sent_with(&line)?;
        ensure(entries.len() == 1 && entries[0]["fileName"] == name.as_str(), || {
            format!("HTTP {status}: the message after Retry posts {entries:?}")
        })?;
        user.until(&format!("{name}'s card"), |state| card_of(state, &name, true).is_some())?;
        say(&format!("  HTTP {status}: \"{text}\", Retry, sent"));
    }
    Ok(())
}

/// A group of a and b. The app's read of its members names c too; the check before the invite reads a and b alone.
/// No invite and no message go, and the message shows failed.
fn recipient_not_in_chat(user: &mut User<'_>) -> SandboxResult {
    const NAME: &str = "made-up 1542 not in chat.txt";
    let chat = user
        .mock
        .add_group("Made-up pair 1542", &[LAB_A, LAB_B])
        .ok_or("no group made")?;
    user.restart_as("a")?;
    let path = user.made_up_of(NAME, 4096)?;
    user.fresh_chat(&chat)?;
    user.stage(&path, true)?;
    let state = user.until(&format!("{NAME} ready"), |state| ready_or_failed(&state["chat"], NAME))?;
    ensure(file_state(&state["chat"], NAME) == "ready", || {
        format!("{NAME} did not upload: {}", state["chat"]["files"])
    })?;
    let members = json!({
        "members": [{"id": LAB_A}, {"id": LAB_B}, {"id": LAB_C}],
        "totalMemberCount": 3,
        "isDeleted": false,
    });
    user.runtime.block_on(
        user.mock
            .answer_next("GET", &format!("/v1/threads/{chat}/members"), 200, &members),
    );
    let line = user.type_and_send()?;
    let failed = user.until("the message failed", |state| state["status"]["status"] == "failed");
    let drive = user.drive_file(NAME)?;
    let invites = user
        .runtime
        .block_on(user.mock.received_requests())
        .iter()
        .filter(|request| request.url.path().ends_with("/invite") && request.url.path().contains(&drive.id))
        .count();
    thread::sleep(SETTLE);
    user.park()?;
    user.shots_light_and_dark("qa1542-not-in-chat")?;
    let state = failed?;
    say(&format!("  status {} rows {}", state["status"], state["rows"]));
    ensure(invites == 0 && drive.shared_with.is_empty(), || {
        format!("{invites} invites went; shared with {:?}", drive.shared_with)
    })?;
    ensure(user.messages_with(&line).is_empty(), || "the message went".to_owned())
}
