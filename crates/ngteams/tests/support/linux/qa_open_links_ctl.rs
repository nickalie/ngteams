//! Round 2 of the QA of task 1046: the user gives the links to `ngteamsctl open-link`. Each call runs
//! `teams_ctl::cli` as the `ngteamsctl` binary does, against the socket of the app in the sandbox.
//!
//! - A message link opens the chat at the message. A plain link of the same chat then opens it at the newest
//!   messages, with no selection and no "Jump to newest" pill.
//! - A reply link opens the thread at the reply. A plain link of the same channel then closes the thread.
//! - A message link with a message id that the chat does not have opens the chat, and the app stays up.
//! - A chat that the account is not in and a tenant that no account has exit 1 with the words of the dialog.
//! - A malformed link exits 0, says that the window shows, and changes nothing.

use std::path::Path;

use clap::Parser as _;
use teams_ctl::cli::{self, Cli, Exit};
use teams_ctl::path::Env;
use teams_ctl::protocol::LINK_NOT_OPENED;
use teams_mock::{AB_CHAT, TEAM_CHANNEL, TENANT};
use teams_ui::link_notice::NOT_SIGNED_IN;
use ui_sandbox::SandboxResult;

use super::{OTHER_CHAT, OTHER_TENANT, POST, REPLY, User, channel_link, chat_link, ensure, note, post_link};

/// A message id in the form of Teams that the 1:1 chat does not have.
const NO_SUCH_MESSAGE: &str = "1700000000001";

struct Ran {
    exit: Exit,
    out: String,
    err: String,
}

/// `ngteamsctl --socket <socket> open-link <url>`.
fn open_link(socket: &Path, url: &str) -> SandboxResult<Ran> {
    let socket = socket.to_string_lossy();
    let parsed = Cli::try_parse_from(["ngteamsctl", "--socket", &socket, "open-link", url])?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = cli::run(&parsed, &Env::default(), &mut out, &mut err);
    let ran = Ran {
        exit,
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
    };
    note(&format!(
        "ngteamsctl open-link: exit {:?}, stdout {:?}, stderr {:?}",
        ran.exit, ran.out, ran.err
    ));
    Ok(ran)
}

fn opened(user: &User<'_>, url: &str) -> SandboxResult {
    let ran = open_link(&user.socket, url)?;
    ensure(ran.exit == Exit::Ok && ran.err.is_empty(), || {
        format!("{url}: exit {:?}, {}", ran.exit, ran.err)
    })
}

fn message_link(chat: &str, message: &str) -> String {
    format!("https://teams.cloud.microsoft/l/message/{chat}/{message}?context=%7B%22contextType%22%3A%22chat%22%7D")
}

pub(super) fn flows(user: &mut User<'_>, linked: &str) -> SandboxResult {
    chat(user, linked)?;
    channel(user)?;
    refused(user)?;
    malformed(user)
}

fn chat(user: &mut User<'_>, linked: &str) -> SandboxResult {
    opened(user, &message_link(AB_CHAT, linked))?;
    user.until("ngteamsctl: the message link selected the message", |state| {
        state["chat"] == AB_CHAT && state["selected"] == linked
    })?;
    user.shot("13-ctl-message-in-chat")?;
    opened(user, &chat_link(AB_CHAT))?;
    user.until("ngteamsctl: the plain link opened the chat at the newest", |state| {
        state["chat"] == AB_CHAT
            && state["selected"].is_null()
            && state["pill"] == false
            && state["pill_drawn"] == false
    })?;
    user.shot("14-ctl-chat-after-message")?;
    let ran = open_link(&user.socket, &message_link(AB_CHAT, NO_SUCH_MESSAGE))?;
    ensure(ran.exit == Exit::Ok, || format!("no such message: {}", ran.err))?;
    let state = user.until("ngteamsctl: a link to no such message opened the chat", |state| {
        state["chat"] == AB_CHAT
    })?;
    note(&format!(
        "no such message: selected {}, pill {}",
        state["selected"], state["pill"]
    ));
    user.shot("15-ctl-no-such-message")?;
    opened(user, &chat_link(AB_CHAT))?;
    user.until("ngteamsctl: the plain link after no such message", |state| {
        state["chat"] == AB_CHAT
            && state["selected"].is_null()
            && state["pill"] == false
            && state["pill_drawn"] == false
    })?;
    Ok(())
}

fn channel(user: &mut User<'_>) -> SandboxResult {
    opened(user, &post_link(REPLY, POST))?;
    user.until("ngteamsctl: the reply link opened the thread at the reply", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
            && state["channel"]["thread"] == POST
            && state["channel"]["thread_selected"] == REPLY
            && state["channel"]["thread_pill"] == false
            && state["channel"]["thread_pill_drawn"] == false
    })?;
    user.shot("16-ctl-reply-in-thread")?;
    opened(user, &channel_link(TEAM_CHANNEL))?;
    user.until("ngteamsctl: the plain link closed the thread", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
            && state["channel"]["thread"].is_null()
            && state["channel"]["posts_selected"].is_null()
            && state["channel"]["posts_pill"] == false
            && state["channel"]["posts_pill_drawn"] == false
    })?;
    user.shot("17-ctl-channel-after-reply")?;
    Ok(())
}

fn refused(user: &mut User<'_>) -> SandboxResult {
    let other_tenant = channel_link(TEAM_CHANNEL).replace(TENANT, OTHER_TENANT);
    for (url, words, name) in [
        (
            chat_link(OTHER_CHAT),
            "in a chat you're not in",
            "18-ctl-not-in-chat-dark",
        ),
        (other_tenant, NOT_SIGNED_IN, "19-ctl-other-tenant-dark"),
    ] {
        user.ask("theme dark")?;
        let ran = open_link(&user.socket, &url)?;
        ensure(ran.exit == Exit::Error && ran.err.contains(words), || {
            format!("{url}: exit {:?}, {}", ran.exit, ran.err)
        })?;
        let state = user.until("the window's notice", |state| {
            state["notice"].as_str().is_some_and(|notice| notice.contains(words))
        })?;
        ensure(state["channel"]["id"] == TEAM_CHANNEL, || {
            format!("what was shown changed: {state}")
        })?;
        user.shot(name)?;
        user.keys(&["enter"])?;
        user.until("Enter closed the notice", |state| state["notice"].is_null())?;
    }
    user.ask("theme light")?;
    Ok(())
}

fn malformed(user: &mut User<'_>) -> SandboxResult {
    let url = format!("https://teams.microsoft.com/l/message/{AB_CHAT}/not-a-message-id");
    let ran = open_link(&user.socket, &url)?;
    ensure(ran.exit == Exit::Ok && ran.err.contains(LINK_NOT_OPENED), || {
        format!("malformed: exit {:?}, {}", ran.exit, ran.err)
    })?;
    let state = user.state()?;
    ensure(
        state["channel"]["id"] == TEAM_CHANNEL && state["notice"].is_null(),
        || format!("a malformed link changed the window: {state}"),
    )?;
    user.shot("20-ctl-malformed")?;
    Ok(())
}
