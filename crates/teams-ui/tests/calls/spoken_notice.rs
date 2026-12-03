//! The notice that the spoken language changed by itself: it names the new language, its Undo asks the engine to set
//! the old one back, and it goes on Close, after its time, or when the change is gone. Every code here is synthetic.

use gpui::VisualTestContext;
use teams_core::{CallAction, CallCaptions, CaptionPhase, Event, LanguageSwitch};
use teams_ui::call_stage::SPOKEN_NOTICE_SHOWN_FOR;

use super::{Rig, actions, call, caption_stage, click, drawn};

fn switched(rig: &Rig, switch: Option<(&str, &str, u64)>) {
    rig.send(Event::CallCaptions {
        call: call(1),
        captions: CallCaptions {
            phase: CaptionPhase::On,
            spoken_language: switch.map_or("en-us", |(_, to, _)| to).into(),
            error: None,
            lines: Vec::new(),
            switched: switch.map(|(from, to, serial)| LanguageSwitch {
                from: from.into(),
                to: to.into(),
                serial,
            }),
        },
    });
    rig.cx.run_until_parked();
}

fn heading(window: &mut VisualTestContext) -> bool {
    drawn(window, "call-spoken-notice-heading")
}

#[test]
fn the_notice_names_the_new_language_and_its_undo_asks_the_engine() {
    let (rig, _windows, window) = caption_stage();
    switched(&rig, None);
    assert!(!drawn(window, "call-spoken-notice"));

    switched(&rig, Some(("en-us", "de-de", 1)));
    assert!(drawn(window, "call-spoken-notice"));
    assert!(heading(window));
    click(window, "call-spoken-notice-undo");
    assert!(matches!(
        actions(&rig).last(),
        Some(CallAction::CaptionLanguageUndo { call: of }) if *of == call(1)
    ));
    assert!(
        !drawn(window, "call-spoken-notice"),
        "Undo puts the notice away at once"
    );

    // the same change told again does not show again; a new one does, and Close puts it away
    switched(&rig, Some(("en-us", "de-de", 1)));
    assert!(!drawn(window, "call-spoken-notice"));
    switched(&rig, Some(("en-us", "fr-fr", 2)));
    assert!(drawn(window, "call-spoken-notice"));
    click(window, "call-spoken-notice-close");
    assert!(!drawn(window, "call-spoken-notice"));
}

#[test]
fn the_notice_goes_after_its_time_and_when_the_change_is_gone() {
    let (rig, _windows, window) = caption_stage();
    switched(&rig, Some(("en-us", "ja-jp", 1)));
    assert!(drawn(window, "call-spoken-notice"));
    rig.cx.executor().advance_clock(SPOKEN_NOTICE_SHOWN_FOR / 2);
    rig.cx.run_until_parked();
    assert!(drawn(window, "call-spoken-notice"));
    rig.cx.executor().advance_clock(SPOKEN_NOTICE_SHOWN_FOR);
    rig.cx.run_until_parked();
    assert!(!drawn(window, "call-spoken-notice"));

    switched(&rig, Some(("ja-jp", "ko-kr", 2)));
    assert!(drawn(window, "call-spoken-notice"));
    // another language chosen, or the call's captions reset: the change is gone, and so is its notice
    switched(&rig, None);
    assert!(!drawn(window, "call-spoken-notice"));
    // serials start again in the next call: the first change of it shows
    switched(&rig, Some(("en-us", "it-it", 1)));
    assert!(drawn(window, "call-spoken-notice"));
    let undos = actions(&rig)
        .iter()
        .filter(|action| matches!(action, CallAction::CaptionLanguageUndo { .. }))
        .count();
    assert_eq!(undos, 0, "nothing is undone unless the user asks");
}
