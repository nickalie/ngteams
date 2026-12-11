//! The words of chat list rows and chat messages (`teams_app::chat_text`): previews, names and times. Made-up data
//! only.

use chrono::NaiveDate;
use teams_app::chat_text::{
    self, BOT, Clock, DELETED, ECHO, HourCycle, Preview, SENT_A_CARD, UNKNOWN_USER, day_label, duration_text,
    first_name, initials, initials_colour, joined, list_time, message_line, message_time, one_line, one_to_one_partner,
    policy_words, preview, system_preview, typing_line, unnamed,
};
use teams_proto::TEAMS_ECHO_BOT_MRI;
use teams_proto::chat::PolicyNotice;
use teams_store::Message;

const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
const BEN: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
const MEETING: &str = "19:meeting_bWFkZS11cA@thread.v2";
const GROUP: &str = "19:00000000000000000000000000000001@thread.v2";
const ONE_TO_ONE: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const STARTED: &str = "<partlist alt =\"\"></partlist><callEventType>callStarted</callEventType>";

fn message(kind: &str, content: &str, sender: &str) -> Message {
    Message {
        conversation_id: GROUP.to_owned(),
        id: "1".to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(sender.to_owned()),
        sender_name: None,
        message_type: kind.to_owned(),
        content: content.to_owned(),
        properties: None,
        arrival_time: 1_760_000_000_000,
        compose_time: None,
        edit_time: None,
        delete_time: None,
    }
}

fn ended(seconds: u64) -> String {
    format!(
        "<ended/><partlist alt=\"\" count=\"1\"><part identity=\"{BEN}\"><name>{BEN}</name>\
         <displayName>x</displayName><duration>{seconds}</duration></part></partlist>\
         <callEventType>callEnded</callEventType>"
    )
}

fn recording(status: &str, code: &str, contents: &str) -> String {
    format!(
        "<URIObject type=\"Video.2/CallRecording.1\"><RecordingStatus status=\"{status}\" code=\"{code}\" />\
         <Title>Weekly sync</Title><a href=\"\">Play</a><OriginalName v=\"Weekly sync-Meeting Recording.mp4\" />\
         <RecordingInitiatorId value=\"{BEN}\" isAutoRecording=\"False\" />\
         <RecordingContent contentTypes=\"{contents}\" duration=\"0:16:50.3\"></RecordingContent></URIObject>"
    )
}

#[test]
fn a_line_folds_its_whitespace_and_stops_at_its_length() {
    assert_eq!(one_line("  one\n\ttwo   three "), "one two three");
    let long = "word ".repeat(40);
    let line = one_line(&long);
    assert_eq!(line.chars().count(), chat_text::PREVIEW_CHARS);
    assert!(line.ends_with('…'));
}

#[test]
fn a_message_line_reads_its_sanitized_text_or_says_what_it_is() {
    assert_eq!(
        message_line(&message(
            "RichText/Html",
            "<p>Hello <b>there</b></p><script>x()</script>",
            BEN
        )),
        "Hello there"
    );
    assert_eq!(message_line(&message("Text", "a < b & c", BEN)), "a < b & c");
    let mut deleted = message("RichText/Html", "<p>gone</p>", BEN);
    deleted.delete_time = Some(1);
    assert_eq!(message_line(&deleted), DELETED);
    assert_eq!(
        message_line(&message("RichText/Media_Card", "<URIObject/>", BEN)),
        SENT_A_CARD
    );
    let mut withheld = message("RichText/Html", "", BEN);
    withheld.properties = Some(r#"{"policyViolation":{"state":1,"violationType":"dlp"}}"#.to_owned());
    assert_eq!(
        message_line(&withheld),
        "This message was blocked due to organization policy."
    );
    // an empty text without a notice stays empty
    assert_eq!(message_line(&message("RichText/Html", "", BEN)), "");
}

#[test]
fn each_policy_notice_has_its_words_for_both_sides() {
    let cases = [
        (PolicyNotice::FileTypeBlocked, false, "not permitted"),
        (PolicyNotice::HarmfulContentBlocked, false, "harmful content"),
        (PolicyNotice::HarmfulLink, false, "might be harmful"),
        (PolicyNotice::Phishing, false, "phishing"),
        (PolicyNotice::Blocked { reported: true }, true, "reported"),
        (
            PolicyNotice::Blocked { reported: false },
            true,
            "This message was blocked.",
        ),
        (PolicyNotice::Blocked { reported: false }, false, "organization policy"),
        (PolicyNotice::Flagged { reported: true }, false, "reported"),
        (
            PolicyNotice::Flagged { reported: false },
            false,
            "This message was flagged.",
        ),
    ];
    for (notice, own, words) in cases {
        assert!(policy_words(notice, own).contains(words), "{notice:?}");
    }
    assert_eq!(chat_text::withheld(Some("not json")), None);
    assert_eq!(chat_text::withheld(None), None);
}

#[test]
fn the_preview_is_the_newest_text_with_you_before_the_account_s_own() {
    let mut call = message("Event/Call", STARTED, BEN);
    call.conversation_id = ONE_TO_ONE.to_owned();
    let own = message("RichText/Html", "<p>Mine</p>", ME);
    let theirs = message("RichText/Html", "<p>Theirs</p>", BEN);
    // a 1:1 call is skipped: the text before it is the line
    assert_eq!(preview(&[call.clone(), own.clone()], ME), "You: Mine");
    assert_eq!(preview(&[theirs, own], ME), "Theirs");
    assert_eq!(preview(&[call], ME), "");
    assert_eq!(preview(&[], ME), "");
    // a type that is not text, with no words of Teams: skipped
    assert_eq!(
        preview(&[message("ThreadActivity/AddMember", "<addmember/>", BEN)], ME),
        ""
    );
    let mut meeting = message("Event/Call", STARTED, BEN);
    meeting.conversation_id = MEETING.to_owned();
    assert_eq!(preview(&[meeting], ME), "Meeting started");
    let mut deleted = message("Event/Call", STARTED, BEN);
    deleted.message_type = "RichText/Html".to_owned();
    deleted.delete_time = Some(1);
    assert_eq!(preview(&[deleted], ME), DELETED);
}

#[test]
fn a_meeting_and_a_recording_preview_in_teams_words() {
    let said = |text: &str| Preview::Said(text.to_owned());
    assert_eq!(system_preview("Event/Call", STARTED, MEETING), said("Meeting started"));
    assert_eq!(
        system_preview("Event/Call", &ended(1930), MEETING),
        said("Meeting ended: 32m 10s")
    );
    assert_eq!(system_preview("Event/Call", &ended(1930), GROUP), Preview::Skipped);
    let rec = |status, code, contents| {
        system_preview(
            "RichText/Media_CallRecording",
            &recording(status, code, contents),
            MEETING,
        )
    };
    assert_eq!(rec("Initial", "0", "Recording"), said("Recording has started"));
    assert_eq!(rec("ChunkFinished", "202", "Recording"), said("Recording has stopped"));
    assert_eq!(
        rec("Success", "200", "Recording+Transcript"),
        said("Recording is ready")
    );
    assert_eq!(rec("Initial", "0", "Transcript"), Preview::Skipped);
    assert_eq!(
        system_preview("RichText/Media_CallTranscript", r#"{"isDeleted":false}"#, MEETING),
        said("Transcript is available")
    );
    assert_eq!(
        system_preview("RichText/Media_CallLogTranscript", r#"{"CallId":"c-1"}"#, MEETING),
        Preview::Skipped
    );
    assert_eq!(system_preview("RichText/Html", "<p>hi</p>", MEETING), Preview::Text);
    assert_eq!(
        system_preview("RichText/Media_Card", "<URIObject/>", MEETING),
        Preview::Text
    );
    assert_eq!(system_preview("Event/Other", "", GROUP), Preview::Skipped);
    let huddle = "<conversationType>\"huddleGroupCall\"</conversationType>";
    assert_eq!(
        system_preview("Event/Call", &format!("{STARTED}{huddle}"), GROUP),
        said("Meeting started")
    );
    assert_eq!(
        system_preview("Event/Call", &format!("{}{huddle}", ended(5)), GROUP),
        said("Meeting ended")
    );
}

#[test]
fn lengths_and_names_read_as_teams_says_them() {
    assert_eq!(duration_text(0), "0s");
    assert_eq!(duration_text(3_723), "1h 2m 3s");
    assert_eq!(duration_text(3_600), "1h");
    assert_eq!(unnamed(TEAMS_ECHO_BOT_MRI), ECHO);
    assert_eq!(unnamed("28:made-up"), BOT);
    assert_eq!(unnamed(BEN), UNKNOWN_USER);
    assert_eq!(first_name("Ben Bee"), "Ben");
    assert_eq!(first_name(""), "");
}

#[test]
fn names_join_as_teams_joins_them() {
    let names = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert_eq!(joined(&[], 0), "");
    assert_eq!(joined(&names(&["A"]), 0), "A");
    assert_eq!(joined(&names(&["A", "B"]), 0), "A and B");
    assert_eq!(joined(&names(&["A", "B", "C"]), 0), "A, B, and C");
    assert_eq!(joined(&names(&["A", "B", "C", "D"]), 2), "A, B, C, D, +2");
}

#[test]
fn faces_take_the_desktop_s_initials() {
    assert_eq!(initials("Ben Bee"), "BB");
    assert_eq!(initials("alex.example@example.test"), "A");
    assert_eq!(initials("John Paul Smith"), "JS");
    assert_eq!(initials("Ann (Contoso) Lee"), "AL");
    assert_eq!(initials("李 明"), "");
    assert_eq!(initials("+1 425 555 0100"), "");
    assert_eq!(initials("Cleo"), "C");
    assert_eq!(initials("  "), "");
    assert_eq!(initials_colour("Ben Bee"), initials_colour("Ben Bee"));
    assert!(initials_colour("Cleo Sea") < 6);
}

#[test]
fn a_teams_colour_comes_from_its_name() {
    assert_eq!(
        chat_text::team_colour("Made-up Team"),
        chat_text::team_colour("Made-up Team")
    );
    // "A" is byte 65, the second of the eight colours
    assert_eq!(chat_text::team_colour("A"), 0x0014_8a8f);
    assert_eq!(chat_text::team_colour(""), 0x0020_8c5c);
}

#[test]
fn a_one_to_one_chat_names_the_other_one() {
    assert_eq!(one_to_one_partner(ONE_TO_ONE, ME).as_deref(), Some(BEN));
    assert_eq!(one_to_one_partner(ONE_TO_ONE, BEN).as_deref(), Some(ME));
    assert_eq!(one_to_one_partner(GROUP, ME), None);
    assert_eq!(one_to_one_partner(ONE_TO_ONE, "28:made-up"), None);
    assert_eq!(
        one_to_one_partner(
            "19:00000000-0000-4000-8000-00000000000c_00000000-0000-4000-8000-00000000000d@unq.gbl.spaces",
            ME
        ),
        None
    );
    assert_eq!(one_to_one_partner("19:nounderscore@unq.gbl.spaces", ME), None);
}

/// 2026-12-01 15:30 at UTC+1 (a Tuesday).
fn clock(cycle: HourCycle) -> Clock {
    Clock::new(1_796_135_400_000, 60, cycle)
}

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

#[test]
fn times_read_as_teams_words_them_on_either_clock() {
    let now = 1_796_135_400_000;
    let twelve = clock(HourCycle::Twelve);
    let twenty_four = clock(HourCycle::TwentyFour);
    assert_eq!(message_time(now, &twelve), "3:30 PM");
    assert_eq!(message_time(now, &twenty_four), "15:30");
    assert_eq!(message_time(now - DAY, &twenty_four), "Yesterday 15:30");
    assert_eq!(message_time(now - 3 * DAY, &twenty_four), "Saturday 15:30");
    assert_eq!(message_time(now - 30 * DAY, &twenty_four), "1 November 15:30");
    assert_eq!(message_time(now - 365 * DAY, &twenty_four), "1 December 2025 15:30");
    assert_eq!(list_time(now, &twelve), "3:30 PM");
    assert_eq!(list_time(now - DAY, &twelve), "Mon");
    assert_eq!(list_time(now - 30 * DAY, &twelve), "1 Nov");
    assert_eq!(list_time(now - 365 * DAY, &twelve), "1 Dec 2025");
    assert_eq!(message_time(i64::MAX, &twelve), "");
    assert_eq!(list_time(i64::MAX, &twelve), "");
    assert_eq!(chat_text::full_time(now, &twelve), "12/1/2026 3:30 PM");
    assert_eq!(chat_text::full_time(i64::MAX, &twelve), "");
}

#[test]
fn a_day_separator_says_today_yesterday_or_the_day() {
    let now = 1_796_135_400_000;
    let twelve = clock(HourCycle::Twelve);
    let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    assert_eq!(twelve.day(now), Some(today));
    assert_eq!(day_label(today, &twelve), "Today");
    assert_eq!(day_label(today.pred_opt().unwrap(), &twelve), "Yesterday");
    assert_eq!(
        day_label(NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(), &twelve),
        "Friday, 20 November"
    );
    assert_eq!(
        day_label(NaiveDate::from_ymd_opt(2025, 11, 20).unwrap(), &twelve),
        "Thursday, 20 November 2025"
    );
}

#[test]
fn a_clock_out_of_range_says_nothing_and_an_offset_out_of_range_is_utc() {
    let now = 1_796_135_400_000;
    let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let broken = Clock::new(i64::MAX, 60, HourCycle::Twelve);
    assert_eq!(day_label(today, &broken), "");
    // an offset out of range is UTC
    let utc = Clock::new(now, i32::MAX, HourCycle::TwentyFour);
    assert_eq!(message_time(now, &utc), "14:30");
    assert_eq!(Clock::new(now, 25 * 60, HourCycle::TwentyFour).zone, utc.zone);
}

#[test]
fn a_named_zone_shows_each_time_at_its_own_offset() {
    // 2026-10-20 12:00Z, at UTC+2 in Berlin's summer time; now is 2026-12-01, at UTC+1
    let summer = 1_792_497_600_000;
    let berlin = Clock::in_zone(1_796_135_400_000, "Europe/Berlin", 60, HourCycle::TwentyFour);
    assert_eq!(message_time(summer, &berlin), "20 October 14:00");
    assert_eq!(message_time(1_796_135_400_000, &berlin), "15:30");
    // 2026-10-19 22:30Z is 00:30 on the 20th in Berlin's summer
    assert_eq!(
        berlin.day(summer - 13 * HOUR - 30 * 60_000),
        NaiveDate::from_ymd_opt(2026, 10, 20)
    );
    // a zone this build does not know: the offset
    let unknown = Clock::in_zone(1_796_135_400_000, "Mars/Olympus", 60, HourCycle::TwentyFour);
    assert_eq!(unknown, clock(HourCycle::TwentyFour));
    assert_eq!(message_time(summer, &unknown), "20 October 13:00");
}

#[test]
fn the_typing_line_names_one_or_two_and_counts_more() {
    let names = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    assert_eq!(typing_line(&[]), None);
    assert_eq!(typing_line(&names(&["Sam"])).as_deref(), Some("Sam is typing…"));
    assert_eq!(
        typing_line(&names(&["Sam", "Alex"])).as_deref(),
        Some("Sam and Alex are typing…")
    );
    assert_eq!(
        typing_line(&names(&["Sam", "Alex", "Cleo"])).as_deref(),
        Some("Several people are typing…")
    );
}
