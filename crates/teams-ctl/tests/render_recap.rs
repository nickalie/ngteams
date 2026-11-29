//! `ngteamsctl`'s output for a meeting's recap and transcripts: the meeting's lines, the parts and the shared files
//! as tables or a sentence when there is none, and a transcript's timed lines under a heading for each part. Every
//! name, id and link is made up. Times are local, so the checks leave the parts' and the files' times out.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use teams_ctl::protocol::{
    Recap, RecapFileRow, RecapPartRow, RecapStepRow, RecapSummaryRow, RecapTopicRow, Response, TranscriptLineRow,
    TranscriptPartRow, TranscriptSource, Transcripts,
};
use teams_ctl::render::{
    CUT, EMPTY, NO_FILES, NO_PARTS, NO_TRANSCRIPT, PART_UNREAD, SAVING, TEAMS_UNREAD, UNAVAILABLE, text,
};

fn s(text: &str) -> String {
    text.to_owned()
}

#[test]
fn a_recap_reads_as_its_meeting_its_parts_and_its_files() {
    let recap = Response::Recap(Box::new(Recap {
        chat: s("19:meeting_x@thread.v2"),
        title: Some(s("Review")),
        parts: vec![
            RecapPartRow {
                part: 1,
                recording: Some(s("https://lab.invalid/r")),
                link: Some(s("https://lab.invalid/r")),
                transcript: TranscriptSource::Teams,
                ..RecapPartRow::default()
            },
            RecapPartRow {
                part: 2,
                link: Some(s("https://lab.invalid/i")),
                transcript: TranscriptSource::Unavailable,
                ..RecapPartRow::default()
            },
            RecapPartRow {
                part: 3,
                transcript: TranscriptSource::Saved,
                ..RecapPartRow::default()
            },
            RecapPartRow {
                part: 4,
                recording: Some(s("https://lab.invalid/s")),
                ..RecapPartRow::default()
            },
        ],
        files: vec![
            RecapFileRow {
                name: s("notes.docx"),
                url: s("https://lab.invalid/f"),
                time: 0,
                sender: Some(s("Lab B")),
            },
            RecapFileRow {
                name: s("a.txt"),
                url: s("https://lab.invalid/a"),
                time: 0,
                sender: None,
            },
        ],
        saving: true,
        teams_unread: false,
    }));
    let shown = text(&recap);
    let (head, files) = shown.split_once("SHARED").unwrap();
    assert_eq!(
        head,
        format!(
            "title: Review\n\
             chat:  19:meeting_x@thread.v2\n\
             \n\
             {SAVING}\n\
             PART  START  END  TRANSCRIPT   LINK\n\
             1     -      -    teams        https://lab.invalid/r\n\
             2     -      -    unavailable  https://lab.invalid/i\n\
             3     -      -    saved here   -\n\
             4     -      -    none         https://lab.invalid/s\n\
             \n"
        )
    );
    assert!(files.trim_start().starts_with("BY     FILE        LINK\n"), "{files}");
    assert!(
        files.contains("  Lab B  notes.docx  https://lab.invalid/f\n"),
        "{files}"
    );
    assert!(
        files.ends_with("  -      a.txt       https://lab.invalid/a\n"),
        "{files}"
    );
}

#[test]
fn a_meeting_that_left_nothing_says_so() {
    let recap = Response::Recap(Box::new(Recap {
        chat: s("19:x@thread.v2"),
        teams_unread: true,
        ..Recap::default()
    }));
    assert_eq!(
        text(&recap),
        format!("chat: 19:x@thread.v2\n\n{TEAMS_UNREAD}\n{NO_PARTS}\n\n{NO_FILES}\n")
    );
    let none = Response::Transcript(Box::new(Transcripts {
        chat: s("19:x@thread.v2"),
        ..Transcripts::default()
    }));
    assert_eq!(text(&none), format!("chat: 19:x@thread.v2\n\n{NO_TRANSCRIPT}\n"));
}

#[test]
fn a_transcript_reads_as_timed_lines_under_each_part() {
    let read = Response::Transcript(Box::new(Transcripts {
        chat: s("19:meeting_x@thread.v2"),
        title: Some(s("Review")),
        parts: vec![
            TranscriptPartRow {
                part: 1,
                start: None,
                source: TranscriptSource::Teams,
                lines: vec![
                    TranscriptLineRow {
                        at: 1_500,
                        end: 2_000,
                        speaker: Some(s("Lab B")),
                        text: s("Made-up words.\nOn two lines."),
                    },
                    TranscriptLineRow {
                        at: 3_725_000,
                        end: 3_726_000,
                        speaker: None,
                        text: s("\u{1b}[2J"),
                    },
                ],
                unread: false,
            },
            TranscriptPartRow {
                part: 2,
                start: None,
                source: TranscriptSource::Unavailable,
                lines: Vec::new(),
                unread: false,
            },
            TranscriptPartRow {
                part: 3,
                start: None,
                source: TranscriptSource::None,
                lines: Vec::new(),
                unread: false,
            },
        ],
        ..Transcripts::default()
    }));
    assert_eq!(
        text(&read),
        format!(
            "title: Review\n\
             chat:  19:meeting_x@thread.v2\n\
             \n\
             part 1 (teams)\n\
             [00:00:01] Lab B: Made-up words.\\nOn two lines.\n\
             [01:02:05] \\u{{1b}}[2J\n\
             \n\
             part 2 (unavailable)\n\
             {UNAVAILABLE}\n\
             \n\
             part 3 (none)\n\
             {EMPTY}\n"
        )
    );
}

#[test]
fn a_part_s_start_follows_its_source() {
    let read = Response::Transcript(Box::new(Transcripts {
        chat: s("19:x@thread.v2"),
        title: None,
        parts: vec![TranscriptPartRow {
            part: 1,
            start: Some(0),
            source: TranscriptSource::Saved,
            lines: Vec::new(),
            unread: false,
        }],
        ..Transcripts::default()
    }));
    let shown = text(&read);
    assert!(shown.contains("\npart 1 (saved here, "), "{shown}");
}

#[test]
fn a_part_s_ai_summary_follows_the_tables() {
    let made = RecapSummaryRow {
        purpose: s("A made-up purpose."),
        takeaways: vec![s("A made-up takeaway.")],
        topics: vec![RecapTopicRow {
            title: s("Made-up topic"),
            points: vec![s("A point."), s("Another point.")],
        }],
        next_steps: vec![
            RecapStepRow {
                owner: Some(s("Lab B")),
                text: s("A made-up step."),
            },
            RecapStepRow {
                owner: None,
                text: s("A step nobody took."),
            },
        ],
        questions: vec![s("A made-up question?")],
        made_with: s("Claude Sonnet"),
        made_at: 0,
    };
    let recap = Response::Recap(Box::new(Recap {
        chat: s("19:x@thread.v2"),
        parts: vec![
            RecapPartRow {
                part: 1,
                ..RecapPartRow::default()
            },
            RecapPartRow {
                part: 2,
                summary: Some(made),
                ..RecapPartRow::default()
            },
        ],
        ..Recap::default()
    }));
    let shown = text(&recap);
    let (_, summary) = shown.split_once(&format!("{NO_FILES}\n\n")).unwrap();
    let (heading, body) = summary.split_once('\n').unwrap();
    assert!(heading.starts_with("part 2 AI summary (Claude Sonnet, "), "{shown}");
    assert_eq!(
        body,
        "Meeting purpose: A made-up purpose.\n\
         Key takeaways:\n\
         - A made-up takeaway.\n\
         Topics:\n\
         - Made-up topic\n  - A point.\n  - Another point.\n\
         Next steps:\n\
         - Lab B: A made-up step.\n\
         - A step nobody took.\n\
         Questions raised:\n\
         - A made-up question?\n"
    );
}

#[test]
fn a_transcript_says_what_was_not_read_and_what_was_left_out() {
    let read = Response::Transcript(Box::new(Transcripts {
        chat: s("19:x@thread.v2"),
        parts: vec![TranscriptPartRow {
            part: 1,
            source: TranscriptSource::Teams,
            unread: true,
            ..TranscriptPartRow::default()
        }],
        teams_unread: true,
        cut: true,
        ..Transcripts::default()
    }));
    assert_eq!(
        text(&read),
        format!("chat: 19:x@thread.v2\n\n{TEAMS_UNREAD}\n\npart 1 (teams)\n{PART_UNREAD}\n\n{CUT}\n")
    );
}
