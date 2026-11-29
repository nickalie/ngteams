//! The rich text of `send` and `edit`: markdown and mentions, which the app makes into the message's text as its
//! compose box makes it.
//!
//! - **Markdown** (`markdown`): bold, italic, strikethrough, inline code, blocks of code, lists, quotes, headings,
//!   rules and links. Each line break in a paragraph stays a line break. Without it, the text is plain, as before.
//! - **Mentions** ([`Mention`]): each one is the person (or everyone) at each `@<name>` in the text. The app knows
//!   only the chat's other members, and everyone in a group chat; not a bot that its compose box can also offer.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{CtlError, ErrorCode};

/// The `who` of a mention of everyone in a group chat, as the compose box's Everyone.
pub const EVERYONE: &str = "everyone";

/// A mention in the text of a `send` or an `edit` (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mention {
    /// The person's MRI (`8:orgid:…`) or UPN, or [`EVERYONE`].
    pub who: String,
    /// The text the mention shows, at `@<name>` in the text. Without it, the app uses the person's name as the
    /// compose box shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Mention {
    /// The `@<name>` that `text` must hold, when the mention names it.
    #[must_use]
    pub fn tag(&self) -> Option<String> {
        self.name.as_ref().map(|name| format!("@{name}"))
    }
}

impl FromStr for Mention {
    type Err = String;

    /// A mention as the command line gives it: `<who>` or `<who>=<name>`.
    fn from_str(given: &str) -> Result<Self, Self::Err> {
        let (who, name) = match given.split_once('=') {
            Some((who, name)) => (who.trim(), Some(name.trim())),
            None => (given.trim(), None),
        };
        if who.is_empty() {
            return Err("name whom to mention: an MRI, a UPN or `everyone`".to_owned());
        }
        if name.is_some_and(str::is_empty) {
            return Err(format!("the mention of {who} has an empty name after `=`"));
        }
        Ok(Self {
            who: who.to_owned(),
            name: name.map(str::to_owned),
        })
    }
}

/// Whether `text` holds the `@<name>` of each mention that names one.
///
/// # Errors
/// [`ErrorCode::BadRequest`] that names the first `@<name>` the text does not hold.
pub fn mentions_placed(text: &str, mentions: &[Mention]) -> Result<(), CtlError> {
    match mentions.iter().filter_map(Mention::tag).find(|tag| !text.contains(tag)) {
        Some(tag) => Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("the text holds no {tag}: write it where the mention goes"),
        )),
        None => Ok(()),
    }
}
