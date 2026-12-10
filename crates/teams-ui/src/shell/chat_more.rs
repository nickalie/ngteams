//! The chat header's "More chat options", as Teams' header menu has it: "Mark as read" while the chat is unread, else
//! "Mark as unread", then "Mute", or "Unmute" while the chat is muted (`docs/protocol/chat.md`, "Mute"). A group chat
//! adds "Leave" under a rule, or "Remove chat history" once the account left it ([`crate::chat_leave`]). The read-only
//! mode offers no menu, and a channel's header has its own.

use gpui::DismissEvent;
use gpui_component::Selectable as _;
use gpui_component::menu::PopupMenu;

use super::*;
use crate::chat_leave::LeaveKind;
use crate::chat_list::{MORE_CHAT_OPTIONS, leave_item, mark_item, mute_item};

/// The chat header's "More chat options" menu, while it is open, with the chat it opened on. Its entries act on that
/// chat and hold its state from the time it opened, so the menu closes once the main view leaves that chat.
#[derive(Default)]
pub(super) struct More {
    open: Option<(String, Entity<PopupMenu>, Subscription)>,
}

impl More {
    /// Closes the menu unless `main` still shows the chat it opened on.
    pub(super) fn keep_on(&mut self, main: &Main) {
        if !matches!((main, &self.open), (Main::Chat(id), Some((on, ..))) if id == on) {
            self.open = None;
        }
    }

    fn menu_of(&self, chat: &str) -> Option<&Entity<PopupMenu>> {
        self.open
            .as_ref()
            .filter(|(on, ..)| on == chat)
            .map(|(_, menu, _)| menu)
    }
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
        let button = icon_button("chat-header-more", Glyph::ELLIPSIS, MORE_CHAT_OPTIONS)
            .small()
            .selected(self.header_more.menu_of(id).is_some())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_header_more(window, cx)));
        let menu = self.header_more.menu_of(id).map(|menu| {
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
        let open = self.header_more.open.take();
        cx.notify();
        let Main::Chat(id) = &self.main else { return };
        if open.is_some_and(|(on, ..)| on == *id) {
            return;
        }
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
        let on = shown.chat.clone();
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
                    menu.separator()
                        .item(leave_item("chat-header", kind).on_click(move |_, window, cx| {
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
        self.header_more.open = Some((on, menu, dismissed));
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
