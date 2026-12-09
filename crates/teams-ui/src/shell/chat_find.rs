//! Find in chat ([`crate::chat_find`]) beside the chat or channel shown: Ctrl+F or the header's search button opens it
//! over that conversation; a result goes to its message there ([`Shell::open_message`]) with the words found marked.
//! Each conversation keeps its own pane: another conversation shown hides it, and back there it shows again with its
//! query and results, as Teams' does.

use super::*;
use crate::chat_find::{ChatFind, ChatFindEvent, Searched};
use crate::compose::Compose;
use gpui_component::Selectable as _;

impl Shell {
    /// Find in chat of the conversation shown, while it is open.
    #[must_use]
    pub fn chat_find(&self) -> Option<&Entity<ChatFind>> {
        let (Main::Chat(shown) | Main::Channel(shown)) = &self.main else {
            return None;
        };
        self.finds.get(shown).map(|(find, _)| find)
    }

    /// Ctrl+F: Find in chat over the conversation shown, its box taking the keyboard (empty when new, else its query
    /// selected). Nothing without one.
    pub fn find_in_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(searched) = self.searched(cx) else {
            return;
        };
        if !self.finds.contains_key(&searched.id) {
            let id = searched.id.clone();
            let (core, trace) = (Arc::clone(&self.core), Arc::clone(&self.trace));
            let find = cx.new(|cx| ChatFind::new(core, trace, searched, window, cx));
            let events = cx.subscribe_in(&find, window, |this: &mut Self, find, event, window, cx| match event {
                ChatFindEvent::OpenMessage(target, terms) => {
                    this.find_open_message(target.clone(), terms.clone(), window, cx);
                }
                ChatFindEvent::OpenFile(url) => cx.open_url(url),
                ChatFindEvent::Closed => {
                    let id = find.read(cx).conversation().to_owned();
                    this.close_find(&id, window, cx);
                }
            });
            self.finds.insert(id, (find, events));
        }
        self.channel_details = None;
        self.close_switcher(window, cx);
        self.close_search(cx);
        if let Some(find) = self.chat_find().cloned() {
            find.update(cx, |find, cx| find.focus(window, cx));
        }
        cx.notify();
    }

    /// The conversation shown, as Find in chat searches it: its name, and a channel's team's group.
    fn searched(&self, cx: &App) -> Option<Searched> {
        match &self.main {
            Main::Chat(id) => Some(Searched {
                id: id.clone(),
                name: self
                    .list
                    .read(cx)
                    .row(id)
                    .map_or_else(|| SharedString::from(tr("Chat")), |row| row.name.clone()),
                channel: None,
            }),
            Main::Channel(id) => {
                let place = self.channel_team(id, cx);
                Some(Searched {
                    id: id.clone(),
                    name: place.as_ref().map_or_else(
                        || SharedString::from(tr("Channel")),
                        |(_, channel)| channel.name.clone().into(),
                    ),
                    channel: Some(place.and_then(|(team, _)| team.group_id).unwrap_or_default()),
                })
            }
            _ => None,
        }
    }

    /// The team and channel of channel `id`, as the teams list holds them.
    pub(super) fn channel_team(&self, id: &str, cx: &App) -> Option<(teams_store::Team, teams_store::TeamChannel)> {
        self.teams.read(cx).teams()?.iter().find_map(|team| {
            let channel = team.channels.iter().find(|channel| channel.id == id)?;
            Some((team.clone(), channel.clone()))
        })
    }

    /// Goes to a result's message, the words found marked in it; the keyboard stays on the results, as Escape from the
    /// message takes it back to them in Teams.
    fn find_open_message(
        &mut self,
        target: HitTarget,
        terms: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (thread, message) = (
            target.thread.clone().unwrap_or_else(|| target.message.clone()),
            target.message.clone(),
        );
        self.open_message(target, window, cx);
        match (&self.main, &self.chat, &self.channel) {
            (Main::Chat(_), Some(chat), _) => chat.update(cx, |chat, cx| chat.mark_found(message, terms, cx)),
            (Main::Channel(_), _, Some((channel, _))) => {
                channel.update(cx, |channel, cx| channel.mark_found(&thread, message, terms, cx));
            }
            _ => {}
        }
        if let Some(find) = self.chat_find().cloned() {
            find.update(cx, |find, cx| find.keep_results_focused(window, cx));
        }
    }

    /// Closes Find in chat over `id`; the keyboard goes back to the conversation's box (in a channel, the open
    /// thread's, else the posts'), or to the shell.
    fn close_find(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.finds.remove(id);
        match self.conversation_compose(cx) {
            Some(compose) => compose.update(cx, |compose, cx| compose.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    fn conversation_compose(&self, cx: &App) -> Option<Entity<Compose>> {
        let view = match (&self.main, &self.chat, &self.channel) {
            (Main::Chat(id), Some(chat), _) if chat.read(cx).conversation() == id => chat.clone(),
            (Main::Channel(id), _, Some((channel, _))) if channel.read(cx).channel() == id.as_str() => {
                let channel = channel.read(cx);
                channel
                    .thread()
                    .map_or_else(|| channel.posts().clone(), |(_, thread)| thread.clone())
            }
            _ => return None,
        };
        Some(view.read(cx).compose().clone())
    }

    /// The header's "Find in chat" ("Find in channel") button, selected while the pane is open.
    pub(super) fn find_header_button(&self, id: &str, channel: bool, cx: &mut Context<Self>) -> AnyElement {
        let tip = if channel { "Find in channel" } else { "Find in chat" };
        let open = self.finds.contains_key(id);
        crate::icons::selected_by(
            "chat-header-find",
            crate::icons::icon_button_with_key("chat-header-find", Glyph::SEARCH, tip, &crate::chat_find::FindInChat)
                .selected(open)
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    let shown = match &this.main {
                        Main::Chat(id) | Main::Channel(id) => id.clone(),
                        _ => return,
                    };
                    if let Some((find, _)) = this.finds.get(&shown) {
                        find.clone().update(cx, ChatFind::close);
                    } else {
                        this.find_in_chat(window, cx);
                    }
                })),
        )
        .into_any_element()
    }

    /// `conversation` (the pane drawn for `id`) with Find in chat beside it while it is open over `id`, else the
    /// channel's details while they are.
    pub(super) fn with_find(&self, id: &str, conversation: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let side = match self.finds.get(id) {
            Some((find, _)) => Some(find.clone().into_any_element()),
            None => self.channel_details_pane(id, cx),
        };
        let Some(side) = side else {
            return conversation;
        };
        div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w_0().h_full().child(conversation))
            .child(side)
            .into_any_element()
    }
}
