//! The structure of a message's text on the wire ([`TextParts`]), beside the row's plain `text`: the quotes, the
//! links, the mentions, where a forwarded message came from, and whether the app read only the first part of it.
//!
//! The plain `text` keeps the structure with marks too: a quote's lines start with `> `, after a line that names
//! its sender when the quote names one (`> <name> wrote:`; a plain quote has only its `> ` lines), or
//! `> Forwarded from <name>:` for a forwarded message (`> Forwarded:` for a forward in it); a link whose text is not
//! its URL is `<text> (<url>)`; a mention is `@<name>`; a list's items start with `- ` or `<n>. `; a table's rows are
//! `| <cell> | <cell> |`; a block of code is in a ```` ``` ```` fence; a cut message's text is followed by the line
//! [`CUT_MARK`] (its cards' text comes after it). The sender's own words can hold these marks too: the JSON fields
//! are the structure.

use serde::{Deserialize, Serialize};

/// The line after the text of a message that the app gives only in part (`truncated`); its cards' text comes after it.
pub const CUT_MARK: &str = "[cut: the app gives only the first part of this message]";

/// What a message's text holds besides its words. Each field is left out when it is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextParts {
    /// The quotes in its text, in their order, but a quote in another quote comes before it: a reply's quote of
    /// another message, or a plain quote.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<QuoteRow>,
    /// The links in its text, in their order, each with the URL that the app opens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hyperlinks: Vec<HyperlinkRow>,
    /// The mentions in its own text, in their order: a mention in a reply's quote or a forward is the original's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<MentionRow>,
    /// Where a forwarded message came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded: Option<ForwardedRow>,
    /// The content was longer than the app reads, or its text or its quotes', links' and mentions' rows longer than
    /// the app gives: they are only their first part. Left out when `false`.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub truncated: bool,
}

/// A quote: the quoted message's id and sender where the quote names them, and what the quote shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteRow {
    /// The quoted message's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The quoted message's sender's MRI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    /// The quote's own text: a quote in it is left out, as it is a row of its own.
    pub text: String,
}

/// A link: the text it shows and the URL it opens.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyperlinkRow {
    pub text: String,
    pub url: String,
}

/// A mention: the name it shows, and whom it names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionRow {
    pub name: String,
    /// The MRI of the person, the bot or the tag, when the message names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mri: Option<String>,
    /// The kind of mention as the message names it: `person`, `bot`, `everyone`, `tag`, `channel`, `team` or
    /// another word; absent when the message does not list the mention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// Where a forwarded message came from, as the header over its card names it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedRow {
    /// The original's sender's MRI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    /// When the original was sent (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// The chat that the original was sent in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    /// The original message's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_parts_add_nothing_to_a_row() -> Result<(), serde_json::Error> {
        assert_eq!(serde_json::to_string(&TextParts::default())?, "{}");
        let parts: TextParts = serde_json::from_str("{}")?;
        assert_eq!(parts, TextParts::default());
        Ok(())
    }

    #[test]
    fn parts_cross_the_wire() -> Result<(), serde_json::Error> {
        let parts = TextParts {
            quotes: vec![QuoteRow {
                message: Some("1".to_owned()),
                sender: Some("8:orgid:a".to_owned()),
                sender_name: Some("A".to_owned()),
                text: "hi".to_owned(),
            }],
            hyperlinks: vec![HyperlinkRow {
                text: "docs".to_owned(),
                url: "https://example.com/".to_owned(),
            }],
            mentions: vec![MentionRow {
                name: "B".to_owned(),
                mri: Some("8:orgid:b".to_owned()),
                kind: Some("person".to_owned()),
            }],
            forwarded: Some(ForwardedRow {
                sender: Some("8:orgid:c".to_owned()),
                at: Some(5),
                ..ForwardedRow::default()
            }),
            truncated: true,
        };
        let line = serde_json::to_string(&parts)?;
        assert!(line.contains(r#""truncated":true"#), "{line}");
        assert_eq!(serde_json::from_str::<TextParts>(&line)?, parts);
        Ok(())
    }
}
