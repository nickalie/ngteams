//! Who speaks in a group call, by whom the mixer names in the packets of its mix (CSRC).
//!
//! A name says that a client sends sound, not that its microphone hears any: a phone's client sends its silence too, and
//! is named all the time. So a name marks its source only on proof that the sound is its own ([`Voices::speaks`]):
//!
//! - **Its client sends nothing in a silence**: the mixer named it only now and then in one ([`Contributor::sparse`]).
//!   From then on each of its names is its speech, until it is named through a quiet mix of [`SILENCE`].
//! - **It is the only source**: the mix has been loud for [`NAMED_WITHIN`] and nobody else was heard in it lately, in
//!   the roster or not, muted or not (the roster tells a mute late).
//!
//! Only what the mixer named is proof. A name that is missing proves nothing: a client that pauses, mutes, loses its
//! packets or is still connecting has none. Nor do the dominant speakers: they name the one before for about two
//! seconds after a change.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use teams_media::session::Contributor;

use super::SPEAKING_HOLD;

/// How long a source is named in a quiet mix until its client counts as one that sends its silence.
const SILENCE: Duration = Duration::from_secs(1);
/// How long after its first sound a source is named at the latest: the media judges it by four looks 50 ms apart.
const NAMED_WITHIN: Duration = Duration::from_millis(250);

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
#[derive(Debug, Default)]
struct Source {
    /// When the mixer named it.
    named: Option<Run>,
    /// When it was last named while the mix was audible: its last packets, already silent, must not pass for speech
    /// once another one starts.
    spoke: Option<Instant>,
    /// Its client is known to send nothing in a silence.
    pauses: bool,
}

impl Source {
    fn spoke_within(&self, within: Duration, now: Instant) -> bool {
        self.spoke
            .is_some_and(|spoke| now.saturating_duration_since(spoke) < within)
    }
}

/// The sources of a group call's mix.
#[derive(Debug, Default)]
pub(super) struct Voices {
    /// Everyone named in the call, by audio source id: what is known of a client outlasts its silence.
    sources: HashMap<i64, Source>,
    /// When the mix was audible, and since when it is quiet.
    loud: Option<Run>,
    quiet_since: Option<Instant>,
}

impl Voices {
    /// Whether the mixer names whom it mixes: an own server's of an older version doesn't.
    pub(super) fn told(&self) -> bool {
        !self.sources.is_empty()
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

    /// Whom the mixer names.
    pub(super) fn hear(&mut self, contributors: &[Contributor]) {
        for contributor in contributors {
            let source = self.sources.entry(i64::from(contributor.source)).or_default();
            source.pauses |= contributor.sparse;
            let Some(at) = contributor.heard else { continue };
            if source.named.is_some_and(|run| run.last == at) {
                continue;
            }
            let run = Run::on(source.named, at);
            source.named = Some(run);
            match self.quiet_since {
                None => source.spoke = Some(at),
                Some(quiet) if at.saturating_duration_since(quiet.max(run.since)) >= SILENCE => source.pauses = false,
                Some(_) => {}
            }
        }
    }

    /// Whether the source `id` speaks at `now`.
    pub(super) fn speaks(&self, id: i64, now: Instant) -> bool {
        self.sources
            .get(&id)
            .is_some_and(|source| source.spoke_within(SPEAKING_HOLD, now) && (source.pauses || self.alone(id, now)))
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
                .any(|(other, source)| *other != id && source.spoke_within(lately, now))
    }
}
