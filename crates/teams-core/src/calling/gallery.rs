//! Who is in a call as the account sees it (M3 Task 19): the participants its roster names, whose video each of a
//! group call's receiving lines shows, and who is speaking.
//!
//! - **The participants** are the roster's (`teams_call::Participant`, the account left out), in the order they came.
//! - **Whose video goes where** (a group call's): each receiving line ([`super::GROUP_SLOTS`] of them, numbered from
//!   1 as the media numbers its video lines) shows one participant's video. A participant keeps its line while it is
//!   in the call with the same video source, until a speaker takes it (below); a free line goes to the next participant without one, those
//!   whose camera is on first, then those who spoke last. As in Teams, video follows who speaks: one whose camera is
//!   on and who has no line takes the line of one whose camera is off, or, once the mixer names it a speaker, the
//!   line of whoever spoke longest ago (or never). What the lines are to show goes to the mixer as source requests
//!   ([`teams_media::session::SourceRequest`]: the line's stream id, the participant's video source id while its
//!   camera is on, `-1` while it is off), each line only when it changed (the session keeps what went).
//! - **Whose screen the sharing line shows** (a group call's): the participant whose share started last (the
//!   roster's `applicationsharing-video` stream going out), asked for on the call's sharing line by its stream id as a
//!   receiving line's video is (`-1` once nobody shares), as the web client's viewer asks the mixer for it: at a
//!   screen's size (1080p), as the mixer forwards a share unscaled. As in Teams, a new share takes over: the sharing
//!   line follows it while the old sharer's client stops its own.
//! - **Who is speaking**: in a 1:1 call, the far end while what the speaker plays is louder than [`SPEAKING_LEVEL`];
//!   in a group call, everyone the mixer names in the packets of its mix (by audio source id) while what the speaker
//!   plays is, on proof that the sound is its own ([`voices`]); two who speak at once are both marked, and nobody is
//!   while it isn't known whose sound it is. The dominant speakers the mixer tells are not that: they follow a change
//!   of speaker about two seconds late, leave a short remark out and keep the last one through a silence. They only
//!   decide in a call whose mixer names nobody (an older own server's), where the dominant speaker is marked while the
//!   mix is audible. A muted participant is never marked, nor anyone for a source the roster doesn't know. The
//!   account itself is speaking while what its microphone hears is. A level, or a source heard alone, keeps its speaker
//!   for [`SPEAKING_HOLD`], so a pause between words doesn't flicker. While another source is heard, one whose client
//!   is known to pause loses the mark sooner, 200 ms after its last name ([`voices`]).
//! - **Whether the microphone hears anything** (before its processing, muted or not; held as speaking is): what the
//!   speaking mark can't tell when the processing takes everything out, as it does an echo it cancels.

use std::time::Duration;

#[cfg(feature = "calls")]
use {
    std::time::Instant,
    teams_call::Participant,
    teams_media::session::{AudioLevels, Contributor, SourceRequest},
    voices::Voices,
};

#[cfg(feature = "calls")]
mod voices;

/// The RMS level (0 to 1) above which a side is speaking: about -34 dBFS, above a quiet room's noise.
pub const SPEAKING_LEVEL: f32 = 0.02;
/// The RMS level (0 to 1) of what the microphone delivers, before its processing, above which it hears something:
/// -80 dBFS, under any real microphone's own noise, over a silent source's.
pub const HEARING_LEVEL: f32 = 1e-4;
/// How long a side stays speaking after its level fell below [`SPEAKING_LEVEL`].
pub const SPEAKING_HOLD: Duration = Duration::from_millis(400);

/// One participant as the account is shown it ([`crate::Event::CallParticipants`]).
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a sign of its own the call gives of the participant, shown by its own mark"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallParticipant {
    pub mri: String,
    /// As the call's roster gives it.
    pub name: Option<String>,
    /// Whether its camera is on.
    pub video_on: bool,
    /// The video line showing it (a group call's receiving line, from 1; a 1:1 call's far end is line 0), if any.
    pub line: Option<usize>,
    /// Whether it is speaking now.
    pub speaking: bool,
    /// Whether its microphone is muted: each of its endpoints in the call reports it so, or the organizer muted it.
    pub muted: bool,
    /// Whether its hand is raised.
    pub hand_raised: bool,
    /// Whether it organizes the meeting: Teams' People pane says "Organizer" under its name.
    pub organizer: bool,
    /// When it joined the call, as its roster entry says (`endpointJoinTime`, RFC 3339): the attendance list's time.
    pub joined: Option<String>,
    /// Whether it shares its screen now (a group call's roster lists its sharing stream going out): the share's name.
    pub sharing: bool,
}

/// What a call's view is now: its participants, whether the account itself is speaking, and whether its microphone
/// hears anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallView {
    pub participants: Vec<CallParticipant>,
    pub speaking: bool,
    /// What the microphone delivers is above [`HEARING_LEVEL`] before its processing (or was within
    /// [`SPEAKING_HOLD`]).
    pub hearing: bool,
}

/// A running call's participants and lines (see the module docs).
#[derive(Debug, Default)]
#[cfg(feature = "calls")]
pub(super) struct Gallery {
    /// A group call's: who speaks in it is the mixer's to say.
    group: bool,
    /// A group call's that takes video: its receiving lines are assigned.
    lines: bool,
    participants: Vec<Participant>,
    /// Who shares a screen, by MRI, in the order their shares started.
    sharers: Vec<String>,
    /// The receiving lines' stream ids, in line order (line `index + 1`); `None` where the far end named none.
    slots: Vec<Option<u32>>,
    /// Who each receiving line shows, by MRI and video source.
    shown: Vec<Option<(String, i64)>>,
    /// A group call's sharing line's stream id, once the far end named one.
    sharing_slot: Option<u32>,
    /// Who the mixer last said spoke (a group call's), by audio source id.
    dominant: Option<i64>,
    /// Who spoke, by MRI, the newest first: who of them a line shows.
    spoke: Vec<String>,
    /// The mixer's latest speaker history, by audio source id: named again once the roster knows a source.
    history: Vec<i64>,
    /// Who speaks in the mix, as its packets name them.
    voices: Voices,
    /// Until when the far end (what the speaker plays) and the account are speaking.
    far_until: Option<Instant>,
    near_until: Option<Instant>,
    /// Until when the microphone hears something.
    captured_until: Option<Instant>,
    /// What was last told.
    told: Option<CallView>,
}

#[cfg(feature = "calls")]
impl Gallery {
    /// A call's gallery; `group` for a group call's, `lines` for one whose video started (its receiving lines
    /// assigned).
    pub(super) fn new(group: bool, lines: bool) -> Self {
        Self {
            group,
            lines: group && lines,
            ..Self::default()
        }
    }

    /// It is a group call's whose receiving lines are assigned.
    pub(super) fn has_lines(&self) -> bool {
        self.lines
    }

    /// The participants now, as the roster told them; whether a participant's share started.
    pub(super) fn set_participants(&mut self, participants: Vec<Participant>) -> bool {
        let shares = |mri: &str| {
            participants
                .iter()
                .any(|p| p.mri.as_str() == mri && p.sharing_source.is_some())
        };
        self.sharers.retain(|mri| shares(mri));
        let mut started = false;
        for p in participants.iter().filter(|p| p.sharing_source.is_some()) {
            if !self.sharers.iter().any(|mri| mri == p.mri.as_str()) {
                self.sharers.push(p.mri.as_str().to_owned());
                started = true;
            }
        }
        self.participants = participants;
        self.rank_speakers();
        started
    }

    /// The participants the roster told last.
    pub(super) fn participants(&self) -> &[Participant] {
        &self.participants
    }

    /// The receiving lines' stream ids, as the media's dialect names them now.
    pub(super) fn set_slots(&mut self, slots: Vec<Option<u32>>) {
        self.shown.resize(slots.len(), None);
        self.slots = slots;
    }

    /// The group call's sharing line's stream id (`None` while it has none).
    pub(super) fn set_sharing_slot(&mut self, slot: Option<u32>) {
        self.sharing_slot = slot;
    }

    /// Whose screen is shared now, in a group call whose sharing line can show it: the participant whose share
    /// started last.
    pub(super) fn sharer(&self) -> Option<&Participant> {
        if !self.lines || self.sharing_slot.is_none() {
            return None;
        }
        let newest = self.sharers.last()?;
        self.participants.iter().find(|p| p.mri.as_str() == newest)
    }

    /// The source requests that show what the lines are to show now (a 1:1 call's: none): each line that has a stream
    /// id, with its participant's video source (`-1` for none).
    pub(super) fn assign(&mut self) -> Vec<SourceRequest> {
        if !self.lines {
            return Vec::new();
        }
        let present = |shown: &(String, i64), participants: &[Participant]| {
            participants
                .iter()
                .any(|p| p.mri.as_str() == shown.0 && p.video_source == Some(shown.1))
        };
        for line in &mut self.shown {
            if line.as_ref().is_some_and(|shown| !present(shown, &self.participants)) {
                *line = None;
            }
        }
        self.fill_lines();
        self.follow_speakers();
        // a line asks for its participant's video only while its camera is on, so its camera coming on asks again: a
        // caller's requests made before its callees' cameras were on were answered `ok` and brought no video (seen
        // live, M3 Task 19; `docs/protocol/calling.md`, "Group video")
        let source = |shown: &(String, i64)| {
            if self
                .participants
                .iter()
                .any(|p| p.mri.as_str() == shown.0 && p.video_on)
            {
                shown.1
            } else {
                -1
            }
        };
        let screen = self.sharing_slot.map(|stream| {
            let sharer = self.sharer().and_then(|p| p.sharing_source);
            SourceRequest::screen(stream, sharer.unwrap_or(-1))
        });
        self.slots
            .iter()
            .zip(&self.shown)
            .filter_map(|(stream, shown)| {
                Some(SourceRequest::camera(
                    stream.as_ref().copied()?,
                    shown.as_ref().map_or(-1, source),
                ))
            })
            .chain(screen)
            .collect()
    }

    /// Who the mixer says spoke, newest first (a group call's).
    pub(super) fn speakers(&mut self, history: &[i64]) {
        self.dominant = history.first().copied();
        history.clone_into(&mut self.history);
        self.rank_speakers();
    }

    /// The mixer's latest history put first in who spoke, each source the roster names.
    fn rank_speakers(&mut self) {
        let named: Vec<String> = self
            .history
            .iter()
            .filter_map(|source| {
                self.participants
                    .iter()
                    .find(|p| p.audio_source == Some(*source))
                    .map(|p| p.mri.as_str().to_owned())
            })
            .collect();
        self.spoke.retain(|mri| !named.contains(mri));
        self.spoke.splice(0..0, named);
    }

    /// How recently `mri` spoke: lower is newer, `None` for never.
    fn spoke_rank(&self, mri: &str) -> Option<usize> {
        self.spoke.iter().position(|spoke| spoke == mri)
    }

    /// Whether `a` spoke more recently than `b` (one who never spoke never did).
    fn spoke_before(&self, a: &str, b: &str) -> bool {
        match (self.spoke_rank(a), self.spoke_rank(b)) {
            (Some(a), Some(b)) => a < b,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// The participants with a video source and no line: those whose camera is on first, then who spoke last, then in
    /// the order they came.
    fn waiting(&self) -> Vec<(String, i64, bool)> {
        let mut waiting: Vec<(String, i64, bool)> = self
            .participants
            .iter()
            .filter(|p| !self.shown.iter().flatten().any(|(mri, _)| p.mri.as_str() == mri))
            .filter_map(|p| Some((p.mri.as_str().to_owned(), p.video_source?, p.video_on)))
            .collect();
        waiting.sort_by_key(|(mri, _, on)| (!on, self.spoke_rank(mri).unwrap_or(usize::MAX)));
        waiting
    }

    fn fill_lines(&mut self) {
        let mut waiting = self.waiting().into_iter();
        for line in self.shown.iter_mut().filter(|line| line.is_none()) {
            let Some((mri, source, _)) = waiting.next() else { break };
            *line = Some((mri, source));
        }
    }

    fn camera_on(&self, mri: &str) -> bool {
        self.participants.iter().any(|p| p.mri.as_str() == mri && p.video_on)
    }

    /// The line whose participant ranks lowest: one whose camera is off first, else whoever spoke longest ago (or
    /// never), the first such line.
    fn weakest_line(&self) -> Option<usize> {
        let held: Vec<(usize, &str)> = self
            .shown
            .iter()
            .enumerate()
            .filter_map(|(index, line)| Some((index, line.as_ref()?.0.as_str())))
            .collect();
        let mut weakest: Option<(usize, &str)> = None;
        for (index, mri) in held {
            if weakest.is_none_or(|(_, other)| self.weaker(mri, other)) {
                weakest = Some((index, mri));
            }
        }
        weakest.map(|(index, _)| index)
    }

    /// Whether the line showing `held` ranks below the one showing `other`.
    fn weaker(&self, held: &str, other: &str) -> bool {
        match (self.camera_on(held), self.camera_on(other)) {
            (false, true) => true,
            (true, false) => false,
            _ => self.spoke_before(other, held),
        }
    }

    /// Each participant whose camera is on and has no line takes the line it ranks above most: one whose camera is
    /// off first, else, once it spoke, the line of whoever spoke longest ago.
    fn follow_speakers(&mut self) {
        for (mri, source, on) in self.waiting() {
            if !on {
                break;
            }
            let Some(index) = self.weakest_line() else { break };
            let Some((held, _)) = &self.shown[index] else { break };
            if self.camera_on(held) && !self.spoke_before(&mri, held) {
                continue;
            }
            self.shown[index] = Some((mri, source));
        }
    }

    /// What the media hears now (a 1:1 call's far end, and the account).
    pub(super) fn levels(&mut self, levels: AudioLevels, now: Instant) {
        let audible = levels.far > SPEAKING_LEVEL;
        for participant in &self.participants {
            if let Some(source) = participant.audio_source {
                self.voices.muted(source, participant.muted, now);
            }
        }
        self.voices.mix(audible, now);
        if audible {
            self.far_until = Some(now + SPEAKING_HOLD);
        }
        if levels.near > SPEAKING_LEVEL {
            self.near_until = Some(now + SPEAKING_HOLD);
        }
        if levels.captured > HEARING_LEVEL {
            self.captured_until = Some(now + SPEAKING_HOLD);
        }
    }

    /// Who is mixed into what the speaker plays, as the mixer names them (a group call's).
    pub(super) fn contributors(&mut self, contributors: &[Contributor]) {
        self.voices.hear(contributors);
    }

    /// Whether what the mix plays is known to be `participant`'s speech (a group call's): by the mixer's names
    /// ([`Voices`]), or as the dominant speaker's where it names nobody.
    fn heard_in_the_mix(&self, participant: &Participant, now: Instant) -> bool {
        participant.audio_source.is_some_and(|source| {
            if self.voices.told() {
                self.voices.speaks(source, now)
            } else {
                self.dominant == Some(source)
            }
        })
    }

    /// The view at `now`, when it changed since last told.
    pub(super) fn changed(&mut self, now: Instant) -> Option<CallView> {
        let view = self.view(now);
        if self.told.as_ref() == Some(&view) {
            return None;
        }
        self.told = Some(view.clone());
        Some(view)
    }

    fn view(&self, now: Instant) -> CallView {
        let far_speaking = self.far_until.is_some_and(|until| now < until);
        let participants = self
            .participants
            .iter()
            .map(|participant| {
                let mri = participant.mri.as_str().to_owned();
                let line = if self.lines {
                    self.shown
                        .iter()
                        .position(|shown| shown.as_ref().is_some_and(|(shown, _)| *shown == mri))
                        .map(|index| index + 1)
                } else if self.group {
                    None
                } else {
                    Some(0)
                };
                let speaking =
                    far_speaking && !participant.muted && (!self.group || self.heard_in_the_mix(participant, now));
                CallParticipant {
                    mri,
                    name: participant.name.clone(),
                    video_on: participant.video_on,
                    line,
                    speaking,
                    muted: participant.muted,
                    hand_raised: participant.hand_raised,
                    organizer: participant.organizer,
                    joined: participant.joined.clone(),
                    sharing: participant.sharing_source.is_some(),
                }
            })
            .collect();
        CallView {
            participants,
            speaking: self.near_until.is_some_and(|until| now < until),
            hearing: self.captured_until.is_some_and(|until| now < until),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_proto::Mri;

    const LOUD: f32 = SPEAKING_LEVEL * 4.0;

    fn participant(mri: &str, audio: i64) -> Participant {
        Participant {
            mri: Mri::new(mri),
            name: None,
            audio_source: Some(audio),
            video_source: Some(audio + 1),
            video_on: true,
            sharing_source: None,
            muted: false,
            hand_raised: false,
            organizer: false,
            joined: None,
        }
    }

    fn levels(near: f32, far: f32) -> AudioLevels {
        AudioLevels {
            near,
            far,
            captured: near,
        }
    }

    /// Who the view marks speaking: the account first, then each participant.
    fn speaking(view: &CallView) -> (bool, Vec<bool>) {
        (view.speaking, view.participants.iter().map(|p| p.speaking).collect())
    }

    #[test]
    fn a_one_to_one_far_end_speaks_while_the_speaker_plays_and_for_the_hold_after() {
        let mut gallery = Gallery::new(false, false);
        gallery.set_participants(vec![participant("8:orgid:far", 10)]);
        let now = Instant::now();
        gallery.levels(levels(0.0, LOUD), now);
        let view = gallery.changed(now).unwrap();
        assert_eq!(speaking(&view), (false, vec![true]));
        assert_eq!(view.participants[0].line, Some(0));
        // quiet: still speaking within the hold, not after it
        gallery.levels(levels(0.0, 0.0), now + SPEAKING_HOLD / 2);
        assert_eq!(gallery.changed(now + SPEAKING_HOLD / 2), None);
        let view = gallery.changed(now + SPEAKING_HOLD).unwrap();
        assert_eq!(speaking(&view), (false, vec![false]));
    }

    #[test]
    fn the_account_speaks_while_its_microphone_hears_it_never_while_silent() {
        let mut gallery = Gallery::new(false, false);
        gallery.set_participants(vec![participant("8:orgid:far", 10)]);
        let now = Instant::now();
        // a muted microphone hears nothing (its level is 0): never speaking
        gallery.levels(levels(0.0, 0.0), now);
        assert_eq!(speaking(&gallery.changed(now).unwrap()), (false, vec![false]));
        gallery.levels(levels(LOUD, 0.0), now);
        assert_eq!(speaking(&gallery.changed(now).unwrap()), (true, vec![false]));
        assert_eq!(
            speaking(&gallery.changed(now + SPEAKING_HOLD).unwrap()),
            (false, vec![false])
        );
    }

    #[test]
    fn the_microphone_hears_what_its_processing_took_out_and_nothing_from_a_silent_source() {
        let mut gallery = Gallery::new(false, false);
        gallery.set_participants(vec![participant("8:orgid:far", 10)]);
        let now = Instant::now();
        let heard = |captured| AudioLevels {
            near: 0.0,
            far: LOUD,
            captured,
        };
        // a silent source
        gallery.levels(heard(0.0), now);
        let view = gallery.changed(now).unwrap();
        assert!(!view.hearing && !view.speaking);
        // the far end's echo, cancelled: heard, not spoken
        gallery.levels(heard(HEARING_LEVEL * 50.0), now);
        let view = gallery.changed(now).unwrap();
        assert!(view.hearing && !view.speaking);
        // held as speaking is, then gone
        gallery.levels(heard(0.0), now + SPEAKING_HOLD / 2);
        assert_eq!(gallery.changed(now + SPEAKING_HOLD / 2), None);
        assert!(!gallery.changed(now + SPEAKING_HOLD).unwrap().hearing);
    }

    #[test]
    fn a_group_call_s_speaker_is_the_mixer_s_while_the_mix_is_audible() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        let now = Instant::now();
        // the mix alone names nobody
        gallery.levels(levels(0.0, LOUD), now);
        assert_eq!(speaking(&gallery.changed(now).unwrap()), (false, vec![false, false]));
        gallery.speakers(&[20, 10]);
        assert_eq!(speaking(&gallery.changed(now).unwrap()), (false, vec![false, true]));
        // the mix falls silent: the last dominant speaker isn't speaking any more
        let later = now + SPEAKING_HOLD;
        gallery.levels(levels(0.0, 0.0), later);
        assert_eq!(speaking(&gallery.changed(later).unwrap()), (false, vec![false, false]));
    }

    #[test]
    fn a_group_call_without_video_shows_nobody_speaking_and_no_lines() {
        let mut gallery = Gallery::new(true, false);
        assert!(!gallery.has_lines());
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        gallery.set_slots(vec![Some(5), Some(6)]);
        assert!(gallery.assign().is_empty(), "no source requests without video");
        let now = Instant::now();
        gallery.levels(levels(0.0, LOUD), now);
        let view = gallery.changed(now).unwrap();
        assert_eq!(speaking(&view), (false, vec![false, false]));
        assert!(view.participants.iter().all(|p| p.line.is_none()), "{view:?}");
    }

    /// A group call of b (10), c (20) and d (30), told step by step: who the mix names and whether it is audible.
    struct Talk {
        gallery: Gallery,
        now: Instant,
        /// Kept after they fell silent, as the media keeps them.
        named: Vec<Contributor>,
    }

    impl Talk {
        fn new() -> Self {
            let mut gallery = Gallery::new(true, true);
            gallery.set_participants(Self::people());
            Self {
                gallery,
                now: Instant::now(),
                named: Vec::new(),
            }
        }

        /// Each of `sources` spoke in turn and paused: their clients are known to send nothing in a silence.
        fn after(sources: &[u32]) -> Self {
            let mut talk = Self::new();
            for &source in sources {
                talk.hear(LOUD, &[source], LONG);
                talk.pause(source);
            }
            talk.hear(0.0, &[], LONG);
            talk
        }

        fn after_a_round() -> Self {
            Self::after(&[10, 20, 30])
        }

        /// b and d spoke before, and c's client sends its silence too.
        fn with_a_phone() -> Self {
            let mut talk = Self::after(&[10, 30]);
            talk.hear(0.0, &[20], LONG);
            talk
        }

        /// The roster tells who is muted, by place.
        fn mute(&mut self, muted: &[usize]) {
            let mut people = Self::people();
            for &at in muted {
                people[at].muted = true;
            }
            self.gallery.set_participants(people);
        }

        /// The mixer named `source` only now and then since it was last heard.
        fn pause(&mut self, source: u32) {
            for known in self.named.iter_mut().filter(|known| known.source == source) {
                known.sparse = true;
            }
            self.gallery.contributors(&self.named);
        }

        fn people() -> Vec<Participant> {
            vec![
                participant("8:orgid:b", 10),
                participant("8:orgid:c", 20),
                participant("8:orgid:d", 30),
            ]
        }

        /// For `lasting`, every 50 ms: the mix at `far`, its packets naming `sources`; who speaks at the end.
        fn hear(&mut self, far: f32, sources: &[u32], lasting: Duration) -> Vec<&'static str> {
            let end = self.now + lasting;
            while self.now < end {
                self.now += Duration::from_millis(50);
                let heard = self.now;
                self.named.retain(|known| !sources.contains(&known.source));
                self.named.extend(sources.iter().map(|&source| Contributor {
                    source,
                    heard: Some(heard),
                    sparse: false,
                }));
                self.gallery.levels(levels(0.0, far), heard);
                self.gallery.contributors(&self.named);
            }
            self.speaking()
        }

        fn speaking(&self) -> Vec<&'static str> {
            let view = self.gallery.view(self.now);
            ["b", "c", "d"]
                .into_iter()
                .zip(&view.participants)
                .filter_map(|(name, participant)| participant.speaking.then_some(name))
                .collect()
        }
    }

    const WORD: Duration = Duration::from_millis(500);
    const LONG: Duration = Duration::from_secs(3);

    #[test]
    fn who_the_mix_names_speaks_before_the_dominant_speaker_follows() {
        let mut talk = Talk::after_a_round();
        talk.gallery.speakers(&[10]);
        assert_eq!(talk.hear(LOUD, &[10], LONG), ["b"]);
        // b stops and c starts: the mixer's history still leads with b
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
        talk.gallery.speakers(&[20, 10]);
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
    }

    #[test]
    fn someone_named_only_in_the_packets_of_a_silence_is_not_marked() {
        let mut talk = Talk::new();
        talk.gallery.speakers(&[10]);
        talk.named.push(Contributor {
            source: 10,
            heard: None,
            sparse: true,
        });
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
        assert_eq!(talk.hear(LOUD, &[], LONG), Vec::<&str>::new());
    }

    #[test]
    fn a_word_too_short_for_the_history_marks_who_said_it() {
        let mut talk = Talk::new();
        talk.gallery.speakers(&[10]);
        talk.hear(LOUD, &[10], LONG);
        assert_eq!(talk.hear(0.0, &[], LONG), Vec::<&str>::new());
        assert_eq!(talk.hear(LOUD, &[30], WORD), ["d"]);
        assert_eq!(talk.hear(0.0, &[], LONG), Vec::<&str>::new());
    }

    #[test]
    fn who_stopped_is_not_marked_again_for_the_next_one_s_speech() {
        let mut talk = Talk::after_a_round();
        talk.hear(LOUD, &[10], LONG);
        // b's client sends on for a moment, silent, then c starts
        talk.hear(0.0, &[10], SPEAKING_HOLD);
        assert_eq!(talk.hear(LOUD, &[20], Duration::from_millis(50)), ["c"]);
        // so short a silence is no sign that b's client sends its silence
        assert_eq!(talk.hear(LOUD, &[10, 20], WORD), ["b", "c"]);
    }

    #[test]
    fn two_who_speak_at_once_are_both_marked() {
        let mut talk = Talk::after_a_round();
        talk.gallery.speakers(&[10]);
        assert_eq!(talk.hear(LOUD, &[10, 30], WORD), ["b", "d"]);
        assert_eq!(talk.hear(LOUD, &[30], LONG), ["d"]);
    }

    #[test]
    fn a_pause_between_words_keeps_the_mark_and_a_longer_one_takes_it() {
        let mut talk = Talk::new();
        talk.hear(LOUD, &[20], WORD);
        assert_eq!(talk.hear(0.0, &[], SPEAKING_HOLD / 2), ["c"]);
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
        assert_eq!(talk.hear(0.0, &[], SPEAKING_HOLD), Vec::<&str>::new());
    }

    #[test]
    fn nobody_is_marked_for_a_source_the_roster_does_not_know_or_no_longer_knows() {
        let mut talk = Talk::new();
        talk.gallery.speakers(&[20]);
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
        // someone the roster doesn't name yet speaks
        assert_eq!(talk.hear(LOUD, &[40], WORD), Vec::<&str>::new());
        // c comes back with another source: the old one marks nobody
        let mut people = Talk::people();
        people[1].audio_source = Some(50);
        talk.gallery.set_participants(people);
        assert_eq!(talk.hear(LOUD, &[20], WORD), Vec::<&str>::new());
        assert_eq!(talk.hear(LOUD, &[50], LONG), ["c"]);
    }

    #[test]
    fn a_muted_participant_never_speaks() {
        let mut talk = Talk::new();
        talk.gallery.speakers(&[20]);
        talk.hear(LOUD, &[20], WORD);
        talk.mute(&[1]);
        assert_eq!(talk.speaking(), Vec::<&str>::new());
        // nor where the mixer names nobody, nor in a 1:1 call
        for group in [true, false] {
            let mut gallery = Gallery::new(group, group);
            let mut muted = participant("8:orgid:far", 10);
            muted.muted = true;
            gallery.set_participants(vec![muted]);
            gallery.speakers(&[10]);
            let now = Instant::now();
            gallery.levels(levels(0.0, LOUD), now);
            assert_eq!(speaking(&gallery.view(now)), (false, vec![false]));
        }
    }

    const NOBODY: [&str; 0] = [];

    #[test]
    fn who_sends_its_silence_is_marked_for_its_own_speech_and_never_for_another_s() {
        let mut talk = Talk::with_a_phone();
        assert_eq!(talk.speaking(), NOBODY);
        assert_eq!(talk.hear(LOUD, &[20], WORD), ["c"]);
        // b starts without a gap, the history still leading with c
        talk.gallery.speakers(&[20]);
        assert_eq!(talk.hear(LOUD, &[20, 10], WORD), ["b"]);
        // b's names stop before its sound does: c isn't marked for the end of b's speech either
        talk.hear(LOUD, &[20], Duration::from_millis(100));
        for _ in 0..20 {
            assert!(!talk.hear(0.0, &[20], Duration::from_millis(50)).contains(&"c"));
        }
    }

    #[test]
    fn a_remark_too_short_to_be_named_marks_nobody_else() {
        let mut talk = Talk::with_a_phone();
        talk.hear(LOUD, &[20], Duration::from_millis(200));
        for _ in 0..10 {
            assert_eq!(talk.hear(0.0, &[20], Duration::from_millis(50)), NOBODY);
        }
    }

    #[test]
    fn who_is_named_from_the_start_while_another_speaks_is_not_marked() {
        let mut talk = Talk::new();
        talk.gallery.speakers(&[20, 10]);
        assert_eq!(talk.hear(LOUD, &[10, 20], LONG), NOBODY);
        // b's client pauses, c's doesn't: from then on b's names are its speech
        assert_eq!(talk.hear(0.0, &[20], WORD), NOBODY);
        talk.pause(10);
        assert_eq!(talk.hear(LOUD, &[10, 20], WORD), ["b"]);
    }

    #[test]
    fn a_speaker_stays_marked_while_another_puts_a_first_word_in() {
        let mut talk = Talk::after(&[10]);
        assert_eq!(talk.hear(LOUD, &[10], LONG), ["b"]);
        // nothing tells yet that d's names are its speech
        assert_eq!(talk.hear(LOUD, &[10, 30], WORD), ["b"]);
        talk.hear(LOUD, &[10], WORD);
        talk.pause(30);
        assert_eq!(talk.hear(LOUD, &[10, 30], WORD), ["b", "d"]);
    }

    #[test]
    fn a_name_that_is_missing_is_no_proof_of_a_pause() {
        // c's phone loses its packets, mutes (told late or at once), or connects long after the roster listed it
        for (named, gap, muted) in [
            (&[10, 20][..], 450, &[][..]),
            (&[10, 20], 2000, &[]),
            (&[10, 20], 600, &[1]),
            (&[10], 5000, &[]),
        ] {
            let mut talk = Talk::after(&[10]);
            talk.hear(LOUD, named, LONG);
            talk.hear(LOUD, &[10], Duration::from_millis(gap));
            talk.mute(muted);
            talk.hear(LOUD, &[10], WORD);
            talk.mute(&[]);
            assert_eq!(talk.hear(LOUD, &[10, 20], LONG), ["b"], "{named:?} {gap} {muted:?}");
        }
    }

    #[test]
    fn a_client_known_to_pause_still_is_after_a_long_mute() {
        let mut talk = Talk::after_a_round();
        talk.mute(&[1]);
        // libwebrtc forgets a source it didn't hear for ten seconds
        talk.named.retain(|known| known.source != 20);
        talk.hear(LOUD, &[10], LONG);
        talk.mute(&[]);
        assert_eq!(talk.hear(LOUD, &[10, 20], WORD), ["b", "c"]);
    }

    #[test]
    fn who_mutes_right_after_speaking_passes_the_mark_to_nobody() {
        let mut talk = Talk::with_a_phone();
        assert_eq!(talk.hear(LOUD, &[10, 20], LONG), ["b"]);
        talk.mute(&[0]);
        // the end of b's speech still plays
        for far in [LOUD, LOUD, LOUD].into_iter().chain([0.0; 20]) {
            assert_eq!(talk.hear(far, &[20], Duration::from_millis(50)), NOBODY);
        }
    }

    #[test]
    fn who_speaks_before_the_roster_tells_its_unmute_marks_nobody_else() {
        let mut talk = Talk::with_a_phone();
        talk.mute(&[0]);
        talk.hear(0.0, &[20], LONG);
        for _ in 0..20 {
            assert_eq!(talk.hear(LOUD, &[10, 20], Duration::from_millis(50)), NOBODY);
        }
    }

    #[test]
    fn two_who_send_their_silence_mark_nobody_while_neither_is_known_to_speak() {
        let mut talk = Talk::new();
        talk.hear(0.0, &[20, 30], LONG);
        talk.gallery.speakers(&[20]);
        assert_eq!(talk.hear(LOUD, &[20, 30], LONG), NOBODY);
    }

    #[test]
    fn who_sends_its_silence_is_not_marked_for_a_source_the_roster_does_not_know() {
        let mut talk = Talk::with_a_phone();
        talk.gallery.speakers(&[20]);
        assert_eq!(talk.hear(LOUD, &[20, 40], LONG), NOBODY);
    }

    #[test]
    fn who_starts_to_send_its_silence_is_no_longer_marked_for_another_s_speech() {
        let mut talk = Talk::after_a_round();
        assert_eq!(talk.hear(LOUD, &[10, 20], WORD), ["b", "c"]);
        talk.hear(0.0, &[20], LONG);
        assert_eq!(talk.hear(LOUD, &[10, 20], WORD), ["b"]);
    }

    #[test]
    fn someone_who_speaks_after_a_long_silence_is_marked_at_once() {
        let mut talk = Talk::after_a_round();
        // the first packets are still quiet
        talk.hear(0.0, &[20], Duration::from_millis(100));
        assert_eq!(talk.hear(LOUD, &[20], Duration::from_millis(50)), ["c"]);
    }

    impl Talk {
        /// `source` speaks and falls silent as a client that pauses does on real Teams: it is named for a moment of
        /// the silence, and then the mixer sends nothing.
        fn turn(&mut self, source: u32) {
            self.hear(LOUD, &[source], WORD);
            self.hear(0.0, &[source], TAIL);
            self.hear(0.0, &[], WORD);
        }

        /// b and d each spoke twice, the mix stopping after each time.
        fn of_two_who_pause() -> Self {
            let mut talk = Self::new();
            for source in [10, 30, 10, 30] {
                talk.turn(source);
            }
            talk
        }
    }

    const TAIL: Duration = Duration::from_millis(350);

    #[test]
    fn two_whose_packets_stopped_after_their_speech_are_both_marked_when_they_speak_at_once() {
        let mut talk = Talk::of_two_who_pause();
        assert_eq!(talk.hear(LOUD, &[10, 30], WORD), ["b", "d"]);
        // and the next one who starts without a gap, at once
        assert_eq!(talk.hear(LOUD, &[10], LONG), ["b"]);
        assert_eq!(talk.hear(LOUD, &[30], Duration::from_millis(50)), ["b", "d"]);
        assert_eq!(talk.hear(LOUD, &[30], WORD), ["d"]);
    }

    #[test]
    fn who_stopped_loses_the_mark_soon_after_its_name_while_another_goes_on() {
        let mut talk = Talk::of_two_who_pause();
        talk.hear(LOUD, &[10, 30], LONG);
        // b's last sound was 350 ms ago when its client stops sending
        assert_eq!(talk.hear(LOUD, &[10, 30], TAIL), ["b", "d"]);
        assert_eq!(talk.hear(LOUD, &[30], Duration::from_millis(150)), ["b", "d"]);
        assert_eq!(talk.hear(LOUD, &[30], Duration::from_millis(50)), ["d"]);
        // alone, a pause as long as the hold keeps the mark
        talk.hear(LOUD, &[30], WORD);
        assert_eq!(talk.hear(0.0, &[30], TAIL), ["d"]);
        assert_eq!(talk.hear(LOUD, &[30], Duration::from_millis(50)), ["d"]);
    }

    #[test]
    fn one_stop_of_the_mix_is_no_proof() {
        let mut talk = Talk::new();
        for source in [10, 30] {
            talk.turn(source);
        }
        assert_eq!(talk.hear(LOUD, &[10, 30], LONG), NOBODY);
    }

    #[test]
    fn who_sends_its_silence_is_not_marked_for_another_s_speech_after_its_packets_stalled() {
        // amid its speech, too long into its silence for a pause, and after a silence that takes any proof back
        for silence in [Duration::ZERO, Duration::from_millis(950), LONG] {
            let mut talk = Talk::of_two_who_pause();
            for _ in 0..4 {
                talk.hear(LOUD, &[20], WORD);
                talk.hear(0.0, &[20], silence);
                talk.hear(0.0, &[], WORD);
            }
            assert_eq!(talk.hear(LOUD, &[10, 20], LONG), ["b"], "{silence:?}");
        }
    }

    #[test]
    fn a_stall_right_after_a_word_is_forgotten_once_the_silence_is_sent_again() {
        let mut talk = Talk::of_two_who_pause();
        for _ in 0..4 {
            talk.turn(20);
            talk.hear(0.0, &[20], LONG);
        }
        assert_eq!(talk.hear(LOUD, &[10, 20], LONG), ["b"]);
    }

    #[test]
    fn who_mutes_right_after_each_word_gives_no_proof_of_a_pause() {
        for told in [Duration::from_millis(200), Duration::from_secs(1)] {
            let mut talk = Talk::of_two_who_pause();
            for _ in 0..4 {
                talk.hear(LOUD, &[20], WORD);
                talk.hear(0.0, &[20], TAIL);
                // the roster tells the mute late
                talk.hear(0.0, &[], told);
                talk.mute(&[1]);
                talk.hear(0.0, &[], LONG);
                talk.mute(&[]);
            }
            assert_eq!(talk.hear(LOUD, &[10, 20], LONG), ["b"], "{told:?}");
        }
    }

    #[test]
    fn a_mute_long_after_the_pauses_leaves_their_proof() {
        let mut talk = Talk::of_two_who_pause();
        talk.hear(0.0, &[], LONG);
        talk.mute(&[0]);
        talk.hear(0.0, &[], LONG);
        talk.mute(&[]);
        assert_eq!(talk.hear(LOUD, &[10, 30], WORD), ["b", "d"]);
    }

    #[test]
    fn a_stop_after_two_were_named_proves_neither_of_them() {
        let mut talk = Talk::new();
        for _ in 0..4 {
            talk.hear(LOUD, &[10, 30], WORD);
            talk.hear(0.0, &[10, 30], TAIL);
            talk.hear(0.0, &[], WORD);
        }
        assert_eq!(talk.hear(LOUD, &[10, 30], LONG), NOBODY);
    }

    fn shown(gallery: &Gallery) -> Vec<Option<String>> {
        let view = gallery.view(Instant::now());
        let mut lines = vec![None; gallery.shown.len()];
        for p in view.participants {
            if let Some(line) = p.line {
                lines[line - 1] = Some(p.mri);
            }
        }
        lines
    }

    fn named(mris: &[&str]) -> Vec<Option<String>> {
        mris.iter().map(|mri| Some((*mri).to_owned())).collect()
    }

    #[test]
    fn a_speaker_without_a_line_takes_the_line_of_whoever_spoke_longest_ago() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_participants(vec![
            participant("8:orgid:b", 10),
            participant("8:orgid:c", 20),
            participant("8:orgid:d", 30),
            participant("8:orgid:e", 40),
        ]);
        gallery.set_slots(vec![Some(5), Some(6)]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:b", "8:orgid:c"]));
        // nobody spoke: a waiting camera takes no line
        assert_eq!(
            gallery.assign(),
            vec![SourceRequest::camera(5, 11), SourceRequest::camera(6, 21)]
        );
        gallery.speakers(&[40]);
        assert_eq!(
            gallery.assign(),
            vec![SourceRequest::camera(5, 41), SourceRequest::camera(6, 21)]
        );
        assert_eq!(shown(&gallery), named(&["8:orgid:e", "8:orgid:c"]));
        gallery.speakers(&[30, 40]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:e", "8:orgid:d"]));
        // c spoke last of the waiting: it takes e's, who spoke longer ago than d
        gallery.speakers(&[20, 30, 40]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:c", "8:orgid:d"]));
        // one who already has a line speaking changes nothing
        gallery.speakers(&[30, 20, 40]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:c", "8:orgid:d"]));
    }

    #[test]
    fn a_camera_that_goes_off_gives_its_line_to_a_waiting_one_that_is_on() {
        let mut gallery = Gallery::new(true, true);
        let off = |mri: &str, audio: i64| {
            let mut off = participant(mri, audio);
            off.video_on = false;
            off
        };
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        gallery.set_slots(vec![Some(5)]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:b"]));
        gallery.set_participants(vec![off("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        assert_eq!(gallery.assign(), vec![SourceRequest::camera(5, 21)]);
        assert_eq!(shown(&gallery), named(&["8:orgid:c"]));
        // with every camera off, a line keeps whom it shows
        gallery.set_participants(vec![off("8:orgid:b", 10), off("8:orgid:c", 20)]);
        gallery.speakers(&[10]);
        assert_eq!(gallery.assign(), vec![SourceRequest::camera(5, -1)]);
        assert_eq!(shown(&gallery), named(&["8:orgid:c"]));
    }

    #[test]
    fn a_speaker_the_roster_names_only_later_still_takes_a_line() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_participants(vec![participant("8:orgid:b", 10)]);
        gallery.set_slots(vec![Some(5)]);
        gallery.assign();
        // d speaks before its roster entry comes: the history names a source nobody has yet
        gallery.speakers(&[30]);
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:d", 30)]);
        assert_eq!(gallery.assign(), vec![SourceRequest::camera(5, 31)]);
        assert_eq!(shown(&gallery), named(&["8:orgid:d"]));
    }

    #[test]
    fn free_lines_go_to_cameras_on_then_to_who_spoke_last() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_participants(vec![
            participant("8:orgid:b", 10),
            participant("8:orgid:c", 20),
            participant("8:orgid:d", 30),
        ]);
        gallery.speakers(&[30, 20]);
        gallery.set_slots(vec![Some(5), Some(6)]);
        gallery.assign();
        assert_eq!(shown(&gallery), named(&["8:orgid:d", "8:orgid:c"]));
    }

    #[test]
    fn a_group_call_s_shared_screen_is_asked_for_on_its_sharing_line_and_let_go_once_it_stops() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        gallery.set_slots(vec![Some(5)]);
        assert!(gallery.sharer().is_none(), "no sharing line yet");
        gallery.set_sharing_slot(Some(425));
        assert!(gallery.sharer().is_none(), "nobody shares");
        assert_eq!(
            gallery.assign(),
            vec![SourceRequest::camera(5, 11), SourceRequest::screen(425, -1)]
        );
        let mut sharing = participant("8:orgid:c", 20);
        sharing.sharing_source = Some(212);
        gallery.set_participants(vec![participant("8:orgid:b", 10), sharing]);
        assert_eq!(gallery.sharer().map(|p| p.mri.as_str()), Some("8:orgid:c"));
        assert_eq!(
            gallery.assign(),
            vec![SourceRequest::camera(5, 11), SourceRequest::screen(425, 212)]
        );
        gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]);
        assert!(gallery.sharer().is_none());
        assert_eq!(
            gallery.assign(),
            vec![SourceRequest::camera(5, 11), SourceRequest::screen(425, -1)]
        );
    }

    #[test]
    fn a_share_that_starts_while_another_goes_takes_the_sharing_line() {
        let mut gallery = Gallery::new(true, true);
        gallery.set_sharing_slot(Some(425));
        let sharing = |mri: &str, audio: i64, source: i64| {
            let mut sharing = participant(mri, audio);
            sharing.sharing_source = Some(source);
            sharing
        };
        assert!(!gallery.set_participants(vec![participant("8:orgid:b", 10), participant("8:orgid:c", 20)]));
        assert!(gallery.set_participants(vec![sharing("8:orgid:b", 10, 12), participant("8:orgid:c", 20)]));
        assert!(!gallery.set_participants(vec![sharing("8:orgid:b", 10, 12), participant("8:orgid:c", 20)]));
        // c's share starts while b's goes: c's is shown, as long as the roster lists both
        assert!(gallery.set_participants(vec![sharing("8:orgid:b", 10, 12), sharing("8:orgid:c", 20, 22)]));
        assert_eq!(gallery.sharer().map(|p| p.mri.as_str()), Some("8:orgid:c"));
        assert!(!gallery.set_participants(vec![participant("8:orgid:b", 10), sharing("8:orgid:c", 20, 22)]));
        assert_eq!(gallery.sharer().map(|p| p.mri.as_str()), Some("8:orgid:c"));
        // c stops while b's is still listed: b's shows again
        assert!(gallery.set_participants(vec![sharing("8:orgid:b", 10, 12), participant("8:orgid:c", 20)]));
        assert_eq!(gallery.sharer().map(|p| p.mri.as_str()), Some("8:orgid:b"));
    }
}
