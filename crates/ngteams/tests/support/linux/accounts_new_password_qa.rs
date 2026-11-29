//! QA of task 1025: the step that asks for a new password, after the move of the own-server sign-in steps into
//! `teams-app`. Dana's password must change at her first sign-in. The window refuses a too short password and her
//! current password with the same words as before, from its own check and not the server's, then signs her in
//! with a good one.

use teams_ui::account_prompt::{SAME_PASSWORD, SHORT_PASSWORD};
use ui_sandbox::input::{Modifier, VirtualInput, keys};
use ui_sandbox::{Running, Sandbox, SandboxResult};

use super::admin::{CHOSEN, GIVEN, at_new_password, narrow};
use super::{SIGN_IN, WAIT, ensure, prompt_line, prompt_now, shot};

/// A password one character shorter than the minimum.
const SHORT: &str = "seven 7";

/// Types `new` and `again` into the two fields of the new password, then submits them. `typed` is the length of
/// the text that each field holds before.
fn new_password_typed(input: &mut VirtualInput, typed: usize, new: &str, again: &str) -> SandboxResult {
    if typed > 0 {
        // after a refusal the focus stays on the second field
        for _ in 0..typed {
            input.key(keys::BACKSPACE)?;
        }
        input.key_with(&[Modifier::Shift], keys::TAB)?;
        input.key(keys::END)?;
        for _ in 0..typed {
            input.key(keys::BACKSPACE)?;
        }
    }
    input.type_text(new)?;
    input.key(keys::TAB)?;
    input.type_text(again)?;
    input.key(keys::ENTER)
}

/// Waits for the problem `words` under the fields of the new password. If it does not come, keeps a shot and says
/// what the window holds.
fn refused(sandbox: &Sandbox, running: &Running, what: &str, words: &str) -> SandboxResult<String> {
    let line = prompt_line(running, WAIT, what, |line| line.contains(&format!("problem={words}")));
    let line = match line {
        Ok(line) => line,
        Err(error) => {
            shot(sandbox, "ngteams-qa1025-new-password-failed.png")?;
            return Err(format!("{error}; the window holds: {}", prompt_now(sandbox, running)?).into());
        }
    };
    ensure(line.contains(" stage=new-password "), || {
        format!("{what}: the step changed: {line}")
    })?;
    Ok(line)
}

/// The step of the new password refuses a too short password and the current password, then takes a good one.
pub fn refusals_at_480(dark: bool) -> SandboxResult {
    let Some(sandbox) = narrow()? else {
        return Ok(());
    };
    let suffix = if dark { "-dark" } else { "" };
    let (running, _trace, mut input) =
        at_new_password(&sandbox, dark, &format!("ngteams-qa1025-new-password-480{suffix}.png"))?;

    new_password_typed(&mut input, 0, SHORT, SHORT)?;
    refused(&sandbox, &running, "a too short password", SHORT_PASSWORD)?;
    shot(&sandbox, &format!("ngteams-qa1025-new-password-short-480{suffix}.png"))?;

    new_password_typed(&mut input, SHORT.len(), GIVEN, GIVEN)?;
    refused(&sandbox, &running, "the current password again", SAME_PASSWORD)?;
    shot(&sandbox, &format!("ngteams-qa1025-new-password-same-480{suffix}.png"))?;

    new_password_typed(&mut input, GIVEN.len(), CHOSEN, CHOSEN)?;
    let signed = running
        .line_where(SIGN_IN, |line| line.starts_with("change-signed-in "))
        .map_err(|error| format!("the good new password did not sign in: {error:?}"))?;
    ensure(signed == "change-signed-in ready=true", || {
        format!("signed in with the new password: {signed}")
    })?;
    let (status, stderr) = running.finish(WAIT)?;
    ensure(status.success(), || format!("the app exited {status}: {stderr}"))?;
    // the server's refusal also prints its words, the window's own check does not
    ensure(!server_refused(&stderr), || {
        format!("the server, not the window, refused a password: {stderr}")
    })
}

/// Whether `stderr` holds a refusal of a short or the current password that came back from the server.
fn server_refused(stderr: &str) -> bool {
    stderr
        .lines()
        .any(|line| line.starts_with("teams: ") && (line.contains(SHORT_PASSWORD) || line.contains(SAME_PASSWORD)))
}
