//! What a chat's Shared tab lists, on the wire: the files and the links that the chat's stored messages shared, the
//! newest first ([`SharedRow`]). A file's row names the message and the index that `download` takes.
//!
//! The tab's pills are [`SharedPick`] and its keyword box is `search`. A chat or a channel that shared nothing has no
//! rows: that is an answer, not an error. No message gives a file's size, so no row has one.

use serde::{Deserialize, Serialize};

use super::Cut;

/// How long the app takes at most to answer `shared`: the chat's stored messages and the names of who shared, all of
/// them together bounded by [`SHARED_NAMES`]. Past it the app answers [`super::ErrorCode::Timeout`].
pub const SHARED_ANSWER: std::time::Duration = std::time::Duration::from_secs(30);

/// How long `shared` waits for the names of who shared, all of them together; then the names that the messages
/// carried are given for those not read by then.
pub const SHARED_NAMES: std::time::Duration = std::time::Duration::from_secs(5);

/// How many rows `shared` gives without a limit.
pub const SHARED_ROWS: u32 = 50;

/// The most rows one `shared` gives.
pub const MAX_SHARED_ROWS: u32 = 1000;

/// Which items the Shared tab's pills keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedPick {
    /// Files and links, as the "Recent" pill.
    #[default]
    All,
    Files,
    Links,
}

impl SharedPick {
    /// Whether it is the default, which the wire leaves out.
    #[must_use]
    pub fn is_all(&self) -> bool {
        *self == Self::All
    }
}

/// What an item is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedKind {
    /// A file that a message carries: `download` saves it.
    #[default]
    File,
    /// A link that a message holds, or a recording that is ready.
    Link,
}

/// One item of the Shared tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedRow {
    pub kind: SharedKind,
    /// A file's name, or a link's text (else the link).
    pub name: String,
    /// Where it opens in the browser.
    pub url: String,
    /// A file's type, as `messages` names the type of an attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_type: Option<String>,
    /// When it was shared, ms since the epoch.
    pub time: i64,
    /// Who shared it (their MRI), when the message tells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
    /// Their name, as the tab shows it: the engine's, else the name that the message carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    /// The id of the message that shared it.
    pub message: String,
    /// A file's index among the attachments of its message, as `messages` lists them and `download --index` takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
}

/// The answer of `shared`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    /// The chat's or the channel's id.
    pub chat: String,
    /// Its title, as `chats` or `teams` gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub items: Vec<SharedRow>,
    /// Why the answer stopped while more items remain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<Cut>,
    /// With `cut`: the `until` (ms) that gives the next page, the last row's time, when the page ended on a whole
    /// time. Absent when the rows and the next item have one time: then only a larger `limit` gives the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}
