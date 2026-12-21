//! The copy of the text selected with the mouse (`crate::message_copy`): what each message the view holds says in
//! a copy over several messages, its header in Teams' locale formats of its time (`crate::copy_time`) and the name its
//! own header shows.
//!
//! What each row gives is what Teams' copy reads of the item it is: a text message, a card and a message this build
//! does not show are Teams' "message" items (a card's and an unshown message's words are their message's sanitized
//! text); a system line is a "control" item (its row's words, an app's added line with its buttons' titles after
//! them, or an empty line for one this build does not show); a deleted message gives its header alone; a recording's or
//! a transcript's card and a channel's meeting give nothing.

use chrono::{DateTime, Local};
use gpui::App;
use icu_locale_core::Locale;
use teams_proto::chat::{SharedFile, parse_html};

use super::{Body, ChatView, Item, MessageItem, PendingItem, events, message_key, pending_key};
use crate::clock::{self, HourCycle};
use crate::copy_time;
use crate::message_copy::{self, WholeMessage};
use crate::rich_text::{self, Mentions, Rendered};
use crate::selection::MessageKey;
use crate::system_message::EventLine;

/// What a copy names the account by when the view knows no name of its own for it.
const OWN_NAME: &str = "You";

/// How a copy words each time: now, in the locale's formats, on the settings' clock.
struct Times {
    now: DateTime<Local>,
    locale: Locale,
    cycle: HourCycle,
}

impl Times {
    fn header(&self, ms: i64, name: &str) -> String {
        message_copy::header(&copy_time::copy_time(ms, &self.now, &self.locale), name)
    }
}

impl ChatView {
    /// Puts the text selected with the mouse on the clipboard, as plain text and HTML; whether there was any.
    pub fn copy_selection(&self, cx: &mut App) -> bool {
        let cycle = clock::cycle(cx);
        let times = Times {
            now: Local::now(),
            locale: copy_time::system_locale(cycle),
            cycle,
        };
        let Some((start, end)) = self.text_selection.range() else {
            return false;
        };
        let within = |key: &MessageKey| *key >= start.message && *key <= end.message;
        let own_name = self.own_name();
        let stored = self.stored_texts(&within);
        let messages = self.items.iter().filter_map(|item| match item {
            Item::Message(message) if within(&message_key(message)) => self.whole_message(message, &stored, &times, cx),
            Item::Pending(pending) if within(&pending_key(pending)) => Some(whole_pending(pending, &own_name, &times)),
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

    /// The stored content of each message `within` the selection drawn as a card or not shown, by id, sanitized
    /// as a message's text is.
    fn stored_texts(&self, within: &dyn Fn(&MessageKey) -> bool) -> Vec<(String, Rendered)> {
        let wanted = |item: &&MessageItem| {
            matches!(item.body, Body::Cards(_) | Body::Unsupported(_)) && within(&message_key(item))
        };
        self.message_items()
            .filter(wanted)
            .filter_map(|item| self.held_message(&item.id))
            .map(|message| {
                let text = rich_text::layout(&parse_html(&message.content), &Mentions::default());
                (message.id.clone(), text)
            })
            .collect()
    }

    /// A message's copy (see the module docs); `None` for one Teams' copy gives nothing of.
    fn whole_message<'r>(
        &self,
        item: &'r MessageItem,
        stored: &'r [(String, Rendered)],
        times: &Times,
        cx: &App,
    ) -> Option<(MessageKey, WholeMessage<'r>)> {
        let header = || times.header(item.arrival_time, &item.sender_name);
        // a system line's row shows no name: Teams' copy names it as the message itself does, often not at all
        let control_header = || {
            let name = self
                .held_message(&item.id)
                .and_then(|message| message.sender_name.clone())
                .unwrap_or_default();
            times.header(item.arrival_time, &name)
        };
        let stored_text = || stored.iter().find(|(id, _)| *id == item.id).map(|(_, text)| text);
        let control = |line: &EventLine, timed: bool| {
            let words = line.text();
            let words = if timed {
                format!("{} {words}", events::time_of_day(item.arrival_time, times.cycle))
            } else {
                words
            };
            WholeMessage {
                header: control_header(),
                line: Some(words),
                ..WholeMessage::default()
            }
        };
        let message = match &item.body {
            Body::Text(text) => WholeMessage {
                card_texts: self.drawn_card_texts(item, times.cycle, cx),
                ..text_message(item, header(), &text.0)
            },
            Body::Cards(_) | Body::Unsupported(_) => WholeMessage {
                header: header(),
                stored: stored_text(),
                card_texts: self.drawn_card_texts(item, times.cycle, cx),
                ..WholeMessage::default()
            },
            Body::Deleted => WholeMessage {
                header: header(),
                ..WholeMessage::default()
            },
            Body::Event(line) => {
                let mut message = control(line, false);
                let titles = self.app_added_titles(item, cx).concat();
                if let Some(words) = &mut message.line {
                    words.push_str(&titles);
                }
                message
            }
            Body::TimedEvent(line) => control(line, true),
            Body::MeetingEnded(end) => control(&end.line, true),
            Body::UnsupportedEvent(_) => WholeMessage {
                header: control_header(),
                line: Some(String::new()),
                ..WholeMessage::default()
            },
            Body::Card(_) | Body::Meeting(_) | Body::MeetingCall(_) => return None,
        };
        Some((message_key(item), message))
    }
}

/// A text message's copy: its subject, text, reactions, link previews and files.
fn text_message<'r>(item: &'r MessageItem, header: String, rendered: &'r Rendered) -> WholeMessage<'r> {
    WholeMessage {
        header,
        subject: item.subject.as_ref().map(ToString::to_string),
        rendered: Some(rendered),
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
        ..WholeMessage::default()
    }
}

/// A message on its way's copy: the account's, at the time it was written.
fn whole_pending<'r>(pending: &'r PendingItem, own_name: &str, times: &Times) -> (MessageKey, WholeMessage<'r>) {
    let message = WholeMessage {
        header: times.header(pending.created_at, own_name),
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
