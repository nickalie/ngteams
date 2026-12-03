//! `ngteamsctl`'s human-readable output: tables for rows (accounts, chats, messages, …), `key: value` lines for one
//! record, one line per event, and an error with an ambiguous chat's candidates.
//!
//! Times are local (`YYYY-MM-DD HH:MM` in tables, `HH:MM:SS` on event lines). A message's line breaks are shown as
//! ` ↵ `, so each message keeps to its row. A message's marks go before its text (`(system)`, `(policy: <notice>)`,
//! …); its attachments follow its text, each as `[<index>: <name>, <type>]`, then its links' previews, each as
//! `<<title> <url>>`, then its reactions as `{<kind>x<count>[*] …}` (`*`: the account gave it). A bot's name is
//! followed by `(bot)`, or by `(app)` where the app shows Teams' "App" mark. In a channel, a reply's text starts with
//! `(reply to <post>)`, a post's ends with its count of replies, and a post's subject comes before its text, after its
//! email's origin. Under a `messages` table, a line says when the channel was not synced and when nothing older is
//! stored. A `search` row gives its place and its source; under the table, a line says when the service's part is
//! missing. A `message` or `message_edited` event line names the chat by its id, then its title in parentheses, puts
//! `(bot)` after a bot's name, gives the text with the same marks and attachments as a row, and ends with `[me]` for
//! the account's own message and `[@me]` for one that mentions it. Any other control character is shown escaped
//! (`\u{1b}`), so text from the app never drives the terminal.
//! `--json` skips all of this ([`crate::cli`]): JSON escapes them itself.

use std::fmt::Write as _;
use std::io::{self, Write};

use chrono::{DateTime, Local};

mod people;
mod recap;
mod search;
mod shared;

pub use recap::{CUT, EMPTY, NO_FILES, NO_PARTS, NO_TRANSCRIPT, PART_UNREAD, SAVING, TEAMS_UNREAD, UNAVAILABLE};
pub use shared::{MORE_SHARED, NOTHING_SHARED, SHARED_CUT, older_shared};

use crate::protocol::{
    AccountRow, ActivityRow, AppStatus, AttachmentKind, AttachmentRow, AttendeeRow, CalendarRow, CallRow, CameraStats,
    ChatRow, CtlError, CtlEvent, Cut, EmailPerson, EmailRow, EventAction, EventAnswer, EventLine, EventRow,
    EventWritten, HistoryEnd, MemberRow, MessageRow, OutboxRow, OutboxState, OwnStatus, PersonRow, ReactionRow,
    Response, SavedFile, SyncReport, TeamRow, UiState, Unread, View, WindowState,
};

/// Print `response` for a person.
///
/// # Errors
/// The write's own error.
pub fn response(out: &mut dyn Write, response: &Response) -> io::Result<()> {
    out.write_all(text(response).as_bytes())
}

/// `response` as the lines printed for it (empty for a plain `done`), every control character in it escaped but the
/// line ends.
#[must_use]
pub fn text(response: &Response) -> String {
    shown(&unescaped(response), true)
}

fn unescaped(response: &Response) -> String {
    match response {
        Response::Hello(hello) => format!("ngteams {} (protocol {})\n", hello.app, hello.protocol),
        Response::Status(status) => app_status(status),
        Response::Accounts { accounts } => account_table(accounts),
        Response::Chats { chats } => chat_table(chats),
        Response::Messages {
            messages,
            synced,
            end,
            cut,
        } => {
            let mut text = message_table(messages);
            text.push_str(&read_notes(*synced, *end, *cut));
            text
        }
        Response::Teams { teams } => team_table(teams),
        Response::Search {
            messages,
            people,
            files,
            tab,
            service,
        } => search::search(messages, people, files, *tab, *service),
        Response::Unread(unread) => unread_table(unread),
        Response::Members { members } => member_table(members),
        Response::Activity { items } => activity_table(items),
        Response::UiState(state) => ui_state(state),
        Response::Dispatched { action } => format!("dispatched {action}\n"),
        Response::Actions { actions } => actions.iter().fold(String::new(), |mut text, action| {
            let _ = writeln!(text, "{action}");
            text
        }),
        Response::Subscribed | Response::Done => String::new(),
        Response::Outbox(row) => format!("{}\n", outbox(row)),
        Response::OwnStatus(status) => own_status(status),
        Response::Synced(report) => synced(report),
        Response::Calls { calls } => call_table(calls),
        Response::Call(call) => call_table(std::slice::from_ref(call)),
        Response::CameraStats { stats } => camera_stats(stats.as_ref()),
        Response::Calendar { events } => calendar_table(events),
        Response::CalendarEvent(event) => calendar_event(event),
        Response::EventWritten(written) => event_written(written),
        Response::Downloaded { files } => saved(files),
        Response::People { people } => people::people_table(people),
        Response::Person(card) => people::person_card(card),
        Response::Presence { people } => people::presence_table(people),
        Response::Recap(read) => recap::recap(read),
        Response::Transcript(read) => recap::transcripts(read),
        Response::Shared(read) => shared::shared(read),
    }
}

/// Tell an error answer on `err`: its code and message, and an ambiguous chat's or person's candidates.
///
/// # Errors
/// The write's own error.
pub fn error(err: &mut dyn Write, error: &CtlError) -> io::Result<()> {
    writeln!(err, "ngteamsctl: {}: {}", error.code, shown(&error.message, false))?;
    for candidate in &error.candidates {
        writeln!(
            err,
            "  {}  {}",
            shown(&candidate.id, false),
            shown(&candidate.title, false)
        )?;
    }
    Ok(())
}

/// Print the event kinds, one a line (`lagged`, the stream's own, left out).
///
/// # Errors
/// The write's own error.
pub fn kinds(out: &mut dyn Write) -> io::Result<()> {
    for kind in CtlEvent::KINDS.iter().filter(|kind| **kind != "lagged") {
        writeln!(out, "{kind}")?;
    }
    Ok(())
}

/// One event's line: its local time, account, kind and what it carries.
#[must_use]
pub fn event(line: &EventLine) -> String {
    let account = line.account.as_deref().unwrap_or("-");
    let detail = event_detail(&line.event);
    let head = format!("{} {account} {}", clock(line.at), line.event.kind());
    let line = if detail.is_empty() {
        head
    } else {
        format!("{head} {detail}")
    };
    shown(&line, false)
}

fn event_detail(event: &CtlEvent) -> String {
    match event {
        CtlEvent::MessageDeleted { chat, message }
        | CtlEvent::MessageEdited {
            chat,
            message,
            text: None,
            ..
        } => format!("{chat} {message}"),
        CtlEvent::MessageEdited {
            chat,
            message,
            sender,
            sender_name,
            text: Some(text),
            from_me,
            mentions_me,
            row,
            ..
        } => {
            let who = event_sender(sender.as_deref(), sender_name.as_deref(), row);
            let line = format!("{} {message} {who}: {}", chat_label(chat, row), row_text(text, row));
            with_flags(line, *from_me, *mentions_me)
        }
        CtlEvent::Reaction {
            chat,
            message,
            reactions,
        } => match reactions {
            Some(reactions) => format!("{chat} {message} {}", reaction_list(reactions)),
            None => format!("{chat} {message}"),
        },
        CtlEvent::Typing { chat, who, on } => {
            format!(
                "{chat} {} {}",
                who.as_deref().unwrap_or("?"),
                if *on { "on" } else { "off" }
            )
        }
        CtlEvent::Read { chat } | CtlEvent::ChatChanged { chat } => chat.clone(),
        CtlEvent::Unread { chat, count, total } => {
            format!("{} count={count} total={total}", chat.as_deref().unwrap_or("-"))
        }
        CtlEvent::Presence { mri, availability } => format!("{mri} {availability}"),
        CtlEvent::OwnStatus { availability } => availability.clone(),
        CtlEvent::Outbox(row) => outbox(row),
        _ => message_event(event)
            .or_else(|| call_event(event))
            .unwrap_or_else(|| app_event(event)),
    }
}

fn message_event(event: &CtlEvent) -> Option<String> {
    let CtlEvent::Message {
        chat,
        message,
        sender,
        sender_name,
        text,
        from_me,
        mentions_me,
        source,
        row,
        ..
    } = event
    else {
        return None;
    };
    let who = event_sender(sender.as_deref(), sender_name.as_deref(), row);
    let line = format!("{} {message} {who}: {}", chat_label(chat, row), row_text(text, row));
    let mut line = with_flags(line, *from_me, *mentions_me);
    match source {
        crate::protocol::MessageSource::Push => {}
        crate::protocol::MessageSource::CatchUp => line.push_str(" [catch-up]"),
        crate::protocol::MessageSource::Replay => line.push_str(" [replay]"),
    }
    Some(line)
}

/// A message event's sender: the name it carried, else its MRI, with `(bot)` after a bot's.
fn event_sender(sender: Option<&str>, sender_name: Option<&str>, row: &EventRow) -> String {
    let who = sender_name.or(sender).unwrap_or("?");
    if row.bot {
        format!("{who} (bot)")
    } else {
        who.to_owned()
    }
}

/// A message event's `line` with `[me]` for the account's own message and `[@me]` for one that mentions it.
fn with_flags(mut line: String, from_me: bool, mentions_me: bool) -> String {
    for (on, flag) in [(from_me, "[me]"), (mentions_me, "[@me]")] {
        if on {
            line.push(' ');
            line.push_str(flag);
        }
    }
    line
}

/// A message event's chat: its id, then its title in parentheses when the event names it.
fn chat_label(chat: &str, row: &EventRow) -> String {
    match &row.chat_title {
        Some(title) => format!("{chat} ({})", one_line(title)),
        None => chat.to_owned(),
    }
}

/// A message event's text with the marks, attachments and links of a `messages` row ([`message_text`]).
fn row_text(text: &str, row: &EventRow) -> String {
    message_text(&MessageRow {
        text: text.to_owned(),
        card: row.card,
        system: row.system,
        attachments: row.attachments.clone(),
        post: row.post.clone(),
        subject: row.subject.clone(),
        email: row.email.clone(),
        policy: row.policy.clone(),
        links: row.links.clone(),
        ..MessageRow::default()
    })
}

fn call_event(event: &CtlEvent) -> Option<String> {
    Some(match event {
        CtlEvent::IncomingCall {
            call,
            caller,
            caller_name,
            chat,
        } => {
            let who = caller_name.as_deref().unwrap_or(caller);
            format!(
                "{call} from {who}{}",
                chat.as_ref().map(|chat| format!(" in {chat}")).unwrap_or_default()
            )
        }
        CtlEvent::RingEnded { call, how } => format!("{call} {how}"),
        CtlEvent::Call { call, state, reason } => match reason {
            Some(reason) => format!("{call} {state} ({reason})"),
            None => format!("{call} {state}"),
        },
        CtlEvent::CallParticipants { call, joined, left } => {
            let mut line = call.clone();
            if !joined.is_empty() {
                let _ = write!(line, " joined: {}", people(joined));
            }
            if !left.is_empty() {
                let _ = write!(line, " left: {}", people(left));
            }
            line
        }
        CtlEvent::Lobby { call, waiting } => format!("{call} waiting: {}", people(waiting)),
        CtlEvent::Voicemail { call } => call.clone(),
        CtlEvent::CallWindow { open } => (if *open { "open" } else { "closed" }).to_owned(),
        CtlEvent::MeetingStarting {
            id,
            subject,
            minutes,
            joinable,
            ..
        } => format!(
            "{subject} in {minutes} min ({id}){}",
            if *joinable { " [joinable]" } else { "" }
        ),
        _ => return None,
    })
}

fn app_event(event: &CtlEvent) -> String {
    match event {
        CtlEvent::Connection { state } => format!("{state:?}").to_lowercase(),
        CtlEvent::CatchUpFailed { error } => error.clone(),
        CtlEvent::EngineFailed { during, error } => format!("{during}: {error}"),
        CtlEvent::Notification { title, chat } => match chat {
            Some(chat) => format!("{title} ({chat})"),
            None => title.clone(),
        },
        CtlEvent::Ui { state } => format!(
            "{} {} {} window={}{}",
            state.shown.as_deref().unwrap_or("-"),
            view(state.view),
            state.chat.as_deref().unwrap_or("-"),
            window(state.window),
            if state.call_window { " call-window" } else { "" }
        ),
        CtlEvent::Lagged => "events were dropped: the stream ends".to_owned(),
        _ => String::new(),
    }
}

fn people(people: &[PersonRow]) -> String {
    people
        .iter()
        .map(|person| person.name.clone().unwrap_or_else(|| person.mri.clone()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn reaction_list(reactions: &[ReactionRow]) -> String {
    reactions
        .iter()
        .map(|reaction| {
            let mine = if reaction.mine { "*" } else { "" };
            format!("{}x{}{mine}", reaction.reaction, reaction.count)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn app_status(status: &AppStatus) -> String {
    let mut text = format!("ngteams {}  window: {}\n", status.app, window(status.window));
    text.push_str(&account_table(&status.accounts));
    if let Some(call) = &status.call {
        let _ = writeln!(text, "call: {}", call_line(call));
    }
    text
}

fn account_table(accounts: &[AccountRow]) -> String {
    // the server's column only once an account is on an own server: Microsoft 365 alone reads as before
    let own = accounts.iter().any(|account| account.server.is_some());
    let rows = accounts.iter().map(|account| {
        let mut row = vec![
            format!("{}{}", account.index, if account.shown { "*" } else { "" }),
            account.upn.clone(),
            account.state.clone(),
            account.name.clone().unwrap_or_default(),
        ];
        if own {
            row.push(account.server.clone().unwrap_or_else(|| "Microsoft 365".to_owned()));
        }
        row
    });
    if own {
        table(&["#", "ACCOUNT", "STATE", "NAME", "SERVER"], rows)
    } else {
        table(&["#", "ACCOUNT", "STATE", "NAME"], rows)
    }
}

fn chat_table(chats: &[ChatRow]) -> String {
    let rows = chats.iter().map(|chat| {
        vec![
            chat.id.clone(),
            chat.unread.to_string(),
            chat.last_activity.map_or_else(|| "-".to_owned(), stamp),
            chat.chat_type.clone(),
            chat.title.clone(),
            one_line(chat.preview.as_deref().unwrap_or_default()),
        ]
    });
    table(&["ID", "UNREAD", "LAST", "TYPE", "TITLE", "PREVIEW"], rows)
}

fn message_table(messages: &[MessageRow]) -> String {
    let rows = messages.iter().map(|message| {
        vec![
            message.id.clone(),
            stamp(message.at),
            sender(message),
            message_text(message),
        ]
    });
    table(&["ID", "TIME", "FROM", "TEXT"], rows)
}

fn sender(message: &MessageRow) -> String {
    let who = message
        .sender_name
        .as_deref()
        .or(message.sender.as_deref())
        .unwrap_or("-");
    let mut who = who.to_owned();
    for (on, mark) in [
        (message.app, " (app)"),
        (message.bot && !message.app, " (bot)"),
        (message.from_me, " (me)"),
    ] {
        if on {
            who.push_str(mark);
        }
    }
    who
}

fn message_text(message: &MessageRow) -> String {
    let mut text = String::new();
    if let Some(post) = &message.post {
        let _ = write!(text, "(reply to {post}) ");
    }
    for (on, flag) in [
        (message.deleted, "(deleted) "),
        (message.edited, "(edited) "),
        (message.mentions_me, "(@me) "),
        (message.card, "(card) "),
        (message.system, "(system) "),
    ] {
        if on {
            text.push_str(flag);
        }
    }
    if let Some(policy) = &message.policy {
        let _ = write!(text, "(policy: {}) ", one_line(policy));
    }
    if let Some(email) = &message.email {
        let _ = write!(text, "({}) ", email_label(email));
    }
    if let Some(subject) = &message.subject {
        let _ = write!(text, "{} ↵ ", one_line(subject));
    }
    text.push_str(&one_line(&message.text));
    match message.replies {
        Some(1) => text.push_str(" (1 reply)"),
        Some(replies) if replies > 1 => {
            let _ = write!(text, " ({replies} replies)");
        }
        _ => {}
    }
    for attachment in &message.attachments {
        let _ = write!(text, " [{}]", attachment_label(attachment));
    }
    for link in &message.links {
        let _ = write!(text, " <{} {}>", one_line(&link.title), one_line(&link.url));
    }
    if !message.reactions.is_empty() {
        let _ = write!(text, " {{{}}}", reaction_list(&message.reactions));
    }
    text
}

/// An email post's origin: `email from <who> to <whom>`, the recipients not named counted.
fn email_label(email: &EmailRow) -> String {
    let mut label = "email".to_owned();
    if let Some(from) = &email.from {
        let _ = write!(label, " from {}", person_label(from));
    }
    let named: Vec<String> = email.to.iter().chain(&email.cc).map(person_label).collect();
    if !named.is_empty() {
        let _ = write!(label, " to {}", named.join(", "));
    }
    let more = usize::try_from(email.recipients)
        .unwrap_or(usize::MAX)
        .saturating_sub(named.len());
    if more > 0 {
        let _ = write!(label, " and {more} more");
    }
    one_line(&label)
}

fn person_label(person: &EmailPerson) -> String {
    match (&person.name, &person.address) {
        (Some(name), Some(address)) => format!("{name} <{address}>"),
        (Some(one), None) | (None, Some(one)) => one.clone(),
        (None, None) => "-".to_owned(),
    }
}

/// The lines under a `messages` or `thread` table: a channel sync that did not work, and why nothing older came.
fn read_notes(synced: Option<bool>, end: Option<HistoryEnd>, cut: Option<Cut>) -> String {
    let mut notes = String::new();
    if synced == Some(false) {
        notes.push_str("(the channel was not synced: these are the messages the store held)\n");
    }
    match end {
        Some(HistoryEnd::Beginning) => notes.push_str("(the first message: there is nothing older)\n"),
        Some(HistoryEnd::Store) => {
            notes.push_str("(the store holds no older message: the service can hold more)\n");
        }
        Some(HistoryEnd::Since) => notes.push_str("(older messages arrived before --since)\n"),
        None => {}
    }
    match cut {
        Some(Cut::Limit) => notes.push_str("(the limit cut the answer: --before <last id> gives older messages)\n"),
        Some(Cut::Line) => notes.push_str("(the line was full: --before <last id> gives older messages)\n"),
        None => {}
    }
    notes
}

/// The teams, each with its channels under it: a channel's id, its type, and `<team> > <channel>`.
fn team_table(teams: &[TeamRow]) -> String {
    let rows = teams.iter().flat_map(|team| {
        let head = vec![
            team.id.clone(),
            if team.archived { "team, archived" } else { "team" }.to_owned(),
            team.name.clone(),
        ];
        std::iter::once(head).chain(team.channels.iter().map(|channel| {
            let mut kind = channel.channel_type.clone();
            for (on, flag) in [
                (channel.general, ", general"),
                (channel.hidden, ", hidden"),
                (channel.archived, ", archived"),
            ] {
                if on {
                    kind.push_str(flag);
                }
            }
            vec![channel.id.clone(), kind, format!("  {}", channel.title)]
        }))
    });
    table(&["ID", "TYPE", "NAME"], rows)
}

/// An attachment as a message's row lists it: `1: report.pdf, pdf`.
fn attachment_label(attachment: &AttachmentRow) -> String {
    let mut label = format!("{}: {}", attachment.index, one_line(&attachment.name));
    let kind = match attachment.kind {
        AttachmentKind::File => attachment.file_type.as_deref().unwrap_or("file"),
        AttachmentKind::Picture => "picture",
    };
    let _ = write!(label, ", {kind}");
    label
}

/// A line for each file that a download saved.
fn saved(files: &[SavedFile]) -> String {
    files.iter().fold(String::new(), |mut text, file| {
        let _ = writeln!(text, "saved {} ({} bytes)", one_line(&file.path), file.size);
        text
    })
}

fn unread_table(unread: &Unread) -> String {
    let rows = unread
        .chats
        .iter()
        .map(|chat| vec![chat.count.to_string(), chat.chat.clone(), chat.title.clone()]);
    format!("total: {}\n{}", unread.total, table(&["COUNT", "CHAT", "TITLE"], rows))
}

fn member_table(members: &[MemberRow]) -> String {
    let rows = members.iter().map(|member| {
        vec![
            member.mri.clone(),
            member.role.clone().unwrap_or_default(),
            member.name.clone().unwrap_or_default(),
        ]
    });
    table(&["MRI", "ROLE", "NAME"], rows)
}

fn activity_table(items: &[ActivityRow]) -> String {
    let rows = items.iter().map(|item| {
        vec![
            item.id.clone(),
            if item.read { "" } else { "unread" }.to_owned(),
            stamp(item.at),
            item.kind.clone(),
            one_line(&item.title),
            item.place.clone().unwrap_or_default(),
            one_line(item.preview.as_deref().unwrap_or_default()),
        ]
    });
    table(&["ID", "STATE", "TIME", "KIND", "TITLE", "PLACE", "PREVIEW"], rows)
}

fn ui_state(state: &UiState) -> String {
    record(&[
        ("account", state.shown.clone().unwrap_or_else(|| "-".to_owned())),
        ("view", view(state.view).to_owned()),
        ("list", if state.activity { "activity" } else { "chats" }.to_owned()),
        ("chat", state.chat.clone().unwrap_or_else(|| "-".to_owned())),
        ("title", state.chat_title.clone().unwrap_or_else(|| "-".to_owned())),
        ("window", window(state.window).to_owned()),
        (
            "call window",
            if state.call_window { "open" } else { "closed" }.to_owned(),
        ),
    ])
}

fn outbox(row: &OutboxRow) -> String {
    let mut line = format!(
        "#{} {} {} {}",
        row.id,
        row.write,
        row.chat.as_deref().unwrap_or("-"),
        outbox_state(row.state)
    );
    if let Some(message) = &row.message {
        let _ = write!(line, " {message}");
    }
    if let Some(error) = &row.error {
        let _ = write!(line, " ({error})");
    }
    line
}

fn outbox_state(state: OutboxState) -> &'static str {
    match state {
        OutboxState::Queued => "queued",
        OutboxState::Sent => "sent",
        OutboxState::Failed => "failed",
        OutboxState::Unknown => "unknown",
    }
}

fn own_status(status: &OwnStatus) -> String {
    record(&[
        ("reported", status.reported.clone()),
        ("manual", format!("{:?}", status.manual).to_lowercase()),
    ])
}

fn synced(report: &SyncReport) -> String {
    record(&[
        ("conversations", report.conversations.to_string()),
        ("messages", report.messages.to_string()),
        ("failed", report.failed.to_string()),
        ("unreadable", report.unreadable.to_string()),
        ("caught up", if report.caught_up { "yes" } else { "no" }.to_owned()),
    ])
}

fn call_table(calls: &[CallRow]) -> String {
    let rows = calls.iter().map(|call| {
        vec![
            call.id.clone(),
            call.account.clone(),
            call.chat.clone().unwrap_or_else(|| "-".to_owned()),
            call_state(call),
        ]
    });
    table(&["ID", "ACCOUNT", "CHAT", "STATE"], rows)
}

/// Said when no camera ran for a window in a call.
pub const NO_CAMERA_STATS: &str = "no camera timings yet: they come 10 s after the camera is on in a call\n";

fn camera_stats(stats: Option<&CameraStats>) -> String {
    let Some(stats) = stats else {
        return NO_CAMERA_STATS.to_owned();
    };
    let mut text = format!(
        "window {:.1} s, {:.1} s ago: {} frames, {} dropped, {} adapted\n",
        thousandths(stats.window_ms),
        thousandths(stats.age_ms),
        stats.frames,
        stats.dropped,
        stats.adapted
    );
    let micros = |value: u64| format!("{:.2}", thousandths(value));
    let rows = stats.stages.iter().map(|stage| {
        vec![
            stage.stage.clone(),
            stage.count.to_string(),
            micros(stage.mean_us),
            micros(stage.p95_us),
            micros(stage.max_us),
        ]
    });
    text.push_str(&table(&["STAGE", "COUNT", "MEAN MS", "P95 MS", "MAX MS"], rows));
    if !stats.cpu.is_empty() {
        let rows = stats
            .cpu
            .iter()
            .map(|cpu| vec![cpu.threads.clone(), format!("{}%", cpu.percent)]);
        text.push_str(&table(&["THREADS", "CPU"], rows));
    }
    text
}

/// `value` in units of a thousandth: ms as s, µs as ms.
#[expect(clippy::cast_precision_loss, reason = "a time far below 2^52")]
fn thousandths(value: u64) -> f64 {
    value as f64 / 1000.0
}

fn call_line(call: &CallRow) -> String {
    format!(
        "{} on {} {}{}",
        call.id,
        call.account,
        call.chat
            .as_deref()
            .map(|chat| format!("in {chat} "))
            .unwrap_or_default(),
        call_state(call)
    )
}

fn call_state(call: &CallRow) -> String {
    let mut state = call.state.clone();
    if call.ringing {
        let caller = call.caller.as_deref().unwrap_or("?");
        let _ = write!(state, " (ringing from {caller})");
    }
    for (on, flag) in [(call.muted, " muted"), (call.camera, " camera")] {
        if on {
            state.push_str(flag);
        }
    }
    state
}

fn calendar_table(events: &[CalendarRow]) -> String {
    let rows = events.iter().map(|event| {
        vec![
            event.id.clone(),
            stamp(event.start),
            stamp(event.end),
            calendar_flags(event),
            event.organizer.clone().unwrap_or_else(|| "-".to_owned()),
            one_line(&event.subject),
            one_line(event.location.as_deref().unwrap_or_default()),
        ]
    });
    table(
        &["ID", "START", "END", "FLAGS", "ORGANIZER", "SUBJECT", "LOCATION"],
        rows,
    )
}

/// One event: its row's fields, then what `calendar show` read whole (each when there is one), each attendee on a line
/// of its own, and its text below, its line breaks kept.
fn calendar_event(event: &CalendarRow) -> String {
    let organizer = who(event.organizer.as_deref(), event.organizer_address.as_deref());
    let mut fields = vec![
        ("id", event.id.clone()),
        ("subject", event.subject.clone()),
        ("start", stamp(event.start)),
        ("end", stamp(event.end)),
        ("flags", calendar_flags(event)),
        ("location", event.location.clone().unwrap_or_else(|| "-".to_owned())),
        ("organizer", organizer),
    ];
    let detail = [
        ("response", event.response.map(|answer| answer_words(answer).to_owned())),
        ("recurrence", event.recurrence.clone()),
        ("series", event.series.clone()),
        ("join", event.join_url.clone()),
    ];
    fields.extend(detail.into_iter().filter_map(|(key, value)| Some((key, value?))));
    fields.extend(
        event
            .attendees
            .iter()
            .map(|attendee| ("attendee", attendee_line(attendee))),
    );
    let mut text = record(&fields);
    if let Some(body) = event.body.as_deref().map(str::trim).filter(|body| !body.is_empty()) {
        let _ = writeln!(text, "\n{}", shown(body, true));
    }
    text
}

/// A calendar write's answer: what it did and the event's id, then a new event's fields as `calendar show` gives them.
fn event_written(written: &EventWritten) -> String {
    let action = match written.action {
        EventAction::Accepted => "accepted",
        EventAction::Tentative => "tentative",
        EventAction::Declined => "declined",
        EventAction::Created => "created",
        EventAction::Cancelled => "cancelled",
        EventAction::Deleted => "deleted",
        EventAction::ReminderOn => "reminder on",
        EventAction::ReminderOff => "reminder off",
        EventAction::MeetingStartedOn => "meeting started notification on",
        EventAction::MeetingStartedOff => "meeting started notification off",
    };
    let mut text = match &written.id {
        Some(id) => format!("{action} {}\n", shown(id, false)),
        None => format!("{action}\n"),
    };
    if let Some(event) = &written.event {
        text.push_str(&calendar_event(event));
    }
    text
}

/// A person as `calendar show` names them: `Name <address>`, or the one of the two it has.
fn who(name: Option<&str>, address: Option<&str>) -> String {
    match (name, address) {
        (Some(name), Some(address)) if name != address => format!("{name} <{address}>"),
        (Some(who), _) | (None, Some(who)) => who.to_owned(),
        (None, None) => "-".to_owned(),
    }
}

/// An attendee as `calendar show` lists them: `Name <address>`, then optional and their answer when known.
fn attendee_line(attendee: &AttendeeRow) -> String {
    let who = who(attendee.name.as_deref(), attendee.address.as_deref());
    let notes: Vec<&str> = [
        attendee.optional.then_some("optional"),
        attendee.response.map(answer_words),
    ]
    .into_iter()
    .flatten()
    .collect();
    if notes.is_empty() {
        who
    } else {
        format!("{who} ({})", notes.join(", "))
    }
}

fn answer_words(answer: EventAnswer) -> &'static str {
    match answer {
        EventAnswer::Organizer => "organizer",
        EventAnswer::Accepted => "accepted",
        EventAnswer::Tentative => "tentative",
        EventAnswer::Declined => "declined",
        EventAnswer::NotResponded => "not responded",
    }
}

fn calendar_flags(event: &CalendarRow) -> String {
    let flags: Vec<&str> = [
        (event.all_day, "all-day"),
        (event.cancelled, "cancelled"),
        (event.online, "online"),
        (event.joinable, "joinable"),
    ]
    .into_iter()
    .filter_map(|(on, flag)| on.then_some(flag))
    .collect();
    if flags.is_empty() {
        "-".to_owned()
    } else {
        flags.join(",")
    }
}

fn view(view: View) -> &'static str {
    match view {
        View::Chat => "chat",
        View::Channel => "channel",
        View::Calendar => "calendar",
        View::Settings => "settings",
        View::Teams => "teams",
        View::Search => "search",
        View::Other => "other",
    }
}

fn window(state: WindowState) -> &'static str {
    match state {
        WindowState::Shown => "shown",
        WindowState::Tray => "tray",
        WindowState::Closed => "closed",
    }
}

/// Rows under a header, each column as wide as its widest cell, the last one unpadded.
fn table(header: &[&str], rows: impl Iterator<Item = Vec<String>>) -> String {
    let mut cells: Vec<Vec<String>> = vec![header.iter().map(|cell| (*cell).to_owned()).collect()];
    // escaped before measuring, so a cell's control characters neither act nor break the columns
    cells.extend(rows.map(|row| row.iter().map(|cell| shown(cell, false)).collect()));
    let mut widths = vec![0; header.len()];
    for row in &cells {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut text = String::new();
    for row in &cells {
        let last = row.len().saturating_sub(1);
        for (column, cell) in row.iter().enumerate() {
            if column == last {
                text.push_str(cell);
            } else {
                let pad = widths[column].saturating_sub(cell.chars().count());
                let _ = write!(text, "{cell}{}  ", " ".repeat(pad));
            }
        }
        text.truncate(text.trim_end_matches(' ').len());
        text.push('\n');
    }
    text
}

/// `key: value` lines, the values aligned.
fn record(fields: &[(&str, String)]) -> String {
    let width = fields.iter().map(|(key, _)| key.len()).max().unwrap_or(0);
    fields.iter().fold(String::new(), |mut text, (key, value)| {
        let _ = writeln!(text, "{key}:{} {}", " ".repeat(width - key.len()), shown(value, false));
        text
    })
}

/// `text` with its control characters (C0, DEL and C1: a terminal acts on them, `ESC[2J` clears the screen)
/// escaped as Rust writes them (`\u{1b}`, `\t`), line ends too unless `keep_lines`: what the app reports comes from
/// other people's messages and names.
fn shown(text: &str, keep_lines: bool) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut shown, c| {
        if c.is_control() && !(keep_lines && c == '\n') {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
        shown
    })
}

/// A message's text on one line: its line breaks as ` ↵ `.
fn one_line(text: &str) -> String {
    text.trim_end().lines().collect::<Vec<_>>().join(" ↵ ")
}

fn local(ms: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp_millis(ms).map(|time| time.with_timezone(&Local))
}

/// A table's time: `YYYY-MM-DD HH:MM`, local.
fn stamp(ms: i64) -> String {
    local(ms).map_or_else(|| ms.to_string(), |time| time.format("%Y-%m-%d %H:%M").to_string())
}

/// An event line's time: `HH:MM:SS`, local.
fn clock(ms: i64) -> String {
    local(ms).map_or_else(|| ms.to_string(), |time| time.format("%H:%M:%S").to_string())
}
