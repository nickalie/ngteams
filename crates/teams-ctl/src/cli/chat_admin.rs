//! The chat admin writes: `rename` names a group chat, `add-people` adds people to one, `mark-unread` marks a chat
//! unread, and `activity read` and `activity unread` mark the activity feed. Each is a write: it answers with its
//! outbox row, and `--wait` waits for the row to settle. `mark-unread` without `--from` on a chat that is unread
//! already writes nothing and answers done.

use clap::{Args, Subcommand};

use super::WaitArg;
use crate::protocol::{Request, SharedHistory};

#[derive(Debug, Subcommand)]
pub enum ChatAdminCommand {
    /// Name a group chat, as "Name group chat" does; `''` takes the name off.
    Rename {
        /// The chat's id or title.
        chat: String,
        /// The new name (a 1:1 chat, a meeting's chat or a channel takes none).
        name: String,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Add people to a group chat, as "Add people" does.
    AddPeople {
        /// The chat's id or title.
        chat: String,
        /// The people, by MRI, UPN, email, or a name only one person has.
        #[arg(required = true, num_args = 1.., value_name = "MRI|UPN|NAME")]
        people: Vec<String>,
        /// How much of the chat's history they see: none (the default), all, or the number of past days.
        #[arg(long, value_name = "none|all|DAYS", value_parser = history)]
        history: Option<SharedHistory>,
        #[command(flatten)]
        wait: WaitArg,
    },
    /// Mark a chat unread, as the chat list's "Mark as unread" does: from its newest message, or from a message on.
    MarkUnread {
        /// The chat's id or title.
        chat: String,
        /// Mark it unread from this message on, as the message's "Mark as unread" does.
        #[arg(long, value_name = "MESSAGE")]
        from: Option<String>,
        #[command(flatten)]
        wait: WaitArg,
    },
}

impl ChatAdminCommand {
    /// The request the command asks.
    #[must_use]
    pub fn request(&self) -> Request {
        match self {
            Self::Rename { chat, name, wait } => Request::RenameChat {
                chat: chat.clone(),
                name: name.clone(),
                wait: wait.wait,
            },
            Self::AddPeople {
                chat,
                people,
                history,
                wait,
            } => Request::AddPeople {
                chat: chat.clone(),
                people: people.clone(),
                history: history.unwrap_or_default(),
                wait: wait.wait,
            },
            Self::MarkUnread { chat, from, wait } => Request::MarkUnread {
                chat: chat.clone(),
                from: from.clone(),
                wait: wait.wait,
            },
        }
    }

    /// Whether it waits for its row to settle.
    #[must_use]
    pub fn waits(&self) -> bool {
        match self {
            Self::Rename { wait, .. } | Self::AddPeople { wait, .. } | Self::MarkUnread { wait, .. } => wait.wait,
        }
    }
}

/// `activity`'s writes: an item of the feed marked read or unread, or every item read.
#[derive(Debug, Subcommand)]
pub enum ActivityCommand {
    /// Mark an item read, by its id as `activity` lists it; `--all` marks every item read ("Mark all as read").
    Read(ActivityReadArgs),
    /// Mark an item unread, by its id as `activity` lists it.
    Unread {
        /// The item's id.
        item: String,
        #[command(flatten)]
        wait: WaitArg,
    },
}

#[derive(Debug, Args)]
pub struct ActivityReadArgs {
    /// The item's id.
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    pub item: Option<String>,
    /// Every item of the feed.
    #[arg(long)]
    pub all: bool,
    #[command(flatten)]
    pub wait: WaitArg,
}

impl ActivityCommand {
    /// The request the command asks.
    #[must_use]
    pub fn request(&self) -> Request {
        match self {
            Self::Read(ActivityReadArgs {
                item: Some(item), wait, ..
            }) => Request::ActivityRead {
                item: item.clone(),
                unread: false,
                wait: wait.wait,
            },
            Self::Read(ActivityReadArgs { wait, .. }) => Request::ActivityAllRead { wait: wait.wait },
            Self::Unread { item, wait } => Request::ActivityRead {
                item: item.clone(),
                unread: true,
                wait: wait.wait,
            },
        }
    }

    /// Whether it waits for its row to settle.
    #[must_use]
    pub fn waits(&self) -> bool {
        match self {
            Self::Read(ActivityReadArgs { wait, .. }) | Self::Unread { wait, .. } => wait.wait,
        }
    }
}

/// `add-people --history`: `none`, `all` or a number of days (at least 1).
fn history(value: &str) -> Result<SharedHistory, String> {
    match value.trim() {
        "none" => Ok(SharedHistory::None),
        "all" => Ok(SharedHistory::All),
        days => match days.parse::<u32>() {
            Ok(days) if days > 0 => Ok(SharedHistory::Days(days)),
            _ => Err(format!("{value:?} isn't none, all or a number of days (1 or more)")),
        },
    }
}
