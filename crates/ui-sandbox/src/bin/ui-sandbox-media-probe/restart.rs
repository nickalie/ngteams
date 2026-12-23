//! The probe's commands about a server that goes away and comes back while the client runs: the open streams, the
//! device list, the user's choice, new opens meanwhile and after, and a call's session over it; and about a server
//! that comes only after the client started.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use teams_media::devices::catalog::{DeviceDirectory, DeviceKind, DeviceList, DeviceStatus};
use teams_media::devices::deferred::DeferredDevices;
use teams_media::devices::pipewire::{PipeWireDevices, Reach};
use teams_media::devices::{AudioFrame, AudioSink, AudioSource, DeviceError, Devices, FRAME_DURATION, FRAME_SAMPLES};
use teams_media::relay::{Credentials, RelayConfig, RelayServer};
use teams_media::session::{MediaSession, SessionConfig, SessionEvent};
use teams_media::tone::{Tone, ToneGenerator, amplitude_at};

use super::{ProbeResult, WAIT};

/// How long each step may take.
const STEP: Duration = Duration::from_secs(30);
/// A 200 ms window of the microphone.
const WINDOW: usize = 20 * FRAME_SAMPLES;
/// A tone this loud in a window is there.
const THERE: f32 = 0.1;
const PLAYED: Tone = Tone {
    hz: 1_000.0,
    amplitude: 0.5,
};
/// Audio frames that show a call's device runs.
const RUNNING: u64 = 50;

/// Reads the microphone until a window holds `hz`. A wait without a frame is fine, a closed microphone is not.
fn hear(microphone: &mut dyn AudioSource, hz: f32) -> ProbeResult {
    let deadline = Instant::now() + STEP;
    let mut samples = Vec::new();
    while Instant::now() < deadline {
        let Some(frame) = microphone.next_frame(WAIT)? else {
            samples.clear();
            continue;
        };
        samples.extend_from_slice(frame.samples());
        if samples.len() >= WINDOW {
            if amplitude_at(&samples, hz) > THERE {
                return Ok(());
            }
            samples.clear();
        }
    }
    Err(format!("{hz} Hz wasn't heard within {STEP:?}").into())
}

/// The next list told that `wanted` takes.
fn told(lists: &mpsc::Receiver<DeviceList>, what: &str, wanted: impl Fn(&DeviceList) -> bool) -> ProbeResult {
    let deadline = Instant::now() + STEP;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let list = lists
            .recv_timeout(left)
            .map_err(|_| format!("the watcher wasn't told of {what}"))?;
        if wanted(&list) {
            return Ok(());
        }
    }
}

/// Opens a device that must fail; prints why and how long it took.
fn refused<T>(name: &str, open: impl FnOnce() -> Result<T, DeviceError>) -> ProbeResult {
    let started = Instant::now();
    let Err(error) = open() else {
        return Err(format!("the {name} opened without a server").into());
    };
    println!("away_{name}={error}");
    println!("away_ms_{name}={}", started.elapsed().as_millis());
    Ok(())
}

/// Plays [`PLAYED`] at the device's pace until the speaker closes, which `closed` then tells.
fn play_on(mut speaker: Box<dyn AudioSink>, closed: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut generator = ToneGenerator::new(PLAYED);
        let mut frame = AudioFrame::silence();
        let mut due = Instant::now();
        loop {
            generator.fill(frame.samples_mut());
            if speaker.play(&frame).is_err() {
                closed.store(true, Ordering::Relaxed);
                return;
            }
            // a fixed sleep per frame falls behind the speaker, whose gaps then break the tone's phase
            due += FRAME_DURATION;
            thread::sleep(due.saturating_duration_since(Instant::now()));
        }
    });
}

fn until(what: &str, mut done: impl FnMut() -> bool) -> ProbeResult {
    let deadline = Instant::now() + STEP;
    while !done() {
        if Instant::now() > deadline {
            return Err(format!("{what} didn't happen within {STEP:?}").into());
        }
        thread::sleep(FRAME_DURATION);
    }
    Ok(())
}

/// The devices over two outages, the microphone on `chosen` (`hz`) by the user's choice. A short one: opens fail
/// meanwhile (`away=1`), and once the test starts the server again the list, the choice and the running streams are
/// back (`resumed=1`), and a new microphone opens (`reopened=1`). A long one: the running streams close
/// (`closed=1`), a server outside the sandbox at the socket's place is refused (`outside=1`), and once the sandbox's
/// is back an open works again (`recovered=1`).
pub fn restart(devices: &PipeWireDevices, chosen: &str, hz: f32) -> ProbeResult {
    devices.choose(DeviceKind::Microphone, Some(chosen));
    let (tell, lists) = mpsc::channel();
    devices.watch(Box::new(move |list: &DeviceList| {
        let _ = tell.send(list.clone());
    }));
    let mut microphone = devices.microphone()?;
    let closed = Arc::new(AtomicBool::new(false));
    play_on(devices.speaker()?, Arc::clone(&closed));
    hear(microphone.as_mut(), hz)?;
    println!("ready=1");

    told(&lists, "the server's end", |list| list.all().is_empty())?;
    refused("microphone", || devices.microphone())?;
    refused("speaker", || devices.speaker())?;
    println!("away=1");

    told(&lists, "the devices' return", |list| {
        list.find(DeviceKind::Microphone, chosen).is_some()
            && [DeviceKind::Microphone, DeviceKind::Speaker]
                .iter()
                .all(|kind| list.default_of(*kind).is_some())
    })?;
    println!("chosen={}", devices.chosen(DeviceKind::Microphone).unwrap_or_default());
    hear(microphone.as_mut(), hz)?;
    println!("resumed=1");
    hear(devices.microphone()?.as_mut(), hz)?;
    println!("reopened=1");

    until("the microphone's end", || {
        matches!(microphone.next_frame(FRAME_DURATION), Err(DeviceError::Closed))
    })?;
    until("the speaker's end", || closed.load(Ordering::Relaxed))?;
    println!("closed=1");
    until("the refusal of a server outside the sandbox", || {
        devices
            .microphone()
            .is_err_and(|error| error.to_string().contains("leads out of the sandbox"))
    })?;
    println!("outside=1");
    let mut microphone = None;
    until("the server's return", || {
        microphone = devices.microphone().ok();
        microphone.is_some()
    })?;
    hear(microphone.ok_or("no microphone")?.as_mut(), hz)?;
    println!("recovered=1");
    Ok(())
}

/// How long the speaker plays once the devices came, for the test to hear it.
const PLAY_ON: Duration = Duration::from_secs(8);

/// The app's devices ([`DeferredDevices`]) started before the server, the microphone on `chosen` (`hz`) by the user's
/// choice: unavailable at first, their opens failing at once (`waiting=1`); once the test starts the server, the
/// watchers are told, and the list, the choice, the microphone and the speaker work (`came=1`).
pub fn late_start(chosen: &str, hz: f32) -> ProbeResult {
    let devices = DeferredDevices::connect(|| PipeWireDevices::connect(Reach::Sandbox));
    devices.choose(DeviceKind::Microphone, Some(chosen));
    let (tell, lists) = mpsc::channel();
    devices.watch(Box::new(move |list: &DeviceList| {
        let _ = tell.send(list.clone());
    }));
    until("the end of discovery", || devices.status() != DeviceStatus::Preparing)?;
    println!("status={:?}", devices.status());
    refused("microphone", || devices.microphone())?;
    refused("speaker", || devices.speaker())?;
    println!("waiting=1");

    told(&lists, "the devices' coming", |list| {
        list.find(DeviceKind::Microphone, chosen).is_some()
            && [DeviceKind::Microphone, DeviceKind::Speaker]
                .iter()
                .all(|kind| list.default_of(*kind).is_some())
    })?;
    until("the devices' status", || devices.status() == DeviceStatus::Ready)?;
    println!("status_after={:?}", devices.status());
    println!("chosen={}", devices.chosen(DeviceKind::Microphone).unwrap_or_default());
    let closed = Arc::new(AtomicBool::new(false));
    play_on(devices.speaker()?, Arc::clone(&closed));
    hear(devices.microphone()?.as_mut(), hz)?;
    println!("came=1");
    thread::sleep(PLAY_ON);
    if closed.load(Ordering::Relaxed) {
        return Err("the speaker closed".into());
    }
    Ok(())
}

/// Two calls' sessions over one outage, one muted: both microphones run again without a device said gone, and each
/// is as muted as it was.
pub fn call_restart(devices: &PipeWireDevices) -> ProbeResult {
    let relay = RelayConfig {
        servers: vec![RelayServer::parse("turn:127.0.0.1:9")?],
        credentials: Credentials {
            username: "synthetic".to_owned(),
            password: "synthetic".to_owned(),
        },
    };
    let mut calls = Vec::new();
    for muted in [false, true] {
        let session = MediaSession::start(&relay, devices, SessionConfig::default())?;
        session.set_muted(muted);
        calls.push((muted, session));
    }
    let run_past = |counts: &[u64]| {
        until("both microphones' audio", || {
            calls
                .iter()
                .zip(counts)
                .all(|((_, session), count)| session.stats().encoded > count + RUNNING)
        })
    };
    run_past(&[0, 0])?;
    println!("ready=1");
    until("the server's end", || devices.devices().all().is_empty())?;
    let counts: Vec<u64> = calls.iter().map(|(_, session)| session.stats().encoded).collect();
    println!("away=1");
    run_past(&counts)?;
    for (muted, session) in &calls {
        if session.is_muted() != *muted || session.microphone_missing() || session.speaker_missing() {
            return Err(format!("the call that was muted={muted} changed: muted={}", session.is_muted()).into());
        }
        while let Some(event) = session.next_event(Duration::ZERO) {
            if let SessionEvent::DeviceClosed(device) = event {
                return Err(format!("the call was told its {device:?} went away").into());
            }
        }
    }
    println!("resumed=1");
    Ok(())
}
