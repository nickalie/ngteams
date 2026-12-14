//! A right click on a message post on its way opens a menu at the pointer, in the message menu's panel and with its
//! keys ([`super::context_menu`]): "Send again", "Copy text" and "Delete", each only while the post offers it. The
//! first and the last do what the buttons under the post do. No message holds the post yet, so nothing else of a
//! message's menu applies.

use gpui::{AnyElement, ClipboardItem, Context, MouseDownEvent, SharedString, Styled as _, px};

use super::{ChatView, Entry, OnRightClick, PendingItem, copied_text, menu_entry_parts};
use crate::icons::Glyph;
use crate::l10n::tr;
use crate::sending::Again;
use crate::theme::{self, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    SendAgain,
    Copy,
    Delete,
}

impl Choice {
    fn selector(self) -> &'static str {
        match self {
            Self::SendAgain => "unsent-send-again",
            Self::Copy => "unsent-copy",
            Self::Delete => "unsent-delete",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::SendAgain => Glyph::REFRESH,
            Self::Copy => Glyph::COPY,
            Self::Delete => Glyph::TRASH,
        }
    }

    fn label(self) -> &'static str {
        tr(match self {
            Self::SendAgain => "Send again",
            Self::Copy => "Copy text",
            Self::Delete => "Delete",
        })
    }
}

/// The id an open menu keeps for `pending`: never a message's, which is a number.
fn menu_id(pending: &PendingItem) -> String {
    format!("pending-{}", pending.note.row)
}

fn text_of(pending: &PendingItem) -> Option<String> {
    let text = copied_text(&pending.body.as_ref()?.0);
    (!text.trim().is_empty()).then_some(text)
}

fn choices(pending: &PendingItem) -> Vec<Choice> {
    [
        (pending.note.again != Again::No).then_some(Choice::SendAgain),
        text_of(pending).map(|_| Choice::Copy),
        pending.note.discard.then_some(Choice::Delete),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What a right click on `pending`'s bubble calls; none on a post that offers nothing.
pub(super) fn opener(pending: &PendingItem, cx: &mut Context<ChatView>) -> Option<OnRightClick> {
    if choices(pending).is_empty() {
        return None;
    }
    let id = menu_id(pending);
    Some(Box::new(cx.listener(
        move |this, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.open_context_menu(&id, event.position, window, cx);
        },
    )))
}

impl ChatView {
    fn unsent_post(&self, id: &str) -> Option<&PendingItem> {
        self.pending_items().find(|pending| menu_id(pending) == id)
    }

    /// Whether `id` is a post on its way whose menu still has a row.
    pub(super) fn offers_unsent_menu(&self, id: &str) -> bool {
        self.unsent_post(id).is_some_and(|pending| !choices(pending).is_empty())
    }

    /// The rows of the menu of the post on its way `id`; `None` when `id` is no such post.
    pub(super) fn unsent_entries(&self, id: &str, palette: Palette, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let pending = self.unsent_post(id)?;
        let row = pending.note.row;
        let entries = choices(pending).into_iter().map(|choice| {
            let entry = Entry {
                id: choice.selector().into(),
                face: (
                    gpui::IntoElement::into_any_element(choice.glyph().icon().size(px(14.0))),
                    SharedString::from(choice.label()),
                ),
                key: None,
                colour: if choice == Choice::Delete {
                    theme::DANGER
                } else {
                    palette.foreground
                },
            };
            menu_entry_parts(entry, palette, cx, move |this, _, cx| {
                this.choose_unsent(choice, row, cx);
            })
        });
        Some(entries.collect())
    }

    fn choose_unsent(&mut self, choice: Choice, row: i64, cx: &mut Context<Self>) {
        self.close_message_menu(cx);
        match choice {
            Choice::SendAgain => self.send_again(row, cx),
            Choice::Delete => self.discard(row, cx),
            Choice::Copy => {
                let text = self
                    .pending_items()
                    .find(|pending| pending.note.row == row)
                    .and_then(text_of);
                if let Some(text) = text {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
        }
    }
}
