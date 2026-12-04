//! QA of task 1313 (round 1): the spoken language follows the heard language in a meeting, and a second call starts
//! with a clear loop guard. The real loopback engine, HTTP transport and mixer data channel. Every code, MRI and line
//! here is synthetic.

use serde_json::json;
use teams_core::{CallAction, CallId, CallStatus, CaptionPhase, End, Event, LanguageSwitch};
use teams_media::mcp::Packetizer;
use teams_mock::{ABC_CHAT, LAB_A, LAB_C};

use super::caption_language::{COMMAND_ID, barrier, heard, languages_sent, switched};
use super::captions::{COMMAND_END, account_on, mixer_up, newest_callback, phase, service_hears_at};
use super::support::{Account, Lab};

const MEETING_CHAT: &str = "19:meeting_SyntheticCaptionLanguage01@thread.v2";

/// The mock with group video, and a's engine with the tokens that the caption service needs.
async fn lab_with_a() -> (Lab, Account) {
    let lab = Lab::start_group_video().await;
    let a = account_on(&lab).await;
    (lab, a)
}

/// Turns captions on in a's newest call, as the service answers it. The roster callback of that call.
async fn captions_on(lab: &Lab, a: &mut Account, call: CallId) -> String {
    let adds = lab.attempts("addParticipant").await;
    let commands = lab.attempts(COMMAND_ID).await;
    lab.mock.answer_next("POST", "/addParticipant", 200, &json!({})).await;
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    a.handle
        .requests()
        .call(CallAction::Captions { call, enabled: true })
        .await
        .unwrap();
    phase(a, call, CaptionPhase::Starting).await;
    lab.wait_attempts("addParticipant", adds + 1).await;
    let path = newest_callback(lab, "rosterUpdate").await;
    service_hears_at(lab, &path, "Inactive", 1, "en-us");
    lab.wait_attempts(COMMAND_ID, commands + 1).await;
    service_hears_at(lab, &path, "Active", 2, "en-us");
    let on = phase(a, call, CaptionPhase::On).await;
    assert_eq!(on.spoken_language, "en-us");
    assert!(on.switched.is_none());
    path
}

/// Undo of the newest change: the old language comes back, and nothing is left to undo.
async fn undo(lab: &Lab, a: &mut Account, call: CallId, back: &str) {
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    a.handle
        .requests()
        .call(CallAction::CaptionLanguageUndo { call })
        .await
        .unwrap();
    a.next(|event| match event {
        Event::CallCaptions { call: of, captions }
            if *of == call && captions.switched.is_none() && captions.spoken_language == back =>
        {
            Some(())
        }
        _ => None,
    })
    .await;
    assert!(
        a.handle
            .requests()
            .call(CallAction::CaptionLanguageUndo { call })
            .await
            .is_err()
    );
}

/// A meeting that c asks a into: German heard changes the spoken language, captions continue, Undo sets English
/// back, and German heard again does not switch again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa1313_a_meeting_follows_the_heard_language_and_undo_holds() {
    let (lab, mut a) = lab_with_a().await;
    let organizer = LAB_C.trim_start_matches("8:orgid:");
    let info = json!({"organizerId": organizer, "tenantId": teams_mock::TENANT});
    let _asked = lab.mock.ring_meeting(LAB_C, MEETING_CHAT, &[LAB_A], info);
    let ringing = a.incoming().await;
    assert!(ringing.meeting.is_some(), "the ring names its meeting");
    let call = a
        .handle
        .requests()
        .call(CallAction::Answer { call: ringing.call })
        .await
        .unwrap();
    a.status(call, &CallStatus::Connected).await;
    mixer_up(&lab).await;
    captions_on(&lab, &mut a, call).await;
    let mut packets = Packetizer::new(3);

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "de");
    let german = switched(&mut a, call, 1).await;
    assert_eq!(
        german.switched,
        Some(LanguageSwitch {
            from: "en-us".into(),
            to: "de-de".into(),
            serial: 1
        })
    );
    assert_eq!(german.phase, CaptionPhase::On);
    let after = barrier(&lab, &mut a, call, &mut packets, "Meeting line").await;
    assert_eq!(after.phase, CaptionPhase::On, "captions continue after the change");
    assert_eq!(after.spoken_language, "de-de");

    undo(&lab, &mut a, call, "en-us").await;
    heard(&lab, &mut packets, "en-us", "de");
    barrier(&lab, &mut a, call, &mut packets, "Meeting line two").await;
    assert_eq!(languages_sent(&lab).await, ["de-de", "en-us"]);

    a.handle.requests().call(CallAction::HangUp { call }).await.unwrap();
    assert_eq!(a.ended(call).await, End::HungUp);
}

/// The guard is of one call: German, used in the first call, changes the spoken language again in the next call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa1313_a_second_call_starts_with_a_clear_guard() {
    let (lab, mut a) = lab_with_a().await;
    let mut packets = Packetizer::new(3);

    let first = a
        .handle
        .requests()
        .call(CallAction::Call { chat: ABC_CHAT.into() })
        .await
        .unwrap();
    a.status(first, &CallStatus::Connected).await;
    mixer_up(&lab).await;
    captions_on(&lab, &mut a, first).await;
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "de");
    assert_eq!(switched(&mut a, first, 1).await.spoken_language, "de-de");
    undo(&lab, &mut a, first, "en-us").await;
    a.handle
        .requests()
        .call(CallAction::HangUp { call: first })
        .await
        .unwrap();
    assert!(phase(&mut a, first, CaptionPhase::Off).await.switched.is_none());
    assert_eq!(a.ended(first).await, End::HungUp);

    let second = a
        .handle
        .requests()
        .call(CallAction::Call { chat: ABC_CHAT.into() })
        .await
        .unwrap();
    assert_ne!(second, first);
    a.status(second, &CallStatus::Connected).await;
    mixer_up(&lab).await;
    captions_on(&lab, &mut a, second).await;
    let mut packets = Packetizer::new(3);
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "de");
    let again = switched(&mut a, second, 1).await;
    assert_eq!(again.spoken_language, "de-de");
    assert_eq!(
        again.switched.map(|switch| (switch.from, switch.to)),
        Some(("en-us".into(), "de-de".into()))
    );
    assert_eq!(languages_sent(&lab).await, ["de-de", "en-us", "de-de"]);

    a.handle
        .requests()
        .call(CallAction::HangUp { call: second })
        .await
        .unwrap();
    assert_eq!(a.ended(second).await, End::HungUp);
}
