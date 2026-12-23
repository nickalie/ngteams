//! A room's audio math, without a codec: each leg's sample buffer, the mix each listener hears, who is active and who
//! speaks. Everything runs on the room's 20 ms tick.
//!
//! The buffer is the one piece of media logic of our own (libwebrtc's `NetEq` has no maintained Rust equivalent): it
//! holds samples, not packets, so any packet length works; it starts playing once [`TARGET`] is buffered, is concealed
//! for a few ticks when it runs dry, and is trimmed back to [`TARGET`] when a sender's clock runs ahead of ours. The
//! lone packets of a client that sends nothing in a silence never fill it, and never play: they are no sound of its.

use std::collections::VecDeque;

/// The sample rate of every leg's audio.
pub(crate) const RATE: u32 = 48_000;
/// One tick's samples: 20 ms.
pub(crate) const FRAME: usize = 960;
/// How much a buffer holds before it plays, and is trimmed back to: 60 ms.
const TARGET: usize = 3 * FRAME;
/// The most a buffer holds before it is trimmed: 200 ms.
const MOST: usize = 10 * FRAME;
/// How many ticks in a row a dry buffer is concealed before it falls silent, and one that fills waits for more.
const CONCEALED: u8 = 3;
/// A source is active while its level was above this within [`ACTIVE_TICKS`].
const ACTIVE_DBFS: f32 = -50.0;
const ACTIVE_TICKS: u32 = 10;
/// How often a quiet source that spoke before is named: 400 ms, as often as Opus sends a packet of a silence.
const QUIET_TICKS: u32 = 20;
/// A source speaks while its level is above this in [`SPEAKING_OF`] of the last five ticks.
const SPEAKING_DBFS: f32 = -45.0;
const SPEAKING_OF: u32 = 3;
/// The level of silence.
const FLOOR_DBFS: f32 = -100.0;

/// What a tick took from a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Took {
    /// A frame of what came.
    Played,
    /// Nothing came in time: the decoder conceals the frame.
    Conceal,
    /// Nothing to play: silence.
    Silent,
}

/// One leg's samples, from its decoder to the mix.
#[derive(Debug, Default)]
pub(crate) struct Buffer {
    samples: VecDeque<f32>,
    playing: bool,
    dry: u8,
}

impl Buffer {
    /// Decoded samples that came; above [`MOST`] the oldest go, down to [`TARGET`].
    pub(crate) fn push(&mut self, samples: &[f32]) {
        self.samples.extend(samples);
        if !self.playing {
            self.dry = 0;
        }
        if self.samples.len() > MOST {
            let over = self.samples.len() - TARGET;
            self.samples.drain(..over);
        }
    }

    /// The next tick's frame into `frame`: what came, or what the tick does instead ([`Took`]).
    pub(crate) fn take(&mut self, frame: &mut [f32; FRAME]) -> Took {
        if !self.playing && self.samples.len() >= TARGET {
            self.playing = true;
        }
        if !self.playing {
            self.dry = self.dry.saturating_add(1);
            if self.dry > CONCEALED {
                self.samples.clear();
            }
            frame.fill(0.0);
            return Took::Silent;
        }
        if self.samples.len() >= FRAME {
            for (sample, kept) in frame.iter_mut().zip(self.samples.drain(..FRAME)) {
                *sample = kept;
            }
            self.dry = 0;
            return Took::Played;
        }
        self.dry += 1;
        if self.dry > CONCEALED {
            self.playing = false;
            self.dry = 0;
            frame.fill(0.0);
            return Took::Silent;
        }
        Took::Conceal
    }

    /// How many samples it holds.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.samples.len()
    }
}

/// The level of `frame` in dBFS (its RMS against full scale); silence is [`FLOOR_DBFS`].
pub(crate) fn dbfs(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return FLOOR_DBFS;
    }
    let length = f32::from(u16::try_from(frame.len()).unwrap_or(u16::MAX));
    let power = frame.iter().map(|sample| sample * sample).sum::<f32>() / length;
    if power <= 0.0 {
        return FLOOR_DBFS;
    }
    (10.0 * power.log10()).max(FLOOR_DBFS)
}

/// One leg's frame of a tick, as the mix takes it.
#[derive(Clone, Debug)]
pub(crate) struct Heard {
    /// Its audio source id.
    pub source: u32,
    pub frame: [f32; FRAME],
    pub part: Part,
}

/// A source's part in a tick's mix ([`Activity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Mixed,
    /// Quiet, and named all the same.
    Named,
    Absent,
}

/// The most contributing sources an RTP packet names.
const MOST_NAMED: usize = 15;

/// What one listener hears in a tick: silence when nobody else is active.
#[derive(Clone, Debug)]
pub(crate) struct Mix {
    pub frame: [f32; FRAME],
    /// The audio source ids to name with it: those mixed into it, and the quiet ones that are due.
    pub sources: Vec<u32>,
    /// Nobody is mixed into it.
    pub silent: bool,
}

impl Mix {
    /// The sources its packet names, as many as one can: its own, then those `owed` since the last packet.
    pub(crate) fn named(&self, owed: &[u32]) -> Vec<u32> {
        let owed = owed.iter().filter(|source| !self.sources.contains(source));
        self.sources.iter().chain(owed).copied().take(MOST_NAMED).collect()
    }
}

/// What `listener` hears of `heard`: the sum of every active frame but its own.
pub(crate) fn mix_for(listener: usize, heard: &[Heard]) -> Mix {
    let mut mix = Mix {
        frame: [0.0; FRAME],
        sources: Vec::new(),
        silent: true,
    };
    for (index, source) in heard.iter().enumerate() {
        if index == listener || source.part == Part::Absent {
            continue;
        }
        mix.sources.push(source.source);
        if source.part == Part::Mixed {
            mix.silent = false;
            for (out, sample) in mix.frame.iter_mut().zip(source.frame.iter()) {
                *out += sample;
            }
        }
    }
    mix
}

/// A leg's part in the mix: it is mixed while it was above [`ACTIVE_DBFS`] within the last [`ACTIVE_TICKS`], and after
/// that named now and then, as Teams' mixer names a client that sends nothing in a silence. The client takes the names
/// of one so named as speech from then on.
#[derive(Debug, Default)]
pub(crate) struct Activity {
    since_loud: Option<u32>,
}

impl Activity {
    /// One tick's level; the leg's part now.
    pub(crate) fn hear(&mut self, dbfs: f32) -> Part {
        self.since_loud = if dbfs > ACTIVE_DBFS {
            Some(0)
        } else {
            self.since_loud.map(|ticks| ticks.wrapping_add(1))
        };
        match self.since_loud {
            Some(ticks) if ticks < ACTIVE_TICKS => Part::Mixed,
            Some(ticks) if ticks > ACTIVE_TICKS && ticks % QUIET_TICKS == ACTIVE_TICKS => Part::Named,
            _ => Part::Absent,
        }
    }
}

/// One source's recent levels: which of the last five ticks were loud.
#[derive(Debug, Default)]
struct Voice {
    loud: u8,
}

impl Voice {
    /// One tick's level; whether it speaks now.
    fn hear(&mut self, dbfs: f32) -> bool {
        self.loud = ((self.loud << 1) | u8::from(dbfs > SPEAKING_DBFS)) & 0b1_1111;
        self.loud.count_ones() >= SPEAKING_OF
    }
}

/// Who spoke in a room: the audio source ids, the newest speaker first.
#[derive(Debug, Default)]
pub(crate) struct Speakers {
    /// Each source's voice, and whether it spoke at the last tick.
    voices: Vec<(u32, Voice, bool)>,
    history: Vec<u32>,
}

impl Speakers {
    /// The source `source`'s level this tick: one that starts to speak leads the history, and a leader that stops
    /// gives way to the newest one still speaking.
    pub(crate) fn hear(&mut self, source: u32, dbfs: f32) {
        let at = if let Some(at) = self.voices.iter().position(|(id, ..)| *id == source) {
            at
        } else {
            self.voices.push((source, Voice::default(), false));
            self.voices.len() - 1
        };
        let Some((_, voice, speaking)) = self.voices.get_mut(at) else {
            return;
        };
        let now = voice.hear(dbfs);
        let was = std::mem::replace(speaking, now);
        if now && !was {
            self.lead(source);
        } else if was && !now && self.history.first() == Some(&source) {
            self.give_way();
        }
    }

    /// The source `source` is gone from the room.
    pub(crate) fn forget(&mut self, source: u32) {
        self.voices.retain(|(id, ..)| *id != source);
        self.history.retain(|id| *id != source);
        self.give_way();
    }

    pub(crate) fn history(&self) -> &[u32] {
        &self.history
    }

    fn lead(&mut self, source: u32) {
        self.history.retain(|id| *id != source);
        self.history.insert(0, source);
    }

    /// A leader that doesn't speak gives way to the newest one who does: a client from before the mix named its sources
    /// marks the history's first as the one speaking while it hears anything.
    fn give_way(&mut self) {
        let speaks = |source: &u32| self.voices.iter().any(|(id, _, speaking)| id == source && *speaking);
        if self.history.first().is_none_or(speaks) {
            return;
        }
        if let Some(next) = self.history.iter().copied().find(speaks) {
            self.lead(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amplitude: f32) -> [f32; FRAME] {
        let mut frame = [0.0; FRAME];
        let step = std::f32::consts::TAU * 440.0 / 48_000.0;
        let mut phase = 0.0_f32;
        for sample in &mut frame {
            *sample = amplitude * phase.sin();
            phase += step;
        }
        frame
    }

    fn heard(source: u32, level: f32) -> Heard {
        Heard {
            source,
            frame: [level; FRAME],
            part: if level == 0.0 { Part::Absent } else { Part::Mixed },
        }
    }

    #[test]
    fn each_listener_hears_everyone_but_itself() {
        let room = [heard(1000, 0.1), heard(1010, 0.2), heard(1020, 0.4)];
        let mixed: Vec<f32> = (0..3).map(|listener| mix_for(listener, &room).frame[0]).collect();
        let expected = [0.6, 0.5, 0.3];
        for (got, want) in mixed.iter().zip(expected) {
            assert!((got - want).abs() < 1e-6, "{mixed:?}");
        }
        // an inactive source isn't mixed, and someone alone hears nothing
        let quiet = [heard(1000, 0.1), heard(1010, 0.0)];
        assert!(
            mix_for(0, &quiet)
                .frame
                .iter()
                .all(|sample| sample.abs() < f32::EPSILON)
        );
        assert!((mix_for(1, &quiet).frame[0] - 0.1).abs() < 1e-6);
        assert!(mix_for(0, &[heard(1000, 0.3)]).sources.is_empty());
    }

    #[test]
    fn a_mix_names_whom_it_holds() {
        let room = [heard(1000, 0.1), heard(1010, 0.0), heard(1020, 0.4)];
        let named: Vec<Vec<u32>> = (0..3).map(|listener| mix_for(listener, &room).sources).collect();
        assert_eq!(named, [vec![1020], vec![1000, 1020], vec![1000]]);
    }

    #[test]
    fn a_mix_of_more_than_a_packet_can_name_names_the_first_fifteen() {
        let room: Vec<Heard> = (0..20).map(|source| heard(source, 0.01)).collect();
        let mix = mix_for(0, &room);
        assert_eq!(mix.sources.len(), 19);
        assert_eq!(mix.named(&[40]), (1..16).collect::<Vec<u32>>());
        assert_eq!(mix_for(0, &room[..3]).named(&[]), [1, 2]);
    }

    #[test]
    fn a_quiet_source_is_named_and_not_mixed_and_nobody_is_named_twice() {
        let mut quiet = heard(1010, 0.5);
        quiet.part = Part::Named;
        let mix = mix_for(0, &[heard(1000, 0.1), quiet, heard(1020, 0.4)]);
        assert!((mix.frame[0] - 0.4).abs() < 1e-6);
        assert_eq!(mix.named(&[1010, 1020, 1030]), [1010, 1020, 1030]);
    }

    #[test]
    fn a_late_or_fast_sender_is_concealed_then_trimmed() {
        let mut buffer = Buffer::default();
        let mut frame = [0.0; FRAME];
        // nothing plays until 60 ms are in
        buffer.push(&[0.5; 2 * FRAME]);
        assert_eq!(buffer.take(&mut frame), Took::Silent);
        buffer.push(&[0.5; FRAME]);
        for _ in 0..3 {
            assert_eq!(buffer.take(&mut frame), Took::Played);
        }
        assert!((frame[0] - 0.5).abs() < 1e-6);
        // late: three ticks concealed, then silence until the buffer fills again
        for _ in 0..3 {
            assert_eq!(buffer.take(&mut frame), Took::Conceal);
        }
        assert_eq!(buffer.take(&mut frame), Took::Silent);
        assert!(frame.iter().all(|sample| sample.abs() < f32::EPSILON));
        buffer.push(&[0.25; FRAME]);
        assert_eq!(buffer.take(&mut frame), Took::Silent);
        // fast: past 200 ms it is trimmed to 60 ms, the oldest going
        let mut fast = Buffer::default();
        fast.push(&vec![0.1; 5 * FRAME]);
        fast.push(&vec![0.9; 6 * FRAME]);
        assert_eq!(fast.len(), TARGET);
        assert_eq!(fast.take(&mut frame), Took::Played);
        assert!((frame[0] - 0.9).abs() < 1e-6);
    }

    #[test]
    fn the_lone_packets_of_a_silence_never_play_and_speech_after_them_does() {
        let mut buffer = Buffer::default();
        let mut frame = [0.0; FRAME];
        // Opus sends a packet or two every 400 ms of a silence
        for _ in 0..5 {
            buffer.push(&[0.1; 2 * FRAME]);
            for _ in 0..QUIET_TICKS {
                assert_eq!(buffer.take(&mut frame), Took::Silent);
            }
        }
        for _ in 0..2 {
            buffer.push(&[0.5; FRAME]);
            assert_eq!(buffer.take(&mut frame), Took::Silent);
        }
        buffer.push(&[0.5; FRAME]);
        assert_eq!(buffer.take(&mut frame), Took::Played);
        assert!((frame[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_level_is_measured_against_full_scale() {
        assert!((dbfs(&tone(1.0)) - (-3.01)).abs() < 0.1);
        assert!((dbfs(&tone(0.01)) - (-43.01)).abs() < 0.1);
        assert!((dbfs(&[0.0; FRAME]) - FLOOR_DBFS).abs() < f32::EPSILON);
        assert!((dbfs(&[]) - FLOOR_DBFS).abs() < f32::EPSILON);
    }

    #[test]
    fn a_source_stays_active_for_200_ms_after_its_last_loud_frame_then_is_named_every_400_ms() {
        let mut activity = Activity::default();
        for _ in 0..50 {
            assert_eq!(activity.hear(-90.0), Part::Absent, "it never spoke");
        }
        assert_eq!(activity.hear(-20.0), Part::Mixed);
        for _ in 0..9 {
            assert_eq!(activity.hear(-90.0), Part::Mixed);
        }
        let named: Vec<usize> = (10..80).filter(|_| activity.hear(-90.0) == Part::Named).collect();
        assert_eq!(named, [30, 50, 70]);
        assert_eq!(activity.hear(-20.0), Part::Mixed);
    }

    #[test]
    fn the_loudest_recent_speaker_leads_the_history() {
        let mut speakers = Speakers::default();
        let tick = |speakers: &mut Speakers, loud: &[u32]| {
            for source in [1000, 1010, 1020] {
                speakers.hear(source, if loud.contains(&source) { -20.0 } else { -90.0 });
            }
        };
        // a blip of one or two ticks isn't speech
        tick(&mut speakers, &[1010]);
        tick(&mut speakers, &[1010]);
        tick(&mut speakers, &[]);
        assert!(speakers.history().is_empty());
        for _ in 0..3 {
            tick(&mut speakers, &[1000]);
        }
        assert_eq!(speakers.history(), [1000]);
        for _ in 0..3 {
            tick(&mut speakers, &[1020]);
        }
        assert_eq!(speakers.history(), [1020, 1000]);
        // a speaker who speaks again leads again
        for _ in 0..3 {
            tick(&mut speakers, &[1000]);
        }
        assert_eq!(speakers.history(), [1000, 1020]);
        for _ in 0..30 {
            tick(&mut speakers, &[]);
        }
        for _ in 0..3 {
            tick(&mut speakers, &[1020]);
        }
        assert_eq!(speakers.history(), [1020, 1000]);
        speakers.forget(1020);
        assert_eq!(speakers.history(), [1000]);
    }

    /// `ticks` ticks of the sources 1000, 1010 and 1020, those in `loud` speaking.
    fn talk(speakers: &mut Speakers, ticks: usize, loud: &[u32]) {
        for _ in 0..ticks {
            for source in [1000, 1010, 1020] {
                speakers.hear(source, if loud.contains(&source) { -20.0 } else { -90.0 });
            }
        }
    }

    #[test]
    fn a_speaker_who_stops_while_another_talks_on_gives_the_head_to_the_one_who_talks() {
        let mut speakers = Speakers::default();
        talk(&mut speakers, 3, &[1000]);
        talk(&mut speakers, 3, &[1000, 1010]);
        assert_eq!(speakers.history(), [1010, 1000]);
        // 1010 stops (or mutes) and 1000 talks on without a pause: the one who talks leads
        talk(&mut speakers, 5, &[1000]);
        assert_eq!(speakers.history(), [1000, 1010]);
        // nobody talks: the last speaker stays first
        talk(&mut speakers, 5, &[]);
        assert_eq!(speakers.history(), [1000, 1010]);
        // the newest who still talks leads, past one who stopped
        talk(&mut speakers, 3, &[1020]);
        talk(&mut speakers, 3, &[1020, 1010]);
        talk(&mut speakers, 3, &[1020, 1010, 1000]);
        assert_eq!(speakers.history(), [1000, 1010, 1020]);
        talk(&mut speakers, 5, &[1020, 1000]);
        assert_eq!(speakers.history(), [1000, 1010, 1020]);
        talk(&mut speakers, 5, &[1020]);
        assert_eq!(speakers.history(), [1020, 1000, 1010]);
        // a head who leaves gives the head to one who talks, past one who doesn't
        talk(&mut speakers, 3, &[1020, 1010]);
        talk(&mut speakers, 3, &[1020, 1010, 1000]);
        talk(&mut speakers, 5, &[1020, 1000]);
        assert_eq!(speakers.history(), [1000, 1010, 1020]);
        speakers.forget(1000);
        assert_eq!(speakers.history(), [1020, 1010]);
    }
}
