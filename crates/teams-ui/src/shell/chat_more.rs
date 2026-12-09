//! The chat header's "More chat options": "Mark as read" while the chat is unread, else "Mark as unread", then "Mute",
//! or "Unmute" while the chat is muted, as Teams' header menu has them (`docs/protocol/chat.md`, "Mute"). The
//! read-only mode offers no menu, and a channel's header has its own.

use super::*;
use crate::chat_list::{MORE_CHAT_OPTIONS, mark_item, mute_item};

impl Shell {
    /// The header's "..." for chat `id`, once the list has its row; none in the read-only mode.
    pub(super) fn chat_more_button(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.core.read_only() {
            return None;
        }
        let row = self.list.read(cx).row(id)?;
        let (unread, muted) = (row.unread > 0, row.mute_state());
        let (list, chat) = (self.list.downgrade(), id.to_owned());
        let button = icon_button("chat-header-more", Glyph::ELLIPSIS, MORE_CHAT_OPTIONS)
            .small()
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
                let (marking, marked) = (list.clone(), chat.clone());
                let (muting, mute_chosen) = (list.clone(), chat.clone());
                menu.min_w(px(200.0))
                    .item(mark_item("chat-header", unread).on_click(move |_, _, cx| {
                        let _ = marking.update(cx, |list, cx| list.mark(&marked, unread, cx));
                    }))
                    .when_some(muted, |menu, muted| {
                        menu.item(mute_item("chat-header", muted).on_click(move |_, _, cx| {
                            let _ = muting.update(cx, |list, cx| list.mute(&mute_chosen, !muted, cx));
                        }))
                    })
            });
        Some(selected_by("chat-header-more", button).into_any_element())
    }
}
