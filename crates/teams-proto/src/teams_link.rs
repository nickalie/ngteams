//! The links that Teams' "Copy link" gives for a chat, a channel and a message, read into what they open
//! (`docs/protocol/chat.md`, "Links to a chat, a channel or a message").
//!
//! - **A chat**: `<origin>/l/chat/<chat id, percent-encoded>/conversations?context={"contextType":"chat"}`, a 1:1
//!   chat's and a group chat's alike, without a tenant. The older `/l/chat/<id>/0` form reads the same.
//! - **A channel**: `<origin>/l/channel/<channel id, percent-encoded>/<channel name>`, with `groupId` (the team's
//!   group) and `tenantId`.
//! - **A message**: `<origin>/l/message/<conversation id, as it is>/<message id>?…`. A chat's carries only
//!   `context={"contextType":"chat"}`. A channel's carries `tenantId`, `groupId`, `parentMessageId` (its post: the
//!   post's own id for the post and for the thread), `teamName`, `channelName` and `createdTime`.
//!
//! The origin is `https://teams.microsoft.com` or `https://teams.cloud.microsoft`, in any case; `msteams:/l/…` and
//! `msteams://teams.microsoft.com/l/…` (the form the desktop is handed) read as the same path. Any other link, a
//! meeting's join link included, is `None`.

use url::Url;

use crate::ids::{is_chat_id, is_guid, is_team_thread_id};

/// The hosts whose `/l/…` links Teams gives.
const HOSTS: [&str; 2] = ["teams.microsoft.com", "teams.cloud.microsoft"];

/// The id of the account's own notes chat ("<name> (You)").
const NOTES_CHAT: &str = "48:notes";

/// What a Teams link opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// A 1:1, group or meeting chat.
    Chat { chat: String },
    /// A team's channel.
    Channel { channel: String },
    /// A message in a chat or a channel. In a channel, `post` is the post whose thread holds it (the message itself
    /// for the post).
    Message {
        conversation: String,
        message: String,
        post: Option<String>,
        /// The `createdTime` the link carries (ms), when it carries one.
        created: Option<i64>,
    },
}

/// A Teams link read: what it opens and the tenant it names, when it names one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamsLink {
    pub target: LinkTarget,
    /// The `tenantId` of the link (lowercase), when it has one.
    pub tenant: Option<String>,
}

impl TeamsLink {
    /// `url` read (see the module docs); `None` for any other link.
    #[must_use]
    pub fn read(url: &str) -> Option<Self> {
        let url = as_https(url.trim())?;
        let host = url.host_str()?;
        if url.scheme() != "https" || !HOSTS.iter().any(|known| host.eq_ignore_ascii_case(known)) {
            return None;
        }
        let mut segments = url.path_segments()?;
        if segments.next() != Some("l") {
            return None;
        }
        let kind = segments.next()?;
        let id = decoded(segments.next()?)?;
        let after = segments.next();
        let query = |key: &str| {
            url.query_pairs()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let tenant = query("tenantId")
            .filter(|tenant| is_guid(tenant))
            .map(|tenant| tenant.to_ascii_lowercase());
        let target = match kind.to_ascii_lowercase().as_str() {
            "chat" | "channel" if is_team_thread_id(&id) => LinkTarget::Channel { channel: id },
            "chat" if is_chat_id(&id) || id == NOTES_CHAT => LinkTarget::Chat { chat: id },
            "message" if is_chat_id(&id) || id == NOTES_CHAT || is_team_thread_id(&id) => {
                let message = after.filter(|message| digits(message))?.to_owned();
                let post = query("parentMessageId")
                    .filter(|post| digits(post) && is_team_thread_id(&id))
                    .or_else(|| is_team_thread_id(&id).then(|| message.clone()));
                LinkTarget::Message {
                    conversation: id,
                    message,
                    post,
                    created: query("createdTime").and_then(|created| created.parse().ok()),
                }
            }
            _ => return None,
        };
        Some(Self { target, tenant })
    }
}

/// `url` as an `https` URL: an `msteams:` link's path put under `https://teams.microsoft.com`.
fn as_https(url: &str) -> Option<Url> {
    let rest = url
        .get(..8)
        .filter(|scheme| scheme.eq_ignore_ascii_case("msteams:"))
        .map(|_| &url[8..]);
    match rest {
        Some(rest) if rest.starts_with("//") => Url::parse(&format!("https:{rest}")).ok(),
        Some(rest) if rest.starts_with('/') => Url::parse(&format!("https://{}{rest}", HOSTS[0])).ok(),
        Some(_) => None,
        None => Url::parse(url).ok(),
    }
}

/// A path segment percent-decoded, when it is UTF-8 and not empty.
fn decoded(segment: &str) -> Option<String> {
    let id = percent_encoding::percent_decode_str(segment).decode_utf8().ok()?;
    let id = id.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|byte| byte.is_ascii_digit())
}
