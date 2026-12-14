//! What the far end asks of the account's camera while it is sent: the picture size and the rates it takes, and
//! keyframes.
//!
//! The Teams mixer asks on the call's signaling (`controlVideoStreaming`), and forwards the camera to a viewer only
//! from a keyframe. The caller leaves the asks here ([`super::MediaSession::limit_camera`],
//! [`super::MediaSession::ask_camera_keyframe`]) and the camera thread acts on them between two frames, so that no
//! caller waits for libwebrtc. The thread also reads its sender's counts, and forces the keyframe libwebrtc left
//! unmade when the mixer repeats a FIR ([`super::keyframes`]).

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use libwebrtc::rtp_sender::RtpSender;

use super::keyframes::{KeyframeWatch, SenderCounts, Step};
use crate::rtc::Peer;
use crate::video::codec::SendLimits;

/// How often the camera thread reads its sender's counts.
const COUNTS_POLL: Duration = Duration::from_secs(1);

/// What was asked of the camera and not acted on yet.
#[derive(Clone, Copy, Debug, Default)]
struct Asked {
    limits: Option<SendLimits>,
    keyframe: bool,
}

/// The asks, left by the caller for the camera thread; they wait while the camera is off.
#[derive(Default)]
pub(super) struct CameraAsks(Mutex<Asked>);

impl CameraAsks {
    pub(super) fn limit(&self, limits: SendLimits) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).limits = Some(limits);
    }

    pub(super) fn keyframe(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).keyframe = true;
    }

    fn take(&self) -> Asked {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The camera thread's side of its sender.
pub(super) struct CameraSender {
    watch: KeyframeWatch,
    polled: Instant,
    size: Option<(u32, u32)>,
}

impl CameraSender {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            watch: KeyframeWatch::default(),
            polled: now,
            size: None,
        }
    }

    /// Acts on what was asked since the last turn and, every [`COUNTS_POLL`], on the sender's counts.
    pub(super) fn turn(&mut self, asks: &CameraAsks, peer: &Peer, now: Instant) {
        let asked = asks.take();
        if let Some(limits) = asked.limits {
            log::debug!("the far end takes of the camera: {limits:?}");
            peer.limit_camera(limits);
        }
        let counts_due = now.duration_since(self.polled) >= COUNTS_POLL;
        if !asked.keyframe && !counts_due {
            return;
        }
        let Some(sender) = peer.camera_sender() else {
            return;
        };
        if asked.keyframe {
            let forced = sender.generate_key_frame();
            log::debug!("the media controller asks for a keyframe of the camera: forced {forced}");
        }
        if counts_due {
            self.polled = now;
            self.answer(&sender, now);
        }
    }

    /// The pictures handed over are `width` by `height` from now on: the sender's scale goes by it.
    pub(super) fn sized(&mut self, peer: &Peer, width: u32, height: u32) {
        if self.size != Some((width, height)) {
            self.size = Some((width, height));
            peer.set_camera_size(width, height);
        }
    }

    fn answer(&mut self, sender: &RtpSender, now: Instant) {
        let Some(counts) = SenderCounts::read(sender) else {
            return;
        };
        if self.watch.last() != Some(counts) {
            log::debug!(
                "the camera's sender: FIR {}, PLI {}; {} keyframes",
                counts.firs,
                counts.plis,
                counts.keyframes
            );
        }
        if self.watch.read(counts, now) == Step::Force {
            log::info!(
                "a keyframe of the camera asked for and not made: one forced (FIR {}, PLI {}; {} keyframes)",
                counts.firs,
                counts.plis,
                counts.keyframes
            );
            sender.generate_key_frame();
        }
    }
}
