//! The spoken language follows the language the caption service hears (`LanguageMismatch` on the caption data
//! channel), with Undo and the loop guard, through the real loopback engine, HTTP transport and mixer data channel.
//! Every code, MRI and line here is synthetic.

use serde_json::{Value, json};
use teams_core::{CallAction, CallCaptions, CallId, CaptionPhase, End, Event, LanguageSwitch};
use teams_media::mcp::{MIXER_RECIPIENT, Packetizer};
use teams_mock::LAB_A;

use super::captions::{COMMAND_END, connected, connected_on, enable, language, phase, service_hears};
use super::support::{Account, Lab, WAIT};

pub(super) const COMMAND_ID: &str = "00000000-0000-4000-8000-000000000001";

fn mismatch(packets: &mut Packetizer, current: &str, detected: &str) -> Vec<u8> {
    packets.packetize(
        127,
        &[MIXER_RECIPIENT],
        json!({"version": "1.1", "events": [{
            "type": "LanguageMismatch", "id": "synthetic-event", "userId": LAB_A,
            "currentLanguage": current, "detectedLanguage": detected
        }]})
        .to_string()
        .as_bytes(),
    )
}

/// Sends a caption line after what went before and waits for it: everything sent earlier was handled then.
pub(super) async fn barrier(
    lab: &Lab,
    account: &mut Account,
    call: CallId,
    packets: &mut Packetizer,
    text: &str,
) -> CallCaptions {
    assert!(
        lab.mock
            .send_call_data(&lab.last_call(), LAB_A, caption_line(packets, text))
    );
    account
        .next(|event| match event {
            Event::CallCaptions { call: of, captions }
                if *of == call && captions.lines.last().is_some_and(|line| line.text == text) =>
            {
                Some(captions.clone())
            }
            _ => None,
        })
        .await
}

fn caption_line(packets: &mut Packetizer, text: &str) -> Vec<u8> {
    packets.packetize(
        127,
        &[MIXER_RECIPIENT],
        json!({"version": "1.1", "recognitionResults": [{
            "id": format!("synthetic/{text}"), "userId": LAB_A, "displayName": "Synthetic speaker", "text": text,
            "isFinal": true, "spokenLanguage": "en-us", "trackLanguage": "en-us",
            "timestampAudioSent": text.len(), "duration": 100
        }]})
        .to_string()
        .as_bytes(),
    )
}

pub(super) async fn switched(account: &mut Account, call: CallId, serial: u64) -> CallCaptions {
    account
        .next(|event| match event {
            Event::CallCaptions { call: of, captions }
                if *of == call && captions.switched.as_ref().is_some_and(|switch| switch.serial == serial) =>
            {
                Some(captions.clone())
            }
            _ => None,
        })
        .await
}

pub(super) async fn languages_sent(lab: &Lab) -> Vec<String> {
    lab.mock
        .received_requests()
        .await
        .iter()
        .filter(|request| request.url.path().ends_with(COMMAND_END))
        .filter_map(|request| serde_json::from_slice::<Value>(&request.body).ok())
        .filter(|body| body["action"] == "setLanguage")
        .map(|body| body["actionParameters"]["spokenLanguage"].as_str().unwrap().to_owned())
        .collect()
}

pub(super) fn heard(lab: &Lab, packets: &mut Packetizer, current: &str, detected: &str) {
    assert!(
        lab.mock
            .send_call_data(&lab.last_call(), LAB_A, mismatch(packets, current, detected))
    );
}

/// A heard language changes the spoken language; Undo sets it back and the same language never comes again; a new
/// language still does; captions hidden and shown keep the call's guard; the call's end clears it all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_heard_language_becomes_the_spoken_language_and_undo_sets_it_back() {
    let (lab, mut a, call) = connected().await;
    enable(&lab, &mut a, call).await;
    let mut packets = Packetizer::new(3);

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-US", "de");
    let german = switched(&mut a, call, 1).await;
    assert_eq!(
        german.switched,
        Some(LanguageSwitch {
            from: "en-us".into(),
            to: "de-de".into(),
            serial: 1
        })
    );
    assert_eq!(german.spoken_language, "de-de");
    assert_eq!(languages_sent(&lab).await, ["de-de"]);

    // stale (said of English), back to English (used), an unknown code: none of them changes anything
    heard(&lab, &mut packets, "en-us", "fr");
    heard(&lab, &mut packets, "de-de", "en");
    heard(&lab, &mut packets, "de-de", "xx");
    let after = barrier(&lab, &mut a, call, &mut packets, "One").await;
    assert_eq!(after.switched.as_ref().map(|switch| switch.serial), Some(1));
    assert_eq!(languages_sent(&lab).await, ["de-de"]);

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    a.handle
        .requests()
        .call(CallAction::CaptionLanguageUndo { call })
        .await
        .unwrap();
    let undone = a
        .next(|event| match event {
            Event::CallCaptions { call: of, captions }
                if *of == call && captions.switched.is_none() && captions.spoken_language == "en-us" =>
            {
                Some(captions.clone())
            }
            _ => None,
        })
        .await;
    assert!(undone.error.is_none());
    lab.wait_attempts(COMMAND_ID, 3).await;
    assert_eq!(languages_sent(&lab).await, ["de-de", "en-us"]);
    assert!(
        a.handle
            .requests()
            .call(CallAction::CaptionLanguageUndo { call })
            .await
            .is_err(),
        "nothing is left to undo"
    );

    heard(&lab, &mut packets, "en-us", "de");
    barrier(&lab, &mut a, call, &mut packets, "Two").await;
    assert_eq!(
        languages_sent(&lab).await,
        ["de-de", "en-us"],
        "an undone language does not come again"
    );

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "fr");
    assert_eq!(switched(&mut a, call, 2).await.spoken_language, "fr-fr");

    hidden_and_shown_again(&lab, &mut a, call, &mut packets).await;

    a.handle.requests().call(CallAction::HangUp { call }).await.unwrap();
    let ended = phase(&mut a, call, CaptionPhase::Off).await;
    assert!(ended.switched.is_none());
    assert_eq!(a.ended(call).await, End::HungUp);
}

/// Captions hidden and shown again in the same call: the notice is gone, the used languages stay.
async fn hidden_and_shown_again(lab: &Lab, a: &mut Account, call: CallId, packets: &mut Packetizer) {
    let captions = |enabled| CallAction::Captions { call, enabled };
    a.handle.requests().call(captions(false)).await.unwrap();
    assert!(phase(a, call, CaptionPhase::Off).await.switched.is_none());
    a.handle.requests().call(captions(true)).await.unwrap();
    let on = phase(a, call, CaptionPhase::On).await;
    // the service's roster still names English
    assert_eq!(on.spoken_language, "en-us");
    heard(lab, packets, "en-us", "de");
    barrier(lab, a, call, packets, "Three").await;
    assert_eq!(languages_sent(lab).await, ["de-de", "en-us", "fr-fr"]);
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(lab, packets, "en-us", "it");
    let italian = switched(a, call, 3).await;
    assert_eq!(italian.spoken_language, "it-it");
    assert_eq!(languages_sent(lab).await, ["de-de", "en-us", "fr-fr", "it-it"]);
}

/// Two speakers in two languages: one change, then no change back and forth. A change the service refuses shows an
/// error that asks for no retry, and the same language is not tried again. An Undo the service refuses brings the
/// notice back, so that the Undo can be done again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_languages_in_turn_change_the_language_once_and_a_refused_change_is_not_retried() {
    let (lab, mut a, call) = connected().await;
    enable(&lab, &mut a, call).await;
    let mut packets = Packetizer::new(3);

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "es");
    assert_eq!(switched(&mut a, call, 1).await.spoken_language, "es-mx");
    for _ in 0..3 {
        heard(&lab, &mut packets, "es-mx", "en");
        heard(&lab, &mut packets, "es-mx", "es");
    }
    barrier(&lab, &mut a, call, &mut packets, "Turns").await;
    assert_eq!(languages_sent(&lab).await, ["es-mx"]);

    lab.mock.answer_next("POST", COMMAND_END, 403, &json!({})).await;
    heard(&lab, &mut packets, "es-mx", "ja");
    let refused = a
        .next(|event| match event {
            Event::CallCaptions { call: of, captions } if *of == call && captions.error.is_some() => {
                Some(captions.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(refused.phase, CaptionPhase::On);
    assert_eq!(refused.spoken_language, "es-mx");
    assert_eq!(refused.switched.as_ref().map(|switch| switch.serial), Some(1));
    assert!(!refused.error.unwrap().contains("Try again"));
    heard(&lab, &mut packets, "es-mx", "ja");
    barrier(&lab, &mut a, call, &mut packets, "Again").await;
    assert_eq!(languages_sent(&lab).await, ["es-mx", "ja-jp"]);

    refused_undo(&lab, &mut a, call).await;

    a.handle.requests().call(CallAction::HangUp { call }).await.unwrap();
    assert_eq!(a.ended(call).await, End::HungUp);
}

/// An Undo answered 403: the change comes back with a new serial and the error; a second Undo then sets it back.
async fn refused_undo(lab: &Lab, a: &mut Account, call: CallId) {
    let undo = CallAction::CaptionLanguageUndo { call };
    lab.mock.answer_next("POST", COMMAND_END, 403, &json!({})).await;
    a.handle.requests().call(undo.clone()).await.unwrap();
    let again = switched(a, call, 2).await;
    assert_eq!(
        again.switched,
        Some(LanguageSwitch {
            from: "en-us".into(),
            to: "es-mx".into(),
            serial: 2
        })
    );
    assert!(again.error.unwrap().contains("Try again"));
    assert_eq!(again.spoken_language, "es-mx");

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    a.handle.requests().call(undo).await.unwrap();
    let undone = a
        .next(|event| match event {
            Event::CallCaptions { call: of, captions }
                if *of == call && captions.switched.is_none() && captions.spoken_language == "en-us" =>
            {
                Some(captions.clone())
            }
            _ => None,
        })
        .await;
    assert!(undone.error.is_none());
    assert_eq!(languages_sent(lab).await, ["es-mx", "ja-jp", "en-us", "en-us"]);
}

/// A language the user picks is the spoken language once the service says yes: a report about the old language that
/// comes before the roster changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chosen_language_is_used_at_once_and_a_report_about_the_old_one_is_stale() {
    let (lab, mut a, call) = connected().await;
    enable(&lab, &mut a, call).await;
    let mut packets = Packetizer::new(3);

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    language(&a, call, "fr-fr").await;
    let chosen = a
        .next(|event| match event {
            Event::CallCaptions { call: of, captions } if *of == call && captions.spoken_language == "fr-fr" => {
                Some(captions.clone())
            }
            _ => None,
        })
        .await;
    assert!(chosen.error.is_none() && chosen.switched.is_none());

    heard(&lab, &mut packets, "en-us", "de");
    heard(&lab, &mut packets, "fr-fr", "fr");
    barrier(&lab, &mut a, call, &mut packets, "Chosen").await;
    assert_eq!(languages_sent(&lab).await, ["fr-fr"]);

    a.handle.requests().call(CallAction::HangUp { call }).await.unwrap();
    assert_eq!(a.ended(call).await, End::HungUp);
}

/// The roster is the truth about the spoken language: a notice whose language the roster no longer names goes away,
/// and an Undo that fails after the roster changed does not bring back an out-of-date notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_goes_when_the_roster_names_another_language() {
    let (lab, mut a, call) = connected_on(Lab::start_group_video().await.through_front()).await;
    enable(&lab, &mut a, call).await;
    let mut packets = Packetizer::new(3);
    let undo = CallAction::CaptionLanguageUndo { call };

    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    heard(&lab, &mut packets, "en-us", "de");
    switched(&mut a, call, 1).await;
    service_hears(&lab, "Active", 3, "de-de").await;
    let kept = barrier(&lab, &mut a, call, &mut packets, "Kept").await;
    assert_eq!(kept.switched.as_ref().map(|switch| switch.serial), Some(1));

    // the service applied the Undo, but its answer is an error that comes after the roster
    lab.mock.refuse_next("POST", COMMAND_END, 403).await;
    let held = lab.mock.hold(|target| target.ends_with(COMMAND_END));
    a.handle.requests().call(undo.clone()).await.unwrap();
    assert!(tokio::task::block_in_place(|| held.wait_entered(WAIT)));
    service_hears(&lab, "Active", 4, "en-us").await;
    roster_before_refusal(&mut a, call).await;
    assert!(held.release());
    assert!(a.handle.requests().call(undo.clone()).await.is_err());

    // another participant picks a third language: the notice and its Undo are out of date
    lab.mock.answer_next("POST", COMMAND_END, 200, &json!({})).await;
    assert_eq!(follow_after_refusal(&lab, &mut a, call, &mut packets).await.serial, 2);
    service_hears(&lab, "Active", 5, "it-it").await;
    let other = a
        .next(|event| match event {
            Event::CallCaptions { call: of, captions } if *of == call && captions.spoken_language == "it-it" => {
                Some(captions.clone())
            }
            _ => None,
        })
        .await;
    assert!(other.switched.is_none());
    assert!(a.handle.requests().call(undo).await.is_err());
    assert_eq!(languages_sent(&lab).await, ["de-de", "en-us", "fr-fr"]);

    a.handle.requests().call(CallAction::HangUp { call }).await.unwrap();
    assert_eq!(a.ended(call).await, End::HungUp);
}

/// Waits until the roster names `en-us`; fails at once if the refused Undo came first and showed its notice again.
async fn roster_before_refusal(account: &mut Account, call: CallId) {
    let undone = account
        .next(|event| match event {
            Event::CallCaptions { call: of, captions } if *of == call => {
                assert!(captions.switched.is_none(), "the refused Undo came before the roster");
                (captions.spoken_language == "en-us").then(|| captions.clone())
            }
            _ => None,
        })
        .await;
    assert!(undone.error.is_none());
}

/// Reports `fr` until the engine follows it, which it does only after the refused Undo is done: until then, and
/// after that Undo, no notice and no error show.
async fn follow_after_refusal(
    lab: &Lab,
    account: &mut Account,
    call: CallId,
    packets: &mut Packetizer,
) -> LanguageSwitch {
    for attempt in 0..250 {
        heard(lab, packets, "en-us", "fr");
        // a length of its own: the line's audio timestamp is the text's length
        let text = format!("Waiting{}", ".".repeat(attempt));
        assert!(
            lab.mock
                .send_call_data(&lab.last_call(), LAB_A, caption_line(packets, &text))
        );
        let followed = account
            .next(|event| match event {
                Event::CallCaptions { call: of, captions } if *of == call => {
                    if let Some(switch) = captions.switched.as_ref().filter(|switch| switch.to == "fr-fr") {
                        return Some(Some(switch.clone()));
                    }
                    let waited = captions.lines.last().is_some_and(|line| line.text == text);
                    if waited {
                        assert_eq!(captions.spoken_language, "en-us");
                        assert!(captions.switched.is_none() && captions.error.is_none());
                    }
                    waited.then_some(None)
                }
                _ => None,
            })
            .await;
        if let Some(switch) = followed {
            return switch;
        }
        if languages_sent(lab).await.contains(&"fr-fr".to_owned()) {
            return account
                .next(|event| match event {
                    Event::CallCaptions { call: of, captions } if *of == call => {
                        captions.switched.clone().filter(|switch| switch.to == "fr-fr")
                    }
                    _ => None,
                })
                .await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the engine never followed fr after the refused Undo");
}
