//! Per-viewer ephemeral caption state. No speech or service credentials enter the persistent outbox.
//!
//! When the service reports that it hears another language than the call's spoken language (`LanguageMismatch`), the
//! spoken language follows it at once, and the view offers an Undo. To stop a loop of changes (two speakers in two
//! languages), the client never changes automatically to a language the call already used: its spoken language when
//! captions started, each language it changed to, and each language someone set. An Undo thus also stops a second
//! change to the same language. The used languages are kept until the call ends.
#[cfg(feature = "calls")]
use {
    super::{CallActionError, CallId, CallTried, Calling},
    crate::engine::Event,
    std::future::pending,
    std::time::{Duration, Instant},
    teams_media::captions::LanguageMismatch,
    teams_proto::captions::{CaptionWrite, SPOKEN_LANGUAGES, detected_locales, is_mismatch},
    teams_proto::{Credentials, HttpError, Transport},
};

#[cfg(not(feature = "calls"))]
use super::Caption;
#[cfg(feature = "calls")]
pub use teams_media::captions::Caption;

/// Local caption visibility and service readiness.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionPhase {
    #[default]
    Off,
    Starting,
    On,
    Failed,
}

/// The current viewer's captions; reset when hidden or when the call ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallCaptions {
    pub phase: CaptionPhase,
    pub spoken_language: String,
    /// A short user-facing service failure, containing no response bodies, URLs or speech.
    pub error: Option<String>,
    pub lines: Vec<Caption>,
    /// The last automatic change of the spoken language, while it can still be undone.
    pub switched: Option<LanguageSwitch>,
}

/// The spoken language changed automatically from `from` to `to` (both `SPOKEN_LANGUAGES` codes). `serial` counts the
/// changes in the call, so that a view can tell a new change from one it already showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageSwitch {
    pub from: String,
    pub to: String,
    pub serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(feature = "calls")]
pub(super) enum Operation {
    Invite,
    Start,
    Language,
}

/// Why a spoken-language command goes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(feature = "calls")]
enum Switching {
    /// The user picked the language.
    Chosen(String),
    /// The service heard another language.
    Followed { from: String, to: String },
    /// The user undid the last automatic change: the language set back.
    Undo(LanguageSwitch),
}

/// The spoken languages one call used (see the module docs).
#[derive(Default)]
#[cfg(feature = "calls")]
struct Spoken {
    used: Vec<String>,
    serial: u64,
}

#[cfg(feature = "calls")]
impl Spoken {
    fn note(&mut self, language: &str) {
        if !language.is_empty() && !self.used.iter().any(|used| used.eq_ignore_ascii_case(language)) {
            self.used.push(language.to_ascii_lowercase());
        }
    }

    fn used(&self, language: &str) -> bool {
        self.used.iter().any(|used| used.eq_ignore_ascii_case(language))
    }
}

#[derive(Default)]
#[cfg(feature = "calls")]
pub(super) struct Captions {
    call: Option<CallId>,
    view: CallCaptions,
    pub(super) writing: Option<(Operation, super::Attempt)>,
    waiting: bool,
    deadline: Option<Instant>,
    switching: Option<Switching>,
    spoken: Spoken,
}

#[cfg(feature = "calls")]
impl Captions {
    /// The used languages of `call`, kept while the same call shows its captions again.
    fn spoken_of(&mut self, call: CallId) -> Spoken {
        if self.call == Some(call) {
            std::mem::take(&mut self.spoken)
        } else {
            Spoken::default()
        }
    }
}

#[cfg(feature = "calls")]
pub(super) async fn next(writing: Option<&mut (Operation, super::Attempt)>) -> (Operation, CallTried) {
    match writing {
        Some((operation, attempt)) => (*operation, attempt.await),
        None => pending().await,
    }
}

#[cfg(feature = "calls")]
impl<C, T> Calling<C, T>
where
    C: Credentials + 'static,
    T: Transport<Error = HttpError> + Send + 'static,
{
    fn caption_emit(&self) {
        if let Some(call) = self.captions.call {
            self.emit(Event::CallCaptions {
                call,
                captions: self.captions.view.clone(),
            });
        }
    }

    pub(super) fn caption_toggle(&mut self, call: CallId, enabled: bool) -> Result<CallId, CallActionError> {
        if self.up != Some(call) {
            return Err(teams_call::CallError::NotNow.into());
        }
        // Hiding is local: other viewers' caption service must keep running.
        if !enabled {
            self.captions = Captions {
                call: Some(call),
                spoken: self.captions.spoken_of(call),
                ..Captions::default()
            };
            self.caption_emit();
            return Ok(call);
        }
        if self.captions.call == Some(call)
            && matches!(self.captions.view.phase, CaptionPhase::Starting | CaptionPhase::On)
        {
            return Ok(call);
        }
        self.captions = Captions {
            call: Some(call),
            view: CallCaptions {
                phase: CaptionPhase::Starting,
                ..CallCaptions::default()
            },
            deadline: Some(Instant::now() + Duration::from_secs(60)),
            spoken: self.captions.spoken_of(call),
            ..Captions::default()
        };
        self.caption_emit();
        if self.calls.caption_service(call).is_some() {
            self.caption_service_changed(call);
        } else {
            match self.calls.caption_invite(call) {
                Ok(write) => self.caption_send(Operation::Invite, write),
                Err(_) => self.caption_fail("Live captions are unavailable for this call. Try again."),
            }
        }
        Ok(call)
    }

    pub(super) fn caption_language(&mut self, call: CallId, language: &str) -> Result<CallId, CallActionError> {
        if self.captions.call != Some(call)
            || self.captions.view.phase != CaptionPhase::On
            || self.captions.writing.is_some()
        {
            return Err(teams_call::CallError::NotNow.into());
        }
        let write = self.calls.caption_command(call, Some(language))?;
        self.captions.view.error = None;
        self.captions.switching = Some(Switching::Chosen(language.to_ascii_lowercase()));
        self.caption_send(Operation::Language, write);
        Ok(call)
    }

    /// Sets back the spoken language that the last automatic change replaced.
    pub(super) fn caption_language_undo(&mut self, call: CallId) -> Result<CallId, CallActionError> {
        let Some(switch) = self.captions.view.switched.clone() else {
            return Err(teams_call::CallError::NotNow.into());
        };
        if self.captions.call != Some(call)
            || self.captions.view.phase != CaptionPhase::On
            || self.captions.writing.is_some()
        {
            return Err(teams_call::CallError::NotNow.into());
        }
        let write = self.calls.caption_command(call, Some(&switch.from))?;
        self.captions.view.error = None;
        self.captions.view.switched = None;
        self.captions.switching = Some(Switching::Undo(switch));
        self.caption_send(Operation::Language, write);
        self.caption_emit();
        Ok(call)
    }

    /// The service heard another language than the call's: the spoken language follows it, unless the loop guard
    /// (module docs) or a stale or unknown report stops it.
    pub(super) fn caption_mismatch(&mut self, call: CallId, mismatch: &LanguageMismatch) {
        let current = self.captions.view.spoken_language.clone();
        if self.captions.call != Some(call)
            || self.captions.view.phase != CaptionPhase::On
            || self.captions.writing.is_some()
            || !mismatch.current.eq_ignore_ascii_case(&current)
            || !SPOKEN_LANGUAGES.iter().any(|(code, _)| *code == current)
            || !is_mismatch(&mismatch.detected, &current)
        {
            return;
        }
        let locales = detected_locales(&mismatch.detected);
        let Some(to) = locales.first().copied() else { return };
        if locales.iter().any(|locale| self.captions.spoken.used(locale)) {
            return;
        }
        // noted before the send: a failed change is not tried again either
        self.captions.spoken.note(to);
        let Ok(write) = self.calls.caption_command(call, Some(to)) else {
            return;
        };
        log::info!("captions: the service heard another language; the spoken language follows it");
        self.captions.switching = Some(Switching::Followed {
            from: current,
            to: to.to_owned(),
        });
        self.caption_send(Operation::Language, write);
    }

    fn caption_send(&mut self, operation: Operation, write: CaptionWrite) {
        let outbox = self.outbox.clone();
        self.captions.writing = Some((operation, Box::pin(async move { outbox.try_caption(write).await })));
    }

    pub(super) fn caption_service_changed(&mut self, call: CallId) {
        if self.captions.call != Some(call) || self.captions.view.phase == CaptionPhase::Off {
            return;
        }
        let Some(service) = self.calls.caption_service(call) else {
            self.caption_fail("The live caption service stopped. Try again.");
            return;
        };
        self.captions.view.spoken_language.clone_from(&service.spoken_language);
        self.captions.spoken.note(&service.spoken_language);
        if !self.switch_is_current() {
            self.captions.view.switched = None;
        }
        if service.state == "Active" {
            self.captions.view.phase = CaptionPhase::On;
            self.captions.view.error = None;
            self.captions.deadline = None;
            self.captions.waiting = false;
        } else if self.captions.view.phase == CaptionPhase::On {
            self.caption_fail("The live caption service stopped. Try again.");
        } else if self.captions.view.phase == CaptionPhase::Starting
            && self.captions.writing.is_none()
            && !self.captions.waiting
        {
            match self.calls.caption_command(call, None) {
                Ok(write) => self.caption_send(Operation::Start, write),
                Err(_) => self.caption_fail("Live captions could not start. Try again."),
            }
        }
        self.caption_emit();
    }

    pub(super) fn caption_written(&mut self, operation: Operation, tried: &CallTried) {
        self.captions.writing = None;
        let success = matches!(tried, CallTried::Answered(answer) if (200..300).contains(&answer.status()));
        if operation == Operation::Language {
            self.caption_language_written(success);
            return;
        }
        if !success {
            let message = match tried {
                CallTried::Answered(answer) if matches!(answer.status(), 401 | 403) => {
                    "Live captions are not allowed by this account or meeting policy."
                }
                CallTried::Answered(answer) if matches!(answer.status(), 429 | 503) => {
                    "The live caption service is busy. Try again."
                }
                _ => "Live captions could not start. Check your connection and try again.",
            };
            self.caption_fail(message);
            return;
        }
        if operation == Operation::Start {
            self.captions.waiting = true;
        }
        if operation == Operation::Invite {
            // A roster callback can arrive before the HTTP response.
            if let Some(call) = self
                .captions
                .call
                .filter(|call| self.calls.caption_service(*call).is_some())
            {
                self.caption_service_changed(call);
            }
        }
    }

    fn caption_language_written(&mut self, success: bool) {
        match self.captions.switching.take() {
            Some(Switching::Followed { from, to }) if success => {
                self.captions.view.spoken_language.clone_from(&to);
                self.caption_switched(from, to);
            }
            // the loop guard does not try it again, so the words do not ask for that
            Some(Switching::Followed { .. }) => {
                self.captions.view.error =
                    Some("The meeting spoken language could not follow the language heard.".into());
            }
            Some(Switching::Undo(switch)) if success => self.captions.view.spoken_language = switch.from,
            // back with a new serial for one more Undo, unless the roster already names another language
            Some(Switching::Undo(switch)) if switch.to.eq_ignore_ascii_case(&self.captions.view.spoken_language) => {
                self.captions.view.error = Some(LANGUAGE_FAILED.into());
                self.caption_switched(switch.from, switch.to);
            }
            Some(Switching::Chosen(language)) if success => {
                // at once: a mismatch report about the old language must not change it
                self.captions.spoken.note(&language);
                self.captions.view.spoken_language = language;
                self.captions.view.switched = None;
            }
            Some(Switching::Chosen(_)) => self.captions.view.error = Some(LANGUAGE_FAILED.into()),
            Some(Switching::Undo(_)) | None => {}
        }
        self.caption_emit();
    }

    fn switch_is_current(&self) -> bool {
        self.captions
            .view
            .switched
            .as_ref()
            .is_none_or(|switch| switch.to.eq_ignore_ascii_case(&self.captions.view.spoken_language))
    }

    fn caption_switched(&mut self, from: String, to: String) {
        self.captions.spoken.serial += 1;
        self.captions.view.switched = Some(LanguageSwitch {
            from,
            to,
            serial: self.captions.spoken.serial,
        });
    }

    pub(super) fn caption_fail(&mut self, message: &str) {
        if self.captions.view.phase == CaptionPhase::Off {
            return;
        }
        self.captions.writing = None;
        self.captions.waiting = false;
        self.captions.deadline = None;
        self.captions.view.phase = CaptionPhase::Failed;
        self.captions.view.error = Some(message.into());
        self.caption_emit();
    }

    pub(super) fn caption_check(&mut self, now: Instant) {
        if self.captions.deadline.is_some_and(|deadline| deadline <= now) {
            // what it waited for, so that an `info` log tells a timeout's cause
            let waiting = match (self.captions.writing.as_ref(), self.captions.call) {
                (Some((operation, _)), _) => format!("the answer to its {operation:?}"),
                (None, Some(call)) => match self.calls.caption_service(call) {
                    None => "the caption service to join the call".to_owned(),
                    Some(service) => format!("the service's captions to turn on (they are {})", service.state),
                },
                (None, None) => "nothing".to_owned(),
            };
            log::info!("captions took too long to start: waited for {waiting}");
            self.caption_fail("Live captions took too long to start. Try again.");
        }
    }

    pub(super) fn caption_received(&mut self, call: CallId, lines: Vec<Caption>) {
        if self.captions.call != Some(call)
            || !matches!(self.captions.view.phase, CaptionPhase::On | CaptionPhase::Starting)
        {
            return;
        }
        if self.calls.caption_service(call).is_none() {
            return;
        }
        if self.captions.view.phase == CaptionPhase::Starting {
            self.captions.view.phase = CaptionPhase::On;
            self.captions.deadline = None;
        }
        for line in lines {
            update(&mut self.captions.view.lines, line);
        }
        self.caption_emit();
    }

    pub(super) fn caption_ended(&mut self, call: CallId) {
        if self.captions.call == Some(call) {
            // a new Captions: the call's used languages go with it
            self.captions = Captions {
                call: Some(call),
                ..Captions::default()
            };
            self.caption_emit();
            self.captions.call = None;
        }
    }
}

#[cfg(feature = "calls")]
const LANGUAGE_FAILED: &str = "The meeting spoken language could not be changed. Try again.";

#[cfg(feature = "calls")]
fn update(lines: &mut Vec<Caption>, line: Caption) {
    if let Some(old) = lines.iter_mut().find(|old| {
        (old.id == line.id || (line.audio_timestamp != 0 && old.audio_timestamp == line.audio_timestamp))
            && old.speaker == line.speaker
            && old.track_language == line.track_language
    }) {
        if (!line.final_result && (old.final_result || old.duration > line.duration)) || older_result(&line.id, &old.id)
        {
            return;
        }
        *old = line;
    } else {
        lines.push(line);
        if lines.len() > 50 {
            lines.remove(0);
        }
    }
}

#[cfg(feature = "calls")]
fn older_result(next: &str, previous: &str) -> bool {
    let numbered = |value: &str| {
        value
            .rsplit_once('/')
            .and_then(|(session, number)| number.parse::<u64>().ok().map(|number| (session.to_owned(), number)))
    };
    matches!((numbered(next), numbered(previous)), (Some((a, next)), Some((b, previous))) if a == b && next < previous)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(id: &str, text: &str, final_result: bool, duration: u64) -> Caption {
        Caption {
            id: id.into(),
            speaker: Some("synthetic-speaker".into()),
            display_name: Some("Lab Speaker".into()),
            text: text.into(),
            final_result,
            duration,
            spoken_language: "en-us".into(),
            track_language: "en-us".into(),
            audio_timestamp: 123,
        }
    }
    #[test]
    fn interim_updates_one_utterance_and_final_never_regresses() {
        let mut lines = Vec::new();
        update(&mut lines, line("synthetic/1", "A", false, 30));
        update(&mut lines, line("synthetic/3", "A synthetic sentence.", true, 20));
        update(&mut lines, line("synthetic/2", "A synthetic", false, 40));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "A synthetic sentence.");
        assert!(lines[0].final_result);
        assert!(!format!("{lines:?}").contains("synthetic sentence"));
    }
    #[test]
    fn speaker_and_track_are_separate_and_history_is_bounded() {
        let mut lines = Vec::new();
        let first = line("one", "Synthetic.", true, 10);
        update(&mut lines, first.clone());
        let mut other = first;
        other.speaker = Some("other-synthetic".into());
        update(&mut lines, other);
        assert_eq!(lines.len(), 2);
        for index in 0..60 {
            let mut next = line(&index.to_string(), "Synthetic.", true, 10);
            next.audio_timestamp = 1000 + index;
            update(&mut lines, next);
        }
        assert_eq!(lines.len(), 50);
        assert_eq!(lines[0].id, "10");
    }
}
