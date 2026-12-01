//! QA of task 1177 (round 1), in the UI sandbox: the camera and Share in a call whose call controller gave no usable
//! link to change the call's media. The parent runs the mock chat service with its calling service, its Trouter and
//! its media (a loopback TURN server and a mixer behind each party of a group call), and two UI sandboxes, each with
//! its private PipeWire. In each sandbox this test runs again as lab account a's or b's app (`ngteams::app::launch`
//! over an engine on the mock). The user presses the call window's keys: Ctrl+Shift+O (camera), Ctrl+Shift+E (Share),
//! Ctrl+Shift+H (Leave).
//!
//! - **`link`**: a calls b, b answers, and the controller gives `mediaRenegotiation`. a's camera turns on (b presents
//!   it) and off again, with no refusal. a's log names the link as given.
//! - **`none`**: the same 1:1 call with no `mediaRenegotiation` link. The camera and Share are refused with
//!   `no-media-link`, the camera shows off, no media change goes to the service, and the call stays up. a's log names
//!   the link as not given.
//! - **`refused`**: the same 1:1 call with a `mediaRenegotiation` link on a host that is not a calling service's. The
//!   same refusal, and a's log has a warn line that names the link's JSON pointer and no URL.
//! - **`group-link`**: the mock's c rings a and b in the a–b–c chat with `updateMediaDescriptions`. a's camera turns on
//!   and off, each switch described to the service, with no refusal.
//! - **`group-none`**: the same group call with no `updateMediaDescriptions` link: the refusals of `none`.
//!
//! `QA_CAMNL_THEME=dark` gives a's window Teams Dark. Screenshots go to `target/ui-shots/qa1177-*.png` and, with
//! `QA_CAMNL_EVIDENCE` set, to that directory with the apps' info logs. `QA_CAMNL_STEPS` runs only the named steps
//! (comma-separated). Every name, id and text is made up.
//!
//! Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use gpui::{App, AsyncApp, WindowingModes};
use ngteams::app::{self, Launch};
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::Value;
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
use teams_media::session::SessionConfig;
use teams_media::tone::Tone;
use teams_mock::{AB_CHAT, ABC_CHAT, CHAT_BASE, CallPhase, ChatServiceMock, ECHO, LAB_A, LAB_B, LAB_C, TENANT};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::settings::Settings;
use teams_ui::sounds::SoundBoard;
use teams_ui::{Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{VirtualInput, parse_key};
use ui_sandbox::pipewire::{PipeWireOptions, ScreenCast};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

#[path = "../window.rs"]
mod support;
use support::{Alias, display_name};

const CHILD_ENV: &str = "QA_CAMNL_CHILD";
const TRACE_FD_ENV: &str = "QA_CAMNL_TRACE_FD";
const ORIGIN_ENV: &str = "QA_CAMNL_ORIGIN";
const TROUTER_ENV: &str = "QA_CAMNL_TROUTER";
const RELAY_ENV: &str = "QA_CAMNL_RELAY";
const IC3_ENV: &str = "QA_CAMNL_IC3";
const SKYPE_ENV: &str = "QA_CAMNL_SKYPE";
const DIR_ENV: &str = "QA_CAMNL_DIR";
/// Where the screenshots and the apps' logs are copied besides `target/ui-shots/`, if set (the QA run's evidence).
const EVIDENCE_ENV: &str = "QA_CAMNL_EVIDENCE";
/// The steps to run, by name, comma-separated; all of them when unset.
const STEPS_ENV: &str = "QA_CAMNL_STEPS";
/// Set to `dark` for a's Teams Dark window.
const THEME_ENV: &str = "QA_CAMNL_THEME";
/// The file in the sandbox dir the parent writes to have the child quit.
const QUIT_TRIGGER: &str = "quit";
/// A link on a host that is not a calling service's: the client must refuse it.
const REFUSED_LINK: &str = "https://synthetic.invalid/cc/v1/active/SyntheticCall1/1/a1/1/renegotiate";
/// The refusal of a media change in a call with no link for it.
const NO_LINK: &str = "no-media-link";
/// The request paths of a media change (a 1:1 renegotiation, a group call's descriptions and send capabilities).
const MEDIA_WRITES: [&str; 3] = ["/renegotiate", "/updateMediaDescriptions", "/applyChannelParameters"];
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// How long the parent looks for a request or an end that must not come.
const QUIET: Duration = Duration::from_secs(4);
const SETTLE: Duration = Duration::from_millis(900);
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
            eprintln!("qa_camera_no_link_window: {error}");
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
    let Some(a_box) = sandbox_or_skip("qa camera no link", &sandbox_options(A_TONE))? else {
        return Ok(());
    };
    let Some(b_box) = sandbox_or_skip("qa camera no link", &sandbox_options(B_TONE))? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let dir = tempfile::tempdir()?;
    let relay = mock.start_group_video(
        dir.path(),
        Tone {
            hz: 880.0,
            amplitude: 0.5,
        },
    )?;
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
    let outcome = User::new(&a_box, &b_box, &mock, &runtime).and_then(|mut user| {
        let steps: [(&str, Step); 5] = [
            ("link", one_to_one_with_link),
            ("none", one_to_one_without_link),
            ("refused", one_to_one_with_refused_link),
            ("group-link", group_with_link),
            ("group-none", group_without_link),
        ];
        for (name, step) in steps {
            if !wanted(name) {
                continue;
            }
            say(&format!("step {name} ({})", theme()));
            mock.restore_call_links();
            if let Err(error) = step(&mut user, &mut a, &mut b) {
                user.shot_a(&format!("qa1177-{name}-failed-a.png"))?;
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
    a.quit(&a_box)?;
    b.quit(&b_box)?;
    drop(trouter);
    say("qa camera no link window: ok");
    Ok(())
}

type Step = fn(&mut User<'_>, &mut AppUnderTest, &mut AppUnderTest) -> SandboxResult;

/// The controller gives `mediaRenegotiation`: a's camera turns on, b presents it, and it turns off again.
fn one_to_one_with_link(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    let logged = a.log_lines().len();
    let refused = call_up(user, a, b)?;
    a.links_line(logged, "links given: [mediaRenegotiation")?;
    for (turn, on) in [true, false].into_iter().enumerate() {
        b.trace.mark();
        user.a_keys("ctrl+shift+o")?;
        user.offers_settled(turn + 1)?;
        if on {
            b.presents_camera("camera on")?;
            a.in_call(&["connected", "camera-on"])?;
            user.shot_a(&format!("qa1177-link-camera-on-{}.png", theme()))?;
        } else {
            b.no_camera("camera off")?;
            a.in_call(&["connected", "camera-off"])?;
        }
    }
    say("link: the camera turned on and off; b presented it");
    leave(user, a, b, refused)
}

/// The controller gives no `mediaRenegotiation`: the camera and Share are refused for that reason.
fn one_to_one_without_link(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    user.mock.change_call_link("mediaRenegotiation", None);
    let logged = a.log_lines().len();
    let refused = call_up(user, a, b)?;
    let line = a.links_line(logged, "not given: [mediaRenegotiation")?;
    say(&format!("none: a's log: {line}"));
    refusals(user, a, "none")?;
    leave(user, a, b, (refused.0 + 2, refused.1))
}

/// The controller gives a `mediaRenegotiation` link that the client refuses: the same refusal, and a warn line.
fn one_to_one_with_refused_link(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    user.mock.change_call_link("mediaRenegotiation", Some(REFUSED_LINK));
    let logged = a.log_lines().len();
    let refused = call_up(user, a, b)?;
    a.links_line(logged, "not given: [mediaRenegotiation")?;
    let warned: Vec<String> = a
        .log_lines()
        .into_iter()
        .skip(logged)
        .filter(|line| line.contains("mediaRenegotiation was refused"))
        .collect();
    say(&format!("refused: a's warn lines: {warned:?}"));
    if warned.is_empty() || !warned.iter().all(|line| line.contains("WARN")) {
        return Err(format!("no warn line names the refused link: {warned:?}").into());
    }
    refusals(user, a, "refused")?;
    let all = a.log_lines();
    if let Some(line) = all.iter().find(|line| line.contains("synthetic.invalid")) {
        return Err(format!("a's log names the refused link's URL: {line}").into());
    }
    leave(user, a, b, (refused.0 + 2, refused.1))
}

/// The mock's c rings a and b with `updateMediaDescriptions`: a's camera turns on and off, each switch described.
fn group_with_link(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    let logged = a.log_lines().len();
    let refused = group_up(user, a, b)?;
    let line = a.links_line(logged, "updateMediaDescriptions")?;
    if line.contains("not given: [mediaRenegotiation, updateMediaDescriptions") {
        return Err(format!("a's group call got no updateMediaDescriptions: {line}").into());
    }
    for on in [true, false] {
        let writes = user.media_writes();
        user.a_keys("ctrl+shift+o")?;
        wait_until(WAIT, || (user.media_writes() > writes).then_some(()))
            .ok_or("a's camera switch was not described to the service")?;
        a.in_call(&["connected", if on { "camera-on" } else { "camera-off" }])?;
        if on {
            user.shot_a(&format!("qa1177-group-link-camera-on-{}.png", theme()))?;
        }
    }
    say("group-link: the camera turned on and off; each switch was described");
    leave_group(user, a, b, refused)
}

/// The mock's c rings a and b with no `updateMediaDescriptions`: the camera and Share are refused for that reason.
fn group_without_link(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult {
    user.mock.change_call_link("updateMediaDescriptions", None);
    let logged = a.log_lines().len();
    let refused = group_up(user, a, b)?;
    let line = a.links_line(logged, "not given: [")?;
    if !line
        .split("not given: [")
        .nth(1)
        .is_some_and(|missing| missing.contains("updateMediaDescriptions"))
    {
        return Err(format!("a's log does not name updateMediaDescriptions as not given: {line}").into());
    }
    say(&format!("group-none: a's log: {line}"));
    refusals(user, a, "group-none")?;
    leave_group(user, a, b, (refused.0 + 2, refused.1))
}

/// a presses the camera key, then Share: each is refused with [`NO_LINK`], the camera shows off, no media change
/// goes to the service, the screen is not read, and the call stays up.
fn refusals(user: &mut User<'_>, a: &mut AppUnderTest, step: &str) -> SandboxResult {
    let writes = user.media_writes();
    let mark = a.trace.mark();
    user.a_keys("ctrl+shift+o")?;
    a.refused_for(&format!("{step} camera"), "camera")?;
    thread::sleep(SETTLE);
    user.shot_a(&format!("qa1177-{step}-camera-refused-{}.png", theme()))?;
    let shown = a.last_in_call().ok_or("no in-call line")?;
    say(&format!(
        "{step}: after the camera key, the call shows {:?}",
        strings(&shown, "kinds")
    ));
    if !strings(&shown, "kinds").iter().any(|kind| kind == "camera-off") {
        return Err(format!("the camera shows on after its refusal: {shown}").into());
    }
    user.a_keys("ctrl+shift+e")?;
    thread::sleep(SETTLE);
    user.shot_a(&format!("qa1177-{step}-share-menu-{}.png", theme()))?;
    user.a_keys("down")?;
    user.a_keys("enter")?;
    a.refused_for(&format!("{step} share"), "share")?;
    thread::sleep(SETTLE);
    user.shot_a(&format!("qa1177-{step}-share-refused-{}.png", theme()))?;
    thread::sleep(QUIET);
    if user.media_writes() != writes {
        return Err(format!("a media change went to the service: {:?}", user.media_paths()).into());
    }
    let portal = user.portal();
    let opened = portal
        .iter()
        .filter(|(method, _)| *method == "ScreenCast.Start")
        .count();
    let closed = portal
        .iter()
        .filter(|(method, _)| *method == "ScreenCast.Close")
        .count();
    say(&format!("{step}: the screen-cast portal: {portal:?}"));
    if opened > closed {
        return Err(format!("a screen-cast session stays open after the refusal: {portal:?}").into());
    }
    if a.trace.since(mark, |line| {
        line["view"] == "in-call"
            && line["change"] == "shown"
            && strings(line, "kinds").iter().any(|kind| kind == "ended")
    }) {
        return Err("the call ended after the refusals".into());
    }
    let calls = user.mock.calls();
    let call = calls.last().ok_or("the mock has no call")?;
    if call.phase != CallPhase::Connected {
        return Err(format!("the mock's call is {:?} after the refusals", call.phase).into());
    }
    say(&format!(
        "{step}: camera and Share refused ({NO_LINK}), nothing sent, the call stays up"
    ));
    Ok(())
}

/// a calls b in their chat, b answers; the refusals each app told so far.
fn call_up(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult<(usize, usize)> {
    thread::sleep(Duration::from_secs(3));
    let seen = ringing_seen(user.b_box);
    a.trace.wait_for("call-button", "shown")?;
    user.a_keys("ctrl+shift+c")?;
    a.in_call(&["chat", "ringing"])?;
    let ringing = call_notification(user.b_box, seen)?;
    user.b_box.bus().invoke_action(ringing, "answer")?;
    b.in_call(&["incoming", "connected"])?;
    a.in_call(&["chat", "connected"])?;
    thread::sleep(SETTLE * 2);
    Ok((a.trace.refused(), b.trace.refused()))
}

/// The mock's c rings a and b in the a–b–c chat; both answer.
fn group_up(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest) -> SandboxResult<(usize, usize)> {
    thread::sleep(Duration::from_secs(3));
    let seen = (ringing_seen(user.a_box), ringing_seen(user.b_box));
    let _call = user.mock.ring_group(LAB_C, ABC_CHAT, &[LAB_A, LAB_B]);
    let a_ringing = call_notification(user.a_box, seen.0)?;
    let b_ringing = call_notification(user.b_box, seen.1)?;
    user.a_box.bus().invoke_action(a_ringing, "answer")?;
    user.b_box.bus().invoke_action(b_ringing, "answer")?;
    a.in_call(&["incoming", "connected"])?;
    b.in_call(&["incoming", "connected"])?;
    thread::sleep(SETTLE * 2);
    Ok((a.trace.refused(), b.trace.refused()))
}

/// Each app told the refusals `refused` and no more; a hangs up and b sees the call end.
fn leave(user: &mut User<'_>, a: &mut AppUnderTest, b: &mut AppUnderTest, refused: (usize, usize)) -> SandboxResult {
    told(a, b, refused)?;
    hang_up(&mut user.a_input, a)?;
    b.in_call(&["ended", "remote"])?;
    Ok(())
}

/// Each app told the refusals `refused` and no more; both leave the group call.
fn leave_group(
    user: &mut User<'_>,
    a: &mut AppUnderTest,
    b: &mut AppUnderTest,
    refused: (usize, usize),
) -> SandboxResult {
    told(a, b, refused)?;
    hang_up(&mut user.a_input, a)?;
    hang_up(&mut user.b_input, b)?;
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

/// The user at the two sandboxes: a's and b's keyboards, and the mock.
struct User<'a> {
    a_box: &'a Sandbox,
    b_box: &'a Sandbox,
    mock: &'a ChatServiceMock,
    runtime: &'a tokio::runtime::Runtime,
    a_input: VirtualInput,
    b_input: VirtualInput,
}

impl<'a> User<'a> {
    fn new(
        a_box: &'a Sandbox,
        b_box: &'a Sandbox,
        mock: &'a ChatServiceMock,
        runtime: &'a tokio::runtime::Runtime,
    ) -> SandboxResult<Self> {
        Ok(Self {
            a_box,
            b_box,
            mock,
            runtime,
            a_input: a_box.input()?,
            b_input: b_box.input()?,
        })
    }

    fn a_keys(&mut self, spec: &str) -> SandboxResult {
        key(&mut self.a_input, spec)
    }

    /// The paths of the media changes the mock got so far, from any account.
    fn media_paths(&self) -> Vec<String> {
        self.runtime
            .block_on(self.mock.received_requests())
            .into_iter()
            .map(|request| request.url.path().to_owned())
            .filter(|path| MEDIA_WRITES.iter().any(|write| path.ends_with(write)))
            .collect()
    }

    fn media_writes(&self) -> usize {
        self.media_paths().len()
    }

    /// a's offers (`renegotiate`) on the newest call, and whether one waits for its answer (`acknowledge`).
    fn offers(&self) -> SandboxResult<(usize, bool)> {
        let calls = self.mock.calls();
        let call = calls.last().ok_or("the mock has no call")?;
        let (mut sent, mut open) = (0, false);
        for (op, account) in &call.requests {
            if account != LAB_A {
                continue;
            }
            match op.as_str() {
                "renegotiate" => {
                    open = true;
                    sent += 1;
                }
                "acknowledge" => open = false,
                _ => {}
            }
        }
        Ok((sent, open))
    }

    /// Waits until a sent `offers` offers, each answered.
    fn offers_settled(&self, offers: usize) -> SandboxResult {
        let deadline = Instant::now() + WAIT;
        loop {
            let (sent, open) = self.offers()?;
            if sent == offers && !open {
                return Ok(());
            }
            if sent > offers || Instant::now() > deadline {
                return Err(format!("a sent {sent} offers (open: {open}); {offers} were expected").into());
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn portal(&self) -> Vec<(&'static str, &'static str)> {
        self.a_box
            .bus()
            .portal_calls()
            .iter()
            .filter(|call| call.method.starts_with("ScreenCast."))
            .map(|call| (call.method, call.answer))
            .collect()
    }

    fn shot_a(&self, name: &str) -> SandboxResult {
        keep_shot(self.a_box, name)
    }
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

fn is_presented(line: &Value, tile: &str) -> bool {
    line["view"] == "video-tile" && line["change"] == "presented" && strings(line, "kinds") == [tile]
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

    /// Waits for the refusal of `ask` with [`NO_LINK`].
    fn refused_for(&mut self, what: &str, ask: &str) -> SandboxResult<Value> {
        self.trace.next_where(&format!("{what}: refused {NO_LINK}"), |line| {
            line["view"] == "call" && line["change"] == "refused" && strings(line, "kinds") == [ask, NO_LINK]
        })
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

    /// Waits for the line, after the first `after` lines of the app's log, that names a call's links once it is up;
    /// it must hold `text` and no URL.
    fn links_line(&self, after: usize, text: &str) -> SandboxResult<String> {
        let line = wait_until(WAIT, || {
            self.log_lines()
                .into_iter()
                .skip(after)
                .find(|line| line.contains(": up; links given: ["))
        })
        .ok_or_else(|| format!("{}: no links line in {}", self.alias, self.log.display()))?;
        if !line.contains(text) || line.contains("https://") || line.contains("flightproxy") {
            return Err(format!("{}: the links line is not as expected ({text:?}): {line}", self.alias).into());
        }
        Ok(line)
    }

    /// The far end's window presents a's camera anew: a frame of it after now.
    fn presents_camera(&mut self, what: &str) -> SandboxResult {
        self.trace
            .next_where(&format!("{what}: a's camera presented"), |line| {
                is_presented(line, "remote")
            })?;
        Ok(())
    }

    /// The far end's window presents no more of a's camera.
    fn no_camera(&mut self, what: &str) -> SandboxResult {
        thread::sleep(Duration::from_secs(2));
        let mark = self.trace.mark();
        thread::sleep(Duration::from_secs(3));
        if self.trace.since(mark, |line| is_presented(line, "remote")) {
            return Err(format!("{what}: {} still presents a's camera", self.alias).into());
        }
        Ok(())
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

    /// Where the trace is now, for [`Self::since`].
    fn mark(&mut self) -> usize {
        self.catch_up().len()
    }

    /// Whether a line after `mark` is `found`.
    fn since(&mut self, mark: usize, found: impl Fn(&Value) -> bool) -> bool {
        self.catch_up().iter().skip(mark).any(found)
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

/// The account's settings: a's with the chat with b open, in [`THEME_ENV`]'s theme.
fn settings(alias: Alias, dir: &Path) -> SandboxResult<SettingsFile> {
    let settings = SettingsFile::new(dir.join("settings.toml"));
    if alias == Alias::A {
        let opened = Settings {
            selected_chat: Some(AB_CHAT.to_owned()),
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
    }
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
