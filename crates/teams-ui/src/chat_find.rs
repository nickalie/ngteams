//! Find in chat: Ctrl+F (Cmd+F on macOS), or the conversation header's search button, opens a pane at the right of
//! the open chat or channel that searches that conversation only, as browser Teams' does (`docs/protocol/search.md`,
//! "Find in chat").
//!
//! - **The pane** ([`ChatFind`]) is 420 px wide: its title ("Find in chat", "Find in channel") and Close over a box
//!   ("Enter a search keyword...", a search mark, then Clear once text is in it) and a row of filters: the kind
//!   (Messages, or Files in a chat), the date, the sender, attachments and mentions of the account. A filter that is on
//!   is a brand chip with its ×, at the start of the row.
//! - **A search** starts as typing rests ([`TYPING_REST`]) or on Enter: the store's messages of the conversation at
//!   once ([`Core::search`]), then the service's (`SearchScope::InConversation`), which also holds the messages older
//!   than the store, merged and the newest first. As the list reaches its end, the store's older hits come first,
//!   then the service's next page of 25. A filter of attachments or mentions is the service's alone; the date and the sender are applied to the
//!   store's hits too. Files come from the service.
//! - **The results** are grouped by month ("This month", "October 2026"): each with the sender's face and name ("You",
//!   and in a channel "posted" or "replied"), its date, the text with the matched words marked (Teams' marigold) and
//!   the files it shares. A file found shows its name and who changed it when.
//! - **The states**: before a search, "Search in this chat" and what it finds; no hits, Teams' words for a chat or a
//!   channel; a search the service and the store could not answer says so.
//! - **The keyboard**: Down in the box goes to the results, Up and Down move through them, Enter opens the one
//!   highlighted (the keyboard stays on the results), Up from the first goes back to the box, Escape closes the pane.
//!   A result opens its message in the conversation (in a channel, a reply's thread), the matched words marked in
//!   it too ([`ChatFindEvent::OpenMessage`]).
//! - Nothing typed is sent anywhere but the account's own search service (a read) and its store. Traced: `chat-find
//!   opened` and `closed` (the conversation), `shown` (the hits' ids), never a query or a text.

mod filters;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, FocusHandle, Focusable as _, ScrollHandle,
    SharedString, Subscription, Task, Window, actions,
};
use gpui_component::input::{InputEvent, InputState};
use teams_core::{FindIn, SearchScope};
use teams_proto::{FindFilters, FindPlace, FoundFile, FoundMessage, PAGE};

use crate::bridge::Core;
use crate::l10n::tr;
use crate::people::{self, Picture};
use crate::search::{self, Hit, HitTarget, MAX_HITS, YOU};
use crate::trace::{TraceLine, ViewTrace};

pub use filters::{DateFilter, Filters, Kind, Person};
pub use view::{found_mark, month_label, short_day};

actions!(
    teams_ui,
    [
        /// Opens Find in chat over the conversation shown (Teams' Ctrl+F).
        FindInChat
    ]
);

/// The pane's width, px, as Teams' (with its left border).
pub const WIDTH: f32 = 420.0;
/// The box's hint, as Teams' says it.
pub const PLACEHOLDER: &str = "Enter a search keyword...";
/// How long typing rests before what is typed is searched.
pub const TYPING_REST: Duration = Duration::from_millis(400);
/// How many pages a sender's filter reads at most to find one hit (the service doesn't filter by sender here).
const SENDER_PAGES: u32 = 4;
/// How far (the service's `from`) a list empty or too short to scroll reads on by itself.
const READ_ON_TO: u32 = 1000;
/// How near the list's end (px) the next page is read.
const MORE_AT: f32 = 48.0;

/// What the pane tells the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatFindEvent {
    /// Go to a message in the conversation, its words matched marked.
    OpenMessage(HitTarget, Vec<String>),
    /// Open a file found, by its link.
    OpenFile(String),
    /// The pane closed: the keyboard goes back to the conversation.
    Closed,
}

/// Where a channel's hit is: a post, or a reply in a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placed {
    /// A chat's message.
    Chat,
    Posted,
    Replied,
}

/// One message found, as the pane shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindHit {
    pub hit: Hit,
    /// Who sent it (an MRI), when known.
    pub sender: Option<String>,
    pub placed: Placed,
    /// The names of the files it shares.
    pub files: Vec<SharedString>,
}

/// Where a search stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing searched yet.
    Nothing,
    Searching,
    Failed,
    /// The messages found, the newest first; `more` when the service has more.
    Hits {
        hits: Vec<FindHit>,
        more: bool,
    },
    /// The files found, the newest first.
    Files {
        files: Vec<FoundFile>,
        more: bool,
    },
}

/// The conversation a pane searches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Searched {
    pub id: String,
    /// Its name, as the list or the channel shows it.
    pub name: SharedString,
    /// A channel's team group (`None` in a chat); a channel whose team's group isn't known has an empty one.
    pub channel: Option<String>,
}

impl Searched {
    #[must_use]
    pub fn is_channel(&self) -> bool {
        self.channel.is_some()
    }
}

/// Find in chat over one conversation.
pub struct ChatFind {
    core: Arc<dyn Core>,
    trace: Arc<ViewTrace>,
    searched: Searched,
    input: Entity<InputState>,
    list: FocusHandle,
    filters: Filters,
    /// The people the From filter offers: the conversation's members.
    people: Vec<Person>,
    /// The senders' pictures, once read.
    pictures: HashMap<String, Picture>,
    /// The query searched, and what it found.
    query: String,
    found: Found,
    /// Where the service's next page starts (its `from`).
    next: u32,
    highlighted: Option<usize>,
    scroll: ScrollHandle,
    typing: Option<Task<()>>,
    asking: Option<Task<()>>,
    reading_more: bool,
    /// The store's oldest hit shown when its page was full: older ones come from before it.
    store_next: Option<i64>,
    /// Whether the service told it has more.
    served_more: bool,
    /// The popup open over the filters.
    popup: Option<filters::Popup>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ChatFindEvent> for ChatFind {}

impl ChatFind {
    pub fn new(
        core: Arc<dyn Core>,
        trace: Arc<ViewTrace>,
        searched: Searched,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr(PLACEHOLDER)));
        let typed = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.search(cx),
            InputEvent::Change => this.typed(cx),
            _ => {}
        });
        trace.record(&TraceLine::new("chat-find", "opened").conversation(&searched.id));
        let find = Self {
            core,
            trace,
            searched,
            input,
            list: cx.focus_handle(),
            filters: Filters::default(),
            people: Vec::new(),
            pictures: HashMap::new(),
            query: String::new(),
            found: Found::Nothing,
            next: 0,
            highlighted: None,
            scroll: ScrollHandle::new(),
            typing: None,
            asking: None,
            reading_more: false,
            store_next: None,
            served_more: false,
            popup: None,
            _subscriptions: vec![typed],
        };
        find.read_people(cx);
        find
    }

    #[must_use]
    pub fn conversation(&self) -> &str {
        &self.searched.id
    }

    #[must_use]
    pub fn searched(&self) -> &Searched {
        &self.searched
    }

    #[must_use]
    pub fn found(&self) -> &Found {
        &self.found
    }

    #[must_use]
    pub fn filters(&self) -> &Filters {
        &self.filters
    }

    #[must_use]
    pub fn people(&self) -> &[Person] {
        &self.people
    }

    /// The messages shown, the newest first.
    #[must_use]
    pub fn hits(&self) -> &[FindHit] {
        match &self.found {
            Found::Hits { hits, .. } => hits,
            _ => &[],
        }
    }

    /// The files shown, the newest first.
    #[must_use]
    pub fn files(&self) -> &[FoundFile] {
        match &self.found {
            Found::Files { files, .. } => files,
            _ => &[],
        }
    }

    fn count(&self) -> usize {
        self.hits().len() + self.files().len()
    }

    #[must_use]
    pub fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    /// The query last searched.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The pane's title, as Teams words it.
    #[must_use]
    pub fn title(&self) -> &'static str {
        if self.searched.is_channel() {
            "Find in channel"
        } else {
            "Find in chat"
        }
    }

    #[must_use]
    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).contains_focused(window, cx) || self.list.contains_focused(window, cx)
    }

    /// Whether the results have the keyboard.
    #[must_use]
    pub fn results_focused(&self, window: &Window) -> bool {
        self.list.is_focused(window)
    }

    /// The results keep the keyboard after one opened its message.
    pub fn keep_results_focused(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.count() > 0 {
            self.list.focus(window, cx);
            cx.notify();
        }
    }

    /// The box takes the keyboard, what it holds selected.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Puts `query` in the box, as typed.
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(query.to_owned(), window, cx));
    }

    /// The box's text changed: the highlight goes, and the text is searched once typing rests.
    fn typed(&mut self, cx: &mut Context<Self>) {
        self.highlighted = None;
        let typed = self.input.read(cx).value().trim().to_owned();
        if typed == self.query {
            return;
        }
        self.typing = Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(TYPING_REST).await;
            let _ = this.update(cx, Self::search);
        }));
        cx.notify();
    }

    /// Clear: the box empties, the results go and the box keeps the keyboard.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_query("", window, cx);
        self.reset(cx);
        self.focus(window, cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        self.asking = None;
        self.query.clear();
        self.found = Found::Nothing;
        self.highlighted = None;
        cx.notify();
    }

    /// Searches the conversation for what is typed, with the filters on; a query too short searches nothing.
    pub fn search(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        let query = self.input.read(cx).value().trim().to_owned();
        if query.is_empty() {
            self.reset(cx);
            return;
        }
        self.query.clone_from(&query);
        self.highlighted = None;
        self.reading_more = false;
        self.next = 0;
        self.store_next = None;
        self.served_more = false;
        self.scroll.set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
        if !search::searchable(&query) {
            self.asking = None;
            self.found = Found::Hits {
                hits: Vec::new(),
                more: false,
            };
            cx.notify();
            return;
        }
        self.found = Found::Searching;
        self.asking = Some(match self.filters.kind {
            Kind::Messages => self.ask_messages(query, cx),
            Kind::Files => self.ask_files(query, cx),
        });
        cx.notify();
    }

    /// A filter changed: what is typed is searched again with it.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        if self.query.is_empty() {
            cx.notify();
            return;
        }
        self.search(cx);
    }

    /// Asks the store, then the service, for the messages of `query`.
    fn ask_messages(&self, query: String, cx: &mut Context<Self>) -> Task<()> {
        let core = Arc::clone(&self.core);
        let (searched, filters) = (self.searched.clone(), self.filters.clone());
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let answer = if filters.store_answers() {
                stored(&*core, &query, (&searched, &filters), None).await
            } else {
                None
            };
            let answered = answer.is_some();
            let (local, store_next) = answer.unwrap_or_default();
            let shown = this.update(cx, |this, cx| {
                if this.query != query || local.is_empty() {
                    return false;
                }
                this.store_next = store_next;
                this.merge(local, store_next.is_some(), true, cx);
                true
            });
            // with neither the store's answer nor the service to ask, the search didn't answer
            let unasked = searched.channel.as_deref() == Some("");
            let page = if unasked && !answered {
                None
            } else {
                served(&*core, &query, &searched, &filters, 0).await
            };
            let _ = this.update(cx, |this, cx| {
                if this.query != query {
                    return;
                }
                this.asking = None;
                let stored_more = this.store_next.is_some();
                match page {
                    Some(Served { hits, more, next }) => {
                        this.served_more = more;
                        this.next = next;
                        this.merge(hits, more || stored_more, true, cx);
                    }
                    None if matches!(shown, Ok(true)) => this.merge(Vec::new(), stored_more, true, cx),
                    None => this.failed(cx),
                }
            });
        })
    }

    fn ask_files(&self, query: String, cx: &mut Context<Self>) -> Task<()> {
        let core = Arc::clone(&self.core);
        let scope = SearchScope::FilesInChat {
            chat: self.searched.id.clone(),
            sent: self.filters.sent(),
            from: 0,
        };
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let answer = core.search_service(query.clone(), scope).await;
            let _ = this.update(cx, |this, cx| {
                if this.query != query {
                    return;
                }
                this.asking = None;
                match answer {
                    Ok(found) => {
                        this.next = PAGE;
                        this.found = Found::Files {
                            files: found.files,
                            more: found.more,
                        };
                    }
                    Err(_) => this.found = Found::Failed,
                }
                cx.notify();
            });
        })
    }

    fn failed(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        self.found = Found::Failed;
        cx.notify();
    }

    /// Takes `page` into the hits shown (each message once, the newest first, a message already shown taking the
    /// files the service names); `fresh` for any page of a new search, not of the list's end. `more` when the store
    /// or the service has more. An empty list reads on while more are left; a list too short to scroll reads on once
    /// laid out ([`Self::fill`]).
    fn merge(&mut self, page: Vec<FindHit>, more: bool, fresh: bool, cx: &mut Context<Self>) {
        self.reading_more = false;
        let mut hits = match &mut self.found {
            Found::Hits { hits, .. } if !fresh || !hits.is_empty() => std::mem::take(hits),
            _ => Vec::new(),
        };
        let known: HashMap<String, usize> = hits
            .iter()
            .enumerate()
            .map(|(at, hit)| (hit.hit.target.message.clone(), at))
            .collect();
        for hit in page {
            match known.get(&hit.hit.target.message) {
                Some(&at) if hits[at].files.is_empty() => hits[at].files = hit.files,
                Some(_) => {}
                None => hits.push(hit),
            }
        }
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.hit.target.arrival_time));
        let empty = hits.is_empty();
        let more = more && !(hits.is_empty() && self.next >= READ_ON_TO);
        self.found = Found::Hits { hits, more };
        self.read_pictures(cx);
        search::trace_hits(&self.trace, "chat-find", &self.shown_hits());
        cx.notify();
        if more && empty && self.next < READ_ON_TO {
            self.read_more(cx);
        }
    }

    fn shown_hits(&self) -> Vec<Hit> {
        self.hits().iter().map(|hit| hit.hit.clone()).collect()
    }

    /// Reads the next page when more are left: the store's older hits first, then the service's.
    pub fn read_more(&mut self, cx: &mut Context<Self>) {
        let more = match &self.found {
            Found::Hits { more, .. } | Found::Files { more, .. } => *more,
            _ => false,
        };
        // an ask still running (the search's first) reads no more, as dropping it would lose its page
        if !more || self.reading_more || self.asking.is_some() || self.query.is_empty() {
            return;
        }
        self.reading_more = true;
        let (core, query, from) = (Arc::clone(&self.core), self.query.clone(), self.next);
        let (searched, filters, store_next) = (self.searched.clone(), self.filters.clone(), self.store_next);
        self.asking = Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
            if let Some(before) = store_next {
                let (hits, next) = stored(&*core, &query, (&searched, &filters), Some(before))
                    .await
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| this.store_read(&query, hits, next, cx));
                return;
            }
            let page = if filters.kind == Kind::Files {
                let scope = SearchScope::FilesInChat {
                    chat: searched.id.clone(),
                    sent: filters.sent(),
                    from,
                };
                core.search_service(query.clone(), scope)
                    .await
                    .ok()
                    .map(|found| MoreRead::Files {
                        files: found.files,
                        more: found.more,
                        next: from + PAGE,
                    })
            } else {
                served(&*core, &query, &searched, &filters, from)
                    .await
                    .map(MoreRead::Hits)
            };
            let _ = this.update(cx, |this, cx| this.more_read(&query, page, cx));
        }));
    }

    /// The store's older page came: the service is asked on from where it stopped once the store has no more.
    fn store_read(&mut self, query: &str, hits: Vec<FindHit>, next: Option<i64>, cx: &mut Context<Self>) {
        if self.query != query {
            return;
        }
        self.asking = None;
        self.store_next = next;
        self.merge(hits, next.is_some() || self.served_more, false, cx);
    }

    fn more_read(&mut self, query: &str, page: Option<MoreRead>, cx: &mut Context<Self>) {
        if self.query != query {
            return;
        }
        self.reading_more = false;
        self.asking = None;
        if let Some(MoreRead::Hits(Served { next, .. }) | MoreRead::Files { next, .. }) = &page {
            self.next = *next;
        }
        match (page, &mut self.found) {
            (Some(MoreRead::Files { files: page, more, .. }), Found::Files { files, more: had }) => {
                files.extend(page);
                *had = more;
                cx.notify();
            }
            (Some(MoreRead::Hits(Served { hits, more, .. })), Found::Hits { .. }) => {
                self.served_more = more;
                self.merge(hits, more, false, cx);
            }
            (None, Found::Hits { more, .. } | Found::Files { more, .. }) => {
                *more = false;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Down from the box: the results take the keyboard, the first highlighted.
    pub fn enter_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.count() == 0 {
            return;
        }
        self.highlighted = Some(self.highlighted.unwrap_or(0));
        self.list.focus(window, cx);
        cx.notify();
    }

    /// Up (-1) or Down (1) through the results; Up from the first gives the box the keyboard back. Down at the last
    /// reads the next page.
    pub fn move_highlight(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.count();
        if count == 0 {
            return;
        }
        self.highlighted = match (self.highlighted, step > 0) {
            (None, true) => Some(0),
            (None | Some(0), false) => {
                self.highlighted = None;
                self.focus(window, cx);
                cx.notify();
                return;
            }
            (Some(at), false) => Some(at - 1),
            (Some(at), true) => Some((at + 1).min(count - 1)),
        };
        if let Some(at) = self.highlighted {
            self.scroll.scroll_to_item(at);
            if at + 1 == count {
                self.read_more(cx);
            }
        }
        cx.notify();
    }

    /// Enter on the results: the one highlighted opens.
    pub fn open_highlighted(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.highlighted {
            self.open(at, cx);
        }
    }

    /// Opens the result at `at`: a message in the conversation, a file in the browser.
    pub fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(file) = self.files().get(at) {
            let url = file.url.clone();
            self.highlighted = Some(at);
            cx.emit(ChatFindEvent::OpenFile(url));
            cx.notify();
            return;
        }
        let Some(hit) = self.hits().get(at) else {
            return;
        };
        let target = hit.hit.target.clone();
        let terms = self.query.split_whitespace().map(str::to_owned).collect();
        self.highlighted = Some(at);
        cx.emit(ChatFindEvent::OpenMessage(target, terms));
        cx.notify();
    }

    /// Escape, Close: the pane closes.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        self.asking = None;
        self.popup = None;
        self.trace
            .record(&TraceLine::new("chat-find", "closed").conversation(&self.searched.id));
        cx.emit(ChatFindEvent::Closed);
    }

    /// The list scrolled: near its end, the next page is read.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        let (offset, max) = (self.scroll.offset(), self.scroll.max_offset());
        if max.y > gpui::px(0.0) && -offset.y >= max.y - gpui::px(MORE_AT) {
            self.read_more(cx);
        }
    }

    /// Whether the list, once laid out, is to be checked for a scroll range: results shown, more left, none read.
    fn fills(&self) -> bool {
        let more = matches!(
            self.found,
            Found::Hits { more: true, .. } | Found::Files { more: true, .. }
        );
        more && self.count() > 0 && self.next < READ_ON_TO && !self.reading_more && self.asking.is_none()
    }

    /// The list was laid out: one too short to scroll reads on by itself, as no wheel can reach its end.
    fn fill(&mut self, cx: &mut Context<Self>) {
        if self.fills() && self.scroll.max_offset().y <= gpui::px(0.0) {
            self.read_more(cx);
        }
    }

    /// Reads the conversation's members for the From filter, the account first.
    fn read_people(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let id = self.searched.id.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let members = core.members(id).await.unwrap_or_default();
            let mut people = Vec::new();
            for member in members.into_iter().filter(|member| member.mri.starts_with("8:")) {
                let person = core.person(member.mri.clone()).await.ok();
                let name = person
                    .as_ref()
                    .and_then(|person| person.name.clone())
                    .unwrap_or_else(|| member.mri.clone());
                let picture = person
                    .as_ref()
                    .and_then(|person| person.picture.as_ref())
                    .and_then(people::image_of);
                let me = member.mri == core.me();
                people.push(Person {
                    mri: member.mri,
                    name: name.into(),
                    me,
                    picture,
                });
            }
            people.sort_by_key(|person| !person.me);
            let _ = this.update(cx, |this, cx| {
                this.pictures.extend(
                    people
                        .iter()
                        .filter_map(|person| Some((person.mri.clone(), person.picture.clone()?))),
                );
                this.people = people;
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the pictures of the senders shown that aren't known yet.
    fn read_pictures(&self, cx: &mut Context<Self>) {
        let wanted: Vec<String> = self
            .hits()
            .iter()
            .filter_map(|hit| hit.sender.clone())
            .filter(|mri| !self.pictures.contains_key(mri))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if wanted.is_empty() {
            return;
        }
        let core = Arc::clone(&self.core);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let mut read = Vec::new();
            for mri in wanted {
                if let Some(picture) = core
                    .person(mri.clone())
                    .await
                    .ok()
                    .and_then(|person| person.picture)
                    .as_ref()
                    .and_then(people::image_of)
                {
                    read.push((mri, picture));
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.pictures.extend(read);
                cx.notify();
            });
        })
        .detach();
    }

    #[must_use]
    pub fn picture(&self, mri: Option<&str>) -> Option<&Picture> {
        mri.and_then(|mri| self.pictures.get(mri))
    }
}

/// The store's hits of `query` in the conversation, those that pass the filters the store can apply (the date and the
/// sender), and where its next page starts; `None` when the store didn't answer. A channel's reply names its thread.
async fn stored(
    core: &dyn Core,
    query: &str,
    (searched, filters): (&Searched, &Filters),
    before: Option<i64>,
) -> Option<(Vec<FindHit>, Option<i64>)> {
    let within = vec![searched.id.clone()];
    let asked = match before {
        Some(before) => core.search_before(query.to_owned(), within, before, MAX_HITS).await,
        None => core.search(query.to_owned(), within, MAX_HITS).await,
    };
    let found = asked.ok()?;
    let next = (found.len() >= MAX_HITS)
        .then(|| found.iter().map(|hit| hit.arrival_time).min())
        .flatten();
    let senders: HashMap<String, Option<String>> = found
        .iter()
        .map(|hit| (hit.message_id.clone(), hit.sender.clone()))
        .collect();
    let names = HashMap::from([(searched.id.clone(), searched.name.clone())]);
    let mut hits = search::hits_of(core, found, &names).await;
    let roots: HashMap<String, String> = if searched.is_channel() {
        core.reply_roots(searched.id.clone())
            .await
            .unwrap_or_default()
            .into_iter()
            .collect()
    } else {
        HashMap::new()
    };
    for hit in &mut hits {
        hit.target.thread = roots.get(&hit.target.message).cloned();
    }
    let hits = hits
        .into_iter()
        .map(|hit| {
            let sender = senders.get(&hit.target.message).cloned().flatten();
            let placed = match (&hit.target.thread, searched.is_channel()) {
                (_, false) => Placed::Chat,
                (Some(root), true) if *root != hit.target.message => Placed::Replied,
                _ => Placed::Posted,
            };
            FindHit {
                hit,
                sender,
                placed,
                files: Vec::new(),
            }
        })
        .filter(|hit| filters.passes(hit.sender.as_deref(), hit.hit.target.arrival_time))
        .collect();
    Some((hits, next))
}

/// A page the list's end read: the service's messages, or its files (whether more are left, where the next starts).
enum MoreRead {
    Hits(Served),
    Files {
        files: Vec<FoundFile>,
        more: bool,
        next: u32,
    },
}

/// What the service answered: its hits, whether it has more, and where its next page starts.
struct Served {
    hits: Vec<FindHit>,
    more: bool,
    next: u32,
}

/// The service's page of `query` from `from`; `None` when it didn't answer. With a sender's filter, the pages are read
/// on until one holds a hit of theirs ([`SENDER_PAGES`] at most). A channel whose team's group isn't known isn't asked:
/// the store answers alone.
async fn served(core: &dyn Core, query: &str, searched: &Searched, filters: &Filters, from: u32) -> Option<Served> {
    let place = match &searched.channel {
        Some(group_id) if group_id.is_empty() => {
            return Some(Served {
                hits: Vec::new(),
                more: false,
                next: from,
            });
        }
        Some(group_id) => FindPlace::Channel {
            group_id: group_id.clone(),
        },
        None => FindPlace::Chat,
    };
    let mut from = from;
    for _ in 0..SENDER_PAGES {
        let scope = SearchScope::InConversation(FindIn {
            thread: searched.id.clone(),
            place: place.clone(),
            filters: FindFilters {
                sent: filters.sent(),
                attachment: filters.attachment,
                mentions: filters
                    .mentions
                    .then(|| teams_proto::object_id(core.me()).map(str::to_owned))
                    .flatten(),
            },
            from,
        });
        let found = core.search_service(query.to_owned(), scope).await.ok()?;
        let hits: Vec<FindHit> = found
            .messages
            .into_iter()
            .filter(|message| message.conversation == searched.id)
            .map(|message| service_hit(core, message, query, searched))
            .filter(|hit| filters.passes(hit.sender.as_deref(), hit.hit.target.arrival_time))
            .collect();
        from += PAGE;
        if !hits.is_empty() || !found.more || filters.from.is_none() {
            return Some(Served {
                hits,
                more: found.more,
                next: from,
            });
        }
    }
    Some(Served {
        hits: Vec::new(),
        more: true,
        next: from,
    })
}

/// A service's message as a hit: "You" for the account, the words of `query` marked when the service marked none, a
/// channel's reply in its thread.
fn service_hit(core: &dyn Core, message: FoundMessage, query: &str, searched: &Searched) -> FindHit {
    let me = message.sender_mri.as_deref() == Some(core.me());
    let sender: SharedString = if me {
        tr(YOU).into()
    } else {
        message.sender_name.clone().unwrap_or_default().into()
    };
    let matched = if message.matched.is_empty() {
        search::marked_terms(&message.snippet, query)
    } else {
        message.matched
    };
    let reply = message.parent.as_ref().filter(|parent| **parent != message.id).cloned();
    let placed = match (&reply, searched.is_channel()) {
        (_, false) => Placed::Chat,
        (Some(_), true) => Placed::Replied,
        (None, true) => Placed::Posted,
    };
    let thread = searched
        .is_channel()
        .then(|| reply.unwrap_or_else(|| message.id.clone()));
    FindHit {
        hit: Hit {
            target: HitTarget {
                conversation: message.conversation,
                arrival_time: message.id.parse().unwrap_or(message.sent_ms),
                message: message.id,
                thread,
            },
            chat: searched.name.clone(),
            sender,
            snippet: message.snippet.into(),
            matched,
        },
        sender: message.sender_mri,
        placed,
        files: message.files.into_iter().map(SharedString::from).collect(),
    }
}
