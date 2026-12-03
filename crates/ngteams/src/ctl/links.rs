//! `open-link`: a Teams link opened as the app opens it, what a second launch hands over ([`crate::handoff`]) and what
//! the app opens itself when it starts with one.
//!
//! - **A meeting's join link** (`msteams:/l/meetup-join/…`, or `https://teams.microsoft.com/l/meetup-join/…`, the
//!   form a browser hands the desktop): its meeting's pre-join opened in the call window, as the calendar's Join opens
//!   it ([`calls::show_prejoin`]); nothing goes out until the user joins there. The meeting's chat is the link's; its
//!   organizer and title are read from that chat's thread ([`Core::meeting`]), the organizer otherwise taken from the
//!   link's `context`. A link that names neither is [`ErrorCode::NoMeeting`]. It answers `done`.
//! - **A chat's, a channel's or a message's link** ([`TeamsLink`], the forms Teams' "Copy link" gives): the chat, the
//!   channel, or the message in its chat or its channel's thread opened as a click on a search hit opens it, that
//!   account shown. The account is the one `--account` names; else the first of the accounts of the link's tenant
//!   (every account when the link names none), the one shown first, whose store has the chat or whose teams list
//!   the channel. A chat no account has is looked for again, for a few seconds, while an account's first catch-up
//!   hasn't come. A tenant no account here has is [`ErrorCode::UnknownAccount`], an account of it whose engine stopped
//!   [`ErrorCode::Stopped`]; the window shows that error in a dialog ([`link_notice`]). When no account sees it, the
//!   window says why in the same dialog, with Teams' words for a chat, the client's own for a channel, and it is
//!   [`ErrorCode::UnknownChat`]. It answers `done`.
//! - **Any other link**: the window shown, and the link logged as unrecognised by its shape alone (its scheme), never
//!   its text. It answers with what the window shows, as `activate` does.
//!
//! A meeting's account is the one `--account` names, otherwise the one the window shows. A join while a call is up,
//! rings or is being set up is refused ([`ErrorCode::Busy`]), as the calendar's Join refuses it; the read-only mode
//! joins nothing ([`ErrorCode::RefusedReadOnly`]); an app that shows no calls answers [`ErrorCode::NoCalling`]. The
//! link is never opened in the browser: the desktop hands it here, and would hand it back.

use std::future::Future;
use std::time::Duration;

use gpui::{App, AsyncApp, BackgroundExecutor, Entity, WeakEntity};
use teams_ctl::protocol::{CALENDAR_ANSWER, CtlError, ErrorCode, Request, Response};
use teams_proto::{LinkTarget, MeetingInfo, TeamsLink, join_url_chat, join_url_meeting};
use teams_ui::calls::{self as ui_calls, MeetingToJoin};
use teams_ui::search::HitTarget;
use teams_ui::{Core, Desktop, link_notice};

use super::address::{self, Addressed, engine_error};
use super::calls::{self, Fallback, Target};
use super::dispatch::alive;
use super::ui;
use super::writes::within;
use crate::app::Running;

/// What a meeting's pre-join is titled when its chat's thread names no title (as the meeting chat's Join titles it).
const UNTITLED: &str = "Meeting";

/// What a link opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// A meeting's join link: its chat, and the organizer its `context` names, when it names one.
    Meeting { chat: String, meeting: Option<MeetingInfo> },
    /// A chat's, a channel's or a message's link.
    Teams(TeamsLink),
    /// Anything else.
    Other,
}

impl Link {
    /// `url` read (see the module docs).
    #[must_use]
    pub fn of(url: &str) -> Self {
        let url = url.trim();
        let meeting = has_prefix(url, "msteams:") || has_prefix(url, "https://teams.microsoft.com/");
        match join_url_chat(url).filter(|_| meeting) {
            Some(chat) => Self::Meeting {
                chat,
                meeting: join_url_meeting(url),
            },
            None => TeamsLink::read(url).map_or(Self::Other, Self::Teams),
        }
    }
}

/// Whether `text` starts with `prefix`, in any case.
fn has_prefix(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Whether `request` is `open-link`.
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(request, Request::OpenLink { .. })
}

/// `request`, an `open-link`, answered for `account` (see the module docs).
///
/// # Errors
/// The account isn't one, the app shows no calls or is read-only, the link names no meeting the app joins, the chat's
/// thread wasn't read in time, a call is up or rings, or the app is quitting.
pub async fn answer(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    request: &Request,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let Request::OpenLink { url } = request else {
        return Err(CtlError::new(ErrorCode::BadRequest, "not open-link"));
    };
    match Link::of(url) {
        Link::Meeting { chat, meeting } => {
            let target = cx.update(|cx| calls::target(&alive(running, cx)?, account, Fallback::Shown, cx))?;
            let executor = cx.background_executor().clone();
            let late = format!("the meeting wasn't read in {}s", CALENDAR_ANSWER.as_secs());
            let to_join = within(CALENDAR_ANSWER, &late, to_join(&target, chat, meeting), &executor).await?;
            cx.update(|cx| prejoin(&target, to_join, cx))?;
            Ok(Response::Done)
        }
        Link::Teams(link) => open_teams_link(running, account, link, cx).await,
        Link::Other => cx.update(|cx| {
            let running = alive(running, cx)?;
            log::info!("an unrecognised {} link was opened: the window is shown", scheme(url));
            let desktop = running.read(cx).desktop().clone();
            desktop.update(cx, Desktop::show);
            Ok(Response::UiState(ui::ui_state(running.read(cx), cx)))
        }),
    }
}

/// `link` opened in the first account that sees what it names (see the module docs).
async fn open_teams_link(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    link: TeamsLink,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let accounts = cx.update(|cx| {
        let running = alive(running, cx)?;
        let accounts = link_accounts(running.read(cx), account, link.tenant.as_deref(), cx);
        if let Err(error) = &accounts {
            notice_shown(&running, error, cx);
        }
        accounts
    })?;
    let executor = cx.background_executor().clone();
    let late = format!("the link's chat wasn't read in {}s", CALENDAR_ANSWER.as_secs());
    let found = within(
        CALENDAR_ANSWER,
        &late,
        looked_for(running, &accounts, &link.target, cx),
        &executor,
    )
    .await?;
    cx.update(|cx| {
        let desktop = alive(running, cx)?.read(cx).desktop().clone();
        let Some((addressed, opened)) = found else {
            let words = not_seen(&link.target);
            if let Some(shown) = accounts.first() {
                desktop.update(cx, |desktop, cx| desktop.link_notice_of(&shown.mri, words.into(), cx));
            }
            log::info!("a Teams link names what no account here sees: the window says so");
            return Err(CtlError::new(ErrorCode::UnknownChat, words));
        };
        desktop.update(cx, |desktop, cx| match opened {
            Opened::Chat(chat) => desktop.open_chat_of(&addressed.mri, chat, cx),
            Opened::Channel(channel) => desktop.open_channel_of(&addressed.mri, channel, cx),
            Opened::Message(target) => desktop.open_message_of(&addressed.mri, target, cx),
        });
        Ok(Response::Done)
    })
}

/// The accounts that may open a link of `tenant`: the one `named`; else those of the tenant (every one without it,
/// and one whose tenant isn't known), the one the window shows first.
///
/// # Errors
/// No account is the one named or of the tenant ([`ErrorCode::UnknownAccount`]), or each one's engine stopped.
fn link_accounts(
    running: &Running,
    named: Option<&str>,
    tenant: Option<&str>,
    cx: &App,
) -> Result<Vec<Addressed>, CtlError> {
    if named.is_some() {
        return Ok(vec![address::account(running, named, cx)?]);
    }
    let (shown, _, _) = address::known(running, None, cx)?;
    let mut keys: Vec<&String> = running
        .bridges()
        .iter()
        .map(|(mri, _, _)| mri)
        .filter(|mri| tenant.is_none_or(|tenant| running.tenant_of(mri).is_none_or(|its| its == tenant)))
        .collect();
    keys.sort_by_key(|mri| *mri != shown);
    let Some(first) = keys.first() else {
        return Err(CtlError::new(
            ErrorCode::UnknownAccount,
            "the link is of an organization that no account here is signed in to: add that account first",
        ));
    };
    let first = address::account(running, Some(first.as_str()), cx);
    let mut accounts: Vec<Addressed> = keys
        .iter()
        .filter_map(|mri| address::account(running, Some(mri.as_str()), cx).ok())
        .collect();
    if accounts.is_empty() {
        accounts.push(first?);
    }
    Ok(accounts)
}

/// `error`, why a link has no account to open in, said in a dialog over the account the window shows.
fn notice_shown(running: &Entity<Running>, error: &CtlError, cx: &mut App) {
    let running = running.read(cx);
    let Ok((shown, _, _)) = address::known(running, None, cx) else {
        return;
    };
    let (shown, desktop) = (shown.clone(), running.desktop().clone());
    let words = error.message.clone();
    log::info!("a Teams link has no account here to open in: the window says so");
    desktop.update(cx, |desktop, cx| desktop.link_notice_of(&shown, words.into(), cx));
}

/// How often, and how long between, a chat no account has is looked for again while an account's first catch-up
/// hasn't come: 10 s in all.
const FIRST_CATCH_UP: (usize, Duration) = (50, Duration::from_millis(200));

/// [`seen_by`], asked again for a chat while one of `accounts` has had no catch-up yet ([`FIRST_CATCH_UP`]).
async fn looked_for<'a>(
    running: &WeakEntity<Running>,
    accounts: &'a [Addressed],
    target: &LinkTarget,
    cx: &mut AsyncApp,
) -> Result<Option<(&'a Addressed, Opened)>, CtlError> {
    let executor = cx.background_executor().clone();
    if is_channel(target) {
        return seen_by(accounts, target, &executor).await;
    }
    let waiting = || cx.update(|cx| alive(running, cx).map(|running| catching_up(running.read(cx), accounts, cx)));
    looked_again(
        waiting,
        || seen_by(accounts, target, &executor),
        || executor.timer(FIRST_CATCH_UP.1),
    )
    .await
}

/// `look`, done again after `pause` while `waiting` was true before it, [`FIRST_CATCH_UP`]`.0` times at most.
async fn looked_again<T, Look, Pause>(
    mut waiting: impl FnMut() -> Result<bool, CtlError>,
    mut look: impl FnMut() -> Look,
    mut pause: impl FnMut() -> Pause,
) -> Result<Option<T>, CtlError>
where
    Look: Future<Output = Result<Option<T>, CtlError>>,
    Pause: Future,
{
    let tries = FIRST_CATCH_UP.0;
    for attempt in 1..=tries {
        // read before the look: a catch-up that ends during the look then gets one more look
        let was_waiting = waiting()?;
        let found = look().await?;
        if found.is_some() || !was_waiting || attempt == tries {
            return Ok(found);
        }
        pause().await;
    }
    Ok(None)
}

/// Whether one of `accounts` has had no catch-up since the app started: its store may still lack a chat.
fn catching_up(running: &Running, accounts: &[Addressed], cx: &App) -> bool {
    running.bridges().iter().any(|(mri, _, bridge)| {
        accounts.iter().any(|addressed| &addressed.mri == mri)
            && bridge.read(cx).models().status.read(cx).catch_ups == 0
    })
}

/// What a link opens in the window.
enum Opened {
    Chat(String),
    Channel(String),
    Message(HitTarget),
}

/// The first of `accounts` that sees what `target` names, and what it opens there.
async fn seen_by<'a>(
    accounts: &'a [Addressed],
    target: &LinkTarget,
    executor: &BackgroundExecutor,
) -> Result<Option<(&'a Addressed, Opened)>, CtlError> {
    for addressed in accounts {
        if let Some(opened) = sees(&*addressed.core, target, executor).await? {
            return Ok(Some((addressed, opened)));
        }
    }
    Ok(None)
}

/// What `target` opens for the account of `core`, when it sees it: a chat its store has, a channel its teams list
/// (any channel when the teams are still not read after [`TEAMS_READ`]), a message in either.
async fn sees(core: &dyn Core, target: &LinkTarget, executor: &BackgroundExecutor) -> Result<Option<Opened>, CtlError> {
    match target {
        LinkTarget::Chat { chat } => Ok(has_chat(core, chat).await?.then(|| Opened::Chat(chat.clone()))),
        LinkTarget::Channel { channel } => Ok(has_channel(core, channel, executor)
            .await?
            .then(|| Opened::Channel(channel.clone()))),
        LinkTarget::Message {
            conversation,
            message,
            post,
            created,
        } => {
            let seen = if teams_proto::is_team_thread_id(conversation) {
                has_channel(core, conversation, executor).await?
            } else {
                has_chat(core, conversation).await?
            };
            if !seen {
                return Ok(None);
            }
            let stored = core
                .message(conversation.clone(), message.clone())
                .await
                .map_err(|error| engine_error(&error))?;
            let arrival_time = stored
                .map(|stored| stored.arrival_time)
                .or(*created)
                .or_else(|| message.parse().ok())
                .unwrap_or_default();
            Ok(Some(Opened::Message(HitTarget {
                conversation: conversation.clone(),
                message: message.clone(),
                arrival_time,
                thread: post.clone(),
            })))
        }
    }
}

async fn has_chat(core: &dyn Core, chat: &str) -> Result<bool, CtlError> {
    let stored = core
        .conversation(chat.to_owned())
        .await
        .map_err(|error| engine_error(&error))?;
    Ok(stored.is_some())
}

/// How often, and how long between, a link looks for the account's first read of its teams, which [`Core::teams`]
/// starts: 10 s in all.
const TEAMS_READ: (usize, Duration) = (50, Duration::from_millis(200));

async fn has_channel(core: &dyn Core, channel: &str, executor: &BackgroundExecutor) -> Result<bool, CtlError> {
    let (tries, between) = TEAMS_READ;
    let mut teams = None;
    for tried in 1..=tries {
        teams = core.teams().await.map_err(|error| engine_error(&error))?;
        if teams.is_some() || tried == tries {
            break;
        }
        executor.timer(between).await;
    }
    Ok(teams.is_none_or(|teams| {
        teams
            .iter()
            .any(|team| team.channels.iter().any(|its| its.id == channel))
    }))
}

/// What the window says when no account sees what `target` names.
fn not_seen(target: &LinkTarget) -> &'static str {
    if is_channel(target) {
        link_notice::NOT_IN_CHANNEL
    } else {
        link_notice::NOT_IN_CHAT
    }
}

/// Whether `target` is a channel, or a message in one.
fn is_channel(target: &LinkTarget) -> bool {
    match target {
        LinkTarget::Chat { .. } => false,
        LinkTarget::Channel { .. } => true,
        LinkTarget::Message { conversation, .. } => teams_proto::is_team_thread_id(conversation),
    }
}

/// `url`'s shape as the log names it: its scheme when it has a usual one, never more of it.
fn scheme(url: &str) -> &'static str {
    let url = url.trim();
    ["msteams", "https", "http"]
        .into_iter()
        .find(|scheme| url.len() > scheme.len() && has_prefix(url, scheme) && url[scheme.len()..].starts_with(':'))
        .unwrap_or("other")
}

/// The meeting of `chat` as the pre-join needs it: its organizer and title read from the chat's thread, the organizer
/// otherwise the link's (`meeting`).
async fn to_join(target: &Target, chat: String, meeting: Option<MeetingInfo>) -> Result<MeetingToJoin, CtlError> {
    let core = &*target.account.core;
    if core.read_only() {
        return Err(CtlError::new(
            ErrorCode::RefusedReadOnly,
            "the read-only mode joins no meeting",
        ));
    }
    let (meeting, title) = match (core.meeting(chat.clone()).await, meeting) {
        (Ok(Some(details)), _) => (details.meeting, details.title),
        // the link's own organizer still opens it: a thread the account can't read is its meeting's to tell
        (Ok(None) | Err(_), Some(meeting)) => (meeting, None),
        (Ok(None), None) => {
            return Err(CtlError::new(
                ErrorCode::NoMeeting,
                "the link names no Teams meeting the app can join",
            ));
        }
        (Err(error), None) => return Err(engine_error(&error)),
    };
    Ok(MeetingToJoin::Chat {
        chat,
        meeting,
        title: title
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| UNTITLED.to_owned()),
        post: None,
    })
}

/// `to_join`'s pre-join opened on `target`'s calls, as the calendar's Join opens it.
fn prejoin(target: &Target, to_join: MeetingToJoin, cx: &mut App) -> Result<(), CtlError> {
    let busy_elsewhere = target.accounts.read(cx).busy_elsewhere(&target.account.mri, cx);
    if !ui_calls::show_prejoin(&target.calls, &target.trace, to_join, busy_elsewhere, cx) {
        return Err(calls::refusal(target.calls.read(cx).refused()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/support/ctl_links.rs"]
mod tests;
