//! Where a `send` goes: a chat, a channel (a new post), or a channel post's thread, as the thread pane's "Reply in
//! thread" sends to the post's chain (`teams_proto::reply_chain_id`).
//!
//! - A chat or a channel as [`address::conversation`] names it. A channel by a bare id needs a team thread's id, so a
//!   write never goes to an id that only looks like a thread.
//! - A thread: `<channel>;messageid=<post>`, or the channel with `reply_to`, not both. A reply's id names its post's
//!   thread, as `thread` reads it. The post must be in the store: a sync (`messages` or `thread` on the channel) gets
//!   a new one. A post of another channel, a chat's message or an unknown id is [`ErrorCode::BadRequest`].

use teams_ctl::protocol::{CtlError, ErrorCode};
use teams_ui::Core;

use super::address::{self, engine_error};

/// What joins a channel to a post in a thread's address (`teams_proto::reply_chain_id`).
const CHAIN_JOIN: &str = ";messageid=";

/// The conversation a `send` to `chat`, a reply to `reply_to` when given, writes to (see the module docs).
///
/// # Errors
/// As [`address::conversation`]; [`ErrorCode::BadRequest`] for a post named twice, a thread of a chat, or a post the
/// channel does not hold; the engine's.
pub async fn send_target(core: &dyn Core, chat: &str, reply_to: Option<&str>) -> Result<String, CtlError> {
    let (place, post) = split(chat, reply_to)?;
    let target = address::conversation(core, place).await?;
    if target.channel && !teams_proto::is_team_thread_id(&target.id) {
        return Err(CtlError::new(
            ErrorCode::UnknownChat,
            format!(
                "no chat or channel is {place}: `ngteamsctl chats` lists the chats, `ngteamsctl teams` the channels"
            ),
        ));
    }
    let Some(post) = post else {
        return Ok(target.id);
    };
    if !target.channel {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("{place} is a chat: only a channel's post has a thread to reply in"),
        ));
    }
    let post = post_of(core, &target.id, post.trim()).await?;
    teams_proto::reply_chain_id(&target.id, &post).ok_or_else(|| no_post(&post))
}

/// The place `chat` names and the post a reply goes to, from `<channel>;messageid=<post>` or `reply_to`.
fn split<'a>(chat: &'a str, reply_to: Option<&'a str>) -> Result<(&'a str, Option<&'a str>), CtlError> {
    match (chat.rsplit_once(CHAIN_JOIN), reply_to) {
        (Some(_), Some(_)) => Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("name the post once: {chat} names it, so give no reply-to"),
        )),
        (Some((place, post)), None) => Ok((place, Some(post))),
        (None, post) => Ok((chat, post)),
    }
}

/// The post of the channel's message `id`: its own id for a post, a reply's post for a reply.
async fn post_of(core: &dyn Core, channel: &str, id: &str) -> Result<String, CtlError> {
    if id.is_empty() {
        return Err(CtlError::new(ErrorCode::BadRequest, "name the post to reply to"));
    }
    let message = core
        .message(channel.to_owned(), id.to_owned())
        .await
        .map_err(|error| engine_error(&error))?
        .ok_or_else(|| no_post(id))?;
    let roots = core
        .reply_roots(channel.to_owned())
        .await
        .map_err(|error| engine_error(&error))?;
    Ok(roots
        .into_iter()
        .find(|(reply, _)| *reply == message.id)
        .map_or(message.id, |(_, post)| post))
}

fn no_post(id: &str) -> CtlError {
    CtlError::new(
        ErrorCode::BadRequest,
        format!("the channel holds no post {id}: `ngteamsctl messages <channel>` syncs it and lists its posts"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL: &str = "19:made-up@thread.tacv2";

    #[test]
    fn a_chain_names_its_channel_and_its_post() {
        let chain = format!("{CHANNEL};messageid=1700000000000");
        assert_eq!(split(&chain, None).ok(), Some((CHANNEL, Some("1700000000000"))));
        assert_eq!(
            split("Team > Channel;messageid=17", None).ok(),
            Some(("Team > Channel", Some("17")))
        );
    }

    #[test]
    fn reply_to_names_the_post_of_a_place() {
        assert_eq!(
            split("Team > Channel", Some("17")).ok(),
            Some(("Team > Channel", Some("17")))
        );
        assert_eq!(split(CHANNEL, None).ok(), Some((CHANNEL, None)));
    }

    #[test]
    fn a_post_named_twice_is_refused() {
        let error = split(&format!("{CHANNEL};messageid=17"), Some("17")).err();
        assert_eq!(error.map(|error| error.code), Some(ErrorCode::BadRequest));
    }
}
