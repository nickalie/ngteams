//! The messages that the tests of the marks on `messages` rows post on the mock chat service (`teams-mock`): an alert
//! bot's card with reactions of several kinds (the account's own among them), an outgoing webhook's reply in the
//! team's channel, the system lines of a 1:1 chat (a call that started, ended and was missed) and of a group chat
//! (people added, left and removed, a new chat name), a channel's own event that no row shows, a message that a tenant
//! policy blocked (with the verdict's edit time), an edited message that was then deleted, one with a link's preview,
//! and the transcripts of two calls in the 1:1 chat (one held by its call's recording saved after it, one held by
//! none) and of a call in the channel. Every id, name, link and text is made up.

use serde_json::{Value, json};
use teams_mock::{AB_CHAT, ABC_CHAT, CHANNEL, ChatServiceMock, LAB_A, LAB_B};
use teams_proto::chat::card::{CARD_TYPE, CONNECTOR};

pub const WORKFLOW: (&str, &str) = ("28:00000000-0000-4000-8000-00000000f10e", "Workflows");
pub const HOOK_NAME: &str = "Synthetic hook";
pub const LINK: &str = "https://example.invalid/synthetic-page";
pub const LINK_TITLE: &str = "A made-up page";
pub const LINK_DESCRIPTION: &str = "Nothing real is on it.";
pub const FILE_TYPE_BLOCKED: &str = "This message was blocked because it contains a file type that is not permitted.";

/// The ids of the messages the mock holds.
pub struct Posted {
    pub alert: String,
    pub hook: String,
    pub started: String,
    pub ended: String,
    pub missed: String,
    pub blocked: String,
    pub deleted: String,
    pub linked: String,
    pub added: String,
    pub left: String,
    pub removed: String,
    pub named: String,
    pub channel_event: String,
    pub held_transcript: String,
    pub recording: String,
    pub lone_transcript: String,
    pub channel_transcript: String,
}

impl Posted {
    /// Each system line with the text that the chat view draws for it.
    pub fn lines(&self) -> [(&str, &'static str); 7] {
        [
            (&self.started, "Call started"),
            (&self.ended, "Call ended 1m 3s"),
            (&self.missed, "Call missed"),
            (&self.added, "You added Lab B to the chat."),
            (&self.left, "Lab B left the chat."),
            (&self.removed, "You removed Lab B from the chat."),
            (&self.named, "Lab B changed the group name to Synthetic plans."),
        ]
    }
}

/// A card message's `content` with `attachments`, as the chat service gives it.
pub fn card(attachments: &Value) -> String {
    use base64::Engine as _;
    let activity = json!({"type": "message/card", "attachments": attachments});
    let b64 = base64::engine::general_purpose::STANDARD.encode(activity.to_string());
    format!(
        "<URIObject type=\"SWIFT.1\">Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
         https://go.skype.com/cards.unsupported</a>. <Swift b64=\"{b64}\"></Swift></URIObject>"
    )
}

fn alert() -> String {
    card(
        &json!([{"contentType": CONNECTOR, "content": {"@type": "MessageCard", "title": "Disk full",
        "sections": [{"facts": [{"name": "host", "value": "db-1"}]}]}}]),
    )
}

/// `properties.emotions`: two likes (the account's and b's) and b's heart, the like given first.
fn emotions() -> Value {
    json!([
        {"key": "like", "users": [
            {"mri": LAB_B, "time": 1_700_000_000_000_u64, "value": "1700000000000"},
            {"mri": LAB_A, "time": 1_700_000_000_100_u64, "value": "1700000000100"},
        ]},
        {"key": "heart", "users": [
            {"mri": LAB_B, "time": 1_700_000_000_200_u64, "value": "1700000000200"},
        ]},
    ])
}

fn part(mri: &str, seconds: u64) -> String {
    format!(
        "<part identity=\"{mri}\"><name>{mri}</name><displayName>x</displayName><duration>{seconds}</duration></part>"
    )
}

fn call_ended(parts: &[(&str, u64)]) -> String {
    let parts = parts
        .iter()
        .map(|(mri, seconds)| part(mri, *seconds))
        .collect::<Vec<_>>()
        .concat();
    format!(
        "<ended/><partlist alt=\"\" count=\"{}\">{parts}</partlist><callEventType>callEnded</callEventType>",
        parts.len()
    )
}

const CALL_STARTED: &str = "<partlist alt =\"\"></partlist><callEventType>callStarted</callEventType>";

fn members(kind: &str, initiator: &str, targets: &[&str]) -> String {
    let targets = targets
        .iter()
        .map(|mri| format!("<target>{mri}</target>"))
        .collect::<Vec<_>>()
        .concat();
    format!("<{kind}><eventtime>1</eventtime><initiator>{initiator}</initiator>{targets}</{kind}>")
}

const HELD_CALL: &str = "00000000-0000-4000-8000-0000000000c1";
const LONE_CALL: &str = "00000000-0000-4000-8000-0000000000c2";
const CHANNEL_CALL: &str = "00000000-0000-4000-8000-0000000000c3";
const TRANSCRIPT: &str = "RichText/Media_CallTranscript";
const RECORDING_LINK: &str = "https://example.invalid/synthetic-recording";

fn transcript(call: &str) -> String {
    format!(r#"{{"callId":"{call}","isDeleted":false}}"#)
}

/// The recording of `call` saved, its transcript in it.
fn recording(call: &str) -> String {
    format!(
        "<URIObject type=\"Video.2/CallRecording.1\"><RecordingStatus status=\"Success\" code=\"200\" />\
         <Title>Synthetic call</Title><a href=\"{RECORDING_LINK}\">Play</a>\
         <RecordingInitiatorId value=\"{LAB_A}\" isAutoRecording=\"False\" />\
         <Identifiers><Id type=\"callId\" value=\"{call}\" /></Identifiers>\
         <RecordingContent contentTypes=\"Recording+Transcript\" timestamp=\"2026-01-01T12:01:00.0000000Z\" \
         duration=\"0:00:51.5\"><item type=\"onedriveForBusinessVideo\" uri=\"{RECORDING_LINK}\" /></RecordingContent>\
         </URIObject>"
    )
}

/// `properties.links`: a link to [`LINK`] with its preview.
pub fn links() -> Value {
    json!(
        json!([{"@type": "http://schema.skype.com/HyperLink", "url": LINK,
            "preview": {"title": LINK_TITLE, "description": LINK_DESCRIPTION}}])
        .to_string()
    )
}

/// Posts the messages (see the module docs) on `mock`.
///
/// # Panics
/// The mock refused a post.
#[must_use]
pub fn post(mock: &ChatServiceMock) -> Posted {
    let hook_id = mock.add_outgoing_webhook(CHANNEL, HOOK_NAME, false);
    let hook = format!("28:{hook_id}");
    let b = (LAB_B, "Lab B");
    let thread = (ABC_CHAT, "");
    let add = |chat, from, kind: &str, content: &str| mock.add_message(chat, from, kind, content).unwrap();
    Posted {
        alert: mock
            .add_message_with(AB_CHAT, WORKFLOW, CARD_TYPE, &alert(), |message| {
                message["properties"]["emotions"] = emotions();
            })
            .unwrap(),
        hook: add(
            CHANNEL,
            (hook.as_str(), HOOK_NAME),
            "RichText/Html",
            "<p>Build 42 passed.</p>",
        ),
        started: add(AB_CHAT, b, "Event/Call", CALL_STARTED),
        ended: add(AB_CHAT, b, "Event/Call", &call_ended(&[(LAB_B, 63), (LAB_A, 63)])),
        missed: add(AB_CHAT, b, "Event/Call", &call_ended(&[(LAB_B, 20)])),
        blocked: mock
            .add_message_with(AB_CHAT, b, "RichText/Html", "<p>the blocked words</p>", |message| {
                message["properties"]["policyViolation"] = json!({"state": 1, "violationType": "wft"});
                message["properties"]["edittime"] = json!(1_700_000_000_300_u64);
            })
            .unwrap(),
        deleted: mock
            .add_message_with(AB_CHAT, b, "RichText/Html", "", |message| {
                message["properties"]["edittime"] = json!(1_700_000_000_400_u64);
                message["properties"]["deletetime"] = json!(1_700_000_000_500_u64);
            })
            .unwrap(),
        linked: mock
            .add_message_with(AB_CHAT, b, "RichText/Html", &format!("<p>see {LINK}</p>"), |message| {
                message["properties"]["links"] = links();
            })
            .unwrap(),
        added: add(
            ABC_CHAT,
            thread,
            "ThreadActivity/AddMember",
            &members("addmember", LAB_A, &[LAB_B]),
        ),
        left: add(
            ABC_CHAT,
            thread,
            "ThreadActivity/DeleteMember",
            &members("deletemember", LAB_B, &[LAB_B]),
        ),
        removed: add(
            ABC_CHAT,
            thread,
            "ThreadActivity/DeleteMember",
            &members("deletemember", LAB_A, &[LAB_B]),
        ),
        named: add(
            ABC_CHAT,
            thread,
            "ThreadActivity/TopicUpdate",
            &format!("<topicupdate><initiator>{LAB_B}</initiator><value>Synthetic plans</value></topicupdate>"),
        ),
        channel_event: add(
            CHANNEL,
            (CHANNEL, ""),
            "ThreadActivity/AddMember",
            &members("addmember", LAB_A, &[LAB_B]),
        ),
        held_transcript: add(AB_CHAT, b, TRANSCRIPT, &transcript(HELD_CALL)),
        recording: add(AB_CHAT, b, "RichText/Media_CallRecording", &recording(HELD_CALL)),
        lone_transcript: add(AB_CHAT, b, TRANSCRIPT, &transcript(LONE_CALL)),
        channel_transcript: add(CHANNEL, b, TRANSCRIPT, &transcript(CHANNEL_CALL)),
    }
}
