//! A thread's own events as the lines of a chat, in the desktop's words (`teams_ui::system_message`): members added,
//! joined, left or removed, the chat's name set or taken away, a meeting chat's chat policy and an app added. A meeting
//! chat names everyone by name, the account too. The line is plain text: the desktop's unverified mark after an
//! anonymous member's name is not here.
//!
//! An event that Teams hides ([`ThreadEvent::Hidden`]) stays apart from one that this build does not read (`None`),
//! so that a view can show its placeholder for the second, as the desktop does.

use teams_proto::chat::{
    AppAdded, ChatEvent, ChatPolicy, Members, MessageType, Removed, ThreadActivity, TopicUpdate, chat_event,
    thread_activity,
};

use super::is_meeting_chat;

/// A day, ms: how far back shared history reaches is told in days.
const DAY_MS: u64 = 24 * 60 * 60 * 1_000;

/// How people are named in a thread's event.
pub trait Naming {
    /// Whether `mri` is the account.
    fn is_me(&self, mri: &str) -> bool;
    /// Someone's name: their profile's, else `carried` (the name the event gives), else a placeholder; never an MRI.
    fn name(&self, mri: &str, carried: Option<&str>) -> String;
}

/// A meeting chat's naming: everyone by name, the account too.
struct ByName<'n>(&'n dyn Naming);

impl Naming for ByName<'_> {
    fn is_me(&self, _: &str) -> bool {
        false
    }

    fn name(&self, mri: &str, carried: Option<&str>) -> String {
        self.0.name(mri, carried)
    }
}

/// What a thread's event shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadEvent {
    /// A line in Teams' words.
    Line(String),
    /// Nothing: Teams does not show it (a bot added or removed).
    Hidden,
}

/// What a thread's event of `message_type` with `content` in `conversation` shows; `None` for any other type and for a
/// shape that no capture showed.
#[must_use]
pub fn thread_event(message_type: &str, content: &str, conversation: &str, names: &dyn Naming) -> Option<ThreadEvent> {
    let by_name = ByName(names);
    let meeting = is_meeting_chat(conversation);
    let names: &dyn Naming = if meeting { &by_name } else { names };
    if message_type == MessageType::AddMember.as_str() {
        return added(&thread_activity(content)?, names);
    }
    Some(match chat_event(message_type, content)? {
        ChatEvent::MembersJoined(members) => ThreadEvent::Line(joined(&members, meeting, names)),
        ChatEvent::MembersLeft(members) => ThreadEvent::Line(left(&members, meeting, names)),
        ChatEvent::MembersRemoved(removed) => removed_line(&removed, conversation, names),
        ChatEvent::TopicUpdated(update) => ThreadEvent::Line(topic_line(&update, meeting, names)),
        ChatEvent::MeetingChatPolicy(policy) => ThreadEvent::Line(policy_line(policy).to_owned()),
        ChatEvent::AppAdded(added) => ThreadEvent::Line(app_added(&added, names)),
        _ => return None,
    })
}

/// The people a thread's event names, whose names a view asks for.
#[must_use]
pub fn event_people(message_type: &str, content: &str) -> Vec<String> {
    if message_type == MessageType::AddMember.as_str() {
        return thread_activity(content)
            .map(|activity| activity.initiator.into_iter().chain(activity.targets).collect())
            .unwrap_or_default();
    }
    match chat_event(message_type, content) {
        Some(ChatEvent::MembersJoined(members) | ChatEvent::MembersLeft(members)) => {
            members.members.into_iter().map(|member| member.mri).collect()
        }
        Some(ChatEvent::MembersRemoved(removed)) => std::iter::once(removed.initiator).chain(removed.targets).collect(),
        Some(ChatEvent::TopicUpdated(update)) => vec![update.initiator],
        Some(ChatEvent::AppAdded(added)) => vec![added.initiator],
        _ => Vec::new(),
    }
}

/// Whether `sender` is a thread itself (`19:…`), never a person.
fn is_thread(sender: &str) -> bool {
    sender.starts_with("19:")
}

/// `mine` when `mri` is the account, else the name of `mri` before `theirs`.
fn by_actor(names: &dyn Naming, mri: &str, mine: &str, theirs: &str) -> String {
    if names.is_me(mri) {
        mine.to_owned()
    } else {
        format!("{} {theirs}", names.name(mri, None))
    }
}

/// Whom it was done to: "you" for the account.
fn object(names: &dyn Naming, mri: &str) -> String {
    if names.is_me(mri) {
        "you".to_owned()
    } else {
        names.name(mri, None)
    }
}

/// "A", "A and B", "A and 3 others": Teams' list of the people a line names.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, rest @ ..] => format!("{one} and {}", others(rest.len())),
    }
}

/// "1 other", "3 others".
fn others(count: usize) -> String {
    if count == 1 {
        "1 other".to_owned()
    } else {
        format!("{count} others")
    }
}

/// `singular` for one person, else `plural` (the account alone takes `plural`: "You were").
fn verb<'a>(members: &Members, names: &dyn Naming, singular: &'a str, plural: &'a str) -> &'a str {
    match members.members.as_slice() {
        [one] if !names.is_me(&one.mri) => singular,
        _ => plural,
    }
}

fn member_names(members: &Members, names: &dyn Naming) -> String {
    let called: Vec<String> = members
        .members
        .iter()
        .map(|member| {
            if names.is_me(&member.mri) {
                "You".to_owned()
            } else {
                names.name(&member.mri, member.name.as_deref())
            }
        })
        .collect();
    listed(&called)
}

fn joined(members: &Members, meeting: bool, names: &dyn Naming) -> String {
    let rest = if members.temporary {
        verb(
            members,
            names,
            "has temporarily joined the chat.",
            "have temporarily joined the chat.",
        )
    } else if meeting {
        verb(
            members,
            names,
            "was invited to the meeting.",
            "were invited to the meeting.",
        )
    } else {
        "joined the conversation."
    };
    format!("{} {rest}", member_names(members, names))
}

fn left(members: &Members, meeting: bool, names: &dyn Naming) -> String {
    let rest = if meeting && !members.temporary {
        "left the chat."
    } else {
        verb(
            members,
            names,
            "no longer has access to the chat.",
            "no longer have access to the chat.",
        )
    };
    format!("{} {rest}", member_names(members, names))
}

/// `ThreadActivity/AddMember`: who added whom (and how much history they were shared), or who joined by themself.
fn added(activity: &ThreadActivity, names: &dyn Naming) -> Option<ThreadEvent> {
    let initiator = activity.initiator.as_deref()?;
    let targets: Vec<&String> = activity
        .targets
        .iter()
        .filter(|target| target.as_str() != initiator)
        .collect();
    if targets.is_empty() {
        return Some(ThreadEvent::Line(by_actor(
            names,
            initiator,
            "You joined the conversation.",
            "joined the conversation.",
        )));
    }
    // a lone bot added: Teams shows nothing
    if let [one] = targets.as_slice()
        && one.starts_with("28:")
    {
        return Some(ThreadEvent::Hidden);
    }
    let whom: Vec<String> = targets.iter().map(|target| object(names, target)).collect();
    let rest = format!("{} to the chat{}.", listed(&whom), share_clause(activity));
    Some(ThreadEvent::Line(by_actor(
        names,
        initiator,
        &format!("You added {rest}"),
        &format!("added {rest}"),
    )))
}

/// How much history an addition shared, only as far as the event says it plainly (see the desktop's rule).
fn share_clause(activity: &ThreadActivity) -> String {
    match (activity.share_history_time.as_known(), activity.event_time.as_known()) {
        (Some(0), _) => " and shared all chat history".to_owned(),
        (Some(since), Some(at)) => match at.saturating_sub(*since).saturating_add(DAY_MS / 2) / DAY_MS {
            0 => String::new(),
            1 => " and shared chat history from the past day".to_owned(),
            days => format!(" and shared chat history from the past {days} days"),
        },
        _ => String::new(),
    }
}

fn removed_line(removed: &Removed, conversation: &str, names: &dyn Naming) -> ThreadEvent {
    if removed.targets.first().is_some_and(|target| target.starts_with("28:")) {
        return ThreadEvent::Hidden;
    }
    let whom: Vec<String> = removed.targets.iter().map(|target| object(names, target)).collect();
    // removed by the chat itself
    if removed.initiator == conversation || is_thread(&removed.initiator) {
        return match whom.as_slice() {
            [] => ThreadEvent::Hidden,
            [one] => ThreadEvent::Line(format!("{one} was removed from the chat.")),
            _ => ThreadEvent::Line(format!("{} were removed from the chat.", listed(&whom))),
        };
    }
    let initiator = removed.initiator.as_str();
    if whom.is_empty() {
        return ThreadEvent::Line(by_actor(names, initiator, "You left the chat.", "left the chat."));
    }
    let rest = format!("{} from the chat.", listed(&whom));
    ThreadEvent::Line(by_actor(
        names,
        initiator,
        &format!("You removed {rest}"),
        &format!("removed {rest}"),
    ))
}

fn topic_line(update: &TopicUpdate, meeting: bool, names: &dyn Naming) -> String {
    let initiator = update.initiator.as_str();
    match (&update.topic, meeting) {
        (Some(topic), true) => by_actor(
            names,
            initiator,
            &format!("You named the meeting {topic}."),
            &format!("named the meeting {topic}."),
        ),
        (Some(topic), false) => by_actor(
            names,
            initiator,
            &format!("You changed the group name to {topic}."),
            &format!("changed the group name to {topic}."),
        ),
        (None, _) => by_actor(
            names,
            initiator,
            "You removed the group name for this conversation.",
            "removed the group name for this conversation.",
        ),
    }
}

const fn policy_line(policy: ChatPolicy) -> &'static str {
    match policy {
        ChatPolicy::Enabled => "Chat has been turned on for this meeting.",
        ChatPolicy::Disabled => "Chat has been turned off for this meeting.",
        ChatPolicy::InMeeting => "Chat has been turned on for the duration of the meeting.",
        ChatPolicy::InMeetingByOrganizer => {
            "Chat has been turned on for the duration of the meeting due to org policy."
        }
        ChatPolicy::AnonymousDisabled => {
            "Anonymous participants can't send messages. Others can send messages during the meeting."
        }
    }
}

fn app_added(added: &AppAdded, names: &dyn Naming) -> String {
    let rest = format!("{} here. Try an action below to see how it works.", added.name);
    by_actor(
        names,
        &added.initiator,
        &format!("You added {rest}"),
        &format!("added {rest}"),
    )
}
