//! How a call's camera is sent: libwebrtc encodes it (H.264 as the call negotiated it, in software: OpenH264) and
//! follows its own bandwidth estimate within these bounds.

/// The bounds the sender runs within.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EncoderSettings {
    /// The highest bitrate it is ever set to, in bits per second.
    pub max_bitrate: u32,
    /// The bitrate the bandwidth estimate starts from.
    pub start_bitrate: u32,
    /// The highest frame rate sent.
    pub fps: u16,
}

impl Default for EncoderSettings {
    fn default() -> Self {
        Self {
            max_bitrate: 1_500_000,
            start_bitrate: 300_000,
            fps: 30,
        }
    }
}

/// What the far end takes of the camera now; what it doesn't bound is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SendLimits {
    /// In bits per second.
    pub max_bitrate: Option<u32>,
    /// In frames per second.
    pub max_fps: Option<f64>,
    /// The largest picture, in macroblocks of 16 by 16.
    pub max_macroblocks: Option<u32>,
}

impl SendLimits {
    /// The highest bitrate and frame rate to send at: these limits, never above `settings`.
    #[must_use]
    pub fn rates_within(&self, settings: &EncoderSettings) -> (u32, f64) {
        let fps = f64::from(settings.fps);
        (
            self.max_bitrate
                .map_or(settings.max_bitrate, |most| most.min(settings.max_bitrate)),
            self.max_fps.map_or(fps, |most| most.min(fps)),
        )
    }

    /// How far a `width` by `height` picture is scaled down to fit the limit: by the smallest half step that does, at
    /// most by [`SMALLEST`] halves.
    #[must_use]
    pub fn scale_for(&self, width: u32, height: u32) -> f64 {
        let Some(most) = self.max_macroblocks else {
            return 1.0;
        };
        let macroblocks = |halves: u32| {
            let side = |pixels: u32| pixels.saturating_mul(2).div_ceil(halves).div_ceil(16);
            side(width).saturating_mul(side(height))
        };
        let halves = (2..SMALLEST)
            .find(|&halves| macroblocks(halves) <= most)
            .unwrap_or(SMALLEST);
        f64::from(halves) / 2.0
    }
}

/// The most a picture is scaled down, in halves.
const SMALLEST: u32 = 16;

#[cfg(test)]
mod tests {
    use super::{EncoderSettings, SendLimits};

    #[test]
    fn the_rates_are_the_limits_never_above_the_settings() {
        let settings = EncoderSettings {
            max_bitrate: 600_000,
            start_bitrate: 300_000,
            fps: 30,
        };
        let rates = |max_bitrate, max_fps| {
            let limits = SendLimits {
                max_bitrate,
                max_fps,
                max_macroblocks: None,
            };
            let (bitrate, fps) = limits.rates_within(&settings);
            (bitrate, format!("{fps}"))
        };
        assert_eq!(rates(Some(111_000), Some(7.5)), (111_000, "7.5".into()));
        assert_eq!(rates(Some(666_000), Some(60.0)), (600_000, "30".into()));
        assert_eq!(rates(None, None), (600_000, "30".into()));
    }

    #[test]
    fn a_picture_is_scaled_down_to_the_macroblocks_taken() {
        let scale = |most, width, height| {
            let limits = SendLimits {
                max_macroblocks: most,
                ..SendLimits::default()
            };
            limits.scale_for(width, height)
        };
        let exact = |scale: f64, wanted: f64| assert!((scale - wanted).abs() < f64::EPSILON, "{scale}, not {wanted}");
        exact(scale(None, 640, 360), 1.0);
        exact(scale(Some(920), 640, 360), 1.0);
        exact(scale(Some(919), 640, 360), 1.5);
        exact(scale(Some(240), 640, 360), 2.0);
        exact(scale(Some(240), 480, 360), 2.0);
        exact(scale(Some(8160), 1280, 720), 1.0);
        exact(scale(Some(1), 1280, 720), 8.0);
    }
}
