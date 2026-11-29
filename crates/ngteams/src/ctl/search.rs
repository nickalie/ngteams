//! `search`: what the app's search gives ([`teams_ui::global_search`]), through the addressed account's [`Core`]. The
//! store's search and the service's search are reads, so the read-only mode serves `search` too.
//!
//! - **Messages** (the default tab): the store's hits in the listed chats ([`Core::search`], as the results' store
//!   part finds them) and the service's Messages tab ([`Core::search_service`]), which finds channel messages and
//!   messages older than the store too. A message that both found is one row, marked `store`; the rest are marked
//!   `service`. The rows come the newest first, in the time window asked, at most the limit, and stop where the line
//!   is full. A service hit that the store holds is the stored message's row; else its row is what the service gave
//!   (its text the snippet around the match). Each row names its place: `<team> > <channel>` for a channel of the
//!   account's teams, the chat's title as the chat list names it, else the people the service named.
//! - **People** and **Files**: the service's People and Files tabs; `since` and `until` keep the files changed in the
//!   window, and refuse people. A person's presence is the one the app knows now, as `people` gives it.
//!
//! The service is asked before the store is read, and waited for up to [`SEARCH_ANSWER`] from the ask. When it fails
//! or answers later, the answer holds the store's part and says why the service's part is missing: never an error
//! for that alone.

use std::collections::{HashMap, HashSet};
use std::pin::pin;

use gpui::{AsyncApp, Entity, WeakEntity};
use teams_core::SearchScope;
use teams_ctl::protocol::{
    CtlError, ErrorCode, FileRow, HitSource, MessageRow, Request, Response, SEARCH_ANSWER, SearchTab, ServiceGap,
};
use teams_proto::{Found, FoundFile, FoundMessage, SearchKind};
use teams_ui::chat_list::{self, ALL_CHATS};
use teams_ui::presence::Presences;
use teams_ui::search::{self, MAX_HITS};
use teams_ui::{Core, bot_face};

use super::address::{self, channel_title, engine_error};
use super::dispatch::alive;
use super::people::people_row;
use super::reads::{Fitting, MAX_MESSAGES, Names, Window, count, in_channel, text_of};
use super::writes::before;
use crate::app::Running;

/// Whether `request` is a `search` (see the module docs).
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(request, Request::Search { .. })
}

/// `search` answered for `account` (see the module docs).
///
/// # Errors
/// The account isn't one or its engine stopped, the query is too short, a time window on people, or the store's
/// read failed.
pub async fn answer(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    request: &Request,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let Request::Search {
        query,
        limit,
        since,
        until,
        tab,
    } = request
    else {
        return Err(CtlError::new(ErrorCode::BadRequest, "not a search"));
    };
    let (core, presences) = cx.update(|cx| {
        let running = alive(running, cx)?;
        let running = running.read(cx);
        let addressed = address::account(running, account, cx)?;
        let (_, _, bridge) = address::known(running, Some(&addressed.mri), cx)?;
        let presences = bridge.read(cx).models().presence.clone();
        Ok::<_, CtlError>((addressed.core, presences))
    })?;
    let core = &*core;
    let window = Window::new(*since, *until);
    match tab {
        SearchTab::Messages => messages(core, query, *limit, window, cx).await,
        SearchTab::People => people(core, &presences, query, *limit, window, cx).await,
        SearchTab::Files => files(core, query, *limit, window, cx).await,
    }
}

/// What the service found for `query` on `kind`'s tab, unless it failed or took longer than [`SEARCH_ANSWER`].
async fn service(core: &dyn Core, query: &str, kind: SearchKind, cx: &AsyncApp) -> Result<Found, ServiceGap> {
    let deadline = pin!(cx.background_executor().timer(SEARCH_ANSWER));
    let asked = core.search_service(query.to_owned(), SearchScope::Only(kind));
    match before(deadline, asked).await {
        Some(Ok(found)) => Ok(found),
        Some(Err(_)) => Err(ServiceGap::Failed),
        None => Err(ServiceGap::Timeout),
    }
}

/// A search answer of `tab`'s rows, the service's gap given.
fn answered(tab: SearchTab, service: Option<ServiceGap>) -> Response {
    Response::Search {
        messages: Vec::new(),
        people: Vec::new(),
        files: Vec::new(),
        tab,
        service,
    }
}

/// The words to search for: the query trimmed, of at least one character.
fn words(query: &str) -> Result<&str, CtlError> {
    let words = query.trim();
    if words.is_empty() {
        return Err(CtlError::new(ErrorCode::BadRequest, "nothing to search for"));
    }
    Ok(words)
}

async fn people(
    core: &dyn Core,
    presences: &Entity<Presences>,
    query: &str,
    limit: Option<u32>,
    window: Window,
    cx: &AsyncApp,
) -> Result<Response, CtlError> {
    if window.any() {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            "--since and --until keep messages and files, not people",
        ));
    }
    let query = words(query)?;
    let limit = count(limit, usize::MAX, usize::MAX);
    let mut answer = answered(SearchTab::People, None);
    match service(core, query, SearchKind::People, cx).await {
        Ok(found) => {
            let rows = cx.update(|cx| {
                let presences = presences.read(cx);
                found
                    .people
                    .into_iter()
                    .take(limit)
                    .map(|person| people_row(person, presences))
                    .collect()
            });
            if let Response::Search { people, .. } = &mut answer {
                *people = rows;
            }
        }
        Err(gap) => answer = answered(SearchTab::People, Some(gap)),
    }
    Ok(answer)
}

async fn files(
    core: &dyn Core,
    query: &str,
    limit: Option<u32>,
    window: Window,
    cx: &AsyncApp,
) -> Result<Response, CtlError> {
    let query = words(query)?;
    let limit = count(limit, MAX_HITS, MAX_MESSAGES);
    match service(core, query, SearchKind::Files, cx).await {
        Ok(found) => {
            let rows = file_rows(found.files, window, limit);
            let mut answer = answered(SearchTab::Files, None);
            if let Response::Search { files, .. } = &mut answer {
                *files = rows;
            }
            Ok(answer)
        }
        Err(gap) => Ok(answered(SearchTab::Files, Some(gap))),
    }
}

/// The files changed in `window` (with a window, only those with a known time), at most `limit`, on the wire.
fn file_rows(files: Vec<FoundFile>, window: Window, limit: usize) -> Vec<FileRow> {
    files
        .into_iter()
        .filter(|file| !window.any() || file.modified_ms.is_some_and(|at| window.holds(at)))
        .take(limit)
        .map(|file| FileRow {
            name: file.name,
            url: file.url,
            kind: file.kind,
            location: file.location,
            modified_by: file.modified_by,
            modified_at: file.modified_ms,
            snippet: file.snippet,
        })
        .collect()
}

/// A message that a search found, before it is a row.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hit {
    conversation: String,
    id: String,
    at: i64,
    /// What the service gave of it, when only the service found it.
    found: Option<FoundMessage>,
}

impl Hit {
    fn source(&self) -> HitSource {
        if self.found.is_some() {
            HitSource::Service
        } else {
            HitSource::Store
        }
    }
}

/// The hits of the store (`stored`) and of the service (`found`) in `window`, each message once (the store's when
/// both found it), the newest first.
fn merged(stored: Vec<Hit>, found: Vec<FoundMessage>, window: Window) -> Vec<Hit> {
    let known: HashSet<(String, String)> = stored
        .iter()
        .map(|hit| (hit.conversation.clone(), hit.id.clone()))
        .collect();
    let mut hits: Vec<Hit> = stored.into_iter().filter(|hit| window.holds(hit.at)).collect();
    for message in found {
        // a message is its chat's and its id: ids are arrival times, so two chats may share one
        if window.holds(message.sent_ms) && !known.contains(&(message.conversation.clone(), message.id.clone())) {
            hits.push(Hit {
                conversation: message.conversation.clone(),
                id: message.id.clone(),
                at: message.sent_ms,
                found: Some(message),
            });
        }
    }
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.at));
    let mut seen = HashSet::new();
    hits.retain(|hit| seen.insert((hit.conversation.clone(), hit.id.clone())));
    hits
}

async fn messages(
    core: &dyn Core,
    query: &str,
    limit: Option<u32>,
    window: Window,
    cx: &AsyncApp,
) -> Result<Response, CtlError> {
    if !search::searchable(query) {
        return Err(CtlError::new(ErrorCode::BadRequest, "the query is too short to search"));
    }
    let deadline = pin!(cx.background_executor().timer(SEARCH_ANSWER));
    let asked = core.search_service(query.to_owned(), SearchScope::Only(SearchKind::Messages));
    let limit = count(limit, MAX_HITS, MAX_MESSAGES);
    let stored = stored_hits(core, query, limit, window).await?;
    let (found, gap) = match before(deadline, asked).await {
        Some(Ok(found)) => (found.messages, None),
        Some(Err(_)) => (Vec::new(), Some(ServiceGap::Failed)),
        None => (Vec::new(), Some(ServiceGap::Timeout)),
    };
    let mut names = Names::new(cx, None);
    let mut places = Places::default();
    let mut rows = Fitting::new(answered(SearchTab::Messages, Some(ServiceGap::Timeout)));
    for hit in merged(stored, found, window) {
        if rows.rows.len() == limit {
            break;
        }
        let Some(row) = hit_row(core, &mut names, &mut places, hit).await? else {
            continue;
        };
        if !rows.push(row) {
            break;
        }
    }
    let mut answer = answered(SearchTab::Messages, gap);
    if let Response::Search { messages, .. } = &mut answer {
        *messages = rows.rows;
    }
    Ok(answer)
}

/// The store's hits of `query` in the listed chats, in `window`, as many as `limit` needs.
async fn stored_hits(core: &dyn Core, query: &str, limit: usize, window: Window) -> Result<Vec<Hit>, CtlError> {
    let within: Vec<String> = address::listed(core)
        .await?
        .into_iter()
        .map(|conversation| conversation.id)
        .collect();
    let asked = if window.any() { MAX_MESSAGES } else { limit };
    let query = query.to_owned();
    let hits = match window.until {
        Some(until) => core.search_before(query, within, until, asked),
        None => core.search(query, within, asked),
    }
    .await
    .map_err(|error| engine_error(&error))?;
    Ok(hits
        .into_iter()
        // the hits come the newest first: the rest arrived before `since` too
        .take_while(|hit| window.since.is_none_or(|since| hit.arrival_time >= since))
        .map(|hit| Hit {
            conversation: hit.conversation_id,
            id: hit.message_id,
            at: hit.arrival_time,
            found: None,
        })
        .collect())
}

/// `hit` as a row (see the module docs); `None` for a stored hit gone since, or a message the reads leave out.
async fn hit_row(
    core: &dyn Core,
    names: &mut Names,
    places: &mut Places,
    hit: Hit,
) -> Result<Option<MessageRow>, CtlError> {
    let source = hit.source();
    let stored = core
        .message(hit.conversation.clone(), hit.id.clone())
        .await
        .map_err(|error| engine_error(&error))?;
    let mut row = match (stored, &hit.found) {
        (Some(message), _) => match text_of(&message) {
            Some(text) => names.row(core, &message, text, None).await,
            None => return Ok(None),
        },
        (None, Some(found)) => found_row(core, names, found).await,
        (None, None) => return Ok(None),
    };
    if row.post.is_none() {
        row.post = hit.found.as_ref().and_then(post_of);
    }
    row.source = Some(source);
    row.place = places
        .of(
            core,
            &hit.conversation,
            hit.found.as_ref().and_then(|found| found.to.as_deref()),
        )
        .await;
    Ok(Some(row))
}

/// In a channel, the post whose thread a found reply is in.
fn post_of(found: &FoundMessage) -> Option<String> {
    found
        .parent
        .clone()
        .filter(|parent| *parent != found.id && in_channel(&found.conversation))
}

/// A message only the service found, as the service gave it: its text the snippet around the match.
async fn found_row(core: &dyn Core, names: &mut Names, found: &FoundMessage) -> MessageRow {
    let sender_name = match &found.sender_mri {
        Some(mri) => names.name(core, mri, found.sender_name.as_deref()).await,
        None => found.sender_name.clone(),
    };
    MessageRow {
        id: found.id.clone(),
        chat: found.conversation.clone(),
        sender: found.sender_mri.clone(),
        sender_name,
        at: found.sent_ms,
        text: found.snippet.clone(),
        from_me: found.sender_mri.as_deref() == Some(core.me()),
        bot: found.sender_mri.as_deref().is_some_and(bot_face::is_bot),
        ..MessageRow::default()
    }
}

/// The places of the hits' conversations, each read once: the account's channels and its stored chats.
#[derive(Default)]
struct Places {
    /// Each channel's `<team> > <channel>`, once the teams were read; `None` before.
    channels: Option<HashMap<String, String>>,
    /// Each chat's title as the chat list names it, once asked.
    chats: HashMap<String, Option<String>>,
}

impl Places {
    /// The place of `conversation`: its channel's, its chat's title, else `named` (the people the service named).
    async fn of(&mut self, core: &dyn Core, conversation: &str, named: Option<&str>) -> Option<String> {
        let id = conversation.split(';').next().unwrap_or(conversation);
        if self.channels.is_none() {
            let teams = core.teams().await.ok().flatten().unwrap_or_default();
            self.channels = Some(
                teams
                    .iter()
                    .flat_map(|team| {
                        team.channels
                            .iter()
                            .map(|channel| (channel.id.clone(), channel_title(&team.name, &channel.name)))
                    })
                    .collect(),
            );
        }
        if let Some(title) = self.channels.as_ref().and_then(|channels| channels.get(id)) {
            return Some(title.clone());
        }
        if !self.chats.contains_key(id) {
            let title = chat_title(core, id).await;
            self.chats.insert(id.to_owned(), title);
        }
        self.chats
            .get(id)
            .cloned()
            .flatten()
            .or_else(|| named.map(str::to_owned))
            .filter(|place| !place.trim().is_empty())
    }
}

/// The title the chat list gives the stored chat `id`.
async fn chat_title(core: &dyn Core, id: &str) -> Option<String> {
    let conversations = core.conversations(ALL_CHATS).await.ok()?;
    let conversation = conversations.into_iter().find(|conversation| conversation.id == id)?;
    Some(chat_list::chat_name(core, &conversation).await.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(conversation: &str, id: &str, at: i64) -> Hit {
        Hit {
            conversation: conversation.to_owned(),
            id: id.to_owned(),
            at,
            found: None,
        }
    }

    fn found(conversation: &str, id: &str, parent: Option<&str>) -> FoundMessage {
        FoundMessage {
            conversation: conversation.to_owned(),
            id: id.to_owned(),
            parent: parent.map(str::to_owned),
            sent_ms: id.parse().unwrap_or_default(),
            sender_mri: None,
            sender_name: None,
            to: None,
            snippet: "made-up snippet".to_owned(),
            matched: Vec::new(),
        }
    }

    fn keys(hits: &[Hit]) -> Vec<(&str, &str, HitSource)> {
        hits.iter()
            .map(|hit| (hit.conversation.as_str(), hit.id.as_str(), hit.source()))
            .collect()
    }

    #[test]
    fn a_message_both_found_is_the_stores_once_and_the_rest_come_the_newest_first() {
        let hits = merged(
            vec![
                stored("19:a@thread.v2", "300", 300),
                stored("19:a@thread.v2", "100", 100),
            ],
            vec![
                found("19:a@thread.v2", "300", None),
                found("19:b@thread.v2", "300", None),
                found("19:c@thread.tacv2", "200", Some("150")),
                found("19:c@thread.tacv2", "200", Some("150")),
            ],
            Window::default(),
        );
        assert_eq!(
            keys(&hits),
            [
                ("19:a@thread.v2", "300", HitSource::Store),
                ("19:b@thread.v2", "300", HitSource::Service),
                ("19:c@thread.tacv2", "200", HitSource::Service),
                ("19:a@thread.v2", "100", HitSource::Store),
            ]
        );
    }

    #[test]
    fn the_window_keeps_the_hits_of_both_sources() {
        let hits = merged(
            vec![
                stored("19:a@thread.v2", "300", 300),
                stored("19:a@thread.v2", "100", 100),
            ],
            vec![
                found("19:b@thread.v2", "250", None),
                found("19:b@thread.v2", "50", None),
            ],
            Window::new(Some(100), Some(300)),
        );
        assert_eq!(
            keys(&hits),
            [
                ("19:b@thread.v2", "250", HitSource::Service),
                ("19:a@thread.v2", "100", HitSource::Store),
            ]
        );
    }

    #[test]
    fn a_reply_names_its_post_only_in_a_channel() {
        assert_eq!(
            post_of(&found("19:c@thread.tacv2", "200", Some("150"))).as_deref(),
            Some("150")
        );
        assert_eq!(post_of(&found("19:c@thread.tacv2", "150", Some("150"))), None);
        assert_eq!(post_of(&found("19:a@thread.v2", "200", Some("200"))), None);
        assert_eq!(post_of(&found("19:a@thread.v2", "200", None)), None);
    }

    #[test]
    fn the_files_tab_keeps_the_window_and_the_limit() {
        let file = |name: &str, at: Option<i64>| FoundFile {
            name: name.to_owned(),
            url: format!("https://example.test/{name}"),
            kind: Some("docx".to_owned()),
            location: None,
            modified_by: None,
            modified_ms: at,
            snippet: String::new(),
            matched: Vec::new(),
        };
        let all = vec![file("new", Some(300)), file("old", Some(100)), file("untimed", None)];
        let names = |rows: Vec<FileRow>| rows.into_iter().map(|row| row.name).collect::<Vec<_>>();
        assert_eq!(
            names(file_rows(all.clone(), Window::default(), 10)),
            ["new", "old", "untimed"]
        );
        assert_eq!(names(file_rows(all.clone(), Window::default(), 1)), ["new"]);
        assert_eq!(names(file_rows(all, Window::new(Some(200), None), 10)), ["new"]);
    }

    #[test]
    fn a_query_of_spaces_is_refused() {
        assert_eq!(
            words("  "),
            Err(CtlError::new(ErrorCode::BadRequest, "nothing to search for"))
        );
        assert_eq!(words(" made up "), Ok("made up"));
    }
}
