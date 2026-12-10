//! A group chat's Leave and Remove chat history ([`crate::chat_leave`]), from the people flyout, the chat list row's
//! menu or the header's: the dialog over everything. A chat whose history went leaves the list; the pane on it then
//! shows no chat, and Back never returns to it. Teams opened the next chat in its list there; no chat opens by itself
//! here, so nothing is read, or marked read, that the user didn't open.

use super::*;
use crate::chat_leave::{LeaveChatDialog, LeaveKind};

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
