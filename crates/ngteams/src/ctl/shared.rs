//! `shared`: what a chat's or a channel's Shared tab lists, through the addressed account's [`Core`] as the tab reads
//! it. Nothing here builds a request, and it is a read, so the read-only mode serves it too.
//!
//! - **The chat**: named as `messages` names it ([`address::conversation`]): a chat, or a channel. A name that no chat
//!   or channel has is [`ErrorCode::UnknownChat`].
//! - **The items**: what the chat's stored messages shared ([`stored_messages`], [`shared_items`]), the newest first,
//!   as the tab lists them. A channel's are the store's: `messages` on the channel syncs it. `pick` and `search`
//!   keep what the tab's pills and keyword box keep ([`filtered`]), `since` and `until` a time window, `limit` the
//!   newest of them ([`SHARED_ROWS`] by default, [`MAX_SHARED_ROWS`] at most).
//! - **A page's end**: a cut answer ends before the items of the first time that it leaves out ([`whole`]), so
//!   `--until` its last row's time gives the next page and skips nothing.
//! - **A file's row** names its message and its index among the attachments of the message, as `download` numbers
//!   them: the message's files come first, in their order ([`chat_view::files_of`]).
//! - **Who shared**: each sender's name from the engine ([`Core::person`]), as the tab names them, those it gave
//!   within [`SHARED_NAMES`]; else the name that the message carried.
//! - **The line's cap**: the answer keeps the rows that fit on one line of at most [`MAX_LINE`] bytes, and says that
//!   it was `cut`.
//!
//! A chat that shared nothing answers no items: that is an answer, not an error. It answers within [`SHARED_ANSWER`].

use std::collections::HashMap;
use std::pin::pin;

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;
use gpui::{AsyncApp, BackgroundExecutor, WeakEntity};
use teams_ctl::codec::{self, MAX_LINE};
use teams_ctl::protocol::{
    CtlError, Cut, ErrorCode, MAX_SHARED_ROWS, Outcome, Request, Response, ResponseLine, SHARED_ANSWER, SHARED_NAMES,
    SHARED_ROWS, Shared, SharedKind as RowKind, SharedPick, SharedRow,
};
use teams_store::Message;
use teams_ui::Core;
use teams_ui::chat_view;
use teams_ui::recap::{SharedFilter, SharedItem, SharedKind, filtered, shared_items};
use teams_ui::shared_view::stored_messages;

use super::address;
use super::dispatch::alive;
use super::download::file_type;
use super::reads::Window;
use super::writes::{before, within};
use crate::app::Running;

/// Whether `request` is `shared`.
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(request, Request::Shared { .. })
}

/// What a `shared` request keeps.
#[derive(Clone, Copy, Debug)]
struct Ask<'a> {
    pick: SharedPick,
    search: Option<&'a str>,
    limit: usize,
    window: Window,
}

/// `request`, a `shared` read, answered for `account` (see the module docs).
///
/// # Errors
/// The account isn't one, the chat isn't found or is named by several, the engine stopped, or the read took longer
/// than [`SHARED_ANSWER`].
pub async fn answer(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    request: &Request,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let Request::Shared {
        chat,
        pick,
        search,
        limit,
        since,
        until,
    } = request
    else {
        return Err(CtlError::new(ErrorCode::BadRequest, "not a shared read"));
    };
    let core = cx.update(|cx| {
        let running = alive(running, cx)?;
        Ok::<_, CtlError>(address::account(running.read(cx), account, cx)?.core)
    })?;
    let ask = Ask {
        pick: *pick,
        search: search.as_deref(),
        limit: super::reads::count(*limit, SHARED_ROWS as usize, MAX_SHARED_ROWS as usize),
        window: Window::new(*since, *until),
    };
    let executor = cx.background_executor().clone();
    let late = format!("the shared items weren't read in {}s", SHARED_ANSWER.as_secs());
    let read = within(SHARED_ANSWER, &late, shared(&*core, chat, ask, &executor), &executor).await?;
    Ok(Response::Shared(Box::new(read)))
}

/// The answer for the chat `wanted` (see the module docs).
async fn shared(
    core: &dyn Core,
    wanted: &str,
    ask: Ask<'_>,
    executor: &BackgroundExecutor,
) -> Result<Shared, CtlError> {
    let target = address::conversation(core, wanted).await?;
    let messages = stored_messages(core, target.id.clone()).await;
    let all = shared_items(&messages);
    let (items, more) = kept(&all, ask);
    let names = names(core, &items, executor).await;
    let by_id: HashMap<&str, &Message> = messages.iter().map(|message| (message.id.as_str(), message)).collect();
    let rows = items
        .iter()
        .filter_map(|item| Some(row(item, by_id.get(item.message.as_str())?, &names)));
    let title = address::title(core, &target.id, &messages).await;
    let frame = Shared {
        chat: target.id,
        title,
        items: Vec::new(),
        cut: Some(Cut::Limit),
    };
    Ok(fit(frame, rows, more))
}

/// The items of `all` that `ask` keeps, the newest first, at most its limit and cut on a [`whole`] time; and whether
/// more were kept.
fn kept<'a>(all: &'a [SharedItem], ask: Ask<'_>) -> (Vec<&'a SharedItem>, bool) {
    let filter = match ask.pick {
        SharedPick::All => SharedFilter::Recent,
        SharedPick::Files => SharedFilter::Files,
        SharedPick::Links => SharedFilter::Links,
    };
    let mut items: Vec<&SharedItem> = filtered(all, filter, ask.search.unwrap_or_default())
        .into_iter()
        .filter(|item| ask.window.holds(item.time))
        .collect();
    let next = items.get(ask.limit).map(|item| item.time);
    items.truncate(ask.limit);
    if let Some(next) = next {
        whole(&mut items, next, |item| item.time);
    }
    (items, next.is_some())
}

/// `rows`, the newest first, without its last rows of the time `next`, which the next page then gives; all of them
/// when each has that time.
fn whole<T>(rows: &mut Vec<T>, next: i64, time: impl Fn(&T) -> i64) {
    if let Some(last) = rows.iter().rposition(|row| time(row) != next) {
        rows.truncate(last + 1);
    }
}

/// The engine's name of each sender of `items`, of those it gave within [`SHARED_NAMES`].
async fn names(core: &dyn Core, items: &[&SharedItem], executor: &BackgroundExecutor) -> HashMap<String, String> {
    let mut senders: Vec<String> = items.iter().filter_map(|item| item.sender.clone()).collect();
    senders.sort();
    senders.dedup();
    let mut reads: FuturesUnordered<_> = senders
        .into_iter()
        .map(|mri| async move {
            let name = core.person(mri.clone()).await.ok().and_then(|person| person.name);
            name.map(|name| (mri, name))
        })
        .collect();
    let mut names = HashMap::new();
    let gather = async {
        while let Some(read) = reads.next().await {
            names.extend(read);
        }
    };
    let deadline = pin!(executor.timer(SHARED_NAMES));
    before(deadline, gather).await;
    names
}

/// `item` on the wire; `message` is the message that shared it.
fn row(item: &SharedItem, message: &Message, names: &HashMap<String, String>) -> SharedRow {
    let (kind, file_type, index) = match &item.kind {
        SharedKind::File(file) => (
            RowKind::File,
            Some(file_type(file.kind()).to_owned()),
            index_of(message, file),
        ),
        SharedKind::Link => (RowKind::Link, None, None),
    };
    SharedRow {
        kind,
        name: item.name.clone(),
        url: item.url.clone(),
        file_type,
        time: item.time,
        sender: item.sender.clone(),
        sender_name: item
            .sender
            .as_ref()
            .and_then(|mri| names.get(mri).cloned())
            .or_else(|| item.sender_name.clone()),
        message: item.message.clone(),
        index,
    }
}

/// The index that `download` gives `file` among the attachments of `message`: the message's files come first.
fn index_of(message: &Message, file: &teams_proto::chat::SharedFile) -> Option<u32> {
    let at = chat_view::files_of(message)
        .iter()
        .position(|its| its.name == file.name && its.open_link() == file.open_link())?;
    u32::try_from(at + 1).ok()
}

/// `frame` with the `rows` that fit on its line: cut at the limit when `more` were kept, or on a [`whole`] time where
/// a row does not fit.
fn fit(mut frame: Shared, rows: impl Iterator<Item = SharedRow>, more: bool) -> Shared {
    let line = ResponseLine {
        id: u64::MAX,
        outcome: Outcome::Ok(Response::Shared(Box::new(frame.clone()))),
    };
    let mut room = MAX_LINE.saturating_sub(codec::encode(&line).map_or(MAX_LINE, |line| line.len()));
    frame.cut = more.then_some(Cut::Limit);
    for row in rows {
        // its own line's break stands for the comma
        let size = codec::encode(&row).map_or(usize::MAX, |line| line.len());
        if size > room {
            frame.cut = Some(Cut::Line);
            whole(&mut frame.items, row.time, |item| item.time);
            break;
        }
        room -= size;
        frame.items.push(row);
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "19:made-up-shared@thread.v2";
    const ME: &str = "8:orgid:made-up-me";
    const SHARE: &str = "https://contoso-my.sharepoint.com/:b:/g/personal/made_up/MadeUpShared01";
    const OTHER: &str = "https://contoso-my.sharepoint.com/:b:/g/personal/made_up/MadeUpShared02";

    fn entry(name: &str, link: &str) -> serde_json::Value {
        serde_json::json!({"@type": "http://schema.skype.com/File", "fileName": name,
            "fileType": name.rsplit('.').next(), "objectUrl": link, "fileInfo": {"shareUrl": link, "fileUrl": link}})
    }

    fn message(id: &str, html: &str, files: &serde_json::Value) -> Message {
        let at: i64 = id.parse().unwrap_or_default();
        Message {
            conversation_id: CHAT.to_owned(),
            id: id.to_owned(),
            version: at,
            client_message_id: None,
            sender: Some(ME.to_owned()),
            sender_name: Some("made-up me".to_owned()),
            message_type: "RichText/Html".to_owned(),
            content: html.to_owned(),
            properties: Some(serde_json::json!({ "files": files.to_string() }).to_string()),
            arrival_time: at,
            compose_time: Some(at),
            edit_time: None,
            delete_time: None,
        }
    }

    fn messages() -> Vec<Message> {
        vec![
            message(
                "3000",
                r#"<p>see <a href="https://example.com/wiki">the wiki</a></p>"#,
                &serde_json::json!([]),
            ),
            message(
                "2000",
                "<p>two</p>",
                &serde_json::json!([entry("a.pdf", SHARE), entry("b.docx", OTHER)]),
            ),
            message("1000", "<p>one</p>", &serde_json::json!([entry("old.txt", SHARE)])),
        ]
    }

    fn ask() -> Ask<'static> {
        Ask {
            pick: SharedPick::All,
            search: None,
            limit: 50,
            window: Window::default(),
        }
    }

    fn rows(all: &[SharedItem], messages: &[Message], ask: Ask<'_>) -> Shared {
        let (items, more) = kept(all, ask);
        let names = HashMap::from([(ME.to_owned(), "Made Up".to_owned())]);
        let rows = items.iter().map(|item| {
            let message = messages.iter().find(|message| message.id == item.message);
            row(item, message.unwrap(), &names)
        });
        fit(Shared::default(), rows, more)
    }

    #[test]
    fn the_rows_are_the_tabs_items_with_their_download_index() {
        let messages = messages();
        let all = shared_items(&messages);
        let read = rows(&all, &messages, ask());
        let got: Vec<_> = read
            .items
            .iter()
            .map(|row| (row.kind, row.name.as_str(), row.message.as_str(), row.index))
            .collect();
        assert_eq!(
            got,
            [
                (RowKind::Link, "the wiki", "3000", None),
                (RowKind::File, "a.pdf", "2000", Some(1)),
                (RowKind::File, "b.docx", "2000", Some(2)),
                (RowKind::File, "old.txt", "1000", Some(1)),
            ]
        );
        assert_eq!(read.items[1].file_type.as_deref(), Some("pdf"));
        assert_eq!(read.items[1].sender_name.as_deref(), Some("Made Up"));
        assert_eq!(read.cut, None);
    }

    #[test]
    fn the_pills_the_keyword_the_window_and_the_limit_keep_what_they_keep() {
        let messages = messages();
        let all = shared_items(&messages);
        let names = |ask: Ask<'_>| -> Vec<String> {
            rows(&all, &messages, ask)
                .items
                .into_iter()
                .map(|row| row.name)
                .collect()
        };
        let files = Ask {
            pick: SharedPick::Files,
            ..ask()
        };
        assert_eq!(names(files), ["a.pdf", "b.docx", "old.txt"]);
        let links = Ask {
            pick: SharedPick::Links,
            ..ask()
        };
        assert_eq!(names(links), ["the wiki"]);
        let search = Ask {
            search: Some("DOCX"),
            ..ask()
        };
        assert_eq!(names(search), ["b.docx"]);
        let window = Ask {
            window: Window::new(Some(2000), Some(3000)),
            ..ask()
        };
        assert_eq!(names(window), ["a.pdf", "b.docx"]);
        let limited = Ask { limit: 3, ..ask() };
        let read = rows(&all, &messages, limited);
        assert_eq!(read.items.len(), 3);
        assert_eq!(read.cut, Some(Cut::Limit));
    }

    #[test]
    fn a_page_ends_before_the_items_of_the_time_it_leaves_out() {
        let messages = messages();
        let all = shared_items(&messages);
        let page = |ask: Ask<'_>| -> (Vec<String>, Option<Cut>) {
            let read = rows(&all, &messages, ask);
            (read.items.into_iter().map(|row| row.name).collect(), read.cut)
        };
        let (first, cut) = page(Ask { limit: 2, ..ask() });
        assert_eq!((first, cut), (vec!["the wiki".to_owned()], Some(Cut::Limit)));
        let next = Ask {
            window: Window::new(None, Some(3000)),
            ..ask()
        };
        assert_eq!(page(next).0, ["a.pdf", "b.docx", "old.txt"]);
        let files = Ask {
            pick: SharedPick::Files,
            limit: 1,
            ..ask()
        };
        assert_eq!(page(files), (vec!["a.pdf".to_owned()], Some(Cut::Limit)));
    }

    #[test]
    fn a_sender_the_engine_did_not_name_keeps_the_messages_name() {
        let messages = messages();
        let all = shared_items(&messages);
        let file = all.iter().find(|item| item.is_file()).unwrap();
        let shown = row(file, &messages[1], &HashMap::new());
        assert_eq!(shown.sender_name.as_deref(), Some("made-up me"));
    }

    #[test]
    fn rows_past_the_line_are_cut() {
        let big = |time| SharedRow {
            name: "x".repeat(MAX_LINE / 3),
            time,
            ..SharedRow::default()
        };
        let read = fit(Shared::default(), [big(3), big(2), big(1)].into_iter(), false);
        assert_eq!(read.items.len(), 2);
        assert_eq!(read.cut, Some(Cut::Line));
        let read = fit(Shared::default(), [big(3), big(2), big(2)].into_iter(), false);
        assert_eq!(read.items.iter().map(|row| row.time).collect::<Vec<_>>(), [3]);
        let read = fit(Shared::default(), [big(2), big(2), big(2)].into_iter(), false);
        assert_eq!(read.items.len(), 2);
    }

    #[test]
    fn only_shared_is_served() {
        let shared = Request::Shared {
            chat: CHAT.to_owned(),
            pick: SharedPick::All,
            search: None,
            limit: None,
            since: None,
            until: None,
        };
        assert!(serves(&shared));
        assert!(!serves(&Request::Status));
    }
}
