//! A group chat's Leave and Remove chat history, as browser Teams asks them (seen 2026-12-09 with lab accounts,
//! `docs/protocol/chat-service.md`, "Leaving a group chat"):
//!
//! - **"Leave this chat?"** (the people flyout's, the chat list row's and the header's Leave): "This chat will stay
//!   in your list but you can hide it anytime or remove chat history now.", a "Remove chat history" box ("This will
//!   remove the chat from your list and search. It affects you only."), then Cancel and Leave.
//! - **"Remove chat history?"** (the header's menu, on a chat the account left): "This will remove the chat from your
//!   list and search. It affects you only.", then Cancel and Remove.
//! - **What a confirm does**: Leave goes out through the outbox ([`Action::LeaveChat`]), its button busy until the
//!   outbox settles it; with the box ticked, or on Remove, the history goes next ([`Action::RemoveChatHistory`]).
//!   Then the dialog closes: a chat left stays in the list ("You can't send messages..."), a chat whose history went
//!   leaves it ([`TeamDialogEvent::ChatHidden`]). Teams closed its dialog at once and said nothing when its leave
//!   failed; here the dialog stays and says so, and a leave that went but whose history didn't asks only for that.
//!
//! Escape or Cancel closes it, but not while its writes are out. Traced: `chat-leave opened`, `left`, `removed` (the chat), never a name.

use std::sync::Arc;

use gpui::{
    AsyncWindowContext, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, Styled as _, Task, WeakEntity, Window, div, rgb,
};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use teams_core::{Action, EngineError, Reply};
use teams_store::OutboxState;

use crate::bridge::Core;
use crate::icons::{Spinning as _, selected_by};
use crate::l10n::tr;
use crate::sending::settled_row_unowned;
use crate::team_dialogs::{TeamDialogEvent, buttons, problem, selected_by_full, surface, title};
use crate::theme;
use crate::trace::{TraceLine, ViewTrace};

/// The dialog's title before a leave, as Teams words it.
pub const LEAVE_TITLE: &str = "Leave this chat?";
/// What it says under the title.
pub const LEAVE_ABOUT: &str =
    "This chat will stay in your list but you can hide it anytime or remove chat history now.";
/// The box, and the header menu's entry on a chat the account left.
pub const REMOVE_HISTORY: &str = "Remove chat history";
/// What the box does, under it; and what "Remove chat history?" says.
pub const REMOVE_ABOUT: &str = "This will remove the chat from your list and search. It affects you only.";
/// The title of the header menu's Remove chat history.
pub const REMOVE_TITLE: &str = "Remove chat history?";
/// What the dialog says when the leave didn't go.
pub const NOT_LEFT: &str = "We couldn't take you out of the chat. Check your connection and try again.";
/// What it says when the leave went but the history didn't.
pub const NOT_REMOVED: &str = "You left the chat, but we couldn't remove its history. Try again.";

/// What the dialog asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveKind {
    /// "Leave this chat?", with the box.
    Leave,
    /// "Remove chat history?", on a chat the account left.
    RemoveHistory,
}

/// The dialog (see the module docs).
pub struct LeaveChatDialog {
    core: Arc<dyn Core>,
    trace: Arc<ViewTrace>,
    chat: String,
    kind: LeaveKind,
    /// The "Remove chat history" box.
    ticked: bool,
    problem: Option<&'static str>,
    working: Option<Task<()>>,
    focus: FocusHandle,
}

impl EventEmitter<TeamDialogEvent> for LeaveChatDialog {}

impl LeaveChatDialog {
    /// The dialog on group chat `chat`, focused.
    pub fn new(
        core: Arc<dyn Core>,
        trace: Arc<ViewTrace>,
        chat: String,
        kind: LeaveKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        trace.record(&TraceLine::new("chat-leave", "opened").conversation(&chat));
        Self {
            core,
            trace,
            chat,
            kind,
            ticked: false,
            problem: None,
            working: None,
            focus,
        }
    }

    /// What it asks.
    #[must_use]
    pub fn kind(&self) -> LeaveKind {
        self.kind
    }

    /// The chat it is on.
    #[must_use]
    pub fn chat(&self) -> &str {
        &self.chat
    }

    /// Whether the "Remove chat history" box is ticked.
    #[must_use]
    pub fn ticked(&self) -> bool {
        self.ticked
    }

    /// Ticks or unticks the box.
    pub fn set_ticked(&mut self, ticked: bool, cx: &mut Context<Self>) {
        self.ticked = ticked;
        cx.notify();
    }

    /// Whether its confirm is out, waiting for the outbox.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.working.is_some()
    }

    /// What went wrong, while it says so.
    #[must_use]
    pub fn problem(&self) -> Option<&'static str> {
        self.problem
    }

    /// Closes it, unless its writes are out: closing then would drop what is still to go, and its outcome.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            cx.emit(TeamDialogEvent::Closed);
        }
    }

    /// Leave, or Remove: the writes go out one after the other (see the module docs).
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.core.read_only() {
            return;
        }
        self.problem = None;
        let (core, chat) = (Arc::clone(&self.core), self.chat.clone());
        let leave = self.kind == LeaveKind::Leave;
        let remove = !leave || self.ticked;
        self.working = Some(cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let mut outcome = Outcome::Done { removed: false };
                if leave {
                    let action = Action::LeaveChat {
                        conversation: chat.clone(),
                    };
                    if !left(core.as_ref(), action, cx).await {
                        outcome = Outcome::NotLeft;
                    }
                }
                if remove && outcome != Outcome::NotLeft {
                    outcome = if removed(core.as_ref(), chat, cx).await {
                        Outcome::Done { removed: true }
                    } else {
                        Outcome::NotRemoved
                    };
                }
                let _ = this.update(cx, |this, cx| this.done(outcome, leave, cx));
            },
        ));
        cx.notify();
    }

    fn done(&mut self, outcome: Outcome, left: bool, cx: &mut Context<Self>) {
        self.working = None;
        if left && outcome != Outcome::NotLeft {
            self.trace
                .record(&TraceLine::new("chat-leave", "left").conversation(&self.chat));
        }
        match outcome {
            Outcome::NotLeft => self.problem = Some(NOT_LEFT),
            // the leave went: what is left to do is Remove chat history alone
            Outcome::NotRemoved => {
                self.kind = LeaveKind::RemoveHistory;
                self.problem = Some(NOT_REMOVED);
            }
            Outcome::Done { removed } => {
                if removed {
                    self.trace
                        .record(&TraceLine::new("chat-leave", "removed").conversation(&self.chat));
                }
                cx.emit(if removed {
                    TeamDialogEvent::ChatHidden(self.chat.clone())
                } else {
                    TeamDialogEvent::Closed
                });
            }
        }
        cx.notify();
    }

    /// Its title, its sentence and its button's word.
    fn words(&self) -> (&'static str, &'static str, &'static str) {
        match self.kind {
            LeaveKind::Leave => (LEAVE_TITLE, LEAVE_ABOUT, "Leave"),
            LeaveKind::RemoveHistory => (REMOVE_TITLE, REMOVE_ABOUT, "Remove"),
        }
    }

    /// The box and what it does, under it.
    fn tick(&self, cx: &mut Context<Self>) -> gpui::Div {
        let palette = theme::current(cx);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(selected_by_full(
                "chat-leave-tick",
                Checkbox::new("chat-leave-tick")
                    .label(tr(REMOVE_HISTORY))
                    .checked(self.ticked)
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, checked: &bool, _, cx| this.set_ticked(*checked, cx))),
            ))
            .child(
                div()
                    .pl_6()
                    .text_xs()
                    .text_color(rgb(palette.muted_foreground))
                    .child(tr(REMOVE_ABOUT)),
            )
    }
}

/// What the writes came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    NotLeft,
    NotRemoved,
    Done { removed: bool },
}

/// Whether the account is out of the chat: the outbox sent its leave, or the engine finds it gone already (a leave
/// whose outcome wasn't known, whose own event came after).
async fn left(core: &dyn Core, leave: Action, cx: &AsyncWindowContext) -> bool {
    match core.write(leave).await {
        Err(EngineError::NotAMember { .. }) => true,
        answer => sent(core, Reply::ready(answer), cx).await,
    }
}

/// Whether the chat's history is gone: the outbox sent its removal, or the store no longer holds the chat (an earlier
/// removal whose outcome wasn't known, or a catch-up that forgot it with the removal's row).
async fn removed(core: &dyn Core, chat: String, cx: &AsyncWindowContext) -> bool {
    let removal = Action::RemoveChatHistory {
        conversation: chat.clone(),
    };
    sent(core, core.write(removal), cx).await || matches!(core.conversation(chat).await, Ok(None))
}

/// Whether the outbox sent the row `reply` names. The watch ends once the engine stopped (a sign-out), so the dialog
/// can close.
async fn sent(core: &dyn Core, reply: Reply<teams_store::OutboxEntry>, cx: &AsyncWindowContext) -> bool {
    settled_row_unowned(core, reply, cx.background_executor())
        .await
        .is_some_and(|row| row.state == OutboxState::Sent)
}

impl Render for LeaveChatDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        let (heading, about, confirm) = self.words();
        let busy = self.busy();
        let tick = (self.kind == LeaveKind::Leave).then(|| self.tick(cx));
        surface("chat-leave-dialog", palette, window)
            .key_context("TeamDialog")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.cancel(cx);
                }
            }))
            .child(title(SharedString::from(heading)))
            .child(div().text_sm().child(tr(about)))
            .children(tick)
            .children(self.problem.map(|words| problem("chat-leave-problem", words)))
            .child(
                buttons()
                    .child(selected_by(
                        "chat-leave-cancel",
                        Button::new("chat-leave-cancel")
                            .outline()
                            .label(tr("Cancel"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    ))
                    .child(selected_by(
                        "chat-leave-ok",
                        Button::new("chat-leave-ok")
                            .primary()
                            .label(tr(confirm))
                            .spinning(busy)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    )),
            )
    }
}

impl Focusable for LeaveChatDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
