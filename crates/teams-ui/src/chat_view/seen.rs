//! The send status of the account's own messages, as Teams shows it in the column right of the bubble.
//!
//! - **Sending** (an empty circle): a post whose row is not sent yet, its files shared first ([`teams_core::Holds`]).
//! - **Sent** (a circle with a check): on the newest own message the service took, also while a later post is on its
//!   way, as browser Teams shows it.
//! - **Seen** (the eye; "Seen", in a group chat "Seen by everyone"): on the newest own message that every other person
//!   in the chat read, as the members' read horizons say ([`Core::member_horizons`]); a newer one keeps its check
//!   beside it. Teams shows one eye, not the readers' faces. In a group chat of more than [`MAX_RECEIPT_PEOPLE`]
//!   people, and with the "send read receipts" setting off, no message is shown seen.
//! - **Failed** (a red alert circle): the post was not sent; its row's line under it says so and offers "Send again".
//! - **May have arrived** (the same red alert circle): the post's outcome is unknown; its row's line warns before
//!   "Send again".
//!
//! The members and their horizons are read when the newest own message changes, and then every [`SEEN_POLL`] while it
//! is not seen and the chat is shown: no push of another member's read receipt was ever seen
//! (`docs/protocol/trouter.md`). The members are read from the store and can change (or be stored late), so they are
//! read on each poll; the service's horizons are read only while the members last read can show a message seen.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, div, px, rgb,
};
use teams_proto::chat::MemberHorizon;

use super::{ChatView, Item, Place, Visibility};
use crate::icons::Glyph;
use crate::sending::RowState;
use crate::theme::{self, Palette};

/// How often the members' read horizons are read again while the newest own message is not seen.
pub const SEEN_POLL: Duration = Duration::from_secs(10);

/// The most people (the account too) in a group chat whose read receipts Teams shows.
pub const MAX_RECEIPT_PEOPLE: usize = 20;

/// The side of the status icon.
const MARK: f32 = 14.0;

/// Where one of the account's own messages stands, as its mark shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendStatus {
    Sending,
    Sent,
    Seen,
    Failed,
    MayHaveArrived,
}

impl SendStatus {
    /// The status of a post whose row is in `state`.
    #[must_use]
    pub fn of_row(state: RowState) -> Self {
        match state {
            RowState::Sending | RowState::Waiting => Self::Sending,
            RowState::Sent => Self::Sent,
            RowState::Denied | RowState::Failed | RowState::EarlierSession => Self::Failed,
            RowState::MayHaveArrived => Self::MayHaveArrived,
        }
    }

    /// The trace's and the tests' name for it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Seen => "seen",
            Self::Failed => "failed",
            Self::MayHaveArrived => "may-have-arrived",
        }
    }

    /// What its tooltip says; `group`: in a chat of more than one other person.
    #[must_use]
    pub fn tip(self, group: bool) -> &'static str {
        match self {
            Self::Sending => "Sending",
            Self::Sent => "Sent",
            Self::Seen if group => "Seen by everyone",
            Self::Seen => "Seen",
            Self::Failed => "Failed to send",
            Self::MayHaveArrived => "May have arrived",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Sending => Glyph::CIRCLE,
            Self::Sent => Glyph::CIRCLE_CHECK,
            Self::Seen => Glyph::EYE,
            Self::Failed | Self::MayHaveArrived => Glyph::CIRCLE_ALERT,
        }
    }
}

/// What the view knows of who read the account's own messages.
#[derive(Default)]
pub(super) struct SeenBy {
    /// The chat's people other than the account, as its members were last read: none until then.
    others: Option<Vec<String>>,
    /// Their last read message's arrival time, by MRI.
    horizons: HashMap<String, i64>,
    /// The newest own message held (its id and arrival time), as the rows were last built.
    pub(super) newest_own: Option<(String, i64)>,
    /// The newest own message that everyone read, as the rows and the horizons last were.
    seen_mark: Option<String>,
    /// A read of the members and their horizons is under way.
    reading: bool,
    /// The poll's task, while the view lives.
    poll: Option<Task<()>>,
}

impl SeenBy {
    /// Whether every other person in the chat read up to `arrival`.
    fn seen(&self, arrival: i64) -> bool {
        self.read_by_all().is_some_and(|read| read >= arrival)
    }

    /// Up to where every other person in the chat read: the oldest of their horizons; none while one has none.
    fn read_by_all(&self) -> Option<i64> {
        let others = self.others.as_ref().filter(|others| receipts_shown(others))?;
        others
            .iter()
            .map(|other| self.horizons.get(other).copied())
            .collect::<Option<Vec<i64>>>()?
            .into_iter()
            .min()
    }

    /// Whether the chat can show a message seen: true until its members are read.
    fn receipts_possible(&self) -> bool {
        self.others.as_deref().is_none_or(receipts_shown)
    }

    /// Whether the chat has more than one other person.
    fn group(&self) -> bool {
        self.others.as_ref().is_some_and(|others| others.len() > 1)
    }
}

impl ChatView {
    /// Starts the poll of the members' read horizons, in a chat (not a channel, not the account's own notes).
    pub(super) fn watch_seen(&mut self, cx: &mut Context<Self>) {
        if self.place != Place::Chat || self.conversation == teams_core::NOTES {
            return;
        }
        self.seen_by.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SEEN_POLL).await;
                if this.update(cx, ChatView::ask_seen).is_err() {
                    break;
                }
            }
        }));
    }

    /// Whether the members and their horizons are worth a read now: the chat is shown, read receipts are on, and its
    /// newest own message is not seen yet.
    fn seen_wanted(&self, cx: &App) -> bool {
        self.seen_by.poll.is_some()
            && self.shown == Visibility::Shown
            && self.settings.read(cx).sends_read_receipts()
            && self
                .seen_by
                .newest_own
                .as_ref()
                .is_some_and(|(_, arrival)| !self.seen_by.seen(*arrival))
    }

    /// Reads the chat's members, and their read horizons while the members known can show a message seen, when wanted
    /// and no read is under way; members that now can show it get their horizons read at once.
    pub(super) fn ask_seen(&mut self, cx: &mut Context<Self>) {
        if self.seen_by.reading || !self.seen_wanted(cx) {
            return;
        }
        self.seen_by.reading = true;
        let members = self.core.members(self.conversation.clone());
        let horizons = self
            .seen_by
            .receipts_possible()
            .then(|| self.core.member_horizons(self.conversation.clone()));
        cx.spawn(async move |this, cx| {
            let members = members.await.ok();
            let skipped = horizons.is_none();
            let horizons = match horizons {
                Some(horizons) => horizons.await.ok().flatten(),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.seen_read(members, horizons, cx);
                if skipped && this.seen_by.receipts_possible() {
                    this.ask_seen(cx);
                }
            });
        })
        .detach();
    }

    /// Keeps what a read of the members and their horizons brought: a part that failed keeps what was known.
    fn seen_read(
        &mut self,
        members: Option<Vec<teams_store::Member>>,
        horizons: Option<Vec<MemberHorizon>>,
        cx: &mut Context<Self>,
    ) {
        self.seen_by.reading = false;
        let me = self.core.me().to_owned();
        if let Some(members) = members {
            self.seen_by.others = Some(
                members
                    .into_iter()
                    .map(|member| member.mri)
                    .filter(|mri| mri.starts_with("8:") && *mri != me)
                    .collect(),
            );
        }
        for horizon in horizons.into_iter().flatten() {
            let Some(read) = horizon
                .horizon
                .last_read_arrival
                .and_then(|read| i64::try_from(read).ok())
            else {
                continue;
            };
            let kept = self.seen_by.horizons.entry(horizon.mri).or_insert(read);
            *kept = (*kept).max(read);
        }
        self.place_seen_mark();
        cx.notify();
    }

    /// Notes the newest own message the rows hold; a new one has its horizons read at once.
    pub(super) fn note_newest_own(&mut self, cx: &mut Context<Self>) {
        let newest = self.items.iter().rev().find_map(|item| match item {
            Item::Message(message) if marked(message) => Some((message.id.clone(), message.arrival_time)),
            _ => None,
        });
        self.place_seen_mark();
        if newest != self.seen_by.newest_own {
            self.seen_by.newest_own = newest;
            self.ask_seen(cx);
        }
    }

    /// Finds the newest own message that everyone read, for its eye.
    fn place_seen_mark(&mut self) {
        let read = self.seen_by.read_by_all();
        self.seen_by.seen_mark = read.and_then(|read| {
            self.items.iter().rev().find_map(|item| match item {
                Item::Message(message) if marked(message) && message.arrival_time <= read => Some(message.id.clone()),
                _ => None,
            })
        });
    }

    /// The status a held own message shows, in a chat: the eye on the newest one everyone read, the check on the
    /// newest one when nobody read that far.
    #[must_use]
    pub fn send_status(&self, id: &str, cx: &App) -> Option<SendStatus> {
        if self.place != Place::Chat {
            return None;
        }
        let receipts = self.settings.read(cx).sends_read_receipts();
        if receipts && self.seen_by.seen_mark.as_deref() == Some(id) {
            return Some(SendStatus::Seen);
        }
        let (newest, _) = self.seen_by.newest_own.as_ref()?;
        (newest == id).then_some(SendStatus::Sent)
    }

    /// The newest own message's status as the view shows it, with its id (a post on its way: `pending-<row>`).
    #[must_use]
    pub fn own_status(&self, cx: &App) -> Option<(String, SendStatus)> {
        if let Some(pending) = self.pending_items().last() {
            return Some((
                format!("pending-{}", pending.note.row),
                SendStatus::of_row(pending.note.state),
            ));
        }
        let (id, _) = self.seen_by.newest_own.as_ref()?;
        Some((id.clone(), self.send_status(id, cx)?))
    }

    /// Whether the chat has more than one other person.
    pub(super) fn group_receipts(&self) -> bool {
        self.seen_by.group()
    }
}

/// Whether a chat whose people other than the account are `others` shows read receipts.
fn receipts_shown(others: &[String]) -> bool {
    !others.is_empty() && others.len() < MAX_RECEIPT_PEOPLE
}

/// Whether `message` can carry a send status: the account's own, neither a system line nor deleted.
fn marked(message: &super::MessageItem) -> bool {
    message.own && !message.body.is_system() && !matches!(message.body, super::Body::Deleted)
}

/// The column right of an own bubble, with its status mark when it has one; test selector `send-status-<key>`.
pub(super) fn mark_column(key: &str, status: Option<SendStatus>, group: bool, palette: Palette) -> AnyElement {
    let column = div().w(px(super::MARK_COLUMN)).flex_none().self_end().pb_1().pl_2();
    let Some(status) = status else {
        return column.into_any_element();
    };
    let colour = if matches!(status, SendStatus::Failed | SendStatus::MayHaveArrived) {
        theme::DANGER
    } else {
        palette.brand
    };
    let tip = SharedString::from(crate::l10n::tr(status.tip(group)));
    let selector = format!("send-status-{key}");
    column
        .child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .size(px(MARK))
                .text_color(rgb(colour))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .child(status.glyph().icon().size(px(MARK))),
        )
        .into_any_element()
}
