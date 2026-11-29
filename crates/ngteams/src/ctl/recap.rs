//! The recap reads, through the addressed account's [`Core`] as the meeting chat's Recap tab reads it. Nothing here
//! builds a request, and each is a read, so the read-only mode serves them too.
//!
//! - **The meeting**: a calendar event's chat ([`Core::calendar_event`]; an event with no Teams meeting is
//!   [`ErrorCode::NoMeeting`], an id the calendar does not have [`ErrorCode::UnknownEvent`]), or a chat named as the
//!   other reads name it. A 1:1 or group chat has a recap of its calls, as its Recap tab shows it.
//! - **`recap`**: the chat's parts, merged as the tab merges them ([`call_transcript::shown_parts`]): Teams' recordings
//!   and transcripts ([`Core::meeting_contents`], paired by [`recap_parts`]) and the calls' captions saved on this
//!   computer ([`Core::call_transcripts`]). All of them are numbered by their start, also the transcripts that the tab
//!   hides, and not by the tab's sessions of one call each. Each part has the AI summary that was made of it and kept
//!   on this computer ([`recap_summary::cached`]: no tool runs). The answer also has the files shared in the chat (its
//!   stored messages, as the "Shared files" card reads them) and whether a recording is still being saved. When
//!   Teams' recap cannot be read but saved captions exist, the tab shows those, and so does the answer
//!   (`teams_unread`); with none, the read's failure is the error.
//! - **`transcript`**: each part's transcript, or the one part asked for, as timed lines with the speaker: Teams' own
//!   `WebVTT` ([`Core::meeting_transcript`]) or the saved captions' lines ([`Core::transcript_lines`]), each paragraph
//!   of a speaker's turn a line, as the tab's transcript pane draws it. When all parts are asked for, a part whose read
//!   fails is marked `unread` and the others are given, as the tab shows only that part as unread.
//! - **The line's cap**: an answer is one line of at most [`MAX_LINE`] bytes. A transcript keeps the parts and lines
//!   that fit and says that it was `cut`; a recap that does not fit is an error.
//!
//! A meeting that left nothing answers no parts: that is an answer, not an error. Each answers within
//! [`RECAP_ANSWER`].

use futures_util::future::join_all;
use gpui::{AsyncApp, WeakEntity};
use teams_core::EngineError;
use teams_ctl::codec::{self, MAX_LINE};
use teams_ctl::protocol::{
    CtlError, ErrorCode, Outcome, RECAP_ANSWER, Recap, RecapFileRow, RecapPartRow, RecapStepRow, RecapSummaryRow,
    RecapTopicRow, Request, Response, ResponseLine, TranscriptLineRow, TranscriptPartRow, TranscriptSource,
    Transcripts,
};
use teams_proto::recap::{RecapPart, recap_parts};
use teams_proto::transcript::{Cue, Turn, read_vtt, turns};
use teams_store::CallTranscript;
use teams_ui::Core;
use teams_ui::calendar::event_title;
use teams_ui::call_transcript;
use teams_ui::chat_list;
use teams_ui::recap::{SharedItem, recording_saving, shared_items};
use teams_ui::recap_summary::{self, Made, cache_key};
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
/// took longer than [`RECAP_ANSWER`], or the recap is too large for a line.
pub async fn answer(
    running: &WeakEntity<Running>,
    account: Option<&str>,
    request: &Request,
    cx: &mut AsyncApp,
) -> Result<Response, CtlError> {
    let (core, summaries) = cx.update(|cx| {
        let running = alive(running, cx)?;
        let running = running.read(cx);
        let summaries = running.settings().read(cx).summaries_dir();
        Ok::<_, CtlError>((address::account(running, account, cx)?.core, summaries))
    })?;
    let core = &*core;
    let executor = cx.background_executor().clone();
    let late = format!("the recap wasn't read in {}s", RECAP_ANSWER.as_secs());
    match request {
        Request::Recap { event, chat } => {
            let named = named(event.as_deref(), chat.as_deref())?;
            let (mut recap, keys) = within(RECAP_ANSWER, &late, recap(core, named), &executor).await?;
            cx.update(|cx| {
                add_summaries(&mut recap, &keys, |key| {
                    recap_summary::cached(key, summaries.as_deref(), cx)
                });
            });
            fitting(Response::Recap(Box::new(recap)))
        }
        Request::Transcript { event, chat, part } => {
            let named = named(event.as_deref(), chat.as_deref())?;
            let read = within(RECAP_ANSWER, &late, transcripts(core, named, *part), &executor).await?;
            Ok(Response::Transcript(Box::new(fit(read))))
        }
        _ => Err(CtlError::new(ErrorCode::BadRequest, "not a recap read")),
    }
}

/// Gives each part of `recap` the summary that `kept` has by its key in `keys` (see the module docs).
fn add_summaries(recap: &mut Recap, keys: &[Option<String>], mut kept: impl FnMut(&str) -> Option<Made>) {
    for (row, key) in recap.parts.iter_mut().zip(keys) {
        row.summary = key.as_deref().and_then(&mut kept).map(|made| summary_row(&made));
    }
}

/// `made` on the wire.
fn summary_row(made: &Made) -> RecapSummaryRow {
    let summary = &made.summary;
    RecapSummaryRow {
        purpose: summary.purpose.clone(),
        takeaways: summary.takeaways.clone(),
        topics: summary
            .topics
            .iter()
            .map(|topic| RecapTopicRow {
                title: topic.title.clone(),
                points: topic.points.iter().map(|point| point.text.clone()).collect(),
            })
            .collect(),
        next_steps: summary
            .next_steps
            .iter()
            .map(|step| RecapStepRow {
                owner: step.owner.clone(),
                text: step.text.clone(),
            })
            .collect(),
        questions: summary.questions.iter().map(|point| point.text.clone()).collect(),
        made_with: made.made_with(),
        made_at: made.made_at,
    }
}

/// The bytes that `response`'s line takes, its id at the longest.
fn line_size(response: Response) -> usize {
    let line = ResponseLine {
        id: u64::MAX,
        outcome: Outcome::Ok(response),
    };
    codec::encode(&line).map_or(usize::MAX, |line| line.len())
}

/// `response` when its line fits under [`MAX_LINE`].
fn fitting(response: Response) -> Result<Response, CtlError> {
    if line_size(response.clone()) <= MAX_LINE {
        return Ok(response);
    }
    Err(CtlError::new(
        ErrorCode::Engine,
        "the recap is too large to send on the control socket",
    ))
}

/// `read` with the parts and lines that fit on its line (see the module docs).
fn fit(mut read: Transcripts) -> Transcripts {
    let parts = std::mem::take(&mut read.parts);
    let frame = Transcripts {
        cut: true,
        ..read.clone()
    };
    let room = MAX_LINE.saturating_sub(line_size(Response::Transcript(Box::new(frame))));
    let (parts, cut) = fitted(parts, room);
    read.parts = parts;
    read.cut = cut;
    read
}

/// The parts and their lines that take at most `room` bytes, and whether some were left out.
fn fitted(parts: Vec<TranscriptPartRow>, mut room: usize) -> (Vec<TranscriptPartRow>, bool) {
    let mut kept = Vec::with_capacity(parts.len());
    for mut part in parts {
        let lines = std::mem::take(&mut part.lines);
        let taken = row_size(&part);
        if taken > room {
            return (kept, true);
        }
        let had_lines = !lines.is_empty();
        let mut room_left = room - taken;
        let mut cut = false;
        for line in lines {
            let taken = row_size(&line);
            if taken > room_left {
                cut = true;
                break;
            }
            room_left -= taken;
            part.lines.push(line);
        }
        if cut && had_lines && part.lines.is_empty() {
            // A part kept with no lines would read as an empty transcript.
            return (kept, true);
        }
        room = room_left;
        kept.push(part);
        if cut {
            return (kept, true);
        }
    }
    (kept, false)
}

/// The bytes that `row` takes in a list: its line's break stands for its comma.
fn row_size<T: serde::Serialize>(row: &T) -> usize {
    codec::encode(row).map_or(usize::MAX, |line| line.len())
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

/// The recap's parts, merged as the tab merges them, the chat's saved transcripts, and whether Teams' recap was not
/// read.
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
    let (teams, failed) = match teams {
        Ok(contents) => (Some(recap_parts(&contents)), None),
        Err(EngineError::Stopped) => return Err(engine_error(&EngineError::Stopped)),
        Err(error) => (None, Some(error)),
    };
    let Some(parts) = call_transcript::shown_parts(teams, &saved, core.me()) else {
        return Err(not_read(chat, &failed.unwrap_or(EngineError::RecapUnread)));
    };
    Ok(Read {
        parts,
        saved,
        teams_unread: failed.is_some(),
    })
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

/// The named meeting's recap, and each part's summary key (see the module docs).
async fn recap(core: &dyn Core, named: Named<'_>) -> Result<(Recap, Vec<Option<String>>), CtlError> {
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
    let keys = read.parts.iter().map(cache_key).collect();
    let recap = Recap {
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
    };
    Ok((recap, keys))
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
        summary: None,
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
    let saved = &read.saved;
    // At once, so that slow reads of some parts cannot use all of RECAP_ANSWER.
    let reads = join_all(chosen.iter().map(|&(at, part)| async move {
        match source(part) {
            TranscriptSource::Teams => teams_lines(core, part, at).await,
            TranscriptSource::Saved => saved_lines(core, part, saved, at).await,
            TranscriptSource::Unavailable | TranscriptSource::None => Ok(Vec::new()),
        }
    }))
    .await;
    let mut parts = Vec::with_capacity(chosen.len());
    for ((at, part), lines) in chosen.into_iter().zip(reads) {
        let source = source(part);
        let (lines, unread) = match lines {
            Ok(lines) => (lines, false),
            Err(error) if wanted.is_some() || error.code == ErrorCode::Stopped => return Err(error),
            Err(_) => (Vec::new(), true),
        };
        parts.push(TranscriptPartRow {
            part: at,
            start: part.start_ms,
            source,
            lines,
            unread,
        });
    }
    Ok(Transcripts {
        chat,
        title: Some(title),
        parts,
        teams_unread: read.teams_unread,
        cut: false,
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
    let started_at = call_transcript::started_at(saved, id)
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

    #[test]
    fn a_summary_kept_by_a_part_s_key_is_given_with_that_part() {
        use teams_ui::recap_summary::{Point, Step, Summary, Topic};
        let made = Made {
            summary: Summary {
                purpose: "A made-up purpose.".to_owned(),
                takeaways: vec!["A made-up takeaway.".to_owned()],
                topics: vec![Topic {
                    title: "Made-up topic".to_owned(),
                    points: vec![Point {
                        text: "A point.".to_owned(),
                        at: Some(5),
                    }],
                }],
                next_steps: vec![Step {
                    owner: Some("Lab B".to_owned()),
                    text: "A made-up step.".to_owned(),
                    at: None,
                }],
                questions: vec![Point {
                    text: "A made-up question?".to_owned(),
                    at: None,
                }],
            },
            tool: "made-up-tool".to_owned(),
            model: teams_ui::local_ai::Model::default(),
            made_at: 1_000,
            sections: 1,
        };
        let mut recap = Recap {
            parts: vec![part_row(&part(), 1), part_row(&part(), 2), part_row(&part(), 3)],
            ..Recap::default()
        };
        let keys = [Some("kept".to_owned()), None, Some("not kept".to_owned())];
        add_summaries(&mut recap, &keys, |key| (key == "kept").then(|| made.clone()));
        let summaries: Vec<bool> = recap.parts.iter().map(|row| row.summary.is_some()).collect();
        assert_eq!(summaries, [true, false, false]);
        assert_eq!(
            recap.parts[0].summary,
            Some(RecapSummaryRow {
                purpose: "A made-up purpose.".to_owned(),
                takeaways: vec!["A made-up takeaway.".to_owned()],
                topics: vec![RecapTopicRow {
                    title: "Made-up topic".to_owned(),
                    points: vec!["A point.".to_owned()],
                }],
                next_steps: vec![RecapStepRow {
                    owner: Some("Lab B".to_owned()),
                    text: "A made-up step.".to_owned(),
                }],
                questions: vec!["A made-up question?".to_owned()],
                made_with: made.made_with(),
                made_at: 1_000,
            })
        );
    }

    fn line(text: &str) -> TranscriptLineRow {
        TranscriptLineRow {
            at: 0,
            end: 1,
            speaker: None,
            text: text.to_owned(),
        }
    }

    fn transcript_part(at: u32, lines: &[&str]) -> TranscriptPartRow {
        TranscriptPartRow {
            part: at,
            lines: lines.iter().map(|text| line(text)).collect(),
            ..TranscriptPartRow::default()
        }
    }

    #[test]
    fn a_transcript_keeps_the_parts_and_lines_that_fit_and_says_it_was_cut() {
        let parts = vec![transcript_part(1, &["one", "two"]), transcript_part(2, &["three"])];
        let empty = row_size(&TranscriptPartRow {
            lines: Vec::new(),
            ..parts[0].clone()
        });
        let all = empty * 2 + 2 * row_size(&line("one")) + row_size(&line("three"));
        assert_eq!(fitted(parts.clone(), all), (parts.clone(), false));

        let (kept, cut) = fitted(parts.clone(), empty + row_size(&line("one")));
        assert!(cut);
        assert_eq!(kept, [transcript_part(1, &["one"])]);
        let (kept, cut) = fitted(parts.clone(), empty - 1);
        assert!(cut);
        assert!(kept.is_empty());
        let (kept, cut) = fitted(parts.clone(), empty + 2 * row_size(&line("one")));
        assert!(cut);
        assert_eq!(kept, [transcript_part(1, &["one", "two"])]);
        let (kept, cut) = fitted(parts.clone(), empty - 1 + row_size(&line("one")));
        assert!(cut);
        assert!(kept.is_empty());
        let (kept, cut) = fitted(parts, empty * 2 + 2 * row_size(&line("one")));
        assert!(cut);
        assert_eq!(kept, [transcript_part(1, &["one", "two"])]);
        let silent = vec![transcript_part(1, &[])];
        assert_eq!(fitted(silent.clone(), empty), (silent, false));
    }

    #[test]
    fn a_transcript_too_large_for_a_line_is_cut_to_fit() {
        let read = Transcripts {
            chat: "19:made-up".to_owned(),
            parts: vec![transcript_part(1, &["one"])],
            ..Transcripts::default()
        };
        assert_eq!(fit(read.clone()), read);
        let huge = "a".repeat(MAX_LINE / 2);
        let read = Transcripts {
            parts: vec![transcript_part(1, &[&huge, &huge, &huge])],
            ..Transcripts::default()
        };
        let fitted = fit(read);
        assert!(fitted.cut);
        assert_eq!(fitted.parts[0].lines.len(), 1);
    }

    #[test]
    fn a_recap_too_large_for_a_line_is_an_error() {
        let small = Response::Recap(Box::default());
        assert_eq!(fitting(small.clone()).unwrap(), small);
        let large = Response::Recap(Box::new(Recap {
            title: Some("a".repeat(MAX_LINE)),
            ..Recap::default()
        }));
        assert_eq!(fitting(large).unwrap_err().code, ErrorCode::Engine);
    }
}
