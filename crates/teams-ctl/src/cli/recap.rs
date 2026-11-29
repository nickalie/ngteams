//! The recap reads' commands by a meeting's chat: `recap` shows what the chat's Recap tab shows, and `transcript` its
//! transcripts as timed lines with the speaker. `calendar recap` and `calendar transcript` name the meeting by its
//! calendar event instead.

use clap::Subcommand;

use crate::protocol::Request;

#[derive(Debug, Subcommand)]
pub enum RecapCommand {
    /// A meeting's recap, by its chat, as the chat's Recap tab shows it: each part's recording, transcript and kept AI
    /// summary, the captions saved on this computer and the files shared in the chat. A 1:1 or group chat gives its
    /// calls' recap.
    Recap {
        /// The chat's id or title.
        chat: String,
    },
    /// A meeting's transcripts, by its chat, as timed lines with the speaker: each part's, or one part's.
    Transcript {
        /// The chat's id or title.
        chat: String,
        #[command(flatten)]
        part: PartArg,
    },
}

/// The part of a recap that `transcript` reads.
#[derive(Clone, Copy, Debug, clap::Args)]
pub struct PartArg {
    /// Only this part (from 1), as `recap` numbers them (all of the chat's parts by their start, not the tab's).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub part: Option<u32>,
}

impl RecapCommand {
    /// The request the command asks.
    #[must_use]
    pub fn request(&self) -> Request {
        match self {
            Self::Recap { chat } => Request::Recap {
                event: None,
                chat: Some(chat.clone()),
            },
            Self::Transcript { chat, part } => Request::Transcript {
                event: None,
                chat: Some(chat.clone()),
                part: part.part,
            },
        }
    }
}

/// `calendar recap <event>`'s request.
#[must_use]
pub fn event_recap(event: &str) -> Request {
    Request::Recap {
        event: Some(event.to_owned()),
        chat: None,
    }
}

/// `calendar transcript <event>`'s request.
#[must_use]
pub fn event_transcript(event: &str, part: PartArg) -> Request {
    Request::Transcript {
        event: Some(event.to_owned()),
        chat: None,
        part: part.part,
    }
}
