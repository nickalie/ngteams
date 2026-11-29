//! A meeting's recap and transcripts for a person: the meeting as `key: value` lines, then the parts and the shared
//! files as tables, or a sentence when there is none; a transcript as one line for each paragraph,
//! `[HH:MM:SS] <speaker>: <text>`, the time into its part, under a heading for each part. A part's AI summary, when
//! one was made, follows the tables under a heading of its own.

use std::fmt::Write as _;

use super::{record, shown, stamp, table};
use crate::protocol::{Recap, RecapSummaryRow, TranscriptPartRow, TranscriptSource, Transcripts};

/// What `recap` says when the meeting left no recording and no transcript.
pub const NO_PARTS: &str = "The meeting left no recording or transcript.";
/// What `recap` says when nobody shared a file in the chat (the recap's own words).
pub const NO_FILES: &str = "No files were shared.";
/// What `recap` says while a recording is still being saved.
pub const SAVING: &str = "A recording is still being saved: the recap shows it once it is.";
/// What `recap` and `transcript` say when Teams' recap could not be read but captions saved on this computer could.
pub const TEAMS_UNREAD: &str = "Teams' recap couldn't be read: only the captions saved on this computer are shown.";
/// What `transcript` says when the meeting left no transcript.
pub const NO_TRANSCRIPT: &str = "The meeting left no transcript.";
/// What `transcript` says of a part whose transcript Teams lists but does not give.
pub const UNAVAILABLE: &str = "No transcript available: Teams gives none to read.";
/// What `transcript` says of a part with a transcript that holds no line, or with no transcript.
pub const EMPTY: &str = "The transcript is empty.";
/// What `transcript` says of a part whose transcript could not be read.
pub const PART_UNREAD: &str = "The transcript couldn't be read: try again, or read only this part with --part.";
/// What `transcript` says when the answer was too large to send whole.
pub const CUT: &str = "The answer was too large: the parts after the last one shown are left out. Read one part \
with --part.";

pub(super) fn recap(recap: &Recap) -> String {
    let mut text = heading(&recap.chat, recap.title.as_deref());
    text.push('\n');
    if recap.teams_unread {
        let _ = writeln!(text, "{TEAMS_UNREAD}");
    }
    if recap.saving {
        let _ = writeln!(text, "{SAVING}");
    }
    if recap.parts.is_empty() {
        let _ = writeln!(text, "{NO_PARTS}");
    } else {
        let rows = recap.parts.iter().map(|part| {
            vec![
                part.part.to_string(),
                part.start.map_or_else(|| "-".to_owned(), stamp),
                part.end.map_or_else(|| "-".to_owned(), stamp),
                source(part.transcript).to_owned(),
                part.recording
                    .clone()
                    .or_else(|| part.link.clone())
                    .unwrap_or_else(|| "-".to_owned()),
            ]
        });
        text.push_str(&table(&["PART", "START", "END", "TRANSCRIPT", "LINK"], rows));
    }
    text.push('\n');
    if recap.files.is_empty() {
        let _ = writeln!(text, "{NO_FILES}");
    } else {
        let rows = recap.files.iter().map(|file| {
            vec![
                stamp(file.time),
                file.sender.clone().unwrap_or_else(|| "-".to_owned()),
                file.name.clone(),
                file.url.clone(),
            ]
        });
        text.push_str(&table(&["SHARED", "BY", "FILE", "LINK"], rows));
    }
    for part in &recap.parts {
        if let Some(made) = &part.summary {
            text.push('\n');
            text.push_str(&summary(part.part, made));
        }
    }
    text
}

fn summary(part: u32, made: &RecapSummaryRow) -> String {
    let mut text = format!(
        "part {part} AI summary ({}, {})\n",
        shown(&made.made_with, false),
        stamp(made.made_at)
    );
    let _ = writeln!(text, "Meeting purpose: {}", shown(&made.purpose, false));
    let bullets = |text: &mut String, heading: &str, items: &mut dyn Iterator<Item = String>| {
        let mut items = items.peekable();
        if items.peek().is_some() {
            let _ = writeln!(text, "{heading}:");
            for item in items {
                let _ = writeln!(text, "- {item}");
            }
        }
    };
    bullets(
        &mut text,
        "Key takeaways",
        &mut made.takeaways.iter().map(|item| shown(item, false)),
    );
    bullets(
        &mut text,
        "Topics",
        &mut made.topics.iter().map(|topic| {
            let mut item = shown(&topic.title, false);
            for point in &topic.points {
                let _ = write!(item, "\n  - {}", shown(point, false));
            }
            item
        }),
    );
    bullets(
        &mut text,
        "Next steps",
        &mut made.next_steps.iter().map(|step| match &step.owner {
            Some(owner) => format!("{}: {}", shown(owner, false), shown(&step.text, false)),
            None => shown(&step.text, false),
        }),
    );
    bullets(
        &mut text,
        "Questions raised",
        &mut made.questions.iter().map(|item| shown(item, false)),
    );
    text
}

pub(super) fn transcripts(read: &Transcripts) -> String {
    let mut text = heading(&read.chat, read.title.as_deref());
    if read.teams_unread {
        let _ = writeln!(text, "\n{TEAMS_UNREAD}");
    }
    if read.parts.is_empty() {
        let _ = writeln!(text, "\n{NO_TRANSCRIPT}");
    }
    for part in &read.parts {
        text.push('\n');
        text.push_str(&transcript_part(part));
    }
    if read.cut {
        let _ = writeln!(text, "\n{CUT}");
    }
    text
}

fn heading(chat: &str, title: Option<&str>) -> String {
    let mut fields = Vec::new();
    if let Some(title) = title {
        fields.push(("title", title.to_owned()));
    }
    fields.push(("chat", chat.to_owned()));
    record(&fields)
}

fn transcript_part(part: &TranscriptPartRow) -> String {
    let start = part
        .start
        .map_or_else(String::new, |start| format!(", {}", stamp(start)));
    let mut text = format!("part {} ({}{start})\n", part.part, source(part.source));
    if part.source == TranscriptSource::Unavailable {
        let _ = writeln!(text, "{UNAVAILABLE}");
        return text;
    }
    if part.unread {
        let _ = writeln!(text, "{PART_UNREAD}");
        return text;
    }
    if part.lines.is_empty() {
        let _ = writeln!(text, "{EMPTY}");
    }
    for line in &part.lines {
        let speaker = line
            .speaker
            .as_deref()
            .map_or_else(String::new, |speaker| format!("{}: ", shown(speaker, false)));
        let _ = writeln!(text, "[{}] {speaker}{}", offset(line.at), shown(&line.text, false));
    }
    text
}

fn source(source: TranscriptSource) -> &'static str {
    match source {
        TranscriptSource::Teams => "teams",
        TranscriptSource::Saved => "saved here",
        TranscriptSource::Unavailable => "unavailable",
        TranscriptSource::None => "none",
    }
}

/// Ms into a part as `HH:MM:SS`.
fn offset(ms: u64) -> String {
    let seconds = ms / 1_000;
    format!("{:02}:{:02}:{:02}", seconds / 3_600, seconds / 60 % 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offset_is_hours_minutes_and_seconds() {
        assert_eq!(offset(0), "00:00:00");
        assert_eq!(offset(61_999), "00:01:01");
        assert_eq!(offset(3_723_000), "01:02:03");
    }
}
