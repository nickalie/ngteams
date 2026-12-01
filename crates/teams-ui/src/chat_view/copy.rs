//! The copy of the text selected with the mouse (`crate::message_copy`): what each message the view holds says in
//! a copy over several messages, its header in the time and the name its own header shows.

use chrono::Local;
use gpui::App;
use teams_proto::chat::SharedFile;

use super::{Body, ChatView, Item, MessageItem, PendingItem, message_key, pending_key};
use crate::clock::{self, HourCycle};
use crate::message_copy::{self, WholeMessage};
use crate::selection::MessageKey;

/// What a copy names the account by when the view knows no name of its own for it.
const OWN_NAME: &str = "You";

impl ChatView {
    /// Puts the text selected with the mouse on the clipboard, as plain text and HTML; whether there was any.
    pub fn copy_selection(&self, cx: &mut App) -> bool {
        let cycle = clock::cycle(cx);
        let own_name = self.own_name();
        let messages = self.items.iter().filter_map(|item| match item {
            Item::Message(message) => whole_message(message, cycle),
            Item::Pending(pending) => Some(whole_pending(pending, &own_name, cycle)),
            _ => None,
        });
        let Some(copied) = self.text_selection.copied(messages) else {
            return false;
        };
        cx.write_to_clipboard(copied.clipboard_item());
        true
    }

    /// The account's name as its own messages carry it, else as the engine knows it.
    fn own_name(&self) -> String {
        self.items
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::Message(message) if message.own && !message.sender_name.is_empty() => {
                    Some(message.sender_name.to_string())
                }
                _ => None,
            })
            .or_else(|| {
                self.shown(self.core.me())
                    .and_then(|shown| shown.name.as_ref())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| OWN_NAME.to_owned())
    }
}

/// A message's copy, when its text is shown (a card, a system line and a deleted message have none).
fn whole_message(item: &MessageItem, cycle: HourCycle) -> Option<(MessageKey, WholeMessage<'_>)> {
    let Body::Text(text) = &item.body else {
        return None;
    };
    let time = clock::message_time(item.arrival_time, &Local::now(), cycle);
    let message = WholeMessage {
        header: message_copy::header(&time, &item.sender_name),
        subject: item.subject.as_ref().map(ToString::to_string),
        rendered: Some(&text.0),
        reactions: item
            .reactions
            .iter()
            .map(|reaction| (reaction.key.clone(), reaction.count()))
            .collect(),
        previews: item
            .links
            .iter()
            .map(|preview| (preview.title.clone(), preview.description.clone()))
            .collect(),
        files: files(&item.files),
    };
    Some((message_key(item), message))
}

/// A message on its way's copy: the account's, at the time it was written.
fn whole_pending<'r>(pending: &'r PendingItem, own_name: &str, cycle: HourCycle) -> (MessageKey, WholeMessage<'r>) {
    let time = clock::message_time(pending.created_at, &Local::now(), cycle);
    let message = WholeMessage {
        header: message_copy::header(&time, own_name),
        rendered: pending.body.as_ref().map(|text| &*text.0),
        files: files(&pending.files),
        ..WholeMessage::default()
    };
    (pending_key(pending), message)
}

/// Each file's name and the link Teams' copy gives it.
fn files(files: &[SharedFile]) -> Vec<(String, Option<String>)> {
    files
        .iter()
        .map(|file| {
            (
                file.name.clone(),
                file.object_url.clone().or_else(|| file.share_url.clone()),
            )
        })
        .collect()
}
