//! `shared` (also `files`): what a chat's or a channel's Shared tab lists, the files and links of its stored
//! messages. A file's row names the message and the index that `download` takes.

use clap::{Args, ValueEnum};

use super::TimeWindow;
use crate::protocol::{Request, SharedPick};

/// `shared`'s arguments.
#[derive(Debug, Args)]
pub struct SharedArgs {
    /// The chat's id or title, or the channel's id, `<team> > <channel>` or name (`ngteamsctl teams`).
    pub chat: String,
    /// Only the files or only the links, as the tab's pills keep them; both by default ("Recent").
    #[arg(long, value_enum, value_name = "KIND", default_value_t = PickArg::All)]
    pub kind: PickArg,
    /// Only the items whose name or link holds these words, as the tab's keyword box finds them.
    #[arg(long, value_name = "WORDS")]
    pub search: Option<String>,
    #[arg(long, value_name = "N")]
    pub limit: Option<u32>,
    #[command(flatten)]
    pub window: TimeWindow,
}

/// The tab's pill on the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum PickArg {
    All,
    Files,
    Links,
}

impl SharedArgs {
    /// The request the command asks.
    #[must_use]
    pub fn request(&self) -> Request {
        Request::Shared {
            chat: self.chat.clone(),
            pick: match self.kind {
                PickArg::All => SharedPick::All,
                PickArg::Files => SharedPick::Files,
                PickArg::Links => SharedPick::Links,
            },
            search: self.search.clone(),
            limit: self.limit,
            since: self.window.since(),
            until: self.window.until(),
        }
    }
}
