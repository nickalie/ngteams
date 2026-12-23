//! Who is mixed into a group call's audio: the contributing sources (CSRC) of the packets the speaker plays. The mixer
//! names in each packet the audio source ids of those whose clients send it sound now: a client that sends nothing in a
//! silence, as the web client and this one do, is named packet after packet only while its microphone hears something.
//! It still sends a packet or two every 400 ms of a silence (Opus DTX), and once it has spoken in the call the mixer
//! names it in the packets it mixes from those, so one naming alone tells nothing: a source is heard while most looks
//! in a row find it named again ([`RUN`]), and a lone naming, time and again, tells that its client sends nothing in a
//! silence ([`Contributor::sparse`]). libwebrtc keeps each source with the time its last packet played: a source
//! whose time moved since the last look was named again.

use std::time::{Duration, Instant};

use libwebrtc::rtp_receiver::{ContributingSource, RtpReceiver};

/// How often libwebrtc is asked.
const LOOK: Duration = Duration::from_millis(50);

/// The looks a source is judged by, a bit each, and how many of them must find it named again for it to be heard: more
/// than the packets of a silence reach, and one short of all, for a packet that came late.
const LOOKS: u16 = 0b1111;
const RUN: u32 = 3;

/// A lone naming: in one look or two, none in the four looks before and the three after.
const LONE: u16 = 0b0_0000_1000;
const AROUND: u16 = 0b1_1110_0111;
/// How many lone namings tell a client's silence: one can be what a bad line let through.
const SPARSE: u8 = 2;

/// A source of the mix, by audio source id, and when it was last heard (`None`: only named in the packets of a silence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contributor {
    pub source: u32,
    pub heard: Option<Instant>,
    /// Since then it was named only now and then: its client sends no sound in a silence.
    pub sparse: bool,
}

/// What is known of a source: its last naming, the latest looks (the newest the lowest bit), when it was last heard and
/// its lone namings since.
#[derive(Clone, Copy)]
struct Known {
    source: ContributingSource,
    looks: u16,
    heard: Option<Instant>,
    lone: u8,
}

/// The contributing sources of the far end's audio, as last looked at.
#[derive(Default)]
pub(super) struct Contributors {
    receiver: Option<RtpReceiver>,
    looked: Option<Instant>,
    known: Vec<Known>,
}

impl Contributors {
    /// The far end's audio comes on `receiver`: the first one stays, as its track does.
    pub(super) fn listen(&mut self, receiver: RtpReceiver) {
        self.receiver.get_or_insert(receiver);
    }

    /// The sources now, when a look at libwebrtc is due.
    pub(super) fn look(&mut self, now: Instant) -> Option<Vec<Contributor>> {
        let receiver = self.receiver.as_ref()?;
        if self.looked.is_some_and(|at| now.duration_since(at) < LOOK) {
            return None;
        }
        self.looked = Some(now);
        let sources = receiver.contributing_sources();
        Some(self.update(&sources, now))
    }

    fn update(&mut self, sources: &[ContributingSource], now: Instant) -> Vec<Contributor> {
        self.known = sources
            .iter()
            .map(|source| {
                let before = self
                    .known
                    .iter()
                    .find(|known| known.source.source_id == source.source_id);
                let again = before.is_none_or(|before| before.source != *source);
                let looks = before.map_or(0, |before| before.looks << 1) | u16::from(again);
                let heard = again && (looks & LOOKS).count_ones() >= RUN;
                let lone = if heard {
                    0
                } else {
                    let before = before.map_or(0, |before| before.lone);
                    before.saturating_add(u8::from(looks & (LONE | AROUND) == LONE))
                };
                Known {
                    source: *source,
                    looks,
                    heard: heard.then_some(now).or_else(|| before.and_then(|before| before.heard)),
                    lone,
                }
            })
            .collect();
        self.known
            .iter()
            .map(|known| Contributor {
                source: known.source.source_id,
                heard: known.heard,
                sparse: known.lone >= SPARSE,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn played(source_id: u32, timestamp_us: i64) -> ContributingSource {
        ContributingSource {
            source_id,
            timestamp_us,
        }
    }

    /// The contributors after each look of `named`, whether source 10 was named again before it.
    fn heard_after(contributors: &mut Contributors, start: Instant, named: &[bool]) -> Vec<Option<Duration>> {
        let mut time = 1;
        (0..)
            .zip(named)
            .map(|(look, again)| {
                time += i64::from(*again);
                let told = contributors.update(&[played(10, time)], start + LOOK * look);
                assert_eq!(told.len(), 1);
                told[0].heard.map(|heard| heard.duration_since(start))
            })
            .collect()
    }

    #[test]
    fn a_source_named_look_after_look_is_heard_until_its_time_stands_still() {
        let start = Instant::now();
        let named = [true, true, true, true, false, true, false, false, false];
        let heard = heard_after(&mut Contributors::default(), start, &named);
        let at = |look: u32| Some(LOOK * look);
        assert_eq!(heard, [None, None, at(2), at(3), at(3), at(5), at(5), at(5), at(5)]);
    }

    #[test]
    fn the_packets_of_a_silence_are_not_heard() {
        let start = Instant::now();
        // two packets, 20 ms apart, every 400 ms: in one look or in two
        let silence = [true, true, false, false, false, false, false, false].repeat(5);
        let heard = heard_after(&mut Contributors::default(), start, &silence);
        assert!(heard.iter().all(Option::is_none), "{heard:?}");
        // nor do they hold one who spoke before
        let mut contributors = Contributors::default();
        let spoken = heard_after(&mut contributors, start, &[true; 5]);
        assert_eq!(spoken.last(), Some(&Some(LOOK * 4)));
        for look in 5..13 {
            contributors.update(&[played(10, 6)], start + LOOK * look);
        }
        let told = contributors.update(&[played(10, 7)], start + LOOK * 13);
        assert_eq!(told[0].heard, Some(start + LOOK * 4));
    }

    /// Whether source 10 is told sparse after the looks `named`.
    fn sparse_after(named: &[bool]) -> bool {
        let mut contributors = Contributors::default();
        let start = Instant::now();
        heard_after(&mut contributors, start, named);
        contributors.known[0].lone >= SPARSE
    }

    #[test]
    fn a_source_named_only_now_and_then_after_its_speech_is_sparse_until_it_is_heard_again() {
        let speech = [true; 10];
        let gap = [false; 7];
        for lone in [&[true][..], &[true, true]] {
            let once = [&speech[..], &gap, lone, &gap].concat();
            assert!(!sparse_after(&once), "one alone tells nothing");
            let twice = [&once[..], lone, &gap].concat();
            assert!(sparse_after(&twice));
            assert!(!sparse_after(&[&twice[..], &[true; 3]].concat()), "heard again");
        }
    }

    #[test]
    fn a_source_whose_packets_stop_and_come_back_is_not_sparse() {
        let speech = [true; 10];
        let mut stops = speech.to_vec();
        for gap in 1..20 {
            stops.extend(vec![false; gap]);
            stops.extend(speech);
            assert!(!sparse_after(&stops), "{gap}");
        }
        assert!(!sparse_after(&[&speech[..], &[false; 40]].concat()));
    }

    #[test]
    fn a_source_libwebrtc_forgot_is_not_told() {
        let mut contributors = Contributors::default();
        let start = Instant::now();
        assert_eq!(contributors.update(&[played(10, 1), played(20, 1)], start).len(), 2);
        let told = contributors.update(&[played(10, 2)], start + LOOK);
        assert_eq!(
            told,
            [Contributor {
                source: 10,
                heard: None,
                sparse: false,
            }]
        );
    }

    #[test]
    fn nothing_is_looked_at_before_the_far_end_s_audio_comes() {
        assert_eq!(Contributors::default().look(Instant::now()), None);
    }
}
