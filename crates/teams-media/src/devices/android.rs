//! Android's devices: the microphone and the speaker on AAudio, 48 kHz mono float, with the voice-call input preset
//! and usage, so the platform's echo cancellation and noise suppression process the call's audio. The app owns the
//! routes (earpiece, speaker, wired, Bluetooth) through the system's call API. This module holds only the AAudio glue:
//! the frames, the queues and the stream's thread are [`super::callback`]'s.

use ndk::audio::{
    AudioCallbackResult, AudioContentType, AudioDirection, AudioFormat, AudioInputPreset, AudioPerformanceMode,
    AudioSharingMode, AudioStream, AudioStreamBuilder, AudioUsage,
};

use super::callback::{self, Capture, Playback, Reopen};
use super::{AudioSink, AudioSource, DeviceError, Devices, SAMPLE_RATE, VideoSource};

/// The phone's audio devices. The camera comes from the app (CameraX), not from here.
#[derive(Clone, Copy, Debug, Default)]
pub struct AndroidDevices;

impl Devices for AndroidDevices {
    fn microphone(&self) -> Result<Box<dyn AudioSource>, DeviceError> {
        Ok(Box::new(callback::microphone("aaudio-microphone", open_microphone)?))
    }

    fn speaker(&self) -> Result<Box<dyn AudioSink>, DeviceError> {
        Ok(Box::new(callback::speaker("aaudio-speaker", open_speaker)?))
    }

    fn camera(&self) -> Result<Box<dyn VideoSource>, DeviceError> {
        Err(DeviceError::Refused(
            "the camera of a phone comes from the app".to_owned(),
        ))
    }
}

/// A started stream: stopped, then closed, when it is dropped.
struct Running(AudioStream);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.request_stop();
    }
}

fn error(error: impl std::fmt::Display) -> DeviceError {
    DeviceError::Native(format!("AAudio: {error}"))
}

fn voice(direction: AudioDirection, reopen: Reopen) -> Result<AudioStreamBuilder, DeviceError> {
    Ok(AudioStreamBuilder::new()
        .map_err(error)?
        .direction(direction)
        .format(AudioFormat::PCM_Float)
        .channel_count(1)
        .sample_rate(SAMPLE_RATE.cast_signed())
        .sharing_mode(AudioSharingMode::Shared)
        .performance_mode(AudioPerformanceMode::LowLatency)
        .error_callback(Box::new(move |_, _| reopen.request())))
}

fn open_microphone(mut capture: Capture, reopen: Reopen) -> Result<Running, DeviceError> {
    let builder = voice(AudioDirection::Input, reopen)?
        .input_preset(AudioInputPreset::VoiceCommunication)
        .data_callback(Box::new(move |_, data, frames| {
            let count = usize::try_from(frames).unwrap_or(0);
            // SAFETY: AAudio gives this input callback `frames` mono `f32` samples at `data` (the stream's format,
            // checked in `start`), valid until the callback returns.
            let samples = unsafe { std::slice::from_raw_parts(data.cast::<f32>(), count) };
            capture.take(samples);
            AudioCallbackResult::Continue
        }));
    start(builder)
}

fn open_speaker(mut playback: Playback, reopen: Reopen) -> Result<Running, DeviceError> {
    let builder = voice(AudioDirection::Output, reopen)?
        .usage(AudioUsage::VoiceCommunication)
        .content_type(AudioContentType::Speech)
        .data_callback(Box::new(move |_, data, frames| {
            let count = usize::try_from(frames).unwrap_or(0);
            // SAFETY: AAudio gives this output callback room for `frames` mono `f32` samples at `data` (the stream's
            // format, checked in `start`), only for this callback to write until it returns.
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), count) };
            playback.fill(out);
            AudioCallbackResult::Continue
        }));
    start(builder)
}

fn start(builder: AudioStreamBuilder) -> Result<Running, DeviceError> {
    let stream = Running(builder.open_stream().map_err(error)?);
    let format = (stream.0.format(), stream.0.channel_count(), stream.0.sample_rate());
    if format != (AudioFormat::PCM_Float, 1, SAMPLE_RATE.cast_signed()) {
        return Err(DeviceError::Native(format!(
            "AAudio opened {format:?}, not 48 kHz mono float"
        )));
    }
    stream.0.request_start().map_err(error)?;
    Ok(stream)
}
