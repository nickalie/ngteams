//! The device seam over an audio device that calls back with buffers of any length (AAudio on Android, in
//! [`super::android`]). The microphone's callbacks are cut into 10 ms frames ([`Capture`]), and the speaker's callbacks
//! are filled from the frames that the call plays ([`Playback`]). The two meet the call's thread in bounded queues, so
//! a reader that is late loses old audio, never the present.
//!
//! A device's stream lives on a thread of its own ([`Keeper`]): AAudio's stream may not move between threads, and
//! after a disconnect (a headset plugged in, a Bluetooth route) it must be opened again on a thread other than its
//! callback's. A stream that cannot be opened again closes its queue, and the call hears [`DeviceError::Closed`].

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{AudioFrame, AudioSink, AudioSource, DeviceError, FRAME_SAMPLES};
use crate::queue::Queue;

/// The microphone's frames that wait for a late reader: 200 ms.
const MICROPHONE_FRAMES: usize = 20;
/// The speaker's samples that wait for its callback: 200 ms. More drops the oldest, so the delay stays bounded.
const SPEAKER_SAMPLES: usize = 20 * FRAME_SAMPLES;
/// The speaker starts, and starts again after it ran dry, only with this much queued: 20 ms.
const SPEAKER_START: usize = 2 * FRAME_SAMPLES;

/// The microphone's side of its callbacks: it cuts their samples into 10 ms frames.
pub(crate) struct Capture {
    frame: AudioFrame,
    filled: usize,
    frames: Queue<AudioFrame>,
}

impl Capture {
    fn new(frames: Queue<AudioFrame>) -> Self {
        Self {
            frame: AudioFrame::silence(),
            filled: 0,
            frames,
        }
    }

    /// Takes the samples of one callback. Each full 10 ms goes into the queue as one frame.
    pub(crate) fn take(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            let count = (FRAME_SAMPLES - self.filled).min(samples.len());
            let (now, later) = samples.split_at(count);
            self.frame.samples_mut()[self.filled..self.filled + count].copy_from_slice(now);
            self.filled += count;
            samples = later;
            if self.filled == FRAME_SAMPLES {
                self.frames
                    .push(std::mem::replace(&mut self.frame, AudioFrame::silence()));
                self.filled = 0;
            }
        }
    }
}

/// The speaker's side of its callbacks: it fills each buffer from the queued samples, and with silence for the rest.
pub(crate) struct Playback {
    samples: Queue<f32>,
    playing: bool,
}

impl Playback {
    fn new(samples: Queue<f32>) -> Self {
        Self {
            samples,
            playing: false,
        }
    }

    /// Fills `out` for one callback and returns how many of its samples are silence because too little was queued.
    pub(crate) fn fill(&mut self, out: &mut [f32]) -> usize {
        let played = self.samples.with_items(|items| {
            if !self.playing && items.len() < SPEAKER_START {
                return 0;
            }
            let count = out.len().min(items.len());
            for (slot, sample) in out.iter_mut().zip(items.drain(..count)) {
                *slot = sample;
            }
            self.playing = count == out.len();
            count
        });
        out[played..].fill(0.0);
        out.len() - played
    }
}

/// The microphone of a callback device, read by the call.
pub(crate) struct CallbackSource {
    frames: Queue<AudioFrame>,
    _stream: Keeper,
}

impl AudioSource for CallbackSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<AudioFrame>, DeviceError> {
        self.frames.recv(timeout)
    }
}

/// The speaker of a callback device, fed by the call.
pub(crate) struct CallbackSink {
    samples: Queue<f32>,
    _stream: Keeper,
}

impl AudioSink for CallbackSink {
    fn play(&mut self, frame: &AudioFrame) -> Result<(), DeviceError> {
        self.samples.extend(frame.samples().iter().copied()).map(|_| ())
    }
}

/// Opens a microphone on a thread named `name`: `open` opens its stream (again after each [`Reopen`]) with a fresh
/// [`Capture`] for its callbacks.
///
/// # Errors
/// The first open failed, or the thread could not start.
pub(crate) fn microphone<T, O>(name: &str, mut open: O) -> Result<CallbackSource, DeviceError>
where
    O: FnMut(Capture, Reopen) -> Result<T, DeviceError> + Send + 'static,
{
    let frames = Queue::new(MICROPHONE_FRAMES);
    let (into, ended) = (frames.clone(), frames.clone());
    let stream = Keeper::start(
        name,
        move |reopen| open(Capture::new(into.clone()), reopen),
        move || ended.close(),
    )?;
    Ok(CallbackSource {
        frames,
        _stream: stream,
    })
}

/// Opens a speaker on a thread named `name`: `open` opens its stream (again after each [`Reopen`]) with a fresh
/// [`Playback`] for its callbacks.
///
/// # Errors
/// The first open failed, or the thread could not start.
pub(crate) fn speaker<T, O>(name: &str, mut open: O) -> Result<CallbackSink, DeviceError>
where
    O: FnMut(Playback, Reopen) -> Result<T, DeviceError> + Send + 'static,
{
    let samples = Queue::new(SPEAKER_SAMPLES);
    let (from, ended) = (samples.clone(), samples.clone());
    let stream = Keeper::start(
        name,
        move |reopen| open(Playback::new(from.clone()), reopen),
        move || ended.close(),
    )?;
    Ok(CallbackSink {
        samples,
        _stream: stream,
    })
}

enum Control {
    Reopen,
    Stop,
}

/// Asks the stream's thread to open the stream again: a stream's error callback sends it after a disconnect.
#[derive(Clone)]
pub(crate) struct Reopen(Sender<Control>);

impl Reopen {
    pub(crate) fn request(&self) {
        let _ = self.0.send(Control::Reopen);
    }
}

/// The thread that owns one device's stream: it opens it, opens it again on request, and drops it at the end.
struct Keeper {
    control: Sender<Control>,
    thread: Option<JoinHandle<()>>,
}

impl Keeper {
    /// Opens the stream on a new thread and returns when the first open is done. When an open again fails, the
    /// thread calls `ended` and stops.
    fn start<T, O, E>(name: &str, mut open: O, ended: E) -> Result<Self, DeviceError>
    where
        O: FnMut(Reopen) -> Result<T, DeviceError> + Send + 'static,
        E: FnOnce() + Send + 'static,
    {
        let (control, commands) = mpsc::channel();
        let (opened, first) = mpsc::sync_channel(1);
        let reopen = Reopen(control.clone());
        let thread = thread::Builder::new().name(name.to_owned()).spawn(move || {
            let stream = match open(reopen.clone()) {
                Ok(stream) => stream,
                Err(error) => {
                    let _ = opened.send(Err(error));
                    return;
                }
            };
            let _ = opened.send(Ok(()));
            if !keep(stream, &commands, || open(reopen.clone())) {
                ended();
            }
        })?;
        let mut keeper = Self {
            control,
            thread: Some(thread),
        };
        match first.recv() {
            Ok(Ok(())) => Ok(keeper),
            Ok(Err(error)) => {
                keeper.join();
                Err(error)
            }
            Err(_) => {
                keeper.join();
                Err(DeviceError::Closed)
            }
        }
    }

    fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Stop);
        self.join();
    }
}

/// Holds `stream` until a stop, and opens it again on each request. Returns `false` when an open again failed.
fn keep<T>(mut stream: T, commands: &Receiver<Control>, mut open: impl FnMut() -> Result<T, DeviceError>) -> bool {
    while let Ok(Control::Reopen) = commands.recv() {
        drop(stream);
        stream = match open() {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("an audio device could not open again after a disconnect: {error}");
                return false;
            }
        };
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    const NOW: Duration = Duration::ZERO;
    const LONG: Duration = Duration::from_secs(30);

    fn ramp(from: usize, count: usize) -> Vec<f32> {
        (from..from + count)
            .map(|index| f32::from(u16::try_from(index).unwrap()))
            .collect()
    }

    #[test]
    fn callbacks_of_any_length_become_whole_frames_in_order() {
        let frames = Queue::new(MICROPHONE_FRAMES);
        let mut capture = Capture::new(frames.clone());
        let samples = ramp(0, 3 * FRAME_SAMPLES + 100);
        for chunk in samples.chunks(192) {
            capture.take(chunk);
        }
        for index in 0..3 {
            let frame = frames.recv(NOW).unwrap().unwrap();
            assert_eq!(frame.samples()[..], ramp(index * FRAME_SAMPLES, FRAME_SAMPLES)[..]);
        }
        assert_eq!(
            frames.recv(NOW).unwrap(),
            None,
            "a part of a frame waits for the next callback"
        );
        capture.take(&ramp(3 * FRAME_SAMPLES + 100, FRAME_SAMPLES - 100));
        let frame = frames.recv(NOW).unwrap().unwrap();
        assert_eq!(frame.samples()[..], ramp(3 * FRAME_SAMPLES, FRAME_SAMPLES)[..]);
    }

    #[test]
    fn one_long_callback_gives_several_frames() {
        let frames = Queue::new(MICROPHONE_FRAMES);
        let mut capture = Capture::new(frames.clone());
        capture.take(&ramp(0, 4 * FRAME_SAMPLES));
        assert_eq!(frames.with_items(|items| items.len()), 4);
    }

    #[test]
    fn the_speaker_waits_for_20_ms_then_plays_in_order() {
        let samples = Queue::new(SPEAKER_SAMPLES);
        let mut playback = Playback::new(samples.clone());
        let mut out = vec![1.0; 256];
        samples.extend(ramp(0, FRAME_SAMPLES)).unwrap();
        assert_eq!(playback.fill(&mut out), 256, "10 ms is not enough to start");
        assert!(out.iter().all(|sample| *sample == 0.0));
        samples.extend(ramp(FRAME_SAMPLES, FRAME_SAMPLES)).unwrap();
        assert_eq!(playback.fill(&mut out), 0);
        assert_eq!(out, ramp(0, 256));
        assert_eq!(playback.fill(&mut out), 0);
        assert_eq!(out, ramp(256, 256));
    }

    #[test]
    fn a_speaker_that_runs_dry_plays_the_rest_then_silence_and_waits_again() {
        let samples = Queue::new(SPEAKER_SAMPLES);
        let mut playback = Playback::new(samples.clone());
        samples.extend(ramp(0, SPEAKER_START + 10)).unwrap();
        let mut out = vec![1.0; SPEAKER_START];
        assert_eq!(playback.fill(&mut out), 0);
        assert_eq!(playback.fill(&mut out), SPEAKER_START - 10);
        assert_eq!(out[..10], ramp(SPEAKER_START, 10)[..]);
        assert!(out[10..].iter().all(|sample| *sample == 0.0));
        samples.extend(ramp(0, 10)).unwrap();
        assert_eq!(
            playback.fill(&mut out),
            SPEAKER_START,
            "after it ran dry, it waits for 20 ms again"
        );
    }

    #[test]
    fn a_late_speaker_keeps_only_the_newest_200_ms() {
        let samples = Queue::new(SPEAKER_SAMPLES);
        let mut playback = Playback::new(samples.clone());
        samples.extend(ramp(0, SPEAKER_SAMPLES + 480)).unwrap();
        let mut out = vec![0.0; 4];
        playback.fill(&mut out);
        assert_eq!(out, ramp(480, 4));
    }

    /// A stream that counts its opens and drops, notes the drops each open saw, and keeps the reopen handle its error
    /// callback would have.
    #[derive(Clone, Default)]
    struct Fake {
        opens: Arc<AtomicUsize>,
        drops: Arc<AtomicUsize>,
        drops_at_open: Arc<Mutex<Vec<usize>>>,
        fail_from: Arc<Mutex<Option<usize>>>,
        reopen: Arc<Mutex<Option<Reopen>>>,
    }

    struct FakeStream(Arc<AtomicUsize>);

    impl Drop for FakeStream {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Fake {
        fn open(&self, reopen: Reopen) -> Result<FakeStream, DeviceError> {
            self.drops_at_open
                .lock()
                .unwrap()
                .push(self.drops.load(Ordering::SeqCst));
            let open = self.opens.fetch_add(1, Ordering::SeqCst);
            if self.fail_from.lock().unwrap().is_some_and(|from| open >= from) {
                return Err(DeviceError::Native("no device".to_owned()));
            }
            *self.reopen.lock().unwrap() = Some(reopen);
            Ok(FakeStream(Arc::clone(&self.drops)))
        }

        fn disconnect(&self) {
            self.reopen.lock().unwrap().as_ref().unwrap().request();
        }

        fn wait_for(counter: &AtomicUsize, count: usize) {
            for _ in 0..3000 {
                if counter.load(Ordering::SeqCst) >= count {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("the stream thread did not get to {count}");
        }
    }

    #[test]
    fn a_microphone_hands_its_callbacks_frames_to_the_call_and_drops_its_stream_at_the_end() {
        let (fake, feed, open) = driven::<Capture>();
        let mut microphone = microphone("test-microphone", open).unwrap();
        feed.lock().unwrap().as_mut().unwrap().take(&ramp(0, FRAME_SAMPLES));
        let frame = microphone.next_frame(LONG).unwrap().unwrap();
        assert_eq!(frame.samples()[..], ramp(0, FRAME_SAMPLES)[..]);
        assert_eq!(microphone.next_frame(NOW).unwrap(), None);
        drop(microphone);
        assert_eq!(fake.opens.load(Ordering::SeqCst), 1);
        assert_eq!(
            fake.drops.load(Ordering::SeqCst),
            1,
            "the stream is dropped when the microphone is"
        );
    }

    #[test]
    fn a_disconnected_speaker_opens_again_and_keeps_playing() {
        let (fake, feed, open) = driven::<Playback>();
        let mut speaker = speaker("test-speaker", open).unwrap();
        fake.disconnect();
        Fake::wait_for(&fake.opens, 2);
        assert_eq!(
            *fake.drops_at_open.lock().unwrap(),
            [0, 1],
            "the old stream is dropped before the new one opens"
        );
        for _ in 0..2 {
            speaker
                .play(&AudioFrame::from_samples(&ramp(0, FRAME_SAMPLES)).unwrap())
                .unwrap();
        }
        let mut out = vec![0.0; 8];
        assert_eq!(feed.lock().unwrap().as_mut().unwrap().fill(&mut out), 0);
        assert_eq!(out, ramp(0, 8));
        drop(speaker);
        assert_eq!(fake.drops.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_device_that_cannot_open_again_closes_and_the_call_hears_it() {
        let fake = Fake::default();
        let opener = fake.clone();
        let mut microphone = microphone("test-microphone", move |_, reopen| opener.open(reopen)).unwrap();
        *fake.fail_from.lock().unwrap() = Some(1);
        fake.disconnect();
        assert!(matches!(microphone.next_frame(LONG), Err(DeviceError::Closed)));
        let opener = fake.clone();
        *fake.fail_from.lock().unwrap() = None;
        let mut speaker = speaker("test-speaker", move |_, reopen| opener.open(reopen)).unwrap();
        *fake.fail_from.lock().unwrap() = Some(0);
        fake.disconnect();
        Fake::wait_for(&fake.opens, 4);
        let frame = AudioFrame::silence();
        for _ in 0..3000 {
            if speaker.play(&frame).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the speaker did not close");
    }

    #[test]
    fn a_first_open_that_fails_is_the_callers_error() {
        let fake = Fake::default();
        *fake.fail_from.lock().unwrap() = Some(0);
        let opener = fake.clone();
        let error = microphone("test-microphone", move |_, reopen| opener.open(reopen))
            .err()
            .unwrap();
        assert!(matches!(error, DeviceError::Native(message) if message == "no device"));
        let opener = fake.clone();
        let error = speaker("test-speaker", move |_, reopen| opener.open(reopen))
            .err()
            .unwrap();
        assert!(matches!(error, DeviceError::Native(_)));
    }

    #[test]
    fn a_stream_thread_that_ends_without_an_answer_is_a_closed_device() {
        let error = Keeper::start(
            "test-keeper",
            |_| -> Result<(), DeviceError> { panic!("the open broke") },
            || {},
        )
        .err()
        .unwrap();
        assert!(matches!(error, DeviceError::Closed));
    }

    /// AAudio's callbacks are not of one length: odd, short, longer than a frame, and changing.
    const ODD_LENGTHS: [usize; 9] = [1, 7, 479, 481, 13, 960, 2047, 3, 441];

    /// Samples whose values are their indices, exact for each index below 2^24.
    #[expect(clippy::cast_precision_loss, reason = "the test indices stay below 2^24")]
    fn exact_ramp(from: usize, count: usize) -> Vec<f32> {
        (from..from + count).map(|index| index as f32).collect()
    }

    fn is_whole_frame(frame: &AudioFrame) -> bool {
        let samples = frame.samples();
        samples[0] % 480.0 == 0.0
            && samples
                .windows(2)
                .all(|pair| (pair[1] - pair[0] - 1.0).abs() < f32::EPSILON)
    }

    /// The callback's side of the newest stream, for the test to drive.
    type Feed<S> = Arc<Mutex<Option<S>>>;

    /// A device whose callbacks the test drives: the open hands the callback's side to the test.
    fn driven<S: Send + 'static>() -> (Fake, Feed<S>, impl FnMut(S, Reopen) -> Result<FakeStream, DeviceError>) {
        let fake = Fake::default();
        let feed: Feed<S> = Arc::default();
        let (opener, into) = (fake.clone(), Arc::clone(&feed));
        let open = move |side, reopen| {
            *into.lock().unwrap() = Some(side);
            opener.open(reopen)
        };
        (fake, feed, open)
    }

    #[test]
    fn callbacks_of_odd_and_changing_lengths_give_exact_frames_without_a_gap() {
        let (_fake, feed, open) = driven();
        let mut microphone = microphone("test-microphone", open).unwrap();
        let (mut sent, mut read) = (0, 0);
        for length in ODD_LENGTHS.iter().cycle().take(900) {
            feed.lock().unwrap().as_mut().unwrap().take(&exact_ramp(sent, *length));
            sent += length;
            while let Some(frame) = microphone.next_frame(NOW).unwrap() {
                assert_eq!(frame.samples()[..], exact_ramp(read, FRAME_SAMPLES)[..]);
                read += FRAME_SAMPLES;
            }
        }
        assert_eq!(
            read,
            sent / FRAME_SAMPLES * FRAME_SAMPLES,
            "only a part of a frame waits"
        );
    }

    #[test]
    fn a_long_run_with_a_slow_reader_keeps_200_ms_of_the_newest_whole_frames() {
        let (_fake, feed, open) = driven();
        let mut microphone = microphone("test-microphone", open).unwrap();
        let (mut sent, mut previous) = (0, -1.0);
        for (callback, length) in ODD_LENGTHS.iter().cycle().take(20_000).enumerate() {
            feed.lock().unwrap().as_mut().unwrap().take(&exact_ramp(sent, *length));
            sent += length;
            assert!(microphone.frames.with_items(|items| items.len()) <= MICROPHONE_FRAMES);
            if callback % 5 == 0
                && let Some(frame) = microphone.next_frame(NOW).unwrap()
            {
                assert!(is_whole_frame(&frame), "a frame is 10 ms of samples in order");
                assert!(frame.samples()[0] > previous, "frames come in order");
                previous = frame.samples()[0];
            }
        }
        assert_eq!(
            microphone.frames.with_items(|items| items.len()),
            MICROPHONE_FRAMES,
            "a slow reader leaves the queue full"
        );
        let newest = (sent / FRAME_SAMPLES - 1) * FRAME_SAMPLES;
        for kept in (0..MICROPHONE_FRAMES).rev() {
            let frame = microphone.next_frame(NOW).unwrap().unwrap();
            let from = newest - kept * FRAME_SAMPLES;
            assert_eq!(frame.samples()[..], exact_ramp(from, FRAME_SAMPLES)[..]);
        }
        assert_eq!(microphone.next_frame(NOW).unwrap(), None);
    }

    #[test]
    fn a_long_run_with_a_fast_call_keeps_the_speaker_at_200_ms_and_in_order() {
        let (_fake, feed, open) = driven();
        let mut speaker = speaker("test-speaker", open).unwrap();
        let (mut sent, mut previous, mut queued, mut overflows, mut out) = (0, -1.0, 0, 0, Vec::new());
        for (callback, length) in ODD_LENGTHS.iter().cycle().take(20_000).enumerate() {
            for _ in 0..=callback % 2 {
                let frame = AudioFrame::from_samples(&exact_ramp(sent, FRAME_SAMPLES)).unwrap();
                speaker.play(&frame).unwrap();
                sent += FRAME_SAMPLES;
                overflows += usize::from(queued + FRAME_SAMPLES > SPEAKER_SAMPLES);
                queued = (queued + FRAME_SAMPLES).min(SPEAKER_SAMPLES);
            }
            assert_eq!(
                speaker.samples.with_items(|items| items.len()),
                queued,
                "the speaker holds at most 200 ms"
            );
            out.clear();
            out.resize(*length, 1.0);
            let silence = feed.lock().unwrap().as_mut().unwrap().fill(&mut out);
            queued -= *length - silence;
            if callback >= 2 {
                assert_eq!(
                    silence, 0,
                    "a call that plays more than the speaker takes never runs dry"
                );
            }
            for sample in &out[..out.len() - silence] {
                assert!(*sample > previous, "the speaker plays in order");
                previous = *sample;
            }
        }
        assert!(overflows > 100, "the call filled the speaker's 200 ms: {overflows}");
    }

    #[test]
    fn a_long_run_with_a_slow_call_runs_dry_and_starts_again_at_20_ms_and_loses_nothing() {
        let (_fake, feed, open) = driven();
        let mut speaker = speaker("test-speaker", open).unwrap();
        let (mut sent, mut heard, mut playing, mut starts, mut out) = (0, 0, false, 0, Vec::new());
        for (callback, length) in ODD_LENGTHS.iter().cycle().take(20_000).enumerate() {
            if callback % 2 == 0 {
                let frame = AudioFrame::from_samples(&exact_ramp(sent, FRAME_SAMPLES)).unwrap();
                speaker.play(&frame).unwrap();
                sent += FRAME_SAMPLES;
            }
            let queued = speaker.samples.with_items(|items| items.len());
            let expected = if playing || queued >= SPEAKER_START {
                queued.min(*length)
            } else {
                0
            };
            out.clear();
            out.resize(*length, 1.0);
            let silence = feed.lock().unwrap().as_mut().unwrap().fill(&mut out);
            assert_eq!(*length - silence, expected);
            assert_eq!(out[..expected], exact_ramp(heard, expected)[..]);
            assert!(out[expected..].iter().all(|sample| *sample == 0.0));
            if !playing && expected > 0 {
                starts += 1;
            }
            heard += expected;
            playing = silence == 0;
        }
        assert!(
            starts > 100,
            "the speaker started again after each time it ran dry: {starts}"
        );
        assert_eq!(heard + speaker.samples.with_items(|items| items.len()), sent);
    }

    #[test]
    fn a_disconnected_microphone_opens_again_and_does_not_mix_the_two_streams() {
        let (fake, feed, open) = driven();
        let mut microphone = microphone("test-microphone", open).unwrap();
        feed.lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .take(&ramp(0, FRAME_SAMPLES + 100));
        fake.disconnect();
        Fake::wait_for(&fake.opens, 2);
        feed.lock().unwrap().as_mut().unwrap().take(&ramp(1000, FRAME_SAMPLES));
        let first = microphone.next_frame(LONG).unwrap().unwrap();
        assert_eq!(first.samples()[..], ramp(0, FRAME_SAMPLES)[..]);
        let second = microphone.next_frame(LONG).unwrap().unwrap();
        assert_eq!(
            second.samples()[..],
            ramp(1000, FRAME_SAMPLES)[..],
            "the old stream's part of a frame is gone with it"
        );
        assert_eq!(microphone.next_frame(NOW).unwrap(), None);
    }

    #[test]
    fn a_speaker_that_disconnects_again_and_again_holds_one_stream_each_time() {
        let (fake, _feed, open) = driven::<Playback>();
        let mut speaker = speaker("test-speaker", open).unwrap();
        for opens in 2..=6 {
            fake.disconnect();
            Fake::wait_for(&fake.opens, opens);
            speaker.play(&AudioFrame::silence()).unwrap();
        }
        assert_eq!(
            *fake.drops_at_open.lock().unwrap(),
            [0, 1, 2, 3, 4, 5],
            "each old stream is dropped before the next opens"
        );
        drop(speaker);
        assert_eq!(fake.opens.load(Ordering::SeqCst), 6);
        assert_eq!(fake.drops.load(Ordering::SeqCst), 6, "each stream is dropped once");
    }
}
