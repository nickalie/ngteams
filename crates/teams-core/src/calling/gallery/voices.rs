//! Who speaks in a group call, by whom the mixer names in the packets of its mix (CSRC).
//!
//! A name says that a client sends sound, not that its microphone hears any: a phone's client sends its silence too, and
//! is named all the time. So a name marks its source only on proof that the sound is its own ([`Voices::speaks`]):
//!
//! - **Its client sends nothing in a silence**: the mixer named it only now and then in one ([`Contributor::sparse`]).
//!   Teams' mixer sends nothing at all while nobody sends it sound, so there the end of its speech tells: it alone was
//!   named for the short [`TAIL`] a client still sends after its last sound, then the mix stopped, [`STOPS`] times. A
//!   line that stalls stops the mix too, but not time and again right after the speech, and a client that sends its
//!   silence is named through the quiet in between. A mute told about then takes the stop back.
//!   From then on each of its names is its speech, until it is named through a quiet mix of [`SILENCE`].
//! - **It is the only source**: the mix has been loud for [`NAMED_WITHIN`] and nobody else was heard in it lately, in
//!   the roster or not, muted or not (the roster tells a mute late).
//!
//! Only what the mixer named is proof. A name that is missing proves nothing: a client that pauses, mutes, loses its
//! packets or is still connecting has none. Nor do the dominant speakers: they name the one before for about two
//! seconds after a change.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use teams_media::session::Contributor;

use super::SPEAKING_HOLD;

/// How long a source is named in a quiet mix until its client counts as one that sends its silence.
const SILENCE: Duration = Duration::from_secs(1);
/// How long after its first sound a source is named at the latest: the media judges it by four looks 50 ms apart.
const NAMED_WITHIN: Duration = Duration::from_millis(250);

/// How long after its last sound a client that pauses is still named: 250 to 780 ms in nearly all of 160 stops of live
/// calls. One that sends its silence was named for seconds before its line stalled.
const TAIL: RangeInclusive<Duration> = Duration::from_millis(150)..=Duration::from_millis(800);
/// How many stops of the mix right after its speech tell that a client pauses: one can be a line that stalled.
const STOPS: u8 = 2;
/// How long after its last name a client that pauses is still marked while another is heard: more than one look without
/// its packets leaves between two names (100 ms), less than two in a row do (250 ms).
/// Its names go on past its last sound ([`TAIL`]), so they bridge a pause between words themselves.
const NAME_HOLD: Duration = Duration::from_millis(200);
/// How late the roster tells a mute at the latest (0.2 to 0.4 s in live calls).
const MUTE_TOLD: Duration = Duration::from_secs(2);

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
    /// The mixer named it only now and then in a silence.
    sparse: bool,
    /// How often the mix stopped right after its speech, and when it last did.
    stops: u8,
    stopped: Option<Instant>,
    /// The roster says it is muted.
    muted: bool,
}

impl Source {
    /// Whether its client is known to send nothing in a silence.
    fn pauses(&self) -> bool {
        self.sparse || self.stops >= STOPS
    }

    /// Whether its names at `now` are its speech.
    fn named_for_speech(&self, now: Instant) -> bool {
        self.pauses()
            && self
                .named
                .is_some_and(|run| now.saturating_duration_since(run.last) < NAME_HOLD)
    }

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
    /// The last naming before the latest stop of the mix looked at.
    stop_seen: Option<Instant>,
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
            let quiet = *self.quiet_since.get_or_insert(now);
            self.look_for_a_stop(quiet, now);
        }
    }

    /// Counts a stop of the mix, quiet since `quiet`, for the one whose speech it followed.
    fn look_for_a_stop(&mut self, quiet: Instant, now: Instant) {
        let mut named: Vec<(Instant, i64)> = self
            .sources
            .iter()
            .filter_map(|(id, source)| Some((source.named?.last, *id)))
            .collect();
        named.sort_unstable();
        let Some((last, id)) = named.pop() else { return };
        if now.saturating_duration_since(last) < SPEAKING_HOLD || self.stop_seen == Some(last) {
            return;
        }
        self.stop_seen = Some(last);
        let alone = named.last().is_none_or(|(other, _)| *other < quiet);
        if alone
            && TAIL.contains(&last.saturating_duration_since(quiet))
            && let Some(source) = self.sources.get_mut(&id).filter(|source| !source.muted)
        {
            source.stops = source.stops.saturating_add(1);
            source.stopped = Some(last);
        }
    }

    /// Whether the roster says at `now` that the source `id` is muted.
    pub(super) fn muted(&mut self, id: i64, muted: bool, now: Instant) {
        let Some(source) = self.sources.get_mut(&id) else {
            return;
        };
        if muted
            && !source.muted
            && source
                .stopped
                .take_if(|stopped| now.saturating_duration_since(*stopped) < MUTE_TOLD)
                .is_some()
        {
            source.stops = source.stops.saturating_sub(1);
        }
        source.muted = muted;
    }

    /// Whom the mixer names.
    pub(super) fn hear(&mut self, contributors: &[Contributor]) {
        for contributor in contributors {
            let source = self.sources.entry(i64::from(contributor.source)).or_default();
            source.sparse |= contributor.sparse;
            let Some(at) = contributor.heard else { continue };
            if source.named.is_some_and(|run| run.last == at) {
                continue;
            }
            let run = Run::on(source.named, at);
            source.named = Some(run);
            match self.quiet_since {
                None => source.spoke = Some(at),
                Some(quiet) if at.saturating_duration_since(quiet.max(run.since)) >= SILENCE => {
                    source.sparse = false;
                    source.stops = 0;
                }
                Some(_) => {}
            }
        }
    }

    /// Whether the source `id` speaks at `now`.
    pub(super) fn speaks(&self, id: i64, now: Instant) -> bool {
        self.sources.get(&id).is_some_and(|source| {
            source.spoke_within(SPEAKING_HOLD, now) && (source.named_for_speech(now) || self.alone(id, now))
        })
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
