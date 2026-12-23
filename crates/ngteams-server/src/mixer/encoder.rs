//! What one listener's packets carry: the mix in Opus, and the audio source ids to name with it (CSRC).
//!
//! The client takes a source that is named only now and then as one whose client sends nothing in a silence, and its
//! names as speech from then on. So a mix that holds anyone goes out in every tick, however quiet it is; only a silent
//! one leaves packets out (DTX), and whom those would have named the next packet names.

use super::audio::{FRAME, Mix, RATE};

/// The encoder's bit rate.
const BITRATE: i32 = 32_000;
/// The largest Opus packet written.
const MAX_PACKET: usize = 1500;
/// An Opus packet this short is a DTX frame: nothing to send.
const DTX_PACKET: usize = 2;

/// One tick's packet.
#[derive(Debug)]
pub(crate) struct Packet {
    pub opus: Vec<u8>,
    pub named: Vec<u32>,
}

/// One listener's encoder.
pub(crate) struct Encoder {
    opus: opus::Encoder,
    clip: opus::SoftClip,
    /// Whom the packets left out since the last one would have named.
    owed: Vec<u32>,
}

impl Encoder {
    pub(crate) fn new() -> Result<Self, opus::Error> {
        let mut opus = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)?;
        opus.set_bitrate(opus::Bitrate::Bits(BITRATE))?;
        opus.set_inband_fec(true)?;
        Ok(Self {
            opus,
            clip: opus::SoftClip::new(opus::Channels::Mono),
            owed: Vec::new(),
        })
    }

    /// This tick's packet of `mix`; `None` where a silence sends none.
    pub(crate) fn packet(&mut self, mix: &Mix) -> Option<Packet> {
        let named = mix.named(&self.owed);
        let opus = self.encode(mix).unwrap_or_else(|error| {
            tracing::debug!(%error, "a mix didn't encode");
            None
        });
        let Some(opus) = opus else {
            self.owed = named;
            return None;
        };
        self.owed.clear();
        Some(Packet { opus, named })
    }

    fn encode(&mut self, mix: &Mix) -> Result<Option<Vec<u8>>, opus::Error> {
        let mut frame: [f32; FRAME] = mix.frame;
        self.clip.apply(&mut frame);
        self.opus.set_dtx(mix.silent)?;
        let mut packet = vec![0_u8; MAX_PACKET];
        let length = self.opus.encode_float(&frame, &mut packet)?;
        packet.truncate(length);
        Ok((!mix.silent || length > DTX_PACKET).then_some(packet))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::audio::{Heard, Part, dbfs, mix_for};

    const LISTENER: u32 = 1000;
    const NOISY: u32 = 1010;
    const SPEAKER: u32 = 1020;

    /// Steady noise at about `level` dBFS, the same in every run.
    struct Noise {
        seed: u32,
        amplitude: f32,
    }

    impl Noise {
        fn at(level: f32) -> Self {
            // evenly spread samples are 4.8 dB under their peak
            let amplitude = 10.0_f32.powf((level + 4.77) / 20.0);
            Self { seed: 1, amplitude }
        }

        fn frame(&mut self) -> [f32; FRAME] {
            std::array::from_fn(|_| {
                self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let [.., high, higher] = self.seed.to_le_bytes();
                (f32::from(u16::from_le_bytes([high, higher])) / 32_768.0 - 1.0) * self.amplitude
            })
        }
    }

    fn heard(source: u32, frame: &[f32; FRAME], part: Part) -> Heard {
        Heard {
            source,
            frame: *frame,
            part,
        }
    }

    fn mix(others: &[Heard]) -> Mix {
        let mut room = vec![heard(LISTENER, &[0.0; FRAME], Part::Absent)];
        room.extend_from_slice(others);
        mix_for(0, &room)
    }

    fn named(encoder: &mut Encoder, others: &[Heard]) -> Option<Vec<u32>> {
        encoder.packet(&mix(others)).map(|packet| packet.named)
    }

    #[test]
    fn a_noise_much_quieter_than_the_speech_before_it_is_named_in_every_tick() {
        let mut encoder = Encoder::new().unwrap();
        let (mut speech, mut noise) = (Noise::at(-20.0), Noise::at(-48.0));
        assert!((dbfs(&noise.frame()) + 48.0).abs() < 1.0);
        for _ in 0..500 {
            let both = [
                heard(NOISY, &noise.frame(), Part::Mixed),
                heard(SPEAKER, &speech.frame(), Part::Mixed),
            ];
            assert_eq!(named(&mut encoder, &both), Some(vec![NOISY, SPEAKER]));
        }
        for tick in 0..200 {
            let quiet = [heard(NOISY, &noise.frame(), Part::Mixed)];
            assert_eq!(named(&mut encoder, &quiet), Some(vec![NOISY]), "tick {tick}");
        }
    }

    #[test]
    fn who_is_due_in_a_silence_without_a_packet_is_named_once_in_the_next_one() {
        let mut encoder = Encoder::new().unwrap();
        let speech = [heard(SPEAKER, &Noise::at(-20.0).frame(), Part::Mixed)];
        assert_eq!(named(&mut encoder, &speech), Some(vec![SPEAKER]));
        let silence = || std::iter::repeat_n((), 50);
        assert!(silence().any(|()| named(&mut encoder, &[]).is_none()), "no DTX");
        let due = [heard(NOISY, &[0.0; FRAME], Part::Named)];
        assert_eq!(named(&mut encoder, &due), None);
        let next = silence().find_map(|()| named(&mut encoder, &[]));
        assert_eq!(next, Some(vec![NOISY]));
        let after = silence().find_map(|()| named(&mut encoder, &[]));
        assert_eq!(after, Some(vec![]));
    }
}
