//! The chat list of one account, as the desktop's list shows it (`teams_ui::chat_list`), built from the engine's store:
//! each row with its name, faces, preview line, time and unread count, and a 1:1 chat's other one's presence.
//!
//! - **The order** is Teams' `MostRecent`: the latest activity first. The favourites (the `Favorites` folder of the
//!   teams read, in its order) show above the other chats, the account's own notes as "<name> (You)" among them.
//!   A team's channel among the favourites is not listed here: the teams and channels are a later part of the app.
//! - **Which chats**: 1:1, group and meeting chats, but not one that the chat service calls empty while the store
//!   holds no text of it and none unread, unless the user opened it in this run (then after the other chats).
//! - **Names**, faces and previews follow the desktop's rules (`teams_app::chat_text`). A 1:1 chat with a bot is named
//!   by the name that its messages gave, else "Bot".
//! - **Presence**: the engine watches the other one of the top [`LIST_WATCHED`] 1:1 chats, the lowest asked first, so
//!   the top ones are the latest asked. A lower row shows no presence.
//! - **A muted chat** (the folders' muted list) shows Teams' crossed-out bell for its face, no presence badge and no
//!   unread count (its unread text stays bold), as the desktop's row does.
//! - **The unread total** counts each listed chat (not a channel, not the account's own streams or notes, not a
//!   muted chat) with anything unread one time, as the desktop's tray and rail count it.
//! - **A cache** keeps each built row with what it was built from: the chat's version and last activity, its unread
//!   count and its newest message (id, version, deleted). Each load reads these again and builds a row again when one
//!   of them differs. An event can come before the store shows what it tells, so a load does not trust the events
//!   alone. The event pump also marks a row stale when its chat changes, all rows after a catch-up, and the rows named
//!   by someone whose name changed ([`Rows::note`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};

use teams_app::chat_text::{self, Clock, NAMED_MEMBERS, first_name, initials, initials_colour, joined, unnamed};
use teams_core::engine::EngineRequests;
use teams_core::{Availability, ChatListing, MAX_WATCHED, NOTES, has_presence};
use teams_store::{Conversation, ConversationKind, Member, Message};

use crate::error::MobileError;
use crate::session::Change;

/// The most conversations the list reads, as the desktop's list reads them all (`teams_ui::chat_list::ALL_CHATS`).
pub const ALL_CHATS: usize = 10_000;
/// How many of a chat's newest messages are looked through for its preview line.
pub const PREVIEW_PAGE: usize = 20;
/// How many of the top 1:1 chats' other ones the list watches: the chat view watches its senders too.
pub const LIST_WATCHED: usize = MAX_WATCHED - crate::chat::SENDERS_WATCHED - 1;

/// What kind of chat a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ChatKind {
    OneToOne,
    Group,
    Meeting,
    /// The account's own notes, its chat with itself.
    Notes,
    /// A kind that this build does not name.
    Other,
}

impl ChatKind {
    pub(crate) fn of_kind(kind: &ConversationKind) -> Self {
        match kind {
            ConversationKind::OneToOne => Self::OneToOne,
            ConversationKind::Group => Self::Group,
            ConversationKind::Meeting => Self::Meeting,
            ConversationKind::Other(_) if kind.is_meeting() => Self::Meeting,
            ConversationKind::Channel | ConversationKind::Other(_) => Self::Other,
        }
    }
}

/// Someone's presence, as a badge shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Presence {
    Available,
    Busy,
    DoNotDisturb,
    Away,
    BeRightBack,
    Offline,
    /// Not known: no badge.
    Unknown,
}

impl Presence {
    pub(crate) fn of(availability: &Availability) -> Self {
        match availability {
            Availability::Available | Availability::AvailableIdle => Self::Available,
            Availability::Busy | Availability::BusyIdle => Self::Busy,
            Availability::DoNotDisturb => Self::DoNotDisturb,
            Availability::Away => Self::Away,
            Availability::BeRightBack => Self::BeRightBack,
            Availability::Offline => Self::Offline,
            Availability::Other(_) | Availability::Unknown => Self::Unknown,
        }
    }
}

/// A face that an avatar shows: the initials of a name, in one of six colours ([`initials_colour`]); a blank face
/// without them (no name, or one that Teams draws no initials for); a bot's head for a 1:1 chat with a bot or a service.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Face {
    pub initials: String,
    /// 0 to 5: the same name, the same colour.
    pub colour: u8,
    pub bot: bool,
}

impl Face {
    pub(crate) fn of(name: &str) -> Self {
        Self {
            initials: initials(name),
            colour: initials_colour(name),
            bot: false,
        }
    }

    /// The face of someone (or a chat) called `name`, else a blank one in the colour of the `fallback` word that
    /// shows instead: never the initials of a fallback word such as "Unknown user".
    pub(crate) fn named(name: Option<&str>, fallback: &str) -> Self {
        match name {
            Some(name) => Self::of(name),
            None => Self {
                initials: String::new(),
                ..Self::of(fallback)
            },
        }
    }

    pub(crate) fn bot() -> Self {
        Self {
            initials: String::new(),
            colour: 0,
            bot: true,
        }
    }
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChatRow {
    pub id: String,
    pub kind: ChatKind,
    pub name: String,
    /// One face, or a group chat's two (half each); none for a meeting chat (its calendar shows).
    pub faces: Vec<Face>,
    /// The last message on one line.
    pub preview: String,
    /// The time of the last activity, as a list row shows it.
    pub time: String,
    pub unread: u64,
    /// A 1:1 chat's other one (the account itself for its notes), whose presence the row shows; never a bot.
    pub partner: Option<String>,
    pub presence: Presence,
    /// The account muted it: its bell shows for its face, with no presence badge or unread count.
    pub muted: bool,
}

/// The list: the favourites, then the other chats.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChatList {
    pub favorites: Vec<ChatRow>,
    pub chats: Vec<ChatRow>,
    /// The listed chats with anything unread but the muted ones, as the rail's badge counts them.
    pub unread_chats: u64,
}

/// A row as built from the store, before the clock and presence are applied.
#[derive(Clone, Debug)]
pub(crate) struct Built {
    id: String,
    kind: ChatKind,
    pub(crate) name: String,
    faces: Vec<Face>,
    preview: String,
    last_activity: Option<i64>,
    unread: u64,
    partner: Option<String>,
    /// The people whose names the row reads.
    people: Vec<String>,
    /// The people of `people` who had no name when the row was built.
    nameless: Vec<String>,
    /// What the row was built from.
    from: Source,
}

/// What a row is built from, read again by each load: when it differs, the row is built again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Source {
    version: i64,
    last_activity: Option<i64>,
    topic: Option<String>,
    unread: u64,
    /// The newest stored message: its id, version and whether it is deleted.
    newest: Option<(String, i64, bool)>,
}

impl Source {
    async fn read(requests: &EngineRequests, conversation: &Conversation) -> Self {
        let newest = requests
            .messages(conversation.id.clone(), None, 1)
            .await
            .ok()
            .and_then(|page| page.messages.into_iter().next())
            .map(|newest| (newest.id, newest.version, newest.delete_time.is_some()));
        Self {
            version: conversation.version,
            last_activity: conversation.last_activity,
            topic: conversation.topic.clone(),
            unread: requests.unread_count(conversation.id.clone()).await.unwrap_or(0),
            newest,
        }
    }
}

impl Built {
    fn row(&self, clock: &Clock, presence: Presence, muted: bool) -> ChatRow {
        ChatRow {
            id: self.id.clone(),
            kind: self.kind,
            name: self.name.clone(),
            faces: self.faces.clone(),
            preview: self.preview.clone(),
            time: self
                .last_activity
                .map(|ms| chat_text::list_time(ms, clock))
                .unwrap_or_default(),
            unread: self.unread,
            partner: self.partner.clone(),
            presence,
            muted,
        }
    }
}

/// The rows built, and what made them stale since.
#[derive(Default)]
pub(crate) struct Rows {
    state: Mutex<RowsState>,
}

#[derive(Default)]
struct RowsState {
    built: HashMap<String, Built>,
    stale: HashSet<String>,
    renamed: HashSet<String>,
    all_stale: bool,
    /// The empty chats that the user opened in this run, in that order.
    opened: Vec<String>,
}

impl Rows {
    /// Marks what `change` makes stale.
    pub(crate) fn note(&self, change: &Change) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match change {
            Change::Conversations | Change::Teams => state.all_stale = true,
            Change::Conversation { id } | Change::Messages { conversation: id } => {
                state.stale.insert(id.clone());
            }
            Change::Person { mri } => {
                state.renamed.insert(mri.clone());
            }
            Change::Typing { .. }
            | Change::Connection { .. }
            | Change::Presence { .. }
            | Change::SignedOut
            | Change::CatchUpFailed => {}
        }
    }

    /// Notes that the user opened `id`: an empty chat opened shows in the list from now on.
    pub(crate) fn opened(&self, id: &str) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.opened.iter().any(|opened| opened == id) {
            state.opened.push(id.to_owned());
        }
    }

    /// The kept row of `conversation` when it was built from `from` and neither `marks` nor a later mark make it stale.
    fn kept(&self, conversation: &Conversation, from: &Source, marks: &Marks<'_>) -> Option<Built> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let built = state.built.get(&conversation.id)?;
        let outdated = marks.all_stale
            || marks.stale.contains(&conversation.id)
            || state.all_stale
            || state.stale.contains(&conversation.id)
            || built.from != *from
            || built.people.iter().any(|mri| state.renamed.contains(mri));
        (!outdated).then(|| built.clone())
    }

    /// Starts a load: takes what is stale now, which the load builds again. A load that stops before
    /// [`Rows::keep`] gives the marks back.
    fn start(&self) -> Marks<'_> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Marks {
            rows: self,
            all_stale: std::mem::take(&mut state.all_stale),
            stale: std::mem::take(&mut state.stale),
            kept: false,
        }
    }

    /// Keeps the rows of the load that took `marks`. Someone renamed stays marked while a row still has no name for
    /// them: the event of a name can come before the store gives it.
    fn keep(&self, rows: &[Built], mut marks: Marks<'_>) {
        marks.kept = true;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.built = rows.iter().map(|row| (row.id.clone(), row.clone())).collect();
        state
            .renamed
            .retain(|mri| rows.iter().any(|row| row.nameless.contains(mri)));
    }

    fn opened_list(&self) -> Vec<String> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).opened.clone()
    }
}

/// What was stale when a load started, given back to its rows when the load stops before it keeps its rows (the app
/// cancels a load when a newer change comes).
struct Marks<'a> {
    rows: &'a Rows,
    all_stale: bool,
    stale: HashSet<String>,
    kept: bool,
}

impl Drop for Marks<'_> {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        let mut state = self.rows.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.all_stale |= self.all_stale;
        state.stale.extend(std::mem::take(&mut self.stale));
    }
}

/// Whether the chat list shows a conversation: not a channel, not one of the account's own streams.
fn listed(conversation: &Conversation) -> bool {
    !conversation.id.starts_with("48:") && conversation.kind != ConversationKind::Channel
}

/// The list of the account that `requests` reaches (see the module docs).
pub(crate) async fn list(requests: &EngineRequests, rows: &Rows, clock: &Clock) -> Result<ChatList, MobileError> {
    let conversations = requests.conversations(ALL_CHATS).await?;
    // without it (a read that failed), every chat is listed under the chats
    let listing = requests.chat_listing().await.unwrap_or_default();
    let marks = rows.start();
    let mut built = Vec::new();
    for conversation in conversations.iter().filter(|conversation| listed(conversation)) {
        let from = Source::read(requests, conversation).await;
        let row = match rows.kept(conversation, &from, &marks) {
            Some(row) => row,
            None => build(requests, conversation, from).await,
        };
        built.push(row);
    }
    rows.keep(&built, marks);
    let notes = if listing.favorites.iter().flatten().any(|id| id == NOTES) {
        Some(notes_row(requests).await)
    } else {
        None
    };
    let (favorites, chats) = arrange(built, &listing, notes, &rows.opened_list());
    let presence = watched(requests, &favorites, &chats).await;
    let (favorites, chats) = (
        shown(&favorites, &listing, &presence, clock),
        shown(&chats, &listing, &presence, clock),
    );
    let unread_chats = unread_chats(&favorites, &chats);
    Ok(ChatList {
        favorites,
        chats,
        unread_chats: u64::try_from(unread_chats).unwrap_or(u64::MAX),
    })
}

/// The rows as the list shows them, each with its partner's presence and muted when the listing's muted list has it.
fn shown(rows: &[Built], listing: &ChatListing, presence: &HashMap<String, Presence>, clock: &Clock) -> Vec<ChatRow> {
    let muted: HashSet<&str> = listing.muted.iter().map(String::as_str).collect();
    rows.iter()
        .map(|row| {
            let known = row.partner.as_ref().and_then(|mri| presence.get(mri)).copied();
            row.row(
                clock,
                known.unwrap_or(Presence::Unknown),
                muted.contains(row.id.as_str()),
            )
        })
        .collect()
}

/// The listed chats with anything unread, as the desktop rail counts them: not the notes, not a muted chat.
fn unread_chats(favorites: &[ChatRow], chats: &[ChatRow]) -> usize {
    favorites
        .iter()
        .chain(chats)
        .filter(|row| row.kind != ChatKind::Notes && row.unread > 0 && !row.muted)
        .count()
}

/// The favourites in their order (`notes` the account's own notes' row, when it is one of them), and the other chats
/// without the empty ones, but for those `opened`, which come after the others in the order they were opened.
fn arrange(
    rows: Vec<Built>,
    listing: &ChatListing,
    mut notes: Option<Built>,
    opened: &[String],
) -> (Vec<Built>, Vec<Built>) {
    let empty: HashSet<&str> = listing.empty.iter().map(String::as_str).collect();
    let (mut rows, mut hidden): (Vec<Built>, Vec<Built>) = rows
        .into_iter()
        .partition(|row| !(empty.contains(row.id.as_str()) && row.preview.is_empty() && row.unread == 0));
    for id in opened {
        if let Some(at) = hidden.iter().position(|row| &row.id == id) {
            rows.push(hidden.remove(at));
        }
    }
    let mut favorites = Vec::new();
    for id in listing.favorites.iter().flatten() {
        if id == NOTES {
            favorites.extend(notes.take());
        } else if let Some(at) = rows.iter().position(|row| &row.id == id) {
            favorites.push(rows.remove(at));
        }
    }
    (favorites, rows)
}

/// The presence of the other one of the top [`LIST_WATCHED`] 1:1 chats, asked lowest first.
async fn watched(requests: &EngineRequests, favorites: &[Built], chats: &[Built]) -> HashMap<String, Presence> {
    let mut partners: Vec<&String> = Vec::new();
    for partner in favorites.iter().chain(chats).filter_map(|row| row.partner.as_ref()) {
        if partners.len() == LIST_WATCHED {
            break;
        }
        if !partners.contains(&partner) {
            partners.push(partner);
        }
    }
    let mut known = HashMap::new();
    for mri in partners.into_iter().rev() {
        let availability = requests.presence(mri.clone()).await.unwrap_or(Availability::Unknown);
        known.insert(mri.clone(), Presence::of(&availability));
    }
    known
}

/// A chat's row, from the store. A query that fails leaves its part empty: the row still shows.
async fn build(requests: &EngineRequests, conversation: &Conversation, from: Source) -> Built {
    let id = conversation.id.clone();
    let members = requests.members(id.clone()).await.unwrap_or_default();
    let mut page = requests
        .messages(id.clone(), None, PREVIEW_PAGE)
        .await
        .map(|page| page.messages)
        .unwrap_or_default();
    if page.is_empty()
        && let Ok(Some(preview)) = requests.conversation_preview(id.clone()).await
    {
        page.push(preview);
    }
    let unread = from.unread;
    let naming = name_of(requests, conversation, &members, &page).await;
    Built {
        kind: ChatKind::of_kind(&conversation.kind),
        name: naming.name,
        faces: naming.faces,
        preview: chat_text::preview(&page, requests.me()),
        last_activity: conversation.last_activity,
        unread,
        partner: naming.partner,
        people: naming.people,
        nameless: naming.nameless,
        from,
        id,
    }
}

/// The account's own notes' row: "<name> (You)", its preview from the stored notes.
async fn notes_row(requests: &EngineRequests) -> Built {
    let naming = notes_naming(requests).await;
    let page = requests
        .messages(NOTES.to_owned(), None, PREVIEW_PAGE)
        .await
        .map(|page| page.messages)
        .unwrap_or_default();
    Built {
        id: NOTES.to_owned(),
        kind: ChatKind::Notes,
        faces: naming.faces,
        name: naming.name,
        preview: chat_text::preview(&page, requests.me()),
        last_activity: None,
        unread: 0,
        nameless: naming.nameless,
        partner: naming.partner,
        people: naming.people,
        from: Source::default(),
    }
}

/// What the account's own notes are called, in its row and its header: "<name> (You)", with the account's face and
/// presence.
pub(crate) async fn notes_naming(requests: &EngineRequests) -> Naming {
    let me = requests.me().to_owned();
    let name = requests.person(me.clone()).await.ok().and_then(|person| person.name);
    Naming {
        name: name
            .as_ref()
            .map_or_else(|| "You".to_owned(), |name| format!("{name} (You)")),
        faces: vec![Face::named(name.as_deref(), "You")],
        nameless: if name.is_none() { vec![me.clone()] } else { Vec::new() },
        partner: Some(me.clone()),
        people: vec![me],
    }
}

/// What a chat is called, its faces, and whose names and presence it reads.
pub(crate) struct Naming {
    pub(crate) name: String,
    pub(crate) faces: Vec<Face>,
    pub(crate) partner: Option<String>,
    pub(crate) people: Vec<String>,
    /// The people of `people` who have no name yet.
    pub(crate) nameless: Vec<String>,
}

/// What a chat is called, as its row names it (see the module docs).
pub(crate) async fn name_of(
    requests: &EngineRequests,
    conversation: &Conversation,
    members: &[Member],
    page: &[Message],
) -> Naming {
    let me = requests.me();
    let kind = ChatKind::of_kind(&conversation.kind);
    let topic = conversation
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|topic| !topic.is_empty())
        .filter(|_| kind != ChatKind::OneToOne);
    // a meeting's chat shows its calendar, never its people: only its topic is read
    if let Some(topic) = topic
        && kind == ChatKind::Meeting
    {
        return Naming {
            name: topic.to_owned(),
            faces: Vec::new(),
            partner: None,
            people: Vec::new(),
            nameless: Vec::new(),
        };
    }
    let others = others(conversation, members, me, page);
    if others.is_empty() {
        return alone(topic);
    }
    let mut shown: Vec<(String, Option<String>)> = Vec::new();
    for mri in others.iter().take(NAMED_MEMBERS) {
        let name = requests.person(mri.clone()).await.ok().and_then(|person| person.name);
        shown.push((mri.clone(), name));
    }
    let people: Vec<String> = shown.iter().map(|(mri, _)| mri.clone()).collect();
    let nameless: Vec<String> = shown
        .iter()
        .filter(|(_, name)| name.is_none())
        .map(|(mri, _)| mri.clone())
        .collect();
    if kind == ChatKind::OneToOne && others.len() == 1 {
        let (mri, name) = shown.swap_remove(0);
        return one_to_one(mri, name, people, nameless);
    }
    let faces = if kind == ChatKind::Group && others.len() > 1 {
        halves(&shown)
    } else {
        Vec::new()
    };
    let (name, named) = match topic {
        Some(topic) => (topic.to_owned(), true),
        None => (
            members_named(&shown, others.len().saturating_sub(NAMED_MEMBERS)),
            shown.iter().all(|(_, name)| name.is_some()),
        ),
    };
    let faces = if faces.is_empty() && kind != ChatKind::Meeting {
        vec![Face::named(named.then_some(name.as_str()), &name)]
    } else {
        faces
    };
    Naming {
        name,
        faces,
        partner: None,
        people,
        nameless,
    }
}

/// A chat with nobody else in it: called by its topic, else "Chat" with a blank face.
fn alone(topic: Option<&str>) -> Naming {
    Naming {
        name: topic.unwrap_or("Chat").to_owned(),
        faces: vec![Face::named(topic, "Chat")],
        partner: None,
        people: Vec::new(),
        nameless: Vec::new(),
    }
}

/// A group chat's two faces: those of the first two members `shown`, blank for one without a name.
fn halves(shown: &[(String, Option<String>)]) -> Vec<Face> {
    shown
        .iter()
        .take(2)
        .map(|(mri, name)| Face::named(name.as_deref(), unnamed(mri)))
        .collect()
}

/// A 1:1 chat with `mri`, called `name` when it has one. A bot or a service has no presence and shows a bot's head, as
/// the desktop draws it.
fn one_to_one(mri: String, name: Option<String>, people: Vec<String>, nameless: Vec<String>) -> Naming {
    let face = if has_presence(&mri) {
        Face::named(name.as_deref(), unnamed(&mri))
    } else {
        Face::bot()
    };
    let shown = name.unwrap_or_else(|| unnamed(&mri).to_owned());
    Naming {
        faces: vec![face],
        name: shown,
        partner: has_presence(&mri).then_some(mri),
        people,
        nameless,
    }
}

/// The chat's members other than `me`. A 1:1 chat without stored members gives the one its id names: a bot (`28:`)
/// when a message of `page` came from that bot.
fn others(conversation: &Conversation, members: &[Member], me: &str, page: &[Message]) -> Vec<String> {
    let mut others: Vec<String> = members
        .iter()
        .map(|member| member.mri.clone())
        .filter(|mri| mri != me)
        .collect();
    if others.is_empty() && conversation.kind == ConversationKind::OneToOne {
        let partner = chat_text::one_to_one_partner(&conversation.id, me);
        let bot = partner
            .as_deref()
            .and_then(|partner| partner.strip_prefix("8:orgid:"))
            .map(|bare| format!("28:{bare}"))
            .filter(|bot| {
                page.iter()
                    .filter_map(|message| message.sender.as_deref())
                    .any(|sender| sender.eq_ignore_ascii_case(bot))
            });
        others.extend(bot.or(partner));
    }
    others
}

/// A group chat without a topic, by the first names of the members `shown` (alphabetically, `more` others counted).
fn members_named(shown: &[(String, Option<String>)], more: usize) -> String {
    let mut names: Vec<String> = shown
        .iter()
        .map(|(mri, name)| match name {
            Some(name) => first_name(name).to_owned(),
            None => unnamed(mri).to_owned(),
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    joined(&names, more)
}

#[cfg(test)]
#[path = "../tests/support/chat_list_rows.rs"]
mod tests;
