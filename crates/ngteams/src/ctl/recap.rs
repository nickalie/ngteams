//! The recap reads, through the addressed account's [`Core`] as the meeting chat's Recap tab reads it. Nothing here
//! builds a request, and each is a read, so the read-only mode serves them too.
//!
//! - **The meeting**: a calendar event's chat ([`Core::calendar_event`]; an event with no Teams meeting is
//!   [`ErrorCode::NoMeeting`], an id the calendar does not have [`ErrorCode::UnknownEvent`]), or a chat named as the
//!   other reads name it. A 1:1 or group chat has a recap of its calls, as its Recap tab shows it.
//! - **`recap`**: the parts as the tab shows them: Teams' recordings and transcripts ([`Core::meeting_contents`],
//!   paired by [`recap_parts`]) merged with the calls' captions saved on this computer ([`Core::call_transcripts`],
//!   [`call_transcript::merged`]), the files shared in the chat (its stored messages, as the "Shared files" card reads
//!   them) and whether a recording is still being saved. When Teams' recap cannot be read but saved captions exist,
//!   the tab shows those, and so does the answer (`teams_unread`); with none, the read's failure is the error.
//! - **`transcript`**: each part's transcript, or the one part asked for, as timed lines with the speaker: Teams' own
//!   `WebVTT` ([`Core::meeting_transcript`]) or the saved captions' lines ([`Core::transcript_lines`]), each paragraph
//!   of a speaker's turn a line, as the tab's transcript pane draws it.
//!
//! A meeting that left nothing answers no parts: that is an answer, not an error. Each answers within
//! [`RECAP_ANSWER`].

use gpui::{AsyncApp, WeakEntity};
use teams_core::EngineError;
use teams_ctl::protocol::{
    CtlError, ErrorCode, RECAP_ANSWER, Recap, RecapFileRow, RecapPartRow, Request, Response, TranscriptLineRow,
    TranscriptPartRow, TranscriptSource, Transcripts,
};
use teams_proto::recap::{RecapPart, recap_parts};
use teams_proto::transcript::{Cue, Turn, read_vtt, turns};
use teams_store::CallTranscript;
use teams_ui::Core;
use teams_ui::calendar::event_title;
use teams_ui::call_transcript;
use teams_ui::chat_list;
use teams_ui::recap::{SharedItem, recording_saving, shared_items};
use teams_ui::shared_view::stored_messages;

use super::address::{self, engine_error};
use super::calendar::unread;
use super::dispatch::alive;
use super::writes::within;
use crate::app::Running;

/// Whether `request` is a recap read (see the module docs).
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(request, Request::Recap { .. } | Request::Transcript { .. })
}

/// `request`, a recap read, answered for `account` (see the module docs).
///
/// # Errors
/// The account isn't one, the meeting isn't named once or isn't found, a part isn't one, the engine's read failed or
/// took longer than [`RECAP_ANSWER`].
pub async fn answer(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    request: &Request,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let core = cx.update(|cx| {
        let running = alive(running, cx)?;
        let running = running.read(cx);
        Ok::<_, CtlError>(address::account(running, account, cx)?.core)
    })?;
    let core = &*core;
    let executor = cx.background_executor().clone();
    let late = format!("the recap wasn't read in {}s", RECAP_ANSWER.as_secs());
    match request {
        Request::Recap { event, chat } => {
            let named = named(event.as_deref(), chat.as_deref())?;
            let recap = within(RECAP_ANSWER, &late, recap(core, named), &executor).await?;
            Ok(Response::Recap(Box::new(recap)))
        }
        Request::Transcript { event, chat, part } => {
            let named = named(event.as_deref(), chat.as_deref())?;
            let read = within(RECAP_ANSWER, &late, transcripts(core, named, *part), &executor).await?;
            Ok(Response::Transcript(Box::new(read)))
        }
        _ => Err(CtlError::new(ErrorCode::BadRequest, "not a recap read")),
    }
}

/// How a request names its meeting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Named<'a> {
    Event(&'a str),
    Chat(&'a str),
}

/// The meeting that `event` or `chat` names: one of the two, not blank.
fn named<'a>(event: Option<&'a str>, chat: Option<&'a str>) -> Result<Named<'a>, CtlError> {
    let given = |text: Option<&'a str>| text.filter(|text| !text.trim().is_empty());
    match (given(event), given(chat)) {
        (Some(event), None) => Ok(Named::Event(event)),
        (None, Some(chat)) => Ok(Named::Chat(chat)),
        _ => Err(CtlError::new(
            ErrorCode::BadRequest,
            "name the meeting by one calendar event or one chat",
        )),
    }
}

/// The named meeting's chat and title (see the module docs).
async fn meeting(core: &dyn Core, named: Named<'_>) -> Result<(String, String), CtlError> {
    match named {
        Named::Event(id) => {
            let full = core
                .calendar_event(id.to_owned())
                .await
                .map_err(|error| unread(id, &error))?;
            let title = event_title(&full.event);
            let Some(chat) = full.event.meeting_chat else {
                return Err(CtlError::new(
                    ErrorCode::NoMeeting,
                    format!("{title} isn't a Teams meeting: it has no recap"),
                ));
            };
            Ok((chat, title))
        }
        Named::Chat(wanted) => {
            let conversation = address::chat(core, wanted).await?;
            let title = chat_list::chat_name(core, &conversation).await.to_string();
            Ok((conversation.id, title))
        }
    }
}

/// The recap's parts as the tab shows them, the chat's saved transcripts, and whether Teams' recap was not read.
struct Read {
    parts: Vec<RecapPart>,
    saved: Vec<CallTranscript>,
    teams_unread: bool,
}

/// The parts of `chat`'s recap (see the module docs).
async fn parts(core: &dyn Core, chat: &str) -> Result<Read, CtlError> {
    let teams = core.meeting_contents(chat.to_owned()).await;
    let saved = match core.call_transcripts(chat.to_owned()).await {
        Ok(saved) => saved,
        Err(EngineError::Stopped) => return Err(engine_error(&EngineError::Stopped)),
        Err(_) => Vec::new(),
    };
    let ours: Vec<RecapPart> = saved
        .iter()
        .map(|transcript| call_transcript::part(core.me(), transcript))
        .collect();
    match teams {
        Ok(contents) => Ok(Read {
            parts: call_transcript::merged(recap_parts(&contents), ours),
            saved,
            teams_unread: false,
        }),
        Err(error) if matches!(error, EngineError::Stopped) || ours.is_empty() => Err(not_read(chat, &error)),
        Err(_) => Ok(Read {
            parts: ours,
            saved,
            teams_unread: true,
        }),
    }
}

/// The error of a recap read that failed: a recap that MCPS did not give names the chat, any other is the engine's.
fn not_read(chat: &str, error: &EngineError) -> CtlError {
    match error {
        EngineError::RecapUnread => CtlError::new(
            ErrorCode::Engine,
            format!("the recap of {chat} couldn't be read: try again"),
        ),
        other => engine_error(other),
    }
}

/// The named meeting's recap (see the module docs).
async fn recap(core: &dyn Core, named: Named<'_>) -> Result<Recap, CtlError> {
    let (chat, title) = meeting(core, named).await?;
    let read = parts(core, &chat).await?;
    let messages = stored_messages(core, chat.clone()).await;
    let files = shared_items(&messages)
        .into_iter()
        .filter(SharedItem::is_file)
        .map(|item| RecapFileRow {
            name: item.name,
            url: item.url,
            time: item.time,
            sender: item.sender_name,
        })
        .collect();
    Ok(Recap {
        chat,
        title: Some(title),
        parts: read
            .parts
            .iter()
            .zip(1..)
            .map(|(part, at)| part_row(part, at))
            .collect(),
        files,
        saving: recording_saving(&messages),
        teams_unread: read.teams_unread,
    })
}

/// Where `part`'s transcript comes from.
fn source(part: &RecapPart) -> TranscriptSource {
    match part.transcript.as_deref() {
        Some(location) if call_transcript::local_id(location).is_some() => TranscriptSource::Saved,
        Some(_) => TranscriptSource::Teams,
        None if part.is_unread_transcript() => TranscriptSource::Unavailable,
        None => TranscriptSource::None,
    }
}

/// `part`, the recap's part number `at`, on the wire.
fn part_row(part: &RecapPart, at: u32) -> RecapPartRow {
    RecapPartRow {
        part: at,
        start: part.start_ms,
        end: part.end_ms,
        recording: part.recording.clone(),
        link: part.sharing_link.clone(),
        transcript: source(part),
    }
}

/// The named meeting's transcripts: each part's that has one, or only part `wanted` (see the module docs).
async fn transcripts(core: &dyn Core, named: Named<'_>, wanted: Option<u32>) -> Result<Transcripts, CtlError> {
    let (chat, title) = meeting(core, named).await?;
    let read = parts(core, &chat).await?;
    let numbered: Vec<(u32, &RecapPart)> = (1..).zip(&read.parts).collect();
    let chosen: Vec<(u32, &RecapPart)> = match wanted {
        Some(wanted) => vec![part_at(&numbered, wanted)?],
        None => numbered
            .into_iter()
            .filter(|(_, part)| source(part) != TranscriptSource::None)
            .collect(),
    };
    let mut parts = Vec::with_capacity(chosen.len());
    for (at, part) in chosen {
        let source = source(part);
        let lines = match source {
            TranscriptSource::Teams => teams_lines(core, part, at).await?,
            TranscriptSource::Saved => saved_lines(core, part, &read.saved, at).await?,
            TranscriptSource::Unavailable | TranscriptSource::None => Vec::new(),
        };
        parts.push(TranscriptPartRow {
            part: at,
            start: part.start_ms,
            source,
            lines,
        });
    }
    Ok(Transcripts {
        chat,
        title: Some(title),
        parts,
    })
}

/// Part `wanted` of `numbered`, or why there is none.
fn part_at<'a>(numbered: &[(u32, &'a RecapPart)], wanted: u32) -> Result<(u32, &'a RecapPart), CtlError> {
    numbered.iter().find(|(at, _)| *at == wanted).copied().ok_or_else(|| {
        let message = match numbered.len() {
            0 => format!("the meeting left no recap: it has no part {wanted}"),
            1 => format!("the recap has 1 part: it has no part {wanted}"),
            count => format!("the recap has {count} parts: it has no part {wanted}"),
        };
        CtlError::new(ErrorCode::BadRequest, message)
    })
}

/// The lines of Teams' own transcript of `part`, number `at`.
async fn teams_lines(core: &dyn Core, part: &RecapPart, at: u32) -> Result<Vec<TranscriptLineRow>, CtlError> {
    let location = part.transcript.clone().unwrap_or_default();
    let vtt = core
        .meeting_transcript(location)
        .await
        .map_err(|error| transcript_not_read(at, &error))?;
    Ok(lines(&turns(&read_vtt(&vtt).unwrap_or_default())))
}

/// The lines of the captions saved on this computer that are `part`, number `at`, timed from their call's start.
async fn saved_lines(
    core: &dyn Core,
    part: &RecapPart,
    saved: &[CallTranscript],
    at: u32,
) -> Result<Vec<TranscriptLineRow>, CtlError> {
    let Some(id) = part.transcript.as_deref().and_then(call_transcript::local_id) else {
        return Ok(Vec::new());
    };
    let started_at = saved
        .iter()
        .find(|transcript| transcript.id == id)
        .map(|transcript| transcript.started_at)
        .or(part.start_ms)
        .unwrap_or_default();
    let read = core
        .transcript_lines(id)
        .await
        .map_err(|error| transcript_not_read(at, &error))?;
    let cues: Vec<Cue> = call_transcript::cues(started_at, &read);
    Ok(lines(&turns(&cues)))
}

/// The error of part `at`'s transcript read that failed: a transcript that was not given names the part, any other is
/// the engine's.
fn transcript_not_read(at: u32, error: &EngineError) -> CtlError {
    match error {
        EngineError::RecapUnread => CtlError::new(
            ErrorCode::Engine,
            format!("the transcript of part {at} couldn't be read: try again"),
        ),
        other => engine_error(other),
    }
}

/// `turns` as lines: each paragraph of a turn, with the turn's speaker.
fn lines(turns: &[Turn]) -> Vec<TranscriptLineRow> {
    let ms = |at: std::time::Duration| u64::try_from(at.as_millis()).unwrap_or(u64::MAX);
    turns
        .iter()
        .flat_map(|turn| {
            turn.paragraphs.iter().map(|paragraph| TranscriptLineRow {
                at: ms(paragraph.start),
                end: ms(paragraph.end),
                speaker: turn.speaker.clone(),
                text: paragraph.text.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn part() -> RecapPart {
        RecapPart {
            recording: None,
            transcript: None,
            sharing_link: None,
            call_id: None,
            drive_id: None,
            item_id: None,
            start_ms: Some(1_000),
            end_ms: Some(2_000),
            organizer_id: None,
            tenant_id: None,
        }
    }

    #[test]
    fn a_meeting_is_named_by_one_event_or_one_chat() {
        assert_eq!(named(Some("AAMk"), None).unwrap(), Named::Event("AAMk"));
        assert_eq!(named(Some(" "), Some("Sync")).unwrap(), Named::Chat("Sync"));
        for (event, chat) in [(None, None), (Some("AAMk"), Some("Sync")), (Some(""), Some(" "))] {
            assert_eq!(named(event, chat).unwrap_err().code, ErrorCode::BadRequest);
        }
    }

    #[test]
    fn a_part_s_transcript_is_teams_saved_unavailable_or_none() {
        let teams = RecapPart {
            transcript: Some("https://made-up.example.test/t".to_owned()),
            ..part()
        };
        let saved = RecapPart {
            transcript: Some(call_transcript::location("8:orgid:made-up", 7)),
            ..part()
        };
        let recorded = RecapPart {
            recording: Some("https://made-up.example.test/r".to_owned()),
            ..part()
        };
        assert_eq!(source(&teams), TranscriptSource::Teams);
        assert_eq!(source(&saved), TranscriptSource::Saved);
        assert_eq!(source(&part()), TranscriptSource::Unavailable);
        assert_eq!(source(&recorded), TranscriptSource::None);
        let row = part_row(&recorded, 2);
        assert_eq!(
            (row.part, row.start, row.end, row.recording.as_deref()),
            (2, Some(1_000), Some(2_000), Some("https://made-up.example.test/r"))
        );
    }

    #[test]
    fn a_part_that_is_not_one_says_how_many_there_are() {
        let one = part();
        let two = part();
        let numbered = [(1, &one), (2, &two)];
        assert_eq!(part_at(&numbered, 2).unwrap().0, 2);
        for (numbered, message) in [
            (&numbered[..0], "the meeting left no recap: it has no part 3"),
            (&numbered[..1], "the recap has 1 part: it has no part 3"),
            (&numbered[..], "the recap has 2 parts: it has no part 3"),
        ] {
            let error = part_at(numbered, 3).unwrap_err();
            assert_eq!((error.code, error.message.as_str()), (ErrorCode::BadRequest, message));
        }
    }

    #[test]
    fn a_failed_read_names_the_chat_or_the_part_and_a_stopped_engine_stays_stopped() {
        let recap = not_read("19:made-up", &EngineError::RecapUnread);
        assert_eq!(
            (recap.code, recap.message.as_str()),
            (ErrorCode::Engine, "the recap of 19:made-up couldn't be read: try again")
        );
        let transcript = transcript_not_read(2, &EngineError::RecapUnread);
        assert_eq!(
            (transcript.code, transcript.message.as_str()),
            (
                ErrorCode::Engine,
                "the transcript of part 2 couldn't be read: try again"
            )
        );
        assert_eq!(not_read("19:made-up", &EngineError::Stopped).code, ErrorCode::Stopped);
        assert_eq!(transcript_not_read(1, &EngineError::Stopped).code, ErrorCode::Stopped);
    }

    #[test]
    fn each_paragraph_of_a_turn_is_a_line_with_the_turn_s_speaker() {
        let cue = |id: &str, from: u64, to: u64, speaker: &str, text: &str| Cue {
            id: Some(id.to_owned()),
            start: Duration::from_millis(from),
            end: Duration::from_millis(to),
            speaker: Some(speaker.to_owned()),
            text: text.to_owned(),
        };
        let cues = [
            cue("u1-0", 0, 1_500, "Avery Example", "Made-up words."),
            cue("u2-0", 2_000, 3_000, "Avery Example", "More words."),
            cue("u3-0", 4_000, 5_250, "Riley Placeholder", "An answer."),
        ];
        let rows = lines(&turns(&cues));
        let shown: Vec<(u64, u64, Option<&str>, &str)> = rows
            .iter()
            .map(|row| (row.at, row.end, row.speaker.as_deref(), row.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (0, 1_500, Some("Avery Example"), "Made-up words."),
                (2_000, 3_000, Some("Avery Example"), "More words."),
                (4_000, 5_250, Some("Riley Placeholder"), "An answer."),
            ]
        );
    }
}
