//! A thread's own events as the lines of a chat (`teams_app::chat_text::thread_event`), in the desktop's words. Made-up
//! data only.

use teams_app::chat_text::{Naming, ThreadEvent, event_people, thread_event};

const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
const BEN: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
const CLEO: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
const DEE: &str = "8:orgid:00000000-0000-4000-8000-00000000000d";
const BOT: &str = "28:00000000-0000-4000-8000-0000000000bb";
const MEETING: &str = "19:meeting_bWFkZS11cA@thread.v2";
const GROUP: &str = "19:00000000000000000000000000000001@thread.v2";

struct Names;

impl Naming for Names {
    fn is_me(&self, mri: &str) -> bool {
        mri == ME
    }

    fn name(&self, mri: &str, carried: Option<&str>) -> String {
        match mri {
            ME => "Ann Able",
            BEN => "Ben Bee",
            CLEO => "Cleo Sea",
            _ => carried.unwrap_or("Unknown user"),
        }
        .to_owned()
    }
}

/// The line of an event; empty for an event that Teams hides, "?" for one that this build does not read.
fn line(kind: &str, content: &str, conversation: &str) -> String {
    match thread_event(kind, content, conversation, &Names) {
        Some(ThreadEvent::Line(text)) => text,
        Some(ThreadEvent::Hidden) => String::new(),
        None => "?".to_owned(),
    }
}

fn members(mris: &[&str], temp: bool) -> String {
    let kind = if temp { r#","meetingMemberType":"temp""# } else { "" };
    let list: Vec<String> = mris
        .iter()
        .map(|mri| format!(r#"{{"id":"{mri}","friendlyname":"Note Taker"{kind}}}"#))
        .collect();
    format!(
        r#"{{"eventtime":1,"initiator":"{BEN}","members":[{}]}}"#,
        list.join(",")
    )
}

fn targets(mris: &[&str]) -> String {
    mris.iter()
        .fold(String::new(), |all, mri| all + "<target>" + mri + "</target>")
}

fn add(initiator: &str, to: &[&str], share: &str) -> String {
    format!(
        "<addmember><eventtime>259200000</eventtime><initiator>{initiator}</initiator>{}{share}</addmember>",
        targets(to)
    )
}

fn delete(initiator: &str, to: &[&str]) -> String {
    format!(
        "<deletemember><initiator>{initiator}</initiator>{}</deletemember>",
        targets(to)
    )
}

fn topic(initiator: &str, value: &str) -> String {
    format!("<topicupdate><initiator>{initiator}</initiator><value>{value}</value></topicupdate>")
}

#[test]
fn members_joining_and_leaving_are_worded_by_the_chat() {
    let joined = "ThreadActivity/MemberJoined";
    let left = "ThreadActivity/MemberLeft";
    assert_eq!(
        line(joined, &members(&[DEE], false), MEETING),
        "Note Taker was invited to the meeting."
    );
    assert_eq!(
        line(joined, &members(&[ME], false), MEETING),
        "Ann Able was invited to the meeting."
    );
    assert_eq!(
        line(joined, &members(&[BEN, CLEO], false), MEETING),
        "Ben Bee and Cleo Sea were invited to the meeting."
    );
    assert_eq!(
        line(joined, &members(&[BEN, CLEO, ME], false), MEETING),
        "Ben Bee and 2 others were invited to the meeting."
    );
    assert_eq!(
        line(joined, &members(&[BEN, CLEO], false), GROUP),
        "Ben Bee and Cleo Sea joined the conversation."
    );
    assert_eq!(
        line(joined, &members(&[BEN], true), MEETING),
        "Ben Bee has temporarily joined the chat."
    );
    assert_eq!(
        line(joined, &members(&[ME], true), GROUP),
        "You have temporarily joined the chat."
    );
    assert_eq!(
        line(joined, &members(&[BEN], false), GROUP),
        "Ben Bee joined the conversation."
    );
    assert_eq!(line(left, &members(&[BEN], false), MEETING), "Ben Bee left the chat.");
    assert_eq!(
        line(left, &members(&[BEN], true), MEETING),
        "Ben Bee no longer has access to the chat."
    );
    assert_eq!(
        line(left, &members(&[ME, BEN, CLEO, DEE], false), GROUP),
        "You and 3 others no longer have access to the chat."
    );
    assert_eq!(
        line(left, &members(&[ME, BEN], false), GROUP),
        "You and Ben Bee no longer have access to the chat."
    );
}

#[test]
fn additions_are_worded_as_in_teams() {
    let kind = "ThreadActivity/AddMember";
    assert_eq!(
        line(kind, &add(ME, &[BEN], ""), GROUP),
        "You added Ben Bee to the chat."
    );
    assert_eq!(
        line(kind, &add(BEN, &[ME, CLEO], ""), GROUP),
        "Ben Bee added you and Cleo Sea to the chat."
    );
    assert_eq!(
        line(
            kind,
            &add(BEN, &[CLEO], "<sharehistorytime>0</sharehistorytime>"),
            GROUP
        ),
        "Ben Bee added Cleo Sea to the chat and shared all chat history."
    );
    assert_eq!(
        line(
            kind,
            &add(BEN, &[CLEO], "<sharehistorytime>86400000</sharehistorytime>"),
            GROUP
        ),
        "Ben Bee added Cleo Sea to the chat and shared chat history from the past 2 days."
    );
    assert_eq!(
        line(
            kind,
            &add(BEN, &[CLEO], "<sharehistorytime>172800000</sharehistorytime>"),
            GROUP
        ),
        "Ben Bee added Cleo Sea to the chat and shared chat history from the past day."
    );
    assert_eq!(
        line(
            kind,
            &add(BEN, &[CLEO], "<sharehistorytime>255600000</sharehistorytime>"),
            GROUP
        ),
        "Ben Bee added Cleo Sea to the chat."
    );
    assert_eq!(
        line(kind, &add(BEN, &[BEN], ""), GROUP),
        "Ben Bee joined the conversation."
    );
    assert_eq!(line(kind, &add(ME, &[], ""), GROUP), "You joined the conversation.");
    // a meeting chat names the account by name too
    assert_eq!(
        line(kind, &add(ME, &[BEN], ""), MEETING),
        "Ann Able added Ben Bee to the chat."
    );
    assert_eq!(line(kind, &add(BEN, &[BOT], ""), GROUP), "");
    // with no initiator it is a shape that no capture showed
    let unknown = format!("<addmember><eventtime>1</eventtime><target>{BEN}</target></addmember>");
    assert_eq!(line(kind, &unknown, GROUP), "?");
}

#[test]
fn removals_are_worded_as_in_teams() {
    let kind = "ThreadActivity/DeleteMember";
    assert_eq!(line(kind, &delete(BEN, &[BEN]), GROUP), "Ben Bee left the chat.");
    assert_eq!(line(kind, &delete(ME, &[ME]), GROUP), "You left the chat.");
    assert_eq!(
        line(kind, &delete(ME, &[BEN, CLEO]), GROUP),
        "You removed Ben Bee and Cleo Sea from the chat."
    );
    assert_eq!(
        line(kind, &delete(BEN, &[ME]), GROUP),
        "Ben Bee removed you from the chat."
    );
    assert_eq!(
        line(kind, &delete(GROUP, &[BEN]), GROUP),
        "Ben Bee was removed from the chat."
    );
    assert_eq!(
        line(kind, &delete(GROUP, &[BEN, CLEO]), GROUP),
        "Ben Bee and Cleo Sea were removed from the chat."
    );
    assert_eq!(line(kind, &delete(GROUP, &[]), GROUP), "");
    assert_eq!(line(kind, &delete(BEN, &[BOT]), GROUP), "");
}

#[test]
fn the_chats_name_is_worded_as_in_teams() {
    let kind = "ThreadActivity/TopicUpdate";
    assert_eq!(
        line(kind, &topic(BEN, "Weekly sync"), MEETING),
        "Ben Bee named the meeting Weekly sync."
    );
    assert_eq!(
        line(kind, &topic(ME, "Weekly sync"), MEETING),
        "Ann Able named the meeting Weekly sync."
    );
    assert_eq!(
        line(kind, &topic(BEN, "Lunch"), GROUP),
        "Ben Bee changed the group name to Lunch."
    );
    assert_eq!(
        line(kind, &topic(ME, "Lunch"), GROUP),
        "You changed the group name to Lunch."
    );
    assert_eq!(
        line(kind, &topic(BEN, ""), GROUP),
        "Ben Bee removed the group name for this conversation."
    );
    assert_eq!(
        line(kind, &topic(ME, ""), GROUP),
        "You removed the group name for this conversation."
    );
}

#[test]
fn a_meeting_s_chat_policy_and_an_app_added_are_worded_as_in_teams() {
    assert_eq!(
        line(
            "ThreadActivity/MeetingPolicyUpdated",
            "<meetingpolicyupdated><initiator>x</initiator><value>ChatDisabled</value></meetingpolicyupdated>",
            MEETING
        ),
        "Chat has been turned off for this meeting."
    );
    let app = |by: &str| {
        format!(
            "<addcustomapp><initiator>{by}</initiator><target>made-up-app</target><targetname>Workflows</targetname></addcustomapp>"
        )
    };
    assert_eq!(
        line("ThreadActivity/AddCustomApp", &app(BEN), GROUP),
        "Ben Bee added Workflows here. Try an action below to see how it works."
    );
    assert_eq!(
        line("ThreadActivity/AddCustomApp", &app(ME), GROUP),
        "You added Workflows here. Try an action below to see how it works."
    );
    assert_eq!(event_people("ThreadActivity/AddCustomApp", &app(BEN)), vec![BEN]);
}

#[test]
fn an_event_this_build_does_not_read_is_told_apart_from_a_hidden_one() {
    assert_eq!(line("ThreadActivity/RoleUpdate", "<roleupdate/>", GROUP), "?");
    assert_eq!(line("ThreadActivity/AddMember", "<addmember/>", GROUP), "?");
    assert_eq!(line("RichText/Html", "<p>hi</p>", GROUP), "?");
    assert_eq!(line("ThreadActivity/AddMember", &add(BEN, &[BOT], ""), GROUP), "");
}

#[test]
fn the_people_an_event_names_are_asked_for() {
    assert_eq!(
        event_people("ThreadActivity/MemberJoined", &members(&[BEN, CLEO], false)),
        vec![BEN, CLEO]
    );
    assert_eq!(
        event_people("ThreadActivity/AddMember", &add(BEN, &[CLEO], "")),
        vec![BEN, CLEO]
    );
    assert_eq!(
        event_people("ThreadActivity/DeleteMember", &delete(ME, &[BEN])),
        vec![ME, BEN]
    );
    assert_eq!(
        event_people("ThreadActivity/TopicUpdate", &topic(BEN, "Lunch")),
        vec![BEN]
    );
    assert!(event_people("ThreadActivity/AddMember", "not xml").is_empty());
    assert!(event_people("RichText/Html", "<p>hi</p>").is_empty());
}
