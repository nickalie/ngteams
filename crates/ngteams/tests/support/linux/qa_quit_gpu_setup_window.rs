//! QA of task 1330 (round 1), in the UI sandbox on the mock: the app quits through its tray while the camera blur sets
//! up the GPU. The parent runs the mock chat service with its calling service, its Trouter and its media, and one UI
//! sandbox with its private PipeWire and its test pattern camera. In the sandbox this test runs again as lab account
//! a's app (`ngteams::app::launch` over an engine on the mock), with Blur chosen in its settings. After its run, the
//! child calls `teams_media::video::effects::before_exit`, as the app's `main` does.
//!
//! For each delay: a new app places the test call from the settings' Calls page and turns its camera on with
//! Ctrl+Shift+O. The self view comes, and the GPU setup starts its thread (`teams-media-gpu`) with the model's first
//! frame. After the delay from that start, the user clicks the tray menu's "Quit". The app exits with status 0 (no
//! crash in the GPU's driver), within [`EXIT`]. The timings record if the setup's thread was still there when the
//! quit came to `before_exit`. With no such thread within [`SETUP_START`], or none left at the first quit, the quit stops nothing, so the
//! test fails, unless `QA_QUIT_SKIP_GPU=1` (a host with no GPU, as CI): then it records the skip.
//!
//! The SIGTERM test (`sigterm_quit_window`, task 1342) runs the same flow, but the parent sends SIGTERM to the app in
//! place of the click: 0 and 400 ms into the setup, and after the setup ended. Each exit has status 0, no core dump
//! and comes within its time. Then a second SIGTERM soon after the first one ends the app at once by the signal, and
//! a SIGHUP soon after a SIGTERM (a session's end) does not stop the clean quit.
//!
//! The chat test (`end_signals_chat_window`, task 1342) needs no call: in the chat view, SIGINT, SIGHUP and SIGTERM
//! each quit a new app on one store, with status 0, no core dump and no process of the app left. The test is the
//! subreaper of the app, so it also gets a grandchild or a detached process that the app leaves. After the three
//! quits, one more app opens the same store and connects.
//!
//! With `QA_QUIT_EVIDENCE` set, the parent writes its timings to that directory. Every name, id and text is made up.
//!
//! Without weston 15, niri, `dbus-daemon`, PipeWire or WirePlumber it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, ExitStatus};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, future, io, thread};

use gpui::{App, AsyncApp, WindowingModes};
use ngteams::app::{self, Launch};
#[path = "../window.rs"]
mod support;
use ngteams::calling::PersonalCalls;
use ngteams::descriptors::adopt_trace;
use serde_json::Value;
use support::Alias;
use support::display_name;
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
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, ECHO, LAB_A, TENANT};
use teams_proto::Mri;
use teams_proto::{Author, Client, Credentials, HttpTransport};
use teams_store::Store;
use teams_trouter::{CallStack, Options, Trouter, TrouterCredentials};
use teams_ui::settings::{Settings, VideoEffect};
use teams_ui::settings_view::{Page, SettingsView};
use teams_ui::sounds::SoundBoard;
use teams_ui::tray::{MENU_PATH, MENU_QUIT};
use teams_ui::view::Root;
use teams_ui::{Desktop, Ringer, SettingsFile, VideoFeed};
use tokio::sync::broadcast;
use ui_sandbox::input::{Modifier, VirtualInput};
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

const CHILD_ENV: &str = "QA_QUIT_CHILD";
const TRACE_FD_ENV: &str = "QA_QUIT_TRACE_FD";
const ORIGIN_ENV: &str = "QA_QUIT_ORIGIN";
const TROUTER_ENV: &str = "QA_QUIT_TROUTER";
const RELAY_ENV: &str = "QA_QUIT_RELAY";
const IC3_ENV: &str = "QA_QUIT_IC3";
const SKYPE_ENV: &str = "QA_QUIT_SKYPE";
const DIR_ENV: &str = "QA_QUIT_DIR";
/// A directory for the timings.
const EVIDENCE_ENV: &str = "QA_QUIT_EVIDENCE";
/// Set to `1` only on a host with no GPU: no setup at the first quit is then recorded, not a failure.
const SKIP_GPU_ENV: &str = "QA_QUIT_SKIP_GPU";
/// The name of the thread that sets the GPU up (`teams_media::video::effects::gpu`).
const SETUP_THREAD: &str = "teams-media-gpu";
/// The child's line just before `before_exit`, with the TIDs of its [`SETUP_THREAD`] threads after it.
const SETUP_AT_EXIT: &str = "gpu-threads-at-exit";
/// The file in the sandbox dir the parent writes to have the child show the settings or make the test call.
const SETTINGS_TRIGGER: &str = "settings";
/// The quit's delays after the setup's thread started, in ms: the setup takes seconds, and its driver loads come first.
const DELAYS_MS: [u64; 4] = [0, 100, 400, 1000];
/// The longest time from the self view to the setup's thread: the model's thread loads the CPU's model first.
const SETUP_START: Duration = Duration::from_secs(30);
/// The longest time the GPU setup takes: in a debug build, its kernel compile alone takes about 6 s.
const SETUP_END: Duration = Duration::from_secs(60);
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(60);
/// The longest time from the tray's "Quit" to the exit: the exit waits for the setup's current step, which takes
/// seconds in a debug build on a loaded host.
const EXIT: Duration = Duration::from_secs(15);
/// The longest time from SIGTERM to the exit after the setup ended.
const EXIT_AFTER_SETUP: Duration = Duration::from_secs(5);
/// The longest time from the second SIGTERM to the end of the process.
const KILLED: Duration = Duration::from_secs(2);
/// The time between the two signals of [`Ask::TwoSignals`]: two signals that come together count as one.
const SECOND_SIGNAL: Duration = Duration::from_millis(100);
/// The app traces a key's call action when it handles the key, so no trace in this time means no window got the key.
const KEY_HANDLED: Duration = Duration::from_secs(5);
const KEY_TRIES: usize = 3;
/// The longest time the child takes to read a trigger file.
const TRIGGER_READ: Duration = Duration::from_secs(10);
/// a's screen: the main window and the call window side by side.
const SCREEN: (u32, u32) = (2048, 800);
const SIDE_BY_SIDE: &str = "layout {\n    gaps 0\n    default-column-width { proportion 0.5; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\n";

/// How the quit is asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// The tray menu's "Quit".
    Tray,
    /// SIGTERM to the app.
    Signal,
    /// SIGTERM to the app, and again after [`SECOND_SIGNAL`].
    TwoSignals,
    /// SIGTERM to the app, and SIGHUP after [`SECOND_SIGNAL`].
    SignalAndHangUp,
}

/// The test that runs.
#[derive(Clone, Copy)]
#[expect(dead_code, reason = "each test binary constructs one variant")]
pub(super) enum Test {
    /// The tray's Quit of task 1330.
    TrayQuit,
    /// The end signals of task 1342.
    Sigterm,
    /// The end signals of task 1342 in the chat view, each app on the same store.
    ChatSignals,
}

/// When the quit is asked.
#[derive(Clone, Copy)]
enum When {
    /// This many ms after the GPU setup's thread started.
    InSetup(u64),
    /// After the GPU setup's thread ended.
    AfterSetup,
}

pub(super) fn main(test: Test) -> ExitCode {
    let outcome = if std::env::var_os(CHILD_ENV).is_some() {
        child()
    } else {
        match test {
            Test::ChatSignals => with_mock(chat_signals),
            Test::TrayQuit => with_mock(|sandbox, lab, mock| quits_in_the_setup(sandbox, lab, mock, &tray_quits())),
            Test::Sigterm => with_mock(|sandbox, lab, mock| quits_in_the_setup(sandbox, lab, mock, &SIGTERMS)),
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa quit gpu setup window: {error}");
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

/// The tray quits of [`Test::TrayQuit`], one app for each.
fn tray_quits() -> Vec<(Ask, When)> {
    DELAYS_MS
        .into_iter()
        .map(|delay| (Ask::Tray, When::InSetup(delay)))
        .collect()
}

/// The quits of [`Test::Sigterm`], one app for each.
const SIGTERMS: [(Ask, When); 5] = [
    (Ask::Signal, When::InSetup(0)),
    (Ask::Signal, When::InSetup(400)),
    (Ask::Signal, When::AfterSetup),
    (Ask::TwoSignals, When::InSetup(0)),
    (Ask::SignalAndHangUp, When::InSetup(0)),
];

/// The sandbox, the mock and its services for `test`, which gives the evidence's file name and its lines.
fn with_mock(
    test: impl FnOnce(&Sandbox, &MockLab, &ChatServiceMock) -> SandboxResult<(&'static str, Vec<String>)>,
) -> SandboxResult {
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: SIDE_BY_SIDE,
        pipewire: Some(ui_sandbox::pipewire::PipeWireOptions {
            tone: Tone {
                hz: 440.0,
                amplitude: 0.5,
            },
            ..ui_sandbox::pipewire::PipeWireOptions::default()
        }),
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa quit gpu setup window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let dir = tempfile::tempdir()?;
    let relay = mock.start_media(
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
    let (evidence_file, notes) = test(&sandbox, &lab, &mock)?;
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
        fs::create_dir_all(&evidence)?;
        fs::write(Path::new(&evidence).join(evidence_file), notes.join("\n") + "\n")?;
    }
    drop(trouter);
    say("qa quit gpu setup window: ok");
    Ok(())
}

/// Each quit of `plan` in the test call's GPU setup, a new app for each.
fn quits_in_the_setup(
    sandbox: &Sandbox,
    lab: &MockLab,
    mock: &ChatServiceMock,
    plan: &[(Ask, When)],
) -> SandboxResult<(&'static str, Vec<String>)> {
    let mut keys = sandbox.input()?;
    let mut notes = Vec::new();
    let mut setup_start = SETUP_START;
    for (run, &(ask, when)) in plan.iter().enumerate() {
        let mut a = AppUnderTest::start(sandbox, lab, mock, run)?;
        let outcome = quit_during_the_setup(sandbox, &mut keys, &mut a, (ask, when), setup_start);
        let quit = outcome.map_err(|error| {
            format!(
                "{}: {error}\n--- a: {}\n--- sandbox{}",
                quit_name(ask, when),
                a.running.fail(&"killed"),
                sandbox.logs()
            )
        })?;
        let (status, stderr) = a.running.finish(EXIT)?;
        let line = exited(run, &quit, status, &stderr)?;
        if !quit.started {
            // No GPU on this host: the next runs do not wait for a setup thread that does not come.
            setup_start = Duration::ZERO;
        }
        notes.push(line);
    }
    Ok(("qa1330-quit-timings.txt", notes))
}

/// The end signals of [`Test::ChatSignals`], in their order.
const CHAT_SIGNALS: [(libc::c_int, &str); 3] = [
    (libc::SIGINT, "SIGINT"),
    (libc::SIGHUP, "SIGHUP"),
    (libc::SIGTERM, "SIGTERM"),
];

/// In the chat view, each of [`CHAT_SIGNALS`] quits a new app on the same store: status 0 within
/// [`EXIT_AFTER_SETUP`], no core dump and no process of the app left. Then one more app opens that store and connects.
fn chat_signals(
    sandbox: &Sandbox,
    lab: &MockLab,
    mock: &ChatServiceMock,
) -> SandboxResult<(&'static str, Vec<String>)> {
    become_subreaper()?;
    let mut notes = Vec::new();
    for (signal, name) in CHAT_SIGNALS {
        notes.push(one_chat_quit(
            sandbox,
            lab,
            mock,
            signal,
            &format!("{name} in the chat view"),
        )?);
    }
    one_chat_quit(
        sandbox,
        lab,
        mock,
        libc::SIGTERM,
        "SIGTERM to the app after the last end signal",
    )?;
    let line = "the app after the last end signal opened the same store and connected".to_owned();
    say(&line);
    notes.push(line);
    Ok(("qa1342-chat-signals.txt", notes))
}

/// A new app on the store, quit in the chat view by `signal`; its timing line. Each error starts with `label`.
fn one_chat_quit(
    sandbox: &Sandbox,
    lab: &MockLab,
    mock: &ChatServiceMock,
    signal: libc::c_int,
    label: &str,
) -> SandboxResult<String> {
    let ours = own_children();
    let mut a = AppUnderTest::start(sandbox, lab, mock, 0)?;
    let quit = quit_in_the_chat(&mut a, signal).map_err(|error| {
        format!(
            "{label}: {error}\n--- a: {}\n--- sandbox{}",
            a.running.fail(&"killed"),
            sandbox.logs()
        )
    })?;
    let (status, stderr) = a.running.finish(EXIT)?;
    let line = quit.exited(label, &ours, status, &stderr)?;
    say(&line);
    Ok(line)
}

/// An end signal sent in the chat view: when, and the app's descendants just before its exit.
struct ChatQuit {
    sent: Instant,
    /// The descendants of the app at its quit line, after `before_exit`.
    descendants: Descendants,
}

impl ChatQuit {
    /// The timing line, or the error when the app did not exit with status 0 within [`EXIT_AFTER_SETUP`], made a core
    /// dump or left a process. `ours` are this process's children before the app started: as the subreaper, this
    /// process gets each process that the app leaves, also a grandchild or a detached one.
    fn exited(&self, label: &str, ours: &[u32], status: ExitStatus, stderr: &str) -> SandboxResult<String> {
        let took = self.sent.elapsed();
        if status.core_dumped() || !status.success() {
            return Err(format!("{label}: exited {status}: {stderr}").into());
        }
        if took > EXIT_AFTER_SETUP {
            return Err(format!("{label}: exited {took:?} after the signal, not within {EXIT_AFTER_SETUP:?}").into());
        }
        let new: Vec<u32> = own_children().into_iter().filter(|pid| !ours.contains(pid)).collect();
        let left: Vec<u32> = new.iter().copied().filter(|&pid| alive(pid)).collect();
        if !left.is_empty() {
            return Err(format!("{label}: processes of the app left: {left:?}").into());
        }
        let ended = new.len();
        reap(&new);
        Ok(format!(
            "{label}: {status}, gone {took:?} after the signal; at its quit line {} descendants ({} children files \
             not read); after its exit none left, {ended} ended orphans reaped",
            self.descendants.pids.len(),
            self.descendants.unread
        ))
    }
}

/// The app connected, with the chat open.
fn opened_in_the_chat(a: &mut AppUnderTest) -> SandboxResult {
    a.trace.wait_for("status", "connected")?;
    a.trace.wait_for("chat", "opened")?;
    Ok(())
}

/// `signal` to the app in the chat view, and its quit line.
fn quit_in_the_chat(a: &mut AppUnderTest, signal: libc::c_int) -> SandboxResult<ChatQuit> {
    opened_in_the_chat(a)?;
    let pid = a.running.pid();
    let sent = send(pid, signal)?;
    a.running
        .line_where(EXIT, |line| line == "quit")
        .map_err(|error| format!("no quit line: {error:?}"))?;
    let descendants = descendants(pid);
    Ok(ChatQuit { sent, descendants })
}

/// This process gets the processes that its descendants leave when they end (`PR_SET_CHILD_SUBREAPER`).
fn become_subreaper() -> SandboxResult {
    // SAFETY: prctl(2) with PR_SET_CHILD_SUBREAPER only sets a flag of this process
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

/// The descendants of a process, and how many of their `children` files could not be read.
struct Descendants {
    pids: Vec<u32>,
    unread: usize,
}

/// All descendants of process `pid`, from the `children` file of each of their threads.
fn descendants(pid: u32) -> Descendants {
    let mut found = Descendants {
        pids: Vec::new(),
        unread: 0,
    };
    let mut next = vec![pid];
    while let Some(parent) = next.pop() {
        let (children, unread) = children(parent);
        found.unread += unread;
        next.extend(&children);
        found.pids.extend(children);
    }
    found
}

/// The child processes of each thread of process `pid`, and how many `children` files could not be read.
fn children(pid: u32) -> (Vec<u32>, usize) {
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else {
        return (Vec::new(), 1);
    };
    let mut pids = Vec::new();
    let mut unread = 0;
    for task in tasks {
        match task.and_then(|task| fs::read_to_string(task.path().join("children"))) {
            Ok(text) => pids.extend(text.split_whitespace().filter_map(|pid| pid.parse::<u32>().ok())),
            Err(_) => unread += 1,
        }
    }
    (pids, unread)
}

/// The child processes of this process.
fn own_children() -> Vec<u32> {
    children(std::process::id()).0
}

/// Waits for each of `pids`, the ended orphans that this process got as the subreaper.
fn reap(pids: &[u32]) {
    for &pid in pids {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            continue;
        };
        // SAFETY: waitpid(2) with WNOHANG only collects the status of a child of this process that has ended
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
    }
}

/// Process `pid` runs: it is there and not a zombie.
fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z')))
}

fn quit_name(ask: Ask, when: When) -> String {
    let ask = match ask {
        Ask::Tray => "tray Quit",
        Ask::Signal => "SIGTERM",
        Ask::TwoSignals => "two SIGTERMs",
        Ask::SignalAndHangUp => "SIGTERM and SIGHUP",
    };
    match when {
        When::InSetup(delay) => format!("{ask} {delay} ms into the GPU setup"),
        When::AfterSetup => format!("{ask} after the GPU setup"),
    }
}

/// The timing line of a quit, or the error when the app did not exit as [`expected`] says, or when the first quit
/// came after the setup had ended.
fn exited(run: usize, quit: &Quit, status: ExitStatus, stderr: &str) -> SandboxResult<String> {
    let took = quit.clicked.elapsed();
    let name = quit_name(quit.ask, quit.at);
    if status.core_dumped() {
        return Err(format!("{name}: a core dump, {status}: {stderr}").into());
    }
    let (ends, within) = expected(quit.ask, quit.at);
    if !ends(status) {
        return Err(format!("{name}: exited {status}: {stderr}").into());
    }
    if took > within {
        return Err(format!("{name}: exited {took:?} after the quit was asked, not within {within:?}").into());
    }
    let line = format!("{name} {}: {status}, gone {took:?} after it was asked", quit.when());
    say(&line);
    if run == 0 && quit.started && !quit.running && !skip_gpu() {
        return Err(format!(
            "{name}: the GPU setup had ended at the quit: the quit stopped no setup \
             (set {SKIP_GPU_ENV}=1 only on a host with no GPU)"
        )
        .into());
    }
    Ok(line)
}

/// The exit status a quit must give, and the longest time to it.
fn expected(ask: Ask, when: When) -> (fn(ExitStatus) -> bool, Duration) {
    match (ask, when) {
        (Ask::TwoSignals, _) => (|status| status.signal() == Some(libc::SIGTERM), KILLED),
        (_, When::AfterSetup) => (|status| status.success(), EXIT_AFTER_SETUP),
        (_, When::InSetup(_)) => (|status| status.success(), EXIT),
    }
}

/// When the quit was asked, in the GPU setup.
struct Quit {
    ask: Ask,
    at: When,
    /// The click, the signal, or the second signal of [`Ask::TwoSignals`].
    clicked: Instant,
    /// The setup's thread started; `false` only with [`SKIP_GPU_ENV`].
    started: bool,
    /// The setup's thread was still there when the quit came to `before_exit`.
    running: bool,
}

impl Quit {
    fn when(&self) -> String {
        match (self.started, self.running) {
            _ if self.ask == Ask::TwoSignals => "(the second signal ends the app before before_exit)".to_owned(),
            (false, _) => format!("after the self view came (no {SETUP_THREAD} thread, {SKIP_GPU_ENV}=1)"),
            (true, true) => "after the GPU setup started (it still ran at before_exit)".to_owned(),
            (true, false) => "after the GPU setup started (it had ended at before_exit)".to_owned(),
        }
    }
}

/// a in the test call with its camera on and blur; at `when` of the GPU setup (it waits `setup_start` for its
/// thread), the quit that `ask` says.
fn quit_during_the_setup(
    sandbox: &Sandbox,
    keys: &mut VirtualInput,
    a: &mut AppUnderTest,
    (ask, when): (Ask, When),
    setup_start: Duration,
) -> SandboxResult<Quit> {
    a.trace.wait_for("status", "connected")?;
    a.trace.wait_for("calling", "registered")?;
    trigger(sandbox, SETTINGS_TRIGGER, "calls")?;
    a.trace.wait_for("settings", "opened")?;
    trigger(sandbox, SETTINGS_TRIGGER, "test-call")?;
    a.in_call(&["test-call", "connected"])?;
    a.trace.wait_for("call-window", "opened")?;
    a.camera_asked(keys)?;
    let host = sandbox.bus().connect()?;
    let pid = a.running.pid();
    let name = format!("org.kde.StatusNotifierItem-{pid}-1");
    let menu = zbus::blocking::Proxy::new(&host, name.as_str(), MENU_PATH, "com.canonical.dbusmenu")?;
    a.self_view("shown")?;
    let setup = thread_starts(pid, SETUP_THREAD, setup_start);
    let started = setup.is_some();
    if !started && !skip_gpu() {
        return Err(format!(
            "no {SETUP_THREAD} thread within {setup_start:?} of the self view: a quit stops no GPU setup \
             (set {SKIP_GPU_ENV}=1 only on a host with no GPU)"
        )
        .into());
    }
    wait_until(when, setup.as_deref())?;
    let clicked = match ask {
        Ask::Tray => {
            let clicked = Instant::now();
            menu.call_method("Event", &(MENU_QUIT, "clicked", zbus::zvariant::Value::from(""), 0_u32))?;
            clicked
        }
        Ask::Signal => send(pid, libc::SIGTERM)?,
        Ask::TwoSignals => {
            send(pid, libc::SIGTERM)?;
            thread::sleep(SECOND_SIGNAL);
            send(pid, libc::SIGTERM)?
        }
        Ask::SignalAndHangUp => {
            let sent = send(pid, libc::SIGTERM)?;
            thread::sleep(SECOND_SIGNAL);
            send(pid, libc::SIGHUP)?;
            sent
        }
    };
    if ask == Ask::TwoSignals {
        return Ok(Quit {
            ask,
            at: when,
            clicked,
            started,
            running: started,
        });
    }
    let at_exit = a
        .running
        .line_where(EXIT, |line| line.starts_with(SETUP_AT_EXIT))
        .map_err(|error| format!("no {SETUP_AT_EXIT} line: {error:?}"))?;
    let running = setup.is_some_and(|task| {
        let tid = task.file_name().and_then(|tid| tid.to_str()).unwrap_or_default();
        at_exit.split_whitespace().skip(1).any(|left| left == tid)
    });
    a.running
        .line_where(EXIT, |line| line == "quit")
        .map_err(|error| format!("no quit line: {error:?}"))?;
    Ok(Quit {
        ask,
        at: when,
        clicked,
        started,
        running,
    })
}

/// Waits for `when` of the setup, whose thread is `setup`.
fn wait_until(when: When, setup: Option<&Path>) -> SandboxResult {
    match when {
        When::InSetup(delay) => thread::sleep(Duration::from_millis(delay)),
        When::AfterSetup => {
            let start = Instant::now();
            while setup.is_some_and(Path::exists) {
                if start.elapsed() > SETUP_END {
                    return Err(format!("the GPU setup did not end within {SETUP_END:?}").into());
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
    Ok(())
}

/// `signal` to the app; when it was sent.
fn send(pid: u32, signal: libc::c_int) -> SandboxResult<Instant> {
    let pid = libc::pid_t::try_from(pid)?;
    let sent = Instant::now();
    // SAFETY: kill(2) only sends a signal to the app that this test started and has not waited for
    if unsafe { libc::kill(pid, signal) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(sent)
}

fn skip_gpu() -> bool {
    std::env::var(SKIP_GPU_ENV).is_ok_and(|value| value == "1")
}

/// The `/proc` task dir of the first thread named `name` that process `pid` gets within `within`. Later threads
/// that the setup starts get its name too, so only this task tells if the setup itself still runs.
fn thread_starts(pid: u32, name: &str, within: Duration) -> Option<PathBuf> {
    let start = Instant::now();
    loop {
        if let Some(task) = find_thread(pid, name) {
            return Some(task);
        }
        if start.elapsed() >= within {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// The `/proc` task dir of a thread of process `pid` named `name` (at most 15 bytes, so that `comm` holds all of it).
fn find_thread(pid: u32, name: &str) -> Option<PathBuf> {
    fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|task| task.path())
        .find(|task| is_thread(task, name))
}

/// The TIDs of this process's threads named `name`.
fn own_threads(name: &str) -> Vec<String> {
    fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|task| task.path())
        .filter(|task| is_thread(task, name))
        .filter_map(|task| task.file_name()?.to_str().map(str::to_owned))
        .collect()
}

fn is_thread(task: &Path, name: &str) -> bool {
    fs::read_to_string(task.join("comm")).is_ok_and(|comm| comm.trim_end() == name)
}

fn trigger(sandbox: &Sandbox, name: &str, what: &str) -> SandboxResult {
    let staged = sandbox.path(&format!("{name}.staged"));
    fs::write(&staged, what)?;
    let path = sandbox.path(name);
    fs::rename(&staged, &path)?;
    let start = Instant::now();
    while path.exists() {
        if start.elapsed() > TRIGGER_READ {
            return Err(format!("the app didn't read the {name} trigger {what:?}").into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Where the child reaches the mock.
struct MockLab {
    origin: String,
    trouter: String,
    relay: String,
    dir: PathBuf,
}

/// The child app in its sandbox: its process and its trace.
struct AppUnderTest {
    running: Running,
    trace: TraceReader,
}

impl AppUnderTest {
    /// The app of run `run`, with its own store and settings.
    fn start(sandbox: &Sandbox, lab: &MockLab, mock: &ChatServiceMock, run: usize) -> SandboxResult<Self> {
        let dir = lab.dir.join(format!("a{run}"));
        fs::create_dir_all(&dir)?;
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let ic3 = mock.token(LAB_A).ok_or("the mock's token")?;
        let skype = mock.skypetoken(LAB_A).ok_or("the mock's skypetoken")?;
        let own = dir.to_string_lossy().into_owned();
        let child = sandbox.spawn_with_fds(
            &std::env::current_exe()?,
            &[],
            &[
                (CHILD_ENV, "a"),
                (TRACE_FD_ENV, &fd),
                (ORIGIN_ENV, &lab.origin),
                (TROUTER_ENV, &lab.trouter),
                (RELAY_ENV, &lab.relay),
                (IC3_ENV, &ic3),
                (SKYPE_ENV, &skype),
                (DIR_ENV, &own),
            ],
            &[writer.as_fd()],
        )?;
        drop(writer);
        let mut running = Running::new(child)?;
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
        Ok(Self {
            running,
            trace: TraceReader::start(reader),
        })
    }

    fn in_call(&mut self, kinds: &[&str]) -> SandboxResult<Value> {
        self.trace.next_where(&format!("in-call shown {kinds:?}"), |line| {
            line["view"] == "in-call"
                && line["change"] == "shown"
                && kinds
                    .iter()
                    .all(|kind| strings(line, "kinds").iter().any(|shown| shown == kind))
        })
    }

    /// Presses Ctrl+Shift+O until the app asks for the camera, at most [`KEY_TRIES`] times.
    fn camera_asked(&mut self, keys: &mut VirtualInput) -> SandboxResult {
        let (code, _) = keys.keymap().key_for('o').ok_or("not on the US keymap")?;
        for _ in 0..KEY_TRIES {
            keys.key_with(&[Modifier::Ctrl, Modifier::Shift], code)?;
            let asked = self.trace.next_within(KEY_HANDLED, "call asked camera", |line| {
                line["view"] == "call" && line["change"] == "asked" && strings(line, "kinds") == ["camera"]
            });
            if asked.is_ok() {
                return Ok(());
            }
            // a key pressed while the focus moves to the new call window can reach no window
            say("the camera key reached no window: pressed again");
        }
        Err(format!("the camera key reached no window in {KEY_TRIES} tries").into())
    }

    /// Waits for the self view's next `video-tile <change>` line.
    fn self_view(&mut self, change: &str) -> SandboxResult {
        self.trace.next_where(&format!("the self view {change}"), |line| {
            line["view"] == "video-tile" && line["change"] == change && strings(line, "kinds") == ["self"]
        })?;
        Ok(())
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
        self.next_within(WAIT, what, found)
    }

    fn next_within(&mut self, within: Duration, what: &str, found: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| {
                let told: Vec<_> = self.seen.iter().filter(|line| line["view"] != "video-tile").collect();
                format!("no trace line {what}; seen (but the video tiles) {told:?}")
            })?;
            let hit = found(&line);
            self.seen.push(line.clone());
            if hit {
                return Ok(line);
            }
        }
    }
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

// --- the child ---

/// The mock's made-up tokens; they never run out in a test.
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

/// a's engine on the mock, its calls' media on `devices`, relayed through the mock's TURN server.
fn engine(devices: Arc<dyn Devices + Send + Sync>, feed: VideoFeed, dir: &Path) -> SandboxResult<EngineHandle> {
    let tokens = Arc::new(Tokens {
        ic3: env(IC3_ENV)?,
        skypetoken: env(SKYPE_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let tracker = Arc::new(teams_call::Tracker::new(Mri::new(LAB_A)));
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
    let name = display_name("bot-a@lab.example.test").to_owned();
    let identity = Identity {
        mri: Mri::new(LAB_A),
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
    Ok(engine::start(Parts {
        calls: Some(CallParts::new(calling, identity, media)),
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(Client::new(http()?)),
        outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), name))
            .with_calls(Arc::clone(&tracker), teams_core::CallFloor::new()),
        push: Some(push),
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })?)
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let trace = teams_ui::ViewTrace::new(adopt_trace(env(TRACE_FD_ENV)?.parse()?)?);
    let dir = PathBuf::from(env(DIR_ENV)?);
    let pipewire = Arc::new(PipeWireDevices::connect(Reach::Sandbox)?);
    let devices: Arc<dyn Devices + Send + Sync> = pipewire.clone();
    let feed = VideoFeed::new();
    let engine = engine(Arc::clone(&devices), feed.clone(), &dir)?;
    let first = support::started(Alias::A, engine)?;
    let runner = support::runner(&dir)?;
    let settings = SettingsFile::new(dir.join("settings.toml"));
    let mut opened = Settings {
        selected_chat: Some(AB_CHAT.to_owned()),
        video_effect: VideoEffect::Blur,
        ..Settings::default()
    };
    opened.appearance.follow_system = false;
    opened.appearance.theme = teams_ui::theme::LIGHT_KEY;
    settings.save(&opened).map_err(|problem| format!("{problem:?}"))?;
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
            Ok(launched) => {
                // as the app's `main` does after the launch
                app::quit_on_end_signals(cx);
                settings_when_asked(launched.desktop, cx);
                say("ready");
            }
            Err(failed) => {
                *failed_in_app.lock().unwrap_or_else(PoisonError::into_inner) = Some(failed.error);
                app::quit_after(failed.stopped, cx);
            }
        }
    });
    say(&format!("{SETUP_AT_EXIT} {}", own_threads(SETUP_THREAD).join(" ")));
    // as the app's `main` does when its run ends
    teams_media::video::effects::before_exit();
    if let Some(error) = failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
        return Err(error.into());
    }
    say("quit");
    Ok(())
}

/// Each time the parent writes `name` in the sandbox dir: its text, given to `act` on the app's thread.
fn when_asked(name: &'static str, cx: &mut App, act: impl Fn(&str, &mut AsyncApp) + 'static) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let trigger = PathBuf::from(dir).join(name);
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(asked) = fs::read_to_string(&trigger) else {
                continue;
            };
            let _ = fs::remove_file(&trigger);
            act(&asked, cx);
        }
    })
    .detach();
}

/// The shell shows the settings' Calls page, or its settings view's "Make a test call" is pressed.
fn settings_when_asked(desktop: gpui::Entity<Desktop>, cx: &mut App) {
    when_asked(SETTINGS_TRIGGER, cx, move |asked, cx| {
        let Some(window) = cx.update(|cx| desktop.read(cx).window()) else {
            say("no window");
            return;
        };
        let _ = window.update(cx, |kit, window, cx| {
            let Some(shell) = kit
                .view()
                .clone()
                .downcast::<Root>()
                .ok()
                .and_then(|root| root.read(cx).shell_in(cx).cloned())
            else {
                return;
            };
            let view = shell.read(cx).settings_view().clone();
            match asked {
                "calls" => shell.update(cx, |shell, cx| shell.open_settings_page(Page::Calls, window, cx)),
                "test-call" => view.update(cx, SettingsView::make_test_call),
                _ => say("an unknown settings ask"),
            }
        });
    });
}
