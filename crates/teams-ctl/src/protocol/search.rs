//! `search` on the wire: what the app's search gives, as its results' tabs do.
//!
//! - **Messages** (the default [`SearchTab`]): the store's hits in the listed chats and the service's hits, channel
//!   messages and messages older than the store included, once each, the newest first. Each row says where it came
//!   from ([`HitSource`]) and its place: the chat's title, or `<team> > <channel>`.
//! - **People** and **Files**: the service's People and Files tabs.
//!
//! The service part is bounded by [`SEARCH_ANSWER`]. If the service fails or answers later, the answer gives the
//! store's part and says what is missing ([`ServiceGap`]). That alone is never an error.

use serde::{Deserialize, Serialize};

use super::{CtlError, ErrorCode};

/// How long the app waits at most for the service's part of `search`: one read, bounded by the transport's 30 s.
/// Past it the answer gives the store's hits and says [`ServiceGap::Timeout`].
pub const SEARCH_ANSWER: std::time::Duration = std::time::Duration::from_secs(30);

/// A tab of the app's search results, which `search --kind` names (`tab` on the wire).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchTab {
    /// The store's and the service's messages.
    #[default]
    Messages,
    /// The service's people.
    People,
    /// The service's files.
    Files,
}

impl SearchTab {
    /// Whether this is the default tab, which the wire leaves out.
    #[must_use]
    pub fn is_messages(&self) -> bool {
        *self == Self::Messages
    }
}

/// Whether `tab` takes the time window `since`..`until`: the People tab takes none.
///
/// # Errors
/// [`ErrorCode::BadRequest`] for a window on the People tab.
pub fn search_window(tab: SearchTab, since: Option<i64>, until: Option<i64>) -> Result<(), CtlError> {
    if tab == SearchTab::People && (since.is_some() || until.is_some()) {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            "--since and --until keep messages and files, not people",
        ));
    }
    Ok(())
}

/// Where a search hit came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HitSource {
    /// The store's own search found it (the service may have found it too).
    Store,
    /// Only the service found it: a channel's message, one older than the store, or one of a chat not listed.
    Service,
}

/// Why the service's part of a search answer is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceGap {
    /// The service did not answer, or its answer did not read.
    Failed,
    /// The service did not answer within [`SEARCH_ANSWER`].
    Timeout,
}

/// A file that the service's search found, as the search's Files tab lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRow {
    pub name: String,
    /// Where it opens: its web link.
    pub url: String,
    /// Its type as its extension says (`pptx`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Its site or folder, as the service names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_by: Option<String>,
    /// When it was last changed (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<i64>,
    /// The text around the match, plain.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub snippet: String,
}
