//! Find in chat ([`crate::chat_find`]) beside the chat or channel shown: Ctrl+F opens it over that conversation, or
//! gives its box the keyboard again; a result goes to its message there ([`Shell::open_message`]). Another
//! conversation or page shown closes it.

use super::*;
use crate::chat_find::{ChatFind, ChatFindEvent};

impl Shell {
    /// Find in chat, while it is open.
    #[must_use]
    pub fn chat_find(&self) -> Option<&Entity<ChatFind>> {
        self.find.as_ref().map(|(find, _)| find)
    }

    /// Ctrl+F: Find in chat over the conversation shown, its box taking the keyboard. Nothing without one.
    pub fn find_in_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, channel) = match &self.main {
            Main::Chat(id) => (id.clone(), false),
            Main::Channel(id) => (id.clone(), true),
            _ => return,
        };
        if self.chat_find().is_none_or(|find| find.read(cx).conversation() != id) {
            let name = if channel {
                self.channel
                    .as_ref()
                    .filter(|(view, _)| view.read(cx).channel() == id.as_str())
                    .map_or_else(|| SharedString::from("Channel"), |(_, chosen)| chosen.name.clone())
            } else {
                self.list
                    .read(cx)
                    .row(&id)
                    .map_or_else(|| SharedString::from("Chat"), |row| row.name.clone())
            };
            let (core, trace) = (Arc::clone(&self.core), Arc::clone(&self.trace));
            let find = cx.new(|cx| ChatFind::new(core, trace, (id, name, channel), window, cx));
            let events = cx.subscribe_in(&find, window, |this: &mut Self, _, event, window, cx| match event {
                ChatFindEvent::OpenMessage(target) => this.open_message(target.clone(), window, cx),
                ChatFindEvent::Closed => this.close_find(window, cx),
            });
            self.find = Some((find, events));
        }
        self.close_switcher(window, cx);
        self.close_search(cx);
        if let Some(find) = self.chat_find() {
            find.update(cx, |find, cx| find.focus(window, cx));
        }
        cx.notify();
    }

    /// Closes Find in chat; the keyboard goes back to the chat's box, or to the shell.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        match (&self.main, &self.chat) {
            (Main::Chat(id), Some(chat)) if chat.read(cx).conversation() == id => {
                let compose = chat.read(cx).compose().clone();
                compose.update(cx, |compose, cx| compose.focus(window, cx));
            }
            _ => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    /// Drops Find in chat once its conversation isn't shown.
    pub(super) fn drop_stale_find(&mut self, cx: &App) {
        let shown = match &self.main {
            Main::Chat(id) | Main::Channel(id) => Some(id.as_str()),
            _ => None,
        };
        if let Some(find) = self.chat_find()
            && shown != Some(find.read(cx).conversation())
        {
            self.trace
                .record(&TraceLine::new("chat-find", "closed").conversation(find.read(cx).conversation()));
            self.find = None;
        }
    }

    /// `conversation` (the pane drawn for `id`) with Find in chat beside it, when it is open over `id`.
    pub(super) fn with_find(&self, id: &str, conversation: AnyElement, cx: &App) -> AnyElement {
        let Some(find) = self.chat_find().filter(|find| find.read(cx).conversation() == id) else {
            return conversation;
        };
        div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w_0().h_full().child(conversation))
            .child(find.clone())
            .into_any_element()
    }
}
