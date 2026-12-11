//! The compose box's rules without GPUI, the same on the desktop and the phone: a reply's quote and the line it
//! previews, the quotes that an edit keeps, and the limits of the mention picker and of typing.
//!
//! - **A reply's quote** ([`quote_time`], [`quote_line`]): the quoted message's time (its id when numeric, as the
//!   captured reply named it) and its text on one line, at most [`PREVIEW_MAX`] characters, what it quotes left out;
//!   a message whose text a policy withheld is quoted by its notice, as anyone but its sender reads it.
//! - **An edit** ([`is_kept_quote`]): a reply's and a forward's quote stay as they were, sent again before the text.
//! - **A link's address** ([`link_address`]): what the format bar's Link makes of a typed address.

use std::time::Duration;

use teams_proto::chat::{MessageType, Node, RichText, parse_html};
use teams_store::Message;

use crate::chat_text::{policy_words, withheld};

/// The shortest gap between two typing signals: the web client's throttle (`typingIndicator.notificationFrequency`,
/// 6 000 ms; M2 Task 10, `docs/protocol/chat.md`, "Typing").
pub const TYPING_EVERY: Duration = Duration::from_secs(6);
/// The most people the mention picker lists.
pub const PICKER_MAX: usize = 8;
/// How far back from the cursor an `@` still opens the picker, in characters.
pub const MENTION_QUERY_MAX: usize = 40;
/// The longest preview a reply's quote carries, in characters.
pub const PREVIEW_MAX: usize = 300;
/// What the picker's Everyone says under its name, as the web client's does (`compose_mention_everyone_tag_label`).
pub const EVERYONE_LABEL: &str = "Notify everyone in the chat";
/// The most members a chat may have for the picker to offer Everyone: the web client offers it in no chat of more
/// than 1,000 (`compose_mention_everyone_disabled_large_roster_tooltip`).
pub const EVERYONE_MAX_MEMBERS: usize = 1000;
/// How long the picker waits, at most, for the names whose lookup runs.
pub const NAME_WAIT: Duration = Duration::from_secs(3);
/// How often a name whose lookup runs is asked again.
pub const NAME_POLL: Duration = Duration::from_millis(200);

/// A message's content as rich text.
#[must_use]
pub fn rich_text_of(message: &Message) -> RichText {
    if message.message_type == MessageType::RichTextHtml.as_str() {
        parse_html(&message.content)
    } else {
        RichText::plain(&message.content)
    }
}

/// A message's quote of another message that an edit keeps as it was: a reply's, a forward's.
#[must_use]
pub fn is_kept_quote(node: &Node) -> bool {
    matches!(node, Node::Quote(quote) if quote.message_id.is_some() || quote.forward)
}

/// The time a reply's quote of `message` names, ms: its id when that is numeric, else its arrival time.
#[must_use]
pub fn quote_time(message: &Message) -> String {
    let numeric = !message.id.is_empty() && message.id.bytes().all(|byte| byte.is_ascii_digit());
    if numeric {
        message.id.clone()
    } else {
        message.arrival_time.to_string()
    }
}

/// `text`, `message`'s text, on one line ([`one_line_of`]), or the notice of a policy that withheld it.
#[must_use]
pub fn quote_line(message: &Message, text: RichText) -> String {
    let line = one_line_of(text);
    match withheld(message.properties.as_deref()) {
        Some(notice) if line.is_empty() => policy_words(notice, false).to_owned(),
        _ => line,
    }
}

/// A text on one line (what it quotes left out; a forward's content kept), at most [`PREVIEW_MAX`] characters.
#[must_use]
pub fn one_line_of(text: RichText) -> String {
    let nodes = text
        .nodes
        .into_iter()
        .filter(|node| !matches!(node, Node::Quote(quote) if !quote.forward))
        .collect();
    let plain = RichText {
        nodes,
        truncated: false,
    }
    .plain_text();
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= PREVIEW_MAX {
        return line;
    }
    let mut cut: String = line.chars().take(PREVIEW_MAX).collect();
    cut.push('…');
    cut
}

/// Whether the renderer opens `href`: an absolute `http`, `https` or `mailto` URL.
#[must_use]
pub fn opens(href: &str) -> bool {
    let lower = href.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

/// The address a link is made to: as typed with a scheme the renderer opens (`http`, `https`, `mailto`), an address
/// with `@` and no scheme a `mailto:` one, any other `https://`; `None` when nothing was typed or it names another
/// scheme.
#[must_use]
pub fn link_address(typed: &str) -> Option<String> {
    if typed.is_empty() || typed.chars().any(char::is_whitespace) {
        return None;
    }
    if opens(typed) {
        return Some(typed.to_owned());
    }
    let lower = typed.to_ascii_lowercase();
    if typed.contains("://") || lower.starts_with("javascript:") {
        return None;
    }
    if typed.contains('@') && !typed.contains('/') {
        return Some(format!("mailto:{typed}"));
    }
    Some(format!("https://{typed}"))
}
