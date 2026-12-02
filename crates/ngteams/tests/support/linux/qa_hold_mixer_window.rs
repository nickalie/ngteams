//! QA of task 1194 (round 1), in the UI sandbox: the camera and Share in a 1:1 call before, during and after a hold.
//! A hold moves a 1:1 call onto the call controller's mixer. The acknowledgement of each end's answer to the mixer's
//! offer gives the mixer's links (`"callLeg": null`, the same call id). After that, each end changes its media as in a
//! group call: `applyChannelParameters` and `updateMediaDescriptions` at those links, not `renegotiate`.
//!
//! The parent runs the mock chat service with its calling service, its Trouter and its media (a loopback TURN server),
//! and two UI sandboxes, each with its private PipeWire. In each sandbox this test runs again as lab account a's or b's
//! app (`ngteams::app::launch` over an engine on the mock). The mock's hold does not move the call onto a mixer, so the
//! parent plays that move: a mixer of its own offers each end a new session (`newOffer`, `fromMixer`) at the end's
//! `mediaRenegotiation` callback, takes the answer, and acknowledges it at the answer's `mediaAcknowledgement` callback.
//! The user presses the call window's keys (Ctrl+Shift+C call, Ctrl+Shift+O camera, Ctrl+Shift+E Share,
//! Ctrl+Shift+H Leave). The pointer clicks Hold, Resume and Stop sharing, found in screenshots as a user's eye finds
//! them (`call_pixels`).
//!
//! - **`caller-hold`**: a calls b, b answers. Before the hold, a's and b's cameras and a's share go by `renegotiate`.
//!   a clicks Hold, and the call moves onto the mixer. While a holds the call, b's camera and share go to b's mixer
//!   links. Resume reads at rest and under the pointer. a's camera and microphone keys change nothing (Teams greys
//!   them out). a clicks Resume. Then a's and b's cameras and shares go to their own mixer links, and the mixer gets
//!   a's camera frames.
//! - **`callee-hold`**: the same call, and b (the callee) holds and resumes it. While b holds the call, a's camera goes
//!   to a's mixer links. Resume reads at rest and under the pointer, and b's camera and microphone keys change
//!   nothing. After the resume, both cameras and b's share go to their mixer links.
//! - **`failure-ack`**: a calls b and holds the call. The acknowledgement of a's answer to the mixer is a `Failure`,
//!   and an acknowledgement on another call comes too. Neither binds a link: after the resume, nothing goes to the
//!   links they name.
//! - **`group`**: the mock's c rings a and b in the a–b–c chat. a's camera and share turn on and off, each described.
//! - **`meeting`**: the mock's c asks a into a meeting (its Request to join). a joins from the pre-join, and a's camera
//!   and share turn on and off, each described.
//!
//! No step shows a refusal but `failure-ack`'s expected `no-media-link` ones. Screenshots go to `target/ui-shots/qa1194-*.png` and, with `QA_HOLDMIX_EVIDENCE` set, to
//! that directory with the apps' info logs. `QA_HOLDMIX_STEPS` runs only the named steps (comma-separated). Every
//! name, id and text is made up.
//!
//! Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::SocketAddr;
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use gpui::{App, AsyncApp, WindowingModes};
use image::{Rgb, RgbImage};
use ngteams::app::{self, Launch};
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::{Value, json};
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::account::web_client_info;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_core::{CallMedia, CallParts, Identity, Outbox, Relay};
use teams_media::devices::Devices;
use teams_media::devices::pipewire::{PipeWireDevices, Reach};
use teams_media::processing::ProcessingConfig;
use teams_media::relay::RelayServer;
use teams_media::sdp::NgcSdp;
use teams_media::session::SessionConfig;
use teams_media::tone::Tone;
use teams_mock::mixer::MixerPeer;
use teams_mock::{AB_CHAT, ABC_CHAT, CHAT_BASE, ChatServiceMock, ECHO, LAB_A, LAB_B, LAB_C, TENANT, TrouterMock};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::settings::Settings;
use teams_ui::sounds::SoundBoard;
use teams_ui::{Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{VirtualInput, keys, parse_key};
use ui_sandbox::pipewire::{PipeWireOptions, ScreenCast};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

#[path = "../window.rs"]
mod support;
use support::{Alias, display_name};
#[expect(
    dead_code,
    reason = "the shared screenshot reader exposes the other call-window measurements too"
)]
#[path = "call_pixels.rs"]
mod pixels;
use pixels::Rect;

const CHILD_ENV: &str = "QA_HOLDMIX_CHILD";
const TRACE_FD_ENV: &str = "QA_HOLDMIX_TRACE_FD";
const ORIGIN_ENV: &str = "QA_HOLDMIX_ORIGIN";
const TROUTER_ENV: &str = "QA_HOLDMIX_TROUTER";
const RELAY_ENV: &str = "QA_HOLDMIX_RELAY";
const IC3_ENV: &str = "QA_HOLDMIX_IC3";
const SKYPE_ENV: &str = "QA_HOLDMIX_SKYPE";
const DIR_ENV: &str = "QA_HOLDMIX_DIR";
/// Where the screenshots and the apps' logs are copied besides `target/ui-shots/`, if set (the QA run's evidence).
const EVIDENCE_ENV: &str = "QA_HOLDMIX_EVIDENCE";
/// The steps to run, by name, comma-separated; all of them when unset.
const STEPS_ENV: &str = "QA_HOLDMIX_STEPS";
/// Set to `dark` for a's Teams Dark window.
const THEME_ENV: &str = "QA_HOLDMIX_THEME";
/// The file in the sandbox dir the parent writes to have the child quit.
const QUIT_TRIGGER: &str = "quit";
/// The call controller's links, as the mock's calling service hands them out.
const CC: &str = "/api/v2/ep/cc-zz-01-prod-aks.cc.skype.com/cc/v1";
const PROXY: &str = "https://api.flightproxy.teams.microsoft.com";
const CC_QUERY: &str = "?i=10-0-0-1";
/// A call id that is not the call's: an acknowledgement on it must bind nothing.
const OTHER_CALL: &str = "SyntheticOtherCall9";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// How long the parent looks for a request that must not come.
const QUIET: Duration = Duration::from_secs(4);
const SETTLE: Duration = Duration::from_millis(900);
/// The call window's toolbar lies within this many px of its top.
const TOOLBAR_BAND: i32 = 58;
/// The camera frames the mixer must get from an end while its camera is on.
const MIXER_FRAMES: u64 = 15;
/// niri's layout: each window takes the whole screen, and no hot corner opens the overview under the pointer.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
const A_TONE: Tone = Tone {
    hz: 440.0,
    amplitude: 0.5,
};
const B_TONE: Tone = Tone {
    hz: 660.0,
    amplitude: 0.5,
};
const MIXER_TONE: Tone = Tone {
    hz: 880.0,
    amplitude: 0.5,
};

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV).as_deref() {
        Ok("a") => child(Alias::A),
        Ok("b") => child(Alias::B),
        Ok(other) => Err(format!("unknown account {other}").into()),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_hold_mixer_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

// --- the parent ---

fn sandbox_options(tone: Tone) -> SandboxOptions {
    SandboxOptions {
        niri_extra: NIRI_CONFIG,
        pipewire: Some(PipeWireOptions {
            tone,
            screen: ScreenCast::Niri,
            ..PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    }
}

fn theme() -> &'static str {
    if std::env::var(THEME_ENV).as_deref() == Ok("dark") {
        "dark"
    } else {
        "light"
    }
}

fn parent() -> SandboxResult {
    let Some(a_box) = sandbox_or_skip("qa hold mixer", &sandbox_options(A_TONE))? else {
        return Ok(());
    };
    let Some(b_box) = sandbox_or_skip("qa hold mixer", &sandbox_options(B_TONE))? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let dir = tempfile::tempdir()?;
    let relay = mock.start_group_video(dir.path(), MIXER_TONE)?;
    let lab = MockLab {
        origin: mock.origin(),
        trouter: trouter.origin().to_owned(),
        relay: relay.to_string(),
        dir: dir.path().to_owned(),
    };
    let mut a = AppUnderTest::start(&a_box, &lab, &mock, Alias::A)?;
    let mut b = AppUnderTest::start(&b_box, &lab, &mock, Alias::B)?;
    let only = std::env::var(STEPS_ENV).ok();
    let wanted = |name: &str| {
        only.as_deref()
            .is_none_or(|only| only.split(',').any(|step| step == name))
    };
    let service = Service {
        mock: &mock,
        trouter: &trouter,
        runtime: &runtime,
        relay,
    };
    let outcome = User::new(&a_box, &b_box).and_then(|mut user| {
        let steps: [(&str, Step); 5] = [
            ("caller-hold", caller_hold),
            ("callee-hold", callee_hold),
            ("failure-ack", failure_ack),
            ("group", group),
            ("meeting", meeting),
        ];
        for (name, step) in steps {
            if !wanted(name) {
                continue;
            }
            say(&format!("step {name} ({})", theme()));
            if let Err(error) = step(&mut user, &service, &mut a, &mut b) {
                let _ = user.a.shot(&format!("qa1194-{name}-failed-a.png"));
                let _ = user.b.shot(&format!("qa1194-{name}-failed-b.png"));
                return Err(format!("{name}: {error}").into());
            }
        }
        Ok(())
    });
    keep_logs(&lab.dir);
    let outcome = outcome.map_err(|error| {
        format!(
            "{error}\n--- a: {}\n--- b: {}\n--- a's sandbox{}\n--- b's sandbox{}",
            a.running.fail(&"killed"),
            b.running.fail(&"killed"),
            a_box.logs(),
            b_box.logs()
        )
    });
    outcome?;
    for app in [&a, &b] {
        app.no_warnings()?;
    }
    a.quit(&a_box)?;
    b.quit(&b_box)?;
    drop(trouter);
    say("qa hold mixer window: ok");
    Ok(())
}

type Step = fn(&mut User<'_>, &Service<'_>, &mut AppUnderTest, &mut AppUnderTest) -> SandboxResult;

/// a calls b and b answers. Before the hold, both cameras and a's share go by `renegotiate`. a holds the call and it
/// moves onto the mixer: b's camera and share go to b's mixer links, Resume reads at rest and under the pointer, and
/// a's camera and microphone keys change nothing. a resumes: both cameras and shares go to each end's mixer links, and
/// the mixer gets a's camera.
fn caller_hold(
    user: &mut User<'_>,
    service: &Service<'_>,
    a: &mut AppUnderTest,
    b: &mut AppUnderTest,
) -> SandboxResult {
    let refused = call_up(user, a, b)?;
    camera_renegotiated(&mut user.a, a, service, LAB_A, "before the hold")?;
    camera_renegotiated(&mut user.b, b, service, LAB_B, "before the hold")?;
    share_renegotiated(&mut user.a, a, service, LAB_A, "before the hold")?;

    hold(&mut user.a, service, LAB_A, true)?;
    let moved_a = service.move_onto_mixer(LAB_A, CALLER_RENEGOTIATION, 27, Ack::Success)?;
    let moved_b = service.move_onto_mixer(LAB_B, CALLEE_RENEGOTIATION, 28, Ack::Success)?;
    thread::sleep(SETTLE * 2);
    user.a.shot(&format!("qa1194-caller-held-a-{}.png", theme()))?;
    user.b.shot(&format!("qa1194-caller-held-b-{}.png", theme()))?;
    camera_at_mixer(&mut user.b, b, service, LAB_B, &moved_b, "b during a's hold")?;
    share_at_mixer(&mut user.b, b, service, LAB_B, "b during a's hold")?;
    resume_readable(&mut user.a)?;
    holder_camera_key(&mut user.a, a, service, LAB_A)?;

    hold(&mut user.a, service, LAB_A, false)?;
    camera_at_mixer(&mut user.a, a, service, LAB_A, &moved_a, "a after the resume")?;
    share_at_mixer(&mut user.a, a, service, LAB_A, "a after the resume")?;
    camera_at_mixer(&mut user.b, b, service, LAB_B, &moved_b, "b after the resume")?;
    share_at_mixer(&mut user.b, b, service, LAB_B, "b after the resume")?;
    drop((moved_a, moved_b));
    leave(user, a, b, refused)
}

/// a calls b and b answers; b (the callee) holds the call and it moves onto the mixer. a's camera goes to a's mixer
/// links during the hold, Resume reads at rest and under the pointer, and b's camera and microphone keys change
/// nothing; after the resume, both cameras and b's share go to their mixer links.
fn callee_hold(
    user: &mut User<'_>,
    service: &Service<'_>,
    a: &mut AppUnderTest,
    b: &mut AppUnderTest,
) -> SandboxResult {
    let refused = call_up(user, a, b)?;
    hold(&mut user.b, service, LAB_B, true)?;
    let moved_a = service.move_onto_mixer(LAB_A, CALLER_RENEGOTIATION, 27, Ack::Success)?;
    let moved_b = service.move_onto_mixer(LAB_B, CALLEE_RENEGOTIATION, 28, Ack::Success)?;
    thread::sleep(SETTLE * 2);
    user.b.shot(&format!("qa1194-callee-held-b-{}.png", theme()))?;
    camera_at_mixer(&mut user.a, a, service, LAB_A, &moved_a, "a during b's hold")?;
    resume_readable(&mut user.b)?;
    holder_camera_key(&mut user.b, b, service, LAB_B)?;
    hold(&mut user.b, service, LAB_B, false)?;
    camera_at_mixer(&mut user.b, b, service, LAB_B, &moved_b, "b after its resume")?;
    share_at_mixer(&mut user.b, b, service, LAB_B, "b after its resume")?;
    camera_at_mixer(&mut user.a, a, service, LAB_A, &moved_a, "a after b's resume")?;
    drop((moved_a, moved_b));
    leave(user, a, b, refused)
}

/// a calls b and holds the call. The acknowledgement of a's answer to the mixer is a `Failure`, and one on another call
/// comes too: after the resume, a's camera sends nothing, and each of its asks is refused with `no-media-link` (the
/// only refusals this step expects).
fn failure_ack(
    user: &mut User<'_>,
    service: &Service<'_>,
    a: &mut AppUnderTest,
    b: &mut AppUnderTest,
) -> SandboxResult {
    let refused = call_up(user, a, b)?;
    hold(&mut user.a, service, LAB_A, true)?;
    let moved = service.move_onto_mixer(LAB_A, CALLER_RENEGOTIATION, 27, Ack::FailureAndForeign)?;
    hold(&mut user.a, service, LAB_A, false)?;
    let ops = service.ops_by(LAB_A).len();
    let refusals = a.trace.refused();
    for on in [true, false] {
        user.a.keys("ctrl+shift+o")?;
        a.in_call(&["connected", if on { "camera-on" } else { "camera-off" }])?;
        thread::sleep(QUIET);
    }
    let sent = service.ops_by(LAB_A).split_off(ops);
    let reached: Vec<(String, usize)> = moved
        .decoys
        .iter()
        .map(|path| (path.clone(), service.attempts(path)))
        .filter(|(_, count)| *count > 0)
        .collect();
    let told: Vec<Value> = a.trace.refusals().split_off(refusals);
    say(&format!(
        "failure-ack: a's camera on and off sent {sent:?}; refusals {told:?}"
    ));
    if !reached.is_empty() {
        return Err(format!(
            "a's camera reached a link that a Failure or a foreign acknowledgement named: {reached:?}"
        )
        .into());
    }
    if !sent.is_empty() {
        return Err(format!("a's camera sent a media change with no usable link: {sent:?}").into());
    }
    let no_link = |line: &Value| line["kinds"] == json!(["camera", "no-media-link"]);
    if told.is_empty() || !told.iter().all(no_link) {
        return Err(format!("a's camera was not refused with no-media-link alone: {told:?}").into());
    }
    leave(user, a, b, (refused.0 + told.len(), refused.1))
}

/// The mock's c rings a and b in the a–b–c chat: a's camera and share turn on and off, each described.
fn group(user: &mut User<'_>, service: &Service<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    thread::sleep(Duration::from_secs(3));
    let seen = (ringing_seen(user.a.sandbox), ringing_seen(user.b.sandbox));
    let _call = service.mock.ring_group(LAB_C, ABC_CHAT, &[LAB_A, LAB_B]);
    let a_ringing = call_notification(user.a.sandbox, seen.0)?;
    let b_ringing = call_notification(user.b.sandbox, seen.1)?;
    user.a.sandbox.bus().invoke_action(a_ringing, "answer")?;
    user.b.sandbox.bus().invoke_action(b_ringing, "answer")?;
    a.in_call(&["incoming", "connected"])?;
    b.in_call(&["incoming", "connected"])?;
    user.a.find_call_window()?;
    user.b.find_call_window()?;
    let refused = (a.trace.refused(), b.trace.refused());
    described_camera(&mut user.a, a, service, LAB_A, "group")?;
    user.a.shot(&format!("qa1194-group-a-{}.png", theme()))?;
    share_at_mixer(&mut user.a, a, service, LAB_A, "group")?;
    told(a, b, refused)?;
    hang_up(&mut user.a.input, a)?;
    hang_up(&mut user.b.input, b)
}

/// The mock's c asks a into a meeting; a joins from the pre-join: a's camera and share turn on and off, each described.
fn meeting(user: &mut User<'_>, service: &Service<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    thread::sleep(Duration::from_secs(3));
    let seen = ringing_seen(user.a.sandbox);
    let organizer = LAB_C.rsplit(':').next().unwrap_or_default();
    let info = json!({"organizerId": organizer, "tenantId": TENANT});
    let asked = service.mock.ring_meeting(LAB_C, ABC_CHAT, &[LAB_A], info);
    let ringing = call_notification(user.a.sandbox, seen)?;
    user.a.sandbox.bus().invoke_action(ringing, "answer")?;
    thread::sleep(SETTLE * 2);
    user.a.shot(&format!("qa1194-meeting-prejoin-a-{}.png", theme()))?;
    user.a.keys("enter")?;
    a.in_call(&["connected"])?;
    user.a.find_call_window()?;
    let refused = (a.trace.refused(), b.trace.refused());
    described_camera(&mut user.a, a, service, LAB_A, "meeting")?;
    user.a.shot(&format!("qa1194-meeting-a-{}.png", theme()))?;
    share_at_mixer(&mut user.a, a, service, LAB_A, "meeting")?;
    told(a, b, refused)?;
    hang_up(&mut user.a.input, a)?;
    let _ = service.mock.hang_up_call(&asked);
    Ok(())
}

/// The caller's `mediaRenegotiation` callback: in its acknowledgement of the acceptance.
const CALLER_RENEGOTIATION: &str = "/callAcceptanceAcknowledgement/links/mediaRenegotiation";
/// The callee's `mediaRenegotiation` callback: in its acceptance.
const CALLEE_RENEGOTIATION: &str = "/callAcceptance/links/mediaRenegotiation";

/// a calls b in their chat and b answers; both call windows found; the refusals each app told so far.
fn call_up(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult<(usize, usize)> {
    thread::sleep(Duration::from_secs(3));
    let seen = ringing_seen(user.b.sandbox);
    a.trace.wait_for("call-button", "shown")?;
    user.a.keys("ctrl+shift+c")?;
    a.in_call(&["chat", "ringing"])?;
    let ringing = call_notification(user.b.sandbox, seen)?;
    user.b.sandbox.bus().invoke_action(ringing, "answer")?;
    b.in_call(&["incoming", "connected"])?;
    a.in_call(&["chat", "connected"])?;
    user.a.find_call_window()?;
    user.b.find_call_window()?;
    Ok((a.trace.refused(), b.trace.refused()))
}

/// `side` clicks Hold (`held`) or Resume, and the mock gets the operation from `account`.
fn hold(side: &mut Side<'_>, service: &Service<'_>, account: &str, held: bool) -> SandboxResult {
    let op = if held { "hold" } else { "resume" };
    let before = service.count_by(account, op);
    let button = side.hold_button()?;
    side.click(button)?;
    wait_until(WAIT, || (service.count_by(account, op) > before).then_some(()))
        .ok_or_else(|| format!("{}: the click at {button:?} sent no {op}", side.name))?;
    thread::sleep(SETTLE);
    say(&format!("{}: {op} sent", side.name));
    Ok(())
}

/// `side` turns its camera on and off in a 1:1 call that is not on the mixer: each switch goes by `renegotiate`.
fn camera_renegotiated(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
    when: &str,
) -> SandboxResult {
    for on in [true, false] {
        let before = service.count_by(account, "renegotiate");
        side.keys("ctrl+shift+o")?;
        app.in_call(&["connected", if on { "camera-on" } else { "camera-off" }])?;
        wait_until(WAIT, || {
            (service.count_by(account, "renegotiate") > before).then_some(())
        })
        .ok_or_else(|| format!("{} {when}: the camera switch ({on}) was not renegotiated", side.name))?;
        thread::sleep(SETTLE * 2);
        if on {
            side.shot(&format!(
                "qa1194-{}-{}-camera-on-{}.png",
                side.name,
                when.replace(' ', "-"),
                theme()
            ))?;
        }
    }
    say(&format!(
        "{} {when}: the camera turned on and off by renegotiate",
        side.name
    ));
    Ok(())
}

/// `side` shares its screen and stops in a 1:1 call that is not on the mixer: each by `renegotiate`.
fn share_renegotiated(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
    when: &str,
) -> SandboxResult {
    let before = service.count_by(account, "renegotiate");
    side.share(app)?;
    wait_until(WAIT, || {
        (service.count_by(account, "renegotiate") > before).then_some(())
    })
    .ok_or_else(|| format!("{} {when}: the share was not renegotiated", side.name))?;
    thread::sleep(SETTLE * 2);
    let before = service.count_by(account, "renegotiate");
    side.stop_sharing(app)?;
    wait_until(WAIT, || {
        (service.count_by(account, "renegotiate") > before).then_some(())
    })
    .ok_or_else(|| format!("{} {when}: the stop was not renegotiated", side.name))?;
    thread::sleep(SETTLE * 2);
    say(&format!(
        "{} {when}: the share went and stopped by renegotiate",
        side.name
    ));
    Ok(())
}

/// `side`'s camera turns on and off on the mixer: on sends the send capabilities to the mixer's
/// `applyChannelParameters` link that the acknowledgement gave and describes the main video line `sendrecv`, and the
/// mixer gets camera frames; off describes it `recvonly`. Nothing goes by `renegotiate`.
fn camera_at_mixer(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
    moved: &Moved,
    when: &str,
) -> SandboxResult {
    let what = format!("{} {when}", side.name);
    let ops = service.ops_by(account).len();
    let channel = service.attempts(&moved.channel);
    let described = service.descriptions(account).len();
    let frames = moved.mixer.stats().received;
    side.keys("ctrl+shift+o")?;
    app.in_call(&["connected", "camera-on"])?;
    wait_until(WAIT, || (service.attempts(&moved.channel) > channel).then_some(())).ok_or_else(|| {
        format!(
            "{what}: no applyChannelParameters to the mixer's link {}",
            moved.channel
        )
    })?;
    service.main_video(account, described, "sendrecv", &what)?;
    wait_until(WAIT, || {
        (moved.mixer.stats().received >= frames + MIXER_FRAMES).then_some(())
    })
    .ok_or_else(|| format!("{what}: the mixer got no camera frames: {:?}", moved.mixer.stats()))?;
    thread::sleep(SETTLE);
    side.shot(&format!(
        "qa1194-{}-camera-on-{}.png",
        when.replace([' ', '\''], "-"),
        theme()
    ))?;
    let described = service.descriptions(account).len();
    side.keys("ctrl+shift+o")?;
    app.in_call(&["connected", "camera-off"])?;
    service.main_video(account, described, "recvonly", &what)?;
    thread::sleep(QUIET);
    let sent = service.ops_by(account).split_off(ops);
    if sent.iter().any(|op| op == "renegotiate") {
        return Err(format!("{what}: a camera switch on the mixer went by renegotiate: {sent:?}").into());
    }
    say(&format!(
        "{what}: the camera turned on and off at the mixer's links ({sent:?}); the mixer got {} frames",
        moved.mixer.stats().received - frames
    ));
    Ok(())
}

/// `side`'s camera turns on and off in a call on the mixer that the mock set up (a group call, a meeting): each
/// switch describes the main video line.
fn described_camera(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
    when: &str,
) -> SandboxResult {
    let what = format!("{} {when}", side.name);
    for (on, direction) in [(true, "sendrecv"), (false, "recvonly")] {
        let described = service.descriptions(account).len();
        side.keys("ctrl+shift+o")?;
        app.in_call(&["connected", if on { "camera-on" } else { "camera-off" }])?;
        service.main_video(account, described, direction, &what)?;
        thread::sleep(SETTLE);
    }
    thread::sleep(QUIET);
    say(&format!("{what}: the camera turned on and off, each switch described"));
    Ok(())
}

/// `side` shares its screen and stops in a call on the mixer: the sharing line described `sendonly`, then `recvonly`;
/// nothing by `renegotiate`.
fn share_at_mixer(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
    when: &str,
) -> SandboxResult {
    let what = format!("{} {when}", side.name);
    let ops = service.ops_by(account).len();
    let described = service.descriptions(account).len();
    side.share(app)?;
    service.sharing_line(account, described, "sendonly", &what)?;
    thread::sleep(SETTLE);
    side.shot(&format!(
        "qa1194-{}-sharing-{}.png",
        when.replace([' ', '\''], "-"),
        theme()
    ))?;
    let described = service.descriptions(account).len();
    side.stop_sharing(app)?;
    service.sharing_line(account, described, "recvonly", &what)?;
    thread::sleep(SETTLE);
    let sent = service.ops_by(account).split_off(ops);
    if sent.iter().any(|op| op == "renegotiate") {
        return Err(format!("{what}: the share on the mixer went by renegotiate: {sent:?}").into());
    }
    say(&format!(
        "{what}: the share went and stopped, each described ({sent:?})"
    ));
    Ok(())
}

/// The holder presses the camera and the microphone keys while it holds the call. Teams greys both out, so neither
/// key changes the call: no media change goes out, the camera stays off, the microphone as it was, and no refusal
/// shows (QA 1194 found that the camera key turned the camera on and sent the media change).
fn holder_camera_key(
    side: &mut Side<'_>,
    app: &mut AppUnderTest,
    service: &Service<'_>,
    account: &str,
) -> SandboxResult {
    let ops = service.ops_by(account).len();
    let refusals = app.trace.refused();
    let kinds_before = strings(&app.last_in_call().ok_or("no in-call line")?, "kinds");
    side.keys("ctrl+shift+o")?;
    side.keys("ctrl+shift+m")?;
    thread::sleep(QUIET);
    let told = app.trace.refusals().split_off(refusals);
    let kinds = strings(&app.last_in_call().ok_or("no in-call line")?, "kinds");
    side.shot(&format!("qa1194-holder-camera-key-{}-{}.png", side.name, theme()))?;
    let media: Vec<String> = service
        .ops_by(account)
        .split_off(ops)
        .into_iter()
        .filter(|op| MEDIA_OPS.contains(&op.as_str()))
        .collect();
    say(&format!(
        "{}: the camera and microphone keys while it holds the call: media {media:?}; refusals {told:?}; the call \
         shows {kinds:?}",
        side.name
    ));
    if !told.is_empty() {
        return Err(format!("{}: the keys during its hold showed a refusal: {told:?}", side.name).into());
    }
    if !media.is_empty() || kinds.iter().any(|kind| kind == "camera-on") || kinds != kinds_before {
        return Err(format!(
            "{}: the keys changed the held call: media {media:?}, {kinds_before:?} -> {kinds:?}",
            side.name
        )
        .into());
    }
    Ok(())
}

/// Resume at rest (the pointer away) and under the pointer, while the account holds the call: its caption reads
/// against its own fill in both, as Teams draws its bordered Resume (QA 1194 found near-white text on a white button).
fn resume_readable(side: &mut Side<'_>) -> SandboxResult {
    side.park()?;
    let (x, y) = side.hold_button()?.center();
    let inside = Rect {
        x: x - 22,
        y: y - 6,
        w: 44,
        h: 12,
    };
    let at_rest = side.screen()?;
    // between Resume's icon and its caption, below the band measured
    side.input.move_to(u32_of(x - 30), u32_of(y + 8))?;
    thread::sleep(SETTLE);
    let hovered = side.screen();
    side.park()?;
    let hovered = hovered?;
    if region(&at_rest, inside) == region(&hovered, inside) {
        return Err(format!("{}: the pointer did not light Resume up", side.name).into());
    }
    for (state, shot) in [("at rest", at_rest), ("under the pointer", hovered)] {
        let contrast = caption_contrast(&shot, inside);
        say(&format!(
            "{}: Resume's caption {state}, contrast {contrast:.2}",
            side.name
        ));
        if contrast < RESUME_CONTRAST {
            return Err(format!(
                "{}: Resume's caption {state} is hard to read in {inside:?}: contrast {contrast:.2}",
                side.name
            )
            .into());
        }
    }
    Ok(())
}

/// The pixels of `image` in `within`, row by row.
fn region(image: &RgbImage, within: Rect) -> Vec<[u8; 3]> {
    let mut pixels = Vec::new();
    for y in within.y..within.bottom() {
        for x in within.x..within.right() {
            if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
                && let Some(&Rgb(pixel)) = image.get_pixel_checked(x, y)
            {
                pixels.push(pixel);
            }
        }
    }
    pixels
}

/// The least contrast Resume's caption keeps against its fill (WCAG's large text and UI parts).
const RESUME_CONTRAST: f32 = 3.0;

/// The contrast of the strongest pixel in `within` against its commonest colour (the fill under a caption).
fn caption_contrast(image: &RgbImage, within: Rect) -> f32 {
    let mut seen: Vec<([u8; 3], usize)> = Vec::new();
    let mut pixels = Vec::new();
    for y in within.y..within.bottom() {
        for x in within.x..within.right() {
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                continue;
            };
            let Some(&Rgb(pixel)) = image.get_pixel_checked(x, y) else {
                continue;
            };
            pixels.push(pixel);
            match seen.iter_mut().find(|(colour, _)| *colour == pixel) {
                Some((_, count)) => *count += 1,
                None => seen.push((pixel, 1)),
            }
        }
    }
    let Some((fill, _)) = seen.iter().max_by_key(|(_, count)| *count) else {
        return 0.0;
    };
    let fill = luminance(*fill);
    pixels
        .into_iter()
        .map(|pixel| {
            let ink = luminance(pixel);
            (fill.max(ink) + 0.05) / (fill.min(ink) + 0.05)
        })
        .fold(1.0, f32::max)
}

/// WCAG's relative luminance of an sRGB pixel.
fn luminance(pixel: [u8; 3]) -> f32 {
    let channel = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(pixel[0]) + 0.7152 * channel(pixel[1]) + 0.0722 * channel(pixel[2])
}

/// The operations of a media change.
const MEDIA_OPS: [&str; 3] = ["renegotiate", "updateMediaDescriptions", "applyChannelParameters"];

/// Each app told the refusals `refused` and no more; a hangs up and b sees the call end.
fn leave(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest, refused: (usize, usize)) -> SandboxResult {
    told(a, b, refused)?;
    hang_up(&mut user.a.input, a)?;
    b.in_call(&["ended", "remote"])?;
    Ok(())
}

fn told(a: &mut AppUnderTest, b: &mut AppUnderTest, refused: (usize, usize)) -> SandboxResult {
    if (a.trace.refused(), b.trace.refused()) != refused {
        return Err(format!(
            "the refusals are not the expected {refused:?}: a {:?}, b {:?}",
            a.trace.refusals(),
            b.trace.refusals()
        )
        .into());
    }
    Ok(())
}

/// What the acknowledgement of an end's answer to the mixer is.
#[derive(Clone, Copy)]
enum Ack {
    /// A success with the mixer's links, `"callLeg": null`, as captured.
    Success,
    /// One on another call, then a `Failure` on this call: neither may bind a link.
    FailureAndForeign,
}

/// An end moved onto a mixer of the test's: the mixer, and the links its acknowledgement gave.
struct Moved {
    mixer: MixerPeer,
    /// The path of the mixer's `applyChannelParameters` link.
    channel: String,
    /// The paths of the links that must bind nothing.
    decoys: Vec<String>,
}

/// The mock and what the test plays of the service besides it.
struct Service<'a> {
    mock: &'a ChatServiceMock,
    trouter: &'a TrouterMock,
    runtime: &'a tokio::runtime::Runtime,
    relay: SocketAddr,
}

impl Service<'_> {
    fn call_id(&self) -> SandboxResult<String> {
        Ok(self.mock.calls().last().ok_or("the mock has no call")?.id.clone())
    }

    /// The operations `account` sent on the newest call, in order.
    fn ops_by(&self, account: &str) -> Vec<String> {
        self.mock
            .calls()
            .last()
            .map(|call| {
                call.requests
                    .iter()
                    .filter(|(_, by)| by == account)
                    .map(|(op, _)| op.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn count_by(&self, account: &str, op: &str) -> usize {
        self.ops_by(account).iter().filter(|sent| *sent == op).count()
    }

    /// Every request the mock got: its path and its body.
    fn requests(&self) -> Vec<(String, Value)> {
        self.runtime
            .block_on(self.mock.received_requests())
            .into_iter()
            .map(|request| {
                let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
                (request.url.path().to_owned(), body)
            })
            .collect()
    }

    /// The HTTP attempts at `path`.
    fn attempts(&self, path: &str) -> usize {
        self.requests().iter().filter(|(at, _)| at == path).count()
    }

    /// The media descriptions of each `updateMediaDescriptions` on the newest call from `account`, in order. The mock
    /// logs which account sent each, so they are matched in order with its log.
    fn descriptions(&self, account: &str) -> Vec<Value> {
        let Ok(call) = self.call_id() else {
            return Vec::new();
        };
        let calls = self.mock.calls();
        let Some(log) = calls.last() else {
            return Vec::new();
        };
        let senders: Vec<&String> = log
            .requests
            .iter()
            .filter(|(op, _)| op == "updateMediaDescriptions")
            .map(|(_, by)| by)
            .collect();
        self.requests()
            .into_iter()
            .filter(|(path, _)| path.contains(&call) && path.ends_with("/updateMediaDescriptions"))
            .zip(senders)
            .filter(|(_, by)| *by == account)
            .map(|((_, body), _)| body["UpdateMediaDescriptions"]["mediaDescriptions"].clone())
            .collect()
    }

    /// Waits until a description from `account` after the first `after` has its main video line `direction`.
    fn main_video(&self, account: &str, after: usize, direction: &str, what: &str) -> SandboxResult {
        self.described(account, after, what, |lines| {
            lines
                .iter()
                .find(|line| line["label"] == "main-video")
                .or_else(|| lines.first())
                .is_some_and(|line| line["direction"] == direction)
        })
        .map_err(|error| format!("{error} (the main video line {direction})").into())
    }

    /// Waits until a description from `account` after the first `after` has its sharing line (the last) `direction`.
    fn sharing_line(&self, account: &str, after: usize, direction: &str, what: &str) -> SandboxResult {
        self.described(account, after, what, |lines| {
            lines.last().is_some_and(|line| line["direction"] == direction)
        })
        .map_err(|error| format!("{error} (the sharing line {direction})").into())
    }

    fn described(&self, account: &str, after: usize, what: &str, found: impl Fn(&[Value]) -> bool) -> SandboxResult {
        wait_until(WAIT, || {
            self.descriptions(account)
                .iter()
                .skip(after)
                .any(|sent| sent["descriptions"].as_array().is_some_and(|lines| found(lines)))
                .then_some(())
        })
        .ok_or_else(|| {
            format!(
                "{what}: no such description from {account}: {:?}",
                self.descriptions(account).iter().skip(after).collect::<Vec<_>>()
            )
            .into()
        })
    }

    /// The callback path at `pointer` in the newest request on the call that names one. The caller hands its
    /// callback out in a delivery response on its Trouter socket, so those are read too (the newest last).
    fn callback(&self, account: &str, call: &str, pointer: &str) -> SandboxResult<String> {
        let requests = self
            .requests()
            .into_iter()
            .filter(|(path, _)| path.contains(call))
            .map(|(_, body)| body);
        let responses = self
            .trouter
            .sockets()
            .into_iter()
            .filter(|socket| socket.account.as_deref() == Some(account))
            .flat_map(|socket| socket.frames)
            .filter_map(|frame| serde_json::from_str::<Value>(frame.strip_prefix("3:::")?).ok())
            .filter_map(|frame| serde_json::from_str::<Value>(frame["body"].as_str()?).ok());
        let url = requests
            .chain(responses)
            .filter_map(|body| body.pointer(pointer)?.as_str().map(str::to_owned))
            .next_back()
            .ok_or_else(|| format!("no request or response of {account} names {pointer}"))?;
        callback_path(&url)
    }

    /// The service moves `account`'s end of the newest call onto a mixer of the test's: the mixer offers a new
    /// session at the `pointer` callback, the end answers at the `leg`'s answer link, the mixer takes the answer, and
    /// `ack` goes to the answer's `mediaAcknowledgement` callback.
    fn move_onto_mixer(&self, account: &str, pointer: &str, leg: u32, ack: Ack) -> SandboxResult<Moved> {
        let call = self.call_id()?;
        let mixer = MixerPeer::start_at(self.relay, 80_000 + leg * 100, MIXER_TONE)?;
        let offer = mixer.offer()?;
        let callback = self.callback(account, &call, pointer)?;
        let answer_path = format!("{CC}/negotiations/{call}/{leg}/t/9/answer");
        self.runtime
            .block_on(self.mock.answer_next("POST", &answer_path, 200, &json!({})));
        let negotiation = json!({"mediaNegotiation": {
            "mediaContent": {"blob": offer.as_str(), "contentType": offer.content_type(), "newOffer": true,
                "fromMixer": true, "escalationOccurring": true, "isTwoPartyToMultiPartyEscalation": true},
            "links": {"mediaAnswer": format!("{PROXY}{answer_path}{CC_QUERY}")}
        }});
        let _ = self.trouter.deliver_call(account, &callback, &negotiation);
        let answer = wait_until(WAIT, || {
            self.requests()
                .into_iter()
                .find(|(path, _)| *path == answer_path)
                .map(|(_, body)| body)
        })
        .ok_or_else(|| format!("{account} did not answer the mixer's offer"))?;
        let content = &answer["mediaAnswer"]["mediaContent"];
        let sdp = NgcSdp::new(
            content["contentType"].as_str().unwrap_or_default(),
            content["blob"].as_str().unwrap_or_default(),
        )?;
        mixer.accept_answer(&sdp)?;
        let acknowledgement = answer
            .pointer("/mediaAnswer/links/mediaAcknowledgement")
            .and_then(Value::as_str)
            .ok_or("the answer names no mediaAcknowledgement callback")?;
        let acknowledgement = callback_path(acknowledgement)?;
        let link = |path: &str| format!("{PROXY}{path}{CC_QUERY}");
        let links = |call: &str, tag: &str| {
            (
                format!("{CC}/mcProxy/{call}/{leg}/{tag}{leg}/9/applyChannelParameters"),
                format!("{CC}/mcProxy/{call}/{leg}/{tag}{leg}/9/controlVideoStreaming"),
                format!("{CC}/active/{call}/{leg}/{tag}{leg}/3/updateMediaDescriptions"),
            )
        };
        let (channel, video, updates) = links(&call, "k");
        let mut decoys = Vec::new();
        let bodies = match ack {
            Ack::Success => vec![json!({
                "mediaAcknowledgement": {"code": 0, "resultCategories": ["Success"]},
                "links": {"callLeg": null, "controlVideoStreaming": link(&video),
                    "applyChannelParameters": link(&channel), "updateMediaDescriptions": link(&updates)}
            })],
            Ack::FailureAndForeign => {
                let (foreign_channel, foreign_video, foreign_updates) = links(OTHER_CALL, "k");
                let foreign = json!({
                    "mediaAcknowledgement": {"code": 0, "resultCategories": ["Success"]},
                    "links": {"callLeg": null, "controlVideoStreaming": link(&foreign_video),
                        "applyChannelParameters": link(&foreign_channel),
                        "updateMediaDescriptions": link(&foreign_updates)}
                });
                let failure = json!({
                    "mediaAcknowledgement": {"code": 500, "resultCategories": ["Failure"]},
                    "links": {"callLeg": null, "controlVideoStreaming": link(&video),
                        "applyChannelParameters": link(&channel), "updateMediaDescriptions": link(&updates)}
                });
                decoys.extend([
                    foreign_channel,
                    foreign_video,
                    foreign_updates,
                    channel.clone(),
                    video,
                    updates,
                ]);
                vec![foreign, failure]
            }
        };
        for body in &bodies {
            let delivery = self.trouter.deliver_call(account, &acknowledgement, body);
            self.wait_receipt(account, delivery)?;
        }
        say(&format!(
            "{account}: moved onto the mixer ({} acknowledgement(s))",
            bodies.len()
        ));
        Ok(Moved { mixer, channel, decoys })
    }

    /// Waits for `account`'s receipt of the delivery `id`.
    fn wait_receipt(&self, account: &str, id: i64) -> SandboxResult {
        wait_until(WAIT, || {
            self.trouter
                .sockets()
                .iter()
                .filter(|socket| socket.account.as_deref() == Some(account))
                .flat_map(|socket| socket.frames.clone())
                .filter_map(|frame| serde_json::from_str::<Value>(frame.strip_prefix("3:::")?).ok())
                .any(|frame| frame["id"] == id && frame["status"] == 200)
                .then_some(())
        })
        .ok_or_else(|| format!("{account} sent no receipt of delivery {id}").into())
    }
}

/// The path of a Trouter callback URL, as the mock's Trouter delivers it.
fn callback_path(url: &str) -> SandboxResult<String> {
    url.split_once("/v4/f/")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map(|(_, path)| path.to_owned())
        .ok_or_else(|| format!("no callback path in {url}").into())
}

/// The user at the two sandboxes.
struct User<'a> {
    a: Side<'a>,
    b: Side<'a>,
}

impl<'a> User<'a> {
    fn new(a_box: &'a Sandbox, b_box: &'a Sandbox) -> SandboxResult<Self> {
        Ok(Self {
            a: Side::new("a", a_box)?,
            b: Side::new("b", b_box)?,
        })
    }
}

/// One account's sandbox: its keyboard and pointer, and its call window as last found.
struct Side<'a> {
    name: &'static str,
    sandbox: &'a Sandbox,
    input: VirtualInput,
    frame: Option<Rect>,
    /// Where Hold was found: Resume takes its place while the account holds the call.
    hold_at: Option<Rect>,
    shots: usize,
}

impl<'a> Side<'a> {
    fn new(name: &'static str, sandbox: &'a Sandbox) -> SandboxResult<Self> {
        Ok(Self {
            name,
            sandbox,
            input: sandbox.input()?,
            frame: None,
            hold_at: None,
            shots: 0,
        })
    }

    fn keys(&mut self, spec: &str) -> SandboxResult {
        key(&mut self.input, spec)
    }

    /// The screen as it is now.
    fn screen(&mut self) -> SandboxResult<RgbImage> {
        self.shots += 1;
        let name = format!("{}-screen-{}.png", self.name, self.shots);
        let png = self.sandbox.screenshot(&name, false)?;
        let image = image::open(&png)?.to_rgb8();
        let _ = fs::remove_file(png);
        Ok(image)
    }

    /// Finds the call window (it has the keyboard once it opens): where niri's shot of it alone matches the screen's.
    fn find_call_window(&mut self) -> SandboxResult {
        self.hold_at = None;
        thread::sleep(SETTLE * 2);
        let deadline = Instant::now() + WAIT;
        loop {
            self.shots += 1;
            let name = format!("{}-window-{}.png", self.name, self.shots);
            let png = self.sandbox.screenshot(&name, true)?;
            let alone = image::open(&png)?.to_rgb8();
            let _ = fs::remove_file(png);
            let screen = self.screen()?;
            if let Some(frame) = pixels::find(&screen, &alone) {
                self.frame = Some(frame);
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!("{}'s call window isn't on the screen", self.name).into());
            }
            thread::sleep(SETTLE);
        }
    }

    fn window(&self) -> SandboxResult<Rect> {
        self.frame
            .ok_or_else(|| format!("{}'s call window wasn't found", self.name).into())
    }

    /// The pointer rests on the window's frame, off every control.
    fn park(&mut self) -> SandboxResult {
        let window = self.window()?;
        self.input.move_to(u32_of(window.x + 2), u32_of(window.bottom() - 2))?;
        thread::sleep(Duration::from_millis(150));
        Ok(())
    }

    /// A left click in the middle of `target`, then the pointer parked.
    fn click(&mut self, target: Rect) -> SandboxResult {
        let (x, y) = target.center();
        self.input.move_to(u32_of(x), u32_of(y))?;
        thread::sleep(Duration::from_millis(60));
        self.input.click(u32_of(x), u32_of(y), keys::BTN_LEFT)?;
        thread::sleep(Duration::from_millis(60));
        self.park()?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The toolbar's band of the call window, under the title's two lines, off the window's edge.
    fn band(&self) -> SandboxResult<Rect> {
        let window = self.window()?;
        Ok(Rect {
            x: window.x + 4,
            y: window.y + 6,
            w: window.w - 8,
            h: TOOLBAR_BAND - 12,
        })
    }

    /// Leave: the toolbar's largest blob of Teams' red.
    fn leave_button(&self, shot: &RgbImage) -> SandboxResult<(Rect, Vec<Rect>)> {
        let reds = red_blobs(shot, self.band()?);
        let leave = reds
            .iter()
            .max_by_key(|blob| blob.area())
            .copied()
            .ok_or_else(|| format!("no Leave in {}'s toolbar", self.name))?;
        Ok((leave, reds))
    }

    /// Hold: a 1:1 call's toolbar starts with Transfer, then Hold (white glyphs and captions), right of the title. While
    /// the account holds the call, Resume is in Hold's place.
    fn hold_button(&mut self) -> SandboxResult<Rect> {
        if let Some(at) = self.hold_at {
            return Ok(at);
        }
        self.park()?;
        let window = self.window()?;
        let shot = self.screen()?;
        let (leave, _) = self.leave_button(&shot)?;
        let tools: Vec<Rect> = pixels::white_groups(&shot, self.band()?)
            .into_iter()
            .filter(|group| group.x > window.x + window.w * 3 / 10 && group.right() <= leave.x)
            .collect();
        let hold = tools
            .get(1)
            .copied()
            .ok_or_else(|| format!("no Hold in {}'s toolbar: {tools:?}", self.name))?;
        self.hold_at = Some(hold);
        Ok(hold)
    }

    /// Share, and while the account shares, Stop sharing: the button right before Leave.
    fn share_button(&mut self, sharing: bool) -> SandboxResult<Rect> {
        self.park()?;
        let shot = self.screen()?;
        let (leave, reds) = self.leave_button(&shot)?;
        if sharing {
            return reds
                .iter()
                .filter(|blob| blob.right() <= leave.x && blob.area() < leave.area())
                .max_by_key(|blob| blob.x)
                .copied()
                .ok_or_else(|| format!("no Stop sharing left of Leave {leave:?}: {reds:?}").into());
        }
        let groups = pixels::white_groups(&shot, self.band()?);
        groups
            .iter()
            .filter(|group| group.right() <= leave.x)
            .max_by_key(|group| group.x)
            .copied()
            .ok_or_else(|| format!("no Share left of Leave {leave:?}: {groups:?}").into())
    }

    /// Share's key, then its "Screen, window, or tab": the portal picks the screen and hands over its remote.
    fn share(&mut self, app: &mut AppUnderTest) -> SandboxResult {
        let round = self.calls("ScreenCast.OpenPipeWireRemote") + 1;
        let asked = app.trace.asked("share");
        self.keys("ctrl+shift+e")?;
        thread::sleep(SETTLE);
        self.keys("down")?;
        self.keys("enter")?;
        wait_until(WAIT, || (app.trace.asked("share") > asked).then_some(()))
            .ok_or_else(|| format!("{}: Share wasn't asked", self.name))?;
        wait_until(WAIT, || {
            (self.calls("ScreenCast.OpenPipeWireRemote") >= round).then_some(())
        })
        .ok_or_else(|| format!("{}: the portal handed over no remote: {:?}", self.name, self.portal()))?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// A click on Stop sharing: the portal's session closed.
    fn stop_sharing(&mut self, app: &mut AppUnderTest) -> SandboxResult {
        let closed = self.calls("ScreenCast.Close");
        let stop = self.share_button(true)?;
        let asked = app.trace.asked("share");
        self.click(stop)?;
        wait_until(WAIT, || (app.trace.asked("share") > asked).then_some(()))
            .ok_or_else(|| format!("{}: Stop sharing wasn't asked", self.name))?;
        wait_until(WAIT, || (self.calls("ScreenCast.Close") > closed).then_some(()))
            .ok_or_else(|| format!("{}: the portal session wasn't closed: {:?}", self.name, self.portal()))?;
        Ok(())
    }

    fn portal(&self) -> Vec<(&'static str, &'static str)> {
        self.sandbox
            .bus()
            .portal_calls()
            .iter()
            .filter(|call| call.method.starts_with("ScreenCast."))
            .map(|call| (call.method, call.answer))
            .collect()
    }

    fn calls(&self, method: &str) -> usize {
        self.portal().iter().filter(|(asked, _)| *asked == method).count()
    }

    fn shot(&mut self, name: &str) -> SandboxResult {
        if self.frame.is_some() {
            self.park()?;
        }
        keep_shot(self.sandbox, name)
    }
}

/// The blobs of Teams' red in `within` (Leave, Stop sharing's mark).
fn red_blobs(image: &RgbImage, within: Rect) -> Vec<Rect> {
    pixels::blobs(within, |x, y| {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return false;
        };
        image
            .get_pixel_checked(x, y)
            .is_some_and(|&Rgb([r, g, b])| r > 170 && g < 90 && b < 110)
    })
    .into_iter()
    .filter(|blob| blob.pixels >= 40)
    .map(|blob| blob.bounds)
    .collect()
}

fn u32_of(value: i32) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(0)
}

/// Screenshots the focused window of `sandbox` into `name` under `target/ui-shots/` (and the evidence dir).
fn keep_shot(sandbox: &Sandbox, name: &str) -> SandboxResult {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    thread::sleep(Duration::from_millis(500));
    let png = sandbox.screenshot(name, true)?;
    fs::copy(&png, dir.join(name))?;
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) {
        fs::create_dir_all(&evidence)?;
        fs::copy(&png, evidence.join(name))?;
    }
    Ok(())
}

/// Copies a's and b's app logs (info: no payloads) into the evidence dir, if it is set.
fn keep_logs(dir: &Path) {
    let Some(evidence) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) else {
        return;
    };
    for alias in [Alias::A, Alias::B] {
        let Ok(files) = fs::read_dir(dir.join(alias.to_string()).join("log")) else {
            continue;
        };
        for file in files.filter_map(Result::ok) {
            let name = format!("{alias}-{}-{}", theme(), file.file_name().to_string_lossy());
            let _ = fs::create_dir_all(&evidence);
            let _ = fs::copy(file.path(), evidence.join(name));
        }
    }
}

fn key(input: &mut VirtualInput, spec: &str) -> SandboxResult {
    let (modifiers, code) = parse_key(spec, input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
    input.key_with(&modifiers, code)
}

fn hang_up(input: &mut VirtualInput, app: &mut AppUnderTest) -> SandboxResult {
    key(input, "ctrl+shift+h")?;
    app.in_call(&["ended", "hung-up"])?;
    thread::sleep(Duration::from_secs(1));
    Ok(())
}

/// The id of the notification of an incoming call on `sandbox`'s bus that wasn't there before (`seen` of them).
fn call_notification(sandbox: &Sandbox, seen: usize) -> SandboxResult<u32> {
    wait_until(WAIT, || {
        sandbox
            .bus()
            .notifications()
            .into_iter()
            .filter(|notification| notification.actions.iter().any(|action| action == "answer"))
            .nth(seen)
    })
    .map(|notification| notification.id)
    .ok_or_else(|| format!("no incoming call's notification: {:?}", sandbox.bus().notifications()).into())
}

/// How many notifications of an incoming call `sandbox`'s bus has had.
fn ringing_seen(sandbox: &Sandbox) -> usize {
    sandbox
        .bus()
        .notifications()
        .iter()
        .filter(|notification| notification.actions.iter().any(|action| action == "answer"))
        .count()
}

fn strings(line: &Value, key: &str) -> Vec<String> {
    line[key]
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Where the children reach the mock.
struct MockLab {
    origin: String,
    trouter: String,
    relay: String,
    dir: PathBuf,
}

/// A child app in its sandbox: its process, its trace.
struct AppUnderTest {
    alias: Alias,
    running: Running,
    trace: TraceReader,
    /// The app's log (info: no payloads).
    log: PathBuf,
}

impl AppUnderTest {
    fn start(sandbox: &Sandbox, lab: &MockLab, mock: &ChatServiceMock, alias: Alias) -> SandboxResult<Self> {
        let mri = mri_of(alias);
        let dir = lab.dir.join(alias.to_string());
        fs::create_dir_all(&dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = mock.token(mri).ok_or("the mock's token")?;
        let skype = mock.skypetoken(mri).ok_or("the mock's skypetoken")?;
        let account = alias.to_string();
        let own = dir.to_string_lossy().into_owned();
        let theme = std::env::var(THEME_ENV).unwrap_or_default();
        let child = sandbox.spawn_with_fds(
            &std::env::current_exe()?,
            &[],
            &[
                (CHILD_ENV, account.as_str()),
                (TRACE_FD_ENV, &fd),
                (ORIGIN_ENV, &lab.origin),
                (TROUTER_ENV, &lab.trouter),
                (RELAY_ENV, &lab.relay),
                (IC3_ENV, &ic3),
                (SKYPE_ENV, &skype),
                (DIR_ENV, &own),
                (THEME_ENV, &theme),
            ],
            &[writer.as_fd()],
        )?;
        drop(writer);
        let running = Running::new(child)?;
        let mut app = Self {
            alias,
            running,
            trace: TraceReader::start(reader),
            log: dir.join("log"),
        };
        app.running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| app.running.fail(&format!("{alias}: no ready line: {error:?}")))?;
        app.trace.wait_for("status", "connected")?;
        app.trace.wait_for("calling", "registered")?;
        Ok(app)
    }

    /// Waits for an `in-call shown` line whose kinds hold every one of `kinds`.
    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult<Value> {
        let what = format!("{}: in-call shown {kinds:?}", self.alias);
        self.trace.next_where(&what, |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })
    }

    /// The newest `in-call shown` line so far.
    fn last_in_call(&mut self) -> Option<Value> {
        self.trace
            .catch_up()
            .iter()
            .rev()
            .find(|line| line["view"] == "in-call" && line["change"] == "shown")
            .cloned()
    }

    /// Every line of the app's log so far, oldest file first.
    fn log_lines(&self) -> Vec<String> {
        let Ok(files) = fs::read_dir(&self.log) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = files.filter_map(Result::ok).map(|file| file.path()).collect();
        files.sort();
        files.reverse();
        files
            .iter()
            .filter_map(|file| fs::read_to_string(file).ok())
            .flat_map(|log| log.lines().map(str::to_owned).collect::<Vec<_>>())
            .collect()
    }

    /// The app's log has no WARN or ERROR line of a call or its media. The mock serves no teams, calendar or
    /// presence endpoint, so the lines of those are not read.
    fn no_warnings(&self) -> SandboxResult {
        let lines: Vec<String> = self
            .log_lines()
            .into_iter()
            .filter(|line| line.contains(" WARN ") || line.contains(" ERROR "))
            .filter(|line| {
                let target = line.split_whitespace().nth(2).unwrap_or_default();
                target.contains("call") || target.contains("media") || target.contains("trouter")
            })
            .collect();
        say(&format!(
            "{}: {} WARN or ERROR lines of a call in its log",
            self.alias,
            lines.len()
        ));
        if lines.is_empty() {
            return Ok(());
        }
        Err(format!("{}'s log has WARN or ERROR lines: {lines:?}", self.alias).into())
    }

    /// Asks the app to quit and waits for it to exit cleanly.
    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        fs::write(sandbox.path(QUIT_TRIGGER), "")?;
        self.running
            .line_where(WAIT, |line| line == "quit")
            .map_err(|error| self.running.fail(&format!("{}: didn't quit: {error:?}", self.alias)))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        if !status.success() {
            return Err(format!("{}: exited {status}: {stderr}", self.alias).into());
        }
        Ok(())
    }
}

fn mri_of(alias: Alias) -> &'static str {
    match alias {
        Alias::A => LAB_A,
        Alias::B => LAB_B,
        Alias::C => LAB_C,
    }
}

/// The child's view trace, line by line as it comes.
struct TraceReader {
    lines: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl TraceReader {
    fn start(reader: io::PipeReader) -> Self {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or(Value::String(line));
                let _ = sender.send(value);
            }
        });
        Self {
            lines,
            seen: Vec::new(),
        }
    }

    fn catch_up(&mut self) -> &[Value] {
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line);
        }
        &self.seen
    }
    /// The `call asked` lines of `ask` so far.
    fn asked(&mut self, ask: &str) -> usize {
        self.catch_up()
            .iter()
            .filter(|line| {
                line["view"] == "call"
                    && line["change"] == "asked"
                    && strings(line, "kinds").iter().any(|kind| kind == ask)
            })
            .count()
    }

    /// The `call refused` lines so far.
    fn refused(&mut self) -> usize {
        self.refusals().len()
    }

    fn refusals(&mut self) -> Vec<Value> {
        self.catch_up()
            .iter()
            .filter(|line| line["view"] == "call" && line["change"] == "refused")
            .cloned()
            .collect()
    }

    fn wait_for(&mut self, view: &str, change: &str) -> SandboxResult<Value> {
        if let Some(line) = self
            .catch_up()
            .iter()
            .find(|line| line["view"] == view && line["change"] == change)
        {
            return Ok(line.clone());
        }
        self.next_where(&format!("{view} {change}"), |line| {
            line["view"] == view && line["change"] == change
        })
    }

    fn next_where(&mut self, what: &str, found: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .map_err(|_| format!("no trace line {what}; seen {:?}", self.seen))?;
            let hit = found(&line);
            self.seen.push(line.clone());
            if hit {
                return Ok(line);
            }
        }
    }
}

// --- the children ---

/// One account's mock tokens: its `ic3` token and its skypetoken; they never run out in a test.
struct Tokens {
    ic3: String,
    skypetoken: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.ic3.clone())))
    }

    fn bearer_rejected(&self, _audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.ic3.clone())))
    }

    fn skypetoken(&self) -> impl Future<Output = Result<Option<Secret>, TokenError>> + Send {
        future::ready(Ok(Some(Secret::new(self.skypetoken.clone()))))
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(AccessToken {
            token: Secret::new(self.ic3.clone()),
            expires_at: SystemTime::now() + Duration::from_secs(7_200),
            scopes: Vec::new(),
        }))
    }

    fn ic3_after(&self, _old: &Secret) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        self.ic3()
    }

    fn renewals(&self) -> broadcast::Receiver<Renewal> {
        self.renewals.subscribe()
    }
}

fn env(name: &str) -> SandboxResult<String> {
    Ok(std::env::var(name).map_err(|_| format!("{name} isn't set"))?)
}

/// The account's engine on the mock, with its calls' media on `devices`, relayed through the mock TURN server.
fn engine(
    alias: Alias,
    devices: Arc<dyn Devices + Send + Sync>,
    feed: VideoFeed,
    dir: &Path,
) -> SandboxResult<EngineHandle> {
    let mri = mri_of(alias);
    let tokens = Arc::new(Tokens {
        ic3: env(IC3_ENV)?,
        skypetoken: env(SKYPE_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let tracker = Arc::new(teams_call::Tracker::new(Mri::new(mri)));
    let origin = env(ORIGIN_ENV)?;
    let trouter_origin = env(TROUTER_ENV)?;
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin);
    let transport = Arc::new(http()?);
    let options = Options {
        backoff_base: Duration::from_millis(50),
        backoff_cap: Duration::from_millis(200),
        backoff_jitter_percent: 0,
        ..Options::default()
    };
    let trouter = || -> SandboxResult<_> {
        Ok(
            Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &trouter_origin)?
                .with_options(options),
        )
    };
    let calling = trouter()?.for_calls(CallStack::new(Arc::clone(&tracker)));
    let name = display_name(&format!("bot-{alias}@lab.example.test")).to_owned();
    let identity = Identity {
        mri: Mri::new(mri),
        display_name: Some(name.clone()),
        endpoint_id: String::new(),
        language_id: Some("en-us".into()),
        tenant_id: TENANT.into(),
        client: web_client_info(),
        region: Some("amer".into()),
        partition: Some("amer01".into()),
    };
    let media = CallMedia {
        devices,
        video: Some(teams_core::account::call_video(Arc::new(feed))),
        relay: Relay::Fixed(vec![RelayServer::udp(env(RELAY_ENV)?.parse()?)]),
        session: SessionConfig {
            processing: ProcessingConfig::OFF,
            ..Default::default()
        },
    };
    let push = Push::new(trouter()?);
    let handle = engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(mri), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?;
    Ok(handle)
}

/// The app's log (info: no payloads) in `dir`.
fn app_log(dir: &Path) -> SandboxResult {
    teams_log::install(&teams_log::Config {
        dir: dir.join("log"),
        setting: teams_log::Level::Info,
        env: None,
        rotation: teams_log::file::Rotation::default(),
    })
    .map_err(|error| format!("the app's log: {error}"))?;
    Ok(())
}

/// The account's settings, in [`THEME_ENV`]'s theme: a's with the chat with b open.
fn settings(alias: Alias, dir: &Path) -> SandboxResult<SettingsFile> {
    let settings = SettingsFile::new(dir.join("settings.toml"));
    let opened = Settings {
        selected_chat: (alias == Alias::A).then(|| AB_CHAT.to_owned()),
        appearance: teams_ui::theme::Appearance {
            follow_system: false,
            theme: if theme() == "dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            },
            ..teams_ui::theme::Appearance::default()
        },
        ..Settings::default()
    };
    settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
    Ok(settings)
}

fn child(alias: Alias) -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    app_log(&dir)?;
    let pipewire = Arc::new(PipeWireDevices::connect(Reach::Sandbox)?);
    let devices: Arc<dyn Devices + Send + Sync> = pipewire.clone();
    let feed = VideoFeed::new();
    let engine = engine(alias, devices.clone(), feed.clone(), &dir)?;
    let first = support::started(alias, engine)?;
    let runner = support::runner(&dir)?;
    let settings = settings(alias, &dir)?;
    let ringer: Arc<dyn Ringer> = Arc::new(SoundBoard::new(devices));
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first: ngteams::accounts::Started {
                    calls: Some(PersonalCalls {
                        ringer: Some(ringer),
                        sounds: None,
                        echo: Mri::new(ECHO),
                        video: Some(feed),
                        camera: Some(pipewire.clone()),
                        devices: Some(pipewire),
                        noise: teams_media::processing::NoiseControl::default(),
                    }),
                    ..first
                },
                others: Vec::new(),
                trace: Arc::new(trace),
                ctl: None,
                settings: teams_ui::SettingsModel::load(settings),
                bus: teams_ui::bus::address_from_env(),
                sign_in_again: std::rc::Rc::new(|_| std::rc::Rc::new(|_| {})),
                runner,
                read_only: false,
            },
        );
        match launched {
            Ok(_) => {
                quit_when_asked(cx);
                say("ready");
            }
            Err(failed) => {
                *failed_in_app.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed.error);
                app::quit_after(failed.stopped, cx);
            }
        }
    });
    if let Some(error) = failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(error.into());
    }
    say("quit");
    Ok(())
}

/// Once the parent writes [`QUIT_TRIGGER`] in the sandbox dir: the engine shut down, then the app quits.
fn quit_when_asked(cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let trigger = PathBuf::from(dir).join(QUIT_TRIGGER);
    cx.spawn(async move |cx: &mut AsyncApp| {
        while !trigger.exists() {
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        cx.update(|cx| {
            app::quit(cx);
        });
    })
    .detach();
}
