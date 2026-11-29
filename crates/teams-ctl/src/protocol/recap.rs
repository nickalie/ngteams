//! A meeting's recap and transcript on the wire, as the app's Recap tab shows them: its parts ([`RecapPartRow`]: a
//! recording, its transcript, or captions saved on this computer), the files shared in its chat ([`RecapFileRow`]),
//! and a transcript's timed lines ([`TranscriptLineRow`]).
//!
//! A meeting is named by its calendar event or by its chat. A 1:1 or group chat has a recap of its calls too, as the
//! app's Recap tab shows it. A meeting that left nothing has no parts: that is an answer, not an error.

use serde::{Deserialize, Serialize};

use super::is_false;

/// How long the app takes at most to answer `recap` or `transcript`: the event's read, the recap's read, the chat's
/// stored files and each transcript's read, each bounded by the transport's 30 s. Past it the app answers
/// [`super::ErrorCode::Timeout`].
pub const RECAP_ANSWER: std::time::Duration = std::time::Duration::from_secs(90);

/// Where a part's transcript comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptSource {
    /// Teams' own transcript of the part.
    Teams,
    /// The live captions of the call, saved on this computer (Settings > Calls). Nobody else sees them.
    Saved,
    /// Teams lists a transcript but gives no address to read it (a 1:1 or group call's), as its Recap says.
    Unavailable,
    /// The part has no transcript.
    #[default]
    None,
}

/// One part of a recap, as the Recap tab's Part 1, Part 2 show them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecapPartRow {
    /// Its number, from 1, in the order of the parts' start.
    pub part: u32,
    /// When it began and ended, ms since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
    /// The recording's sharing link, when the part has a recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<String>,
    /// The sharing link of the part's item (the recording's, else its transcript's item's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    pub transcript: TranscriptSource,
}

/// A file shared in the meeting's chat, as the recap's "Shared files" card lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecapFileRow {
    pub name: String,
    /// Where it opens.
    pub url: String,
    /// When it was shared, ms since the epoch.
    pub time: i64,
    /// Who shared it, by the name that the message carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<String>,
}

/// A meeting's recap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recap {
    /// The meeting's chat.
    pub chat: String,
    /// The event's subject or the chat's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The parts, the earliest first; none when the meeting left nothing.
    pub parts: Vec<RecapPartRow>,
    /// The files shared in the chat, the newest first.
    pub files: Vec<RecapFileRow>,
    /// The chat says that a recording is still being saved: the recap lists it only once it is.
    #[serde(default, skip_serializing_if = "is_false")]
    pub saving: bool,
    /// Teams' recap could not be read: the parts are only the captions saved on this computer.
    #[serde(default, skip_serializing_if = "is_false")]
    pub teams_unread: bool,
}

/// One line of a transcript: a paragraph of one speaker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptLineRow {
    /// When it starts and ends, ms into the part (its recording, or its call).
    pub at: u64,
    pub end: u64,
    /// Who spoke, when the transcript names them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    pub text: String,
}

/// The transcript of one part of a recap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptPartRow {
    pub part: u32,
    /// When the part began, ms since the epoch: the lines' times count from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    pub source: TranscriptSource,
    /// Its lines in the order they were said; none when the part has no transcript to read.
    pub lines: Vec<TranscriptLineRow>,
}

/// A meeting's transcripts: each part's, or the one part asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcripts {
    pub chat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The parts with a transcript (or one that Teams does not give), the earliest first; none when the meeting left
    /// no transcript.
    pub parts: Vec<TranscriptPartRow>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_recap_keeps_its_lists_and_leaves_out_the_flags_that_are_off() {
        let recap = Recap {
            chat: "19:meeting_MadeUp@thread.v2".to_owned(),
            ..Recap::default()
        };
        let json = serde_json::to_value(&recap).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"chat": "19:meeting_MadeUp@thread.v2", "parts": [], "files": []})
        );
        let back: Recap = serde_json::from_value(json).unwrap();
        assert_eq!(back, recap);
    }

    #[test]
    fn the_flags_that_are_on_cross_the_wire() {
        let recap = Recap {
            saving: true,
            teams_unread: true,
            parts: vec![RecapPartRow {
                part: 1,
                transcript: TranscriptSource::Saved,
                ..RecapPartRow::default()
            }],
            ..Recap::default()
        };
        let json = serde_json::to_value(&recap).unwrap();
        assert_eq!(
            (json["saving"].clone(), json["teams_unread"].clone()),
            (true.into(), true.into())
        );
        assert_eq!(json["parts"][0]["transcript"], "saved");
        assert_eq!(serde_json::from_value::<Recap>(json).unwrap(), recap);
    }
}
