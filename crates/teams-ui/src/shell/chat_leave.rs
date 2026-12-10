//! A group chat's Leave and Remove chat history ([`crate::chat_leave`]), from the people flyout, the chat list row's
//! menu or the header's: the dialog over everything. A chat whose history went leaves the list; the pane on it then
//! shows no chat, and Back never returns to it. Teams opened the next chat in its list there; no chat opens by itself
//! here, so nothing is read, or marked read, that the user didn't open.

use gpui::DismissEvent;
use gpui_component::Selectable as _;
use gpui_component::menu::{PopupMenu, PopupMenuItem};

use super::*;
use crate::chat_leave::{LeaveChatDialog, LeaveKind};
use crate::chat_list::{mark_item, mute_item};

impl Shell {
    /// Asks "Leave this chat?" (or "Remove chat history?") on group chat `chat`; nothing in the read-only mode.
    pub fn open_leave(&mut self, chat: String, kind: LeaveKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.read_only() {
            return;
        }
        self.people.open = None;
        let (core, trace) = (Arc::clone(&self.core), Arc::clone(&self.trace));
        let dialog = cx.new(|cx| LeaveChatDialog::new(core, trace, chat, kind, window, cx));
        self.show_team_dialog(&dialog, window, cx);
    }

    /// The history of `chat` went: a pane showing it shows no chat.
    pub(super) fn chat_hidden(&mut self, chat: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = Main::Chat(chat.to_owned());
        self.history.forget(&shown);
        if self.main != shown {
            return;
        }
        self.main = Main::Nothing;
        self.chat = None;
        self.chat_events = None;
        self.list.update(cx, |list, cx| list.select(None, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }
}

/// The chat header's "More chat options" menu, while it is open.
#[derive(Default)]
pub(super) struct More {
    open: Option<(Entity<PopupMenu>, Subscription)>,
}

impl Shell {
    /// The chat header's "...", as Teams' "More chat options": "Mark as read" or "Mark as unread", then "Mute" or
    /// "Unmute" (`docs/protocol/chat.md`, "Mute"). A group chat adds "Leave" under a rule. A chat the account left has
    /// no Mute, and "Remove chat history" in place of Leave. None until the list has the chat's row, nor in the
    /// read-only mode.
    pub(super) fn header_more_button(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.list.read(cx).row(id)?;
        if self.core.read_only() {
            return None;
        }
        let button = icon_button("chat-header-more", Glyph::ELLIPSIS, crate::chat_list::MORE_CHAT_OPTIONS)
            .small()
            .selected(self.header_more.open.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_header_more(window, cx)));
        let menu = self.header_more.open.as_ref().map(|(menu, _)| {
            div().absolute().top(gpui::relative(1.0)).right_0().child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .debug_selector(|| "chat-header-more-menu".to_owned())
                                .child(menu.clone()),
                        ),
                )
                .with_priority(1),
            )
        });
        Some(
            div()
                .relative()
                .child(selected_by("chat-header-more", button))
                .children(menu)
                .into_any_element(),
        )
    }

    /// Opens the open chat's "More chat options" menu, or closes it.
    pub fn toggle_header_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.header_more.open.take().is_some() {
            cx.notify();
            return;
        }
        let Main::Chat(id) = &self.main else { return };
        let Some(row) = self.list.read(cx).row(id) else { return };
        if self.core.read_only() {
            return;
        }
        let shown = HeaderMore {
            chat: row.id.clone(),
            unread: row.unread > 0,
            muted: row.mute_state().filter(|_| !row.left),
            last: (row.kind == RowKind::Group).then_some(if row.left {
                LeaveKind::RemoveHistory
            } else {
                LeaveKind::Leave
            }),
        };
        self.open_header_more(shown, window, cx);
    }

    fn open_header_more(&mut self, shown: HeaderMore, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let HeaderMore {
                chat,
                unread,
                muted,
                last,
            } = shown.clone();
            let (marked, muting, gone) = (
                (weak.clone(), chat.clone()),
                (weak.clone(), chat.clone()),
                (weak.clone(), chat),
            );
            menu.min_w(px(200.0))
                .item(mark_item("chat-header", unread).on_click(move |_, _, cx| {
                    let (weak, chat) = &marked;
                    let _ = weak.update(cx, |this, cx| this.header_mark(chat, unread, cx));
                }))
                .when_some(muted, |menu, muted| {
                    menu.item(mute_item("chat-header", muted).on_click(move |_, _, cx| {
                        let (weak, chat) = &muting;
                        let _ = weak.update(cx, |this, cx| this.header_mute(chat, !muted, cx));
                    }))
                })
                .when_some(last, move |menu, kind| {
                    let (label, glyph, key) = match kind {
                        LeaveKind::RemoveHistory => (crate::chat_leave::REMOVE_HISTORY, Glyph::TRASH, "remove-history"),
                        LeaveKind::Leave => (crate::chat_people::LEAVE, Glyph::USER_LEFT, "leave"),
                    };
                    let entry = more_item(format!("chat-header-{key}"), label, glyph);
                    menu.separator().item(entry.on_click(move |_, window, cx| {
                        let (weak, chat) = &gone;
                        let _ = weak.update(cx, |this, cx| this.header_leave(chat, kind, window, cx));
                    }))
                })
        });
        let dismissed = cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.header_more.open = None;
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.header_more.open = Some((menu, dismissed));
        cx.notify();
    }

    /// The header menu's "Mark as read" (`read`) or "Mark as unread" on `chat`.
    fn header_mark(&mut self, chat: &str, read: bool, cx: &mut Context<Self>) {
        self.header_more.open = None;
        self.list.update(cx, |list, cx| list.mark(chat, read, cx));
        cx.notify();
    }

    /// The header menu's "Mute" (`muted`) or "Unmute" on `chat`.
    fn header_mute(&mut self, chat: &str, muted: bool, cx: &mut Context<Self>) {
        self.header_more.open = None;
        self.list.update(cx, |list, cx| list.mute(chat, muted, cx));
        cx.notify();
    }

    /// The header menu's "Leave" or "Remove chat history" on `chat`: its dialog.
    fn header_leave(&mut self, chat: &str, kind: LeaveKind, window: &mut Window, cx: &mut Context<Self>) {
        self.header_more.open = None;
        self.open_leave(chat.to_owned(), kind, window, cx);
    }
}

/// What the header's "More chat options" offers on the chat it opened on.
#[derive(Clone)]
struct HeaderMore {
    chat: String,
    unread: bool,
    /// The chat's Mute state; none for a chat that can't be muted, or one the account left.
    muted: Option<bool>,
    /// The entry under the rule: a group chat's Leave, or Remove chat history once the account left.
    last: Option<LeaveKind>,
}

/// A menu entry, drawn in the theme of the moment it is drawn.
fn more_item(id: String, label: &'static str, glyph: Glyph) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        let palette = theme::current(cx);
        let id = id.clone();
        div()
            .debug_selector(move || id.clone())
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1p5()
            .text_color(rgb(palette.foreground))
            .child(glyph.icon().size(px(16.0)))
            .child(tr(label))
    })
}
