//! Who speaks in a group call, by whom the mixer names in the packets of its mix (CSRC).
//!
//! A name says that a client sends sound, not that its microphone hears any: a phone's client sends its silence too, and
//! is named all the time. So a name marks someone only on proof:
//!
//! - **Its client is known to pause**: unmuted, it went unnamed for [`SPEAKING_HOLD`] while the mixer named another.
//!   From then on each of its names is its speech, until it is named through a silence of [`SILENCE`].
//! - **It is the only source**: the mix has been loud for [`NAMED_WITHIN`] and nobody else who isn't muted was heard in
//!   it lately, in the roster or not, so the sound is its own.
//!
//! In every other case nobody can tell whose sound it is, and an unproven source isn't marked. The dominant speakers
//! don't help here: they name the one before for about two seconds after a change.

use std::time::{Duration, Instant};

use teams_call::Participant;
use teams_media::session::Contributor;

use super::SPEAKING_HOLD;

/// How long a source is named in a quiet mix until its client counts as one that sends its silence.
const SILENCE: Duration = Duration::from_secs(1);
/// How long after its first sound a source is named at the latest: the media judges it by four looks 50 ms apart.
const NAMED_WITHIN: Duration = Duration::from_millis(250);
/// How long a client that came or unmuted may take to send: only then does a missing name say that it pauses.
const SENDS_WITHIN: Duration = Duration::from_secs(2);

/// A stretch without a gap of [`SPEAKING_HOLD`].
#[derive(Clone, Copy, Debug)]
struct Run {
    since: Instant,
    last: Instant,
}

impl Run {
    /// `run` going on at `at`, or a new one.
    fn on(run: Option<Self>, at: Instant) -> Self {
        let since = run
            .filter(|run| at.saturating_duration_since(run.last) < SPEAKING_HOLD)
            .map_or(at, |run| run.since);
        Self { since, last: at }
    }
}

/// An audio source: a participant's, or one the roster doesn't know (yet, or any more).
#[derive(Debug)]
struct Source {
    id: i64,
    muted: bool,
    /// Since when the roster has it unmuted.
    open: Option<Instant>,
    /// When the mixer named it.
    named: Option<Run>,
    /// When it was last named while the mix was audible: its last packets, already silent, must not pass for speech
    /// once another one starts.
    spoke: Option<Instant>,
    /// Its client is known to send nothing in a silence.
    pauses: bool,
}

impl Source {
    fn new(id: i64) -> Self {
        Self {
            id,
            muted: false,
            open: None,
            named: None,
            spoke: None,
            pauses: false,
        }
    }

    fn spoke_within(&self, within: Duration, now: Instant) -> bool {
        self.spoke
            .is_some_and(|spoke| now.saturating_duration_since(spoke) < within)
    }

    /// Whether it went unnamed, though unmuted, for [`SPEAKING_HOLD`] of `other`'s run.
    fn paused_during(&self, other: Run) -> bool {
        let Some(open) = self.open else { return false };
        let unnamed = self
            .named
            .map(|run| run.last)
            .filter(|last| *last >= open)
            .unwrap_or(open + SENDS_WITHIN);
        other.last.saturating_duration_since(unnamed.max(other.since)) >= SPEAKING_HOLD
    }
}

/// The sources of a group call's mix.
#[derive(Debug, Default)]
pub(super) struct Voices {
    sources: Vec<Source>,
    /// The mixer names whom it mixes: an own server's of an older version doesn't.
    told: bool,
    /// When the mix was audible, and since when it is quiet.
    loud: Option<Run>,
    quiet_since: Option<Instant>,
}

impl Voices {
    /// Whether the mixer names whom it mixes.
    pub(super) fn told(&self) -> bool {
        self.told
    }

    /// Whether what the speaker plays is audible at `now`.
    pub(super) fn mix(&mut self, audible: bool, now: Instant) {
        if audible {
            self.loud = Some(Run::on(self.loud, now));
            self.quiet_since = None;
        } else {
            self.quiet_since.get_or_insert(now);
        }
    }

    /// The call's `participants` at `now`, and whom the mixer names.
    pub(super) fn hear(&mut self, participants: &[Participant], contributors: &[Contributor], now: Instant) {
        self.told |= !contributors.is_empty();
        self.sources.retain(|source| {
            participants.iter().any(|p| p.audio_source == Some(source.id))
                || contributors.iter().any(|named| i64::from(named.source) == source.id)
        });
        for source in &mut self.sources {
            source.muted = false;
            if !participants.iter().any(|p| p.audio_source == Some(source.id)) {
                source.open = None;
            }
        }
        for participant in participants {
            let Some(id) = participant.audio_source else { continue };
            let source = self.source(id);
            source.muted = participant.muted;
            source.open = (!participant.muted).then(|| source.open.unwrap_or(now));
        }
        for contributor in contributors {
            if let Some(heard) = contributor.heard {
                self.named(i64::from(contributor.source), heard);
            }
        }
        self.learn_pauses();
    }

    fn source(&mut self, id: i64) -> &mut Source {
        let at = self
            .sources
            .iter()
            .position(|source| source.id == id)
            .unwrap_or_else(|| {
                self.sources.push(Source::new(id));
                self.sources.len() - 1
            });
        &mut self.sources[at]
    }

    /// The mixer last named the source `id` at `at`.
    fn named(&mut self, id: i64, at: Instant) {
        let quiet_since = self.quiet_since;
        let source = self.source(id);
        if source.named.is_some_and(|run| run.last == at) {
            return;
        }
        let run = Run::on(source.named, at);
        source.named = Some(run);
        match quiet_since {
            None => source.spoke = Some(at),
            Some(quiet) if at.saturating_duration_since(quiet.max(run.since)) >= SILENCE => source.pauses = false,
            Some(_) => {}
        }
    }

    fn learn_pauses(&mut self) {
        let runs: Vec<(i64, Run)> = self
            .sources
            .iter()
            .filter_map(|source| Some((source.id, source.named?)))
            .collect();
        for source in self.sources.iter_mut().filter(|source| !source.pauses) {
            source.pauses = runs
                .iter()
                .any(|(id, run)| *id != source.id && source.paused_during(*run));
        }
    }

    /// Whether the source `id` speaks at `now`.
    pub(super) fn speaks(&self, id: i64, now: Instant) -> bool {
        self.sources
            .iter()
            .find(|source| source.id == id && source.spoke_within(SPEAKING_HOLD, now))
            .is_some_and(|source| source.pauses || self.alone(id, now))
    }

    /// Whether what the mix plays can only be the source `id`'s.
    fn alone(&self, id: i64, now: Instant) -> bool {
        // longer than another's own mark, so its end never passes the mark on
        let lately = SPEAKING_HOLD + NAMED_WITHIN;
        self.loud
            .is_some_and(|loud| loud.last.saturating_duration_since(loud.since) >= NAMED_WITHIN)
            && !self
                .sources
                .iter()
                .any(|other| other.id != id && !other.muted && other.spoke_within(lately, now))
    }
}
