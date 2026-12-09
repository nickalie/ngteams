//! A copy of several messages as a user makes it in the app's window in the UI sandbox (`harness = false`: GPUI runs
//! on the process's main thread). It is the QA test of task 1192 ("only messages itself are copied, without author and
//! timestamp") and of task 1204 (the rest of Teams' copy: [`rest`]). Each message of a copy is its header, its lines
//! and a line of one space, and each header time is in Teams' words for the app's locale.
//!
//! The parent runs the mock (`teams-mock`) with made-up messages and runs a's app as a child in the sandbox. For each
//! case the child finds where a drag starts and ends in the laid-out messages, and the parent drags there with the
//! sandbox's pointer, presses Ctrl+C on its keyboard and reads the clipboard's text and HTML back over Wayland.
//!
//! - **A 1:1 chat**: b's message with `<`, `&`, quotes, an https link and a `javascript:` link; a's own reply that
//!   quotes it; b's message with a file; b's message with reactions. Then the same copy on the 24-hour clock.
//! - **A selection inside one message** copies only its text.
//! - **A group chat**, **a channel's posts** (a post with a subject and replies) and **a thread** (a post and its
//!   replies).
//! - **Select all** (Ctrl+A) in the message list, then Ctrl+C.
//!
//! Every name, id and text is made up, and all messages are from earlier days (the mock's clock), except one of the
//! times chat from today. Screenshots are kept under `target/ui-shots/qa1192-*.png`; `QA1192_EVIDENCE` names a
//! directory that gets a copy of each, each copy and the results. Without weston 15, niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, future, thread};

use chrono::{DateTime, SecondsFormat};
use gpui::{App, AppContext as _, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use ngteams::app::{self, Launch};
#[path = "qa_copy_messages_rest.rs"]
mod rest;
#[path = "../window.rs"]
mod support;
use rest::{LOCALES, locale, teams_time};
use serde_json::{Value, json};
use support::{Alias, display_name};
use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal};
use teams_auth::token::TokenError;
use teams_core::Outbox;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
use teams_mock::{
    AB_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, MIDDLE_TIER_BASE, PRESENCE_BASE,
    PROVISIONING_BASE, TEAM_CHANNEL, TrouterMock, USER_PROFILE_BASE,
};
use teams_proto::{Author, Client as ChatClient, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::chat_view::{Body, ChatView, Item};
use teams_ui::clock::HourCycle;
use teams_ui::rich_text::Block;
use teams_ui::selection::Spot;
use teams_ui::settings::TimeFormat;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA1192_CHILD";
const ORIGIN_ENV: &str = "QA1192_ORIGIN";
const TROUTER_ENV: &str = "QA1192_TROUTER";
const TOKEN_ENV: &str = "QA1192_TOKEN";
const DIR_ENV: &str = "QA1192_DIR";
const EVIDENCE_ENV: &str = "QA1192_EVIDENCE";
/// The file the parent writes each question to.
const ASK: &str = "qa1192-ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(900);
/// A pause after each key or click, as a hand makes it.
const STEP: Duration = Duration::from_millis(120);
/// niri with no gaps, borders or hot corners: the window fills the screen from its top left.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
/// Tall enough for the 35 short messages of the long chat at once.
const SCREEN: (u32, u32) = (1280, 2000);
/// The left button's evdev code.
const BUTTON_LEFT: u32 = 0x110;
/// What the clipboard holds before each copy, so a copy that put nothing there shows.
const MARKER: &str = "qa1192 clipboard before the copy";
const PLAIN: &str = "text/plain;charset=utf-8";
const HTML: &str = "text/html";

const OWN_NAME: &str = "Lab A";
const B_NAME: &str = "Lab B";
const C_NAME: &str = "Lab C";
const FIRST_TEXT: &str = "Ask Bee <dev> & \"ops\" it's about the plan and this made-up trick today";
const FIRST_HTML: &str = "<p>Ask Bee &lt;dev&gt; &amp; \"ops\" it's about <a href=\"https://example.com/plan\">the \
                          plan</a> and <a href=\"javascript:alert(1)\">this made-up trick</a> today</p>";
const FILE_NAME: &str = "made-up-plan.pdf";

/// What the walk saw wrong that does not stop it: each is said at the end, and the test fails.
static FINDINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What the walk checked and found right, for the results file.
static PASSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn main() -> ExitCode {
    let result = match std::env::var(CHILD_ENV) {
        Ok(_) => child(),
        Err(_) => parent(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_copy_messages_window: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Notes a step on stderr with the time since the process started.
fn step(what: &str) {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(Instant::now);
    eprintln!("[{:>7.2}s] {what}", start.elapsed().as_secs_f64());
}

/// Notes `finding` unless `ok`; else counts `what` as passed.
fn check(what: &str, ok: bool, finding: impl FnOnce() -> String) {
    if ok {
        step(&format!("pass: {what}"));
        PASSED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(what.to_owned());
    } else {
        let finding = format!("{what}: {}", finding());
        step(&format!("FINDING: {finding}"));
        FINDINGS.lock().unwrap_or_else(PoisonError::into_inner).push(finding);
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn evidence_dir() -> Option<PathBuf> {
    std::env::var_os(EVIDENCE_ENV).map(PathBuf::from)
}

/// Where the screenshots are kept: `target/ui-shots/`, never committed.
fn shots_dir() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Writes `text` as `name` in the evidence dir, if any.
fn save(name: &str, text: &str) -> SandboxResult {
    if let Some(dir) = evidence_dir() {
        let dir = dir.join("copies");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(name), text)?;
    }
    Ok(())
}

// --- what was seeded, and what its copy must hold ---

/// A message put on the mock, and what a copy over several messages must give for it.
#[derive(Clone, Debug)]
struct Seeded {
    id: String,
    /// Its `originalarrivaltime` in ms, the time its header shows.
    time: i64,
    name: &'static str,
    subject: Option<&'static str>,
    /// A reply's quote: its sender's name and what it quotes.
    quote: Option<(&'static str, &'static str)>,
    text: &'static str,
    reactions: Option<&'static str>,
    file: Option<&'static str>,
}

impl Seeded {
    fn new(Placed { id, arrival }: Placed, name: &'static str, text: &'static str) -> Self {
        Self {
            id,
            time: arrival,
            name,
            subject: None,
            quote: None,
            text,
            reactions: None,
            file: None,
        }
    }

    /// Its `[<time>] <name>` line on clock `cycle`, its time in Teams' words for the app's locale ([`teams_time`]).
    fn header(&self, cycle: HourCycle) -> String {
        format!("[{}] {}", teams_time(self.time, locale(), cycle), self.name)
    }

    /// Its lines in the plain text of a copy over several messages.
    fn plain(&self, cycle: HourCycle) -> String {
        let mut lines = vec![self.header(cycle)];
        lines.extend(self.subject.map(str::to_owned));
        if let Some((name, quoted)) = self.quote {
            lines.push(name.to_owned());
            lines.push(quoted.to_owned());
        }
        lines.push(self.text.to_owned());
        lines.extend(self.reactions.map(str::to_owned));
        lines.extend(self.file.map(str::to_owned));
        lines.join("\n")
    }
}

/// The plain text a copy of `messages` whole must be: each message's lines, then a line of one space.
fn expected(messages: &[&Seeded], cycle: HourCycle) -> String {
    joined(messages.iter().map(|message| message.plain(cycle)))
}

/// Each block's lines, then a line of one space (the `&nbsp;` of Teams' copy).
fn joined(blocks: impl Iterator<Item = String>) -> String {
    blocks.map(|block| format!("{block}\n ")).collect::<Vec<_>>().join("\n")
}

/// A file as the service puts it in a message's `properties.files`.
fn file_property() -> String {
    let base = "https://contoso-my.sharepoint.com/personal/made_up_user_contoso_test/";
    let object = format!("{base}Documents/Microsoft Teams Chat Files/{FILE_NAME}");
    let id = "00000000-0000-4000-8000-0000000001f1";
    json!([{
        "itemid": id, "fileName": FILE_NAME, "fileType": "pdf",
        "fileInfo": {
            "itemId": null, "fileUrl": object, "siteUrl": base, "serverRelativeUrl": "",
            "shareUrl": "https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUpShareLink1192",
            "shareId": "00000000-0000-4000-8000-0000000001f2",
        },
        "fileChicletState": {"serviceName": "p2p", "state": "active"},
        "@type": "http://schema.skype.com/File", "version": 2, "id": id, "baseUrl": base, "objectUrl": object,
        "openUrl": null, "type": "pdf", "title": FILE_NAME, "state": "active", "chicletBreadcrumbs": null,
        "providerData": "", "botFileProperties": {}, "isUploadError": null, "progressComplete": null,
        "permissionScope": "Anyone", "filePreview": {"previewUrl": "", "previewHeight": 0, "previewWidth": 0},
    }])
    .to_string()
}

fn given(mri: &str, time: i64) -> Value {
    json!({"mri": mri, "time": time, "value": time.to_string()})
}

/// A reply's quote of message `id` of b's, then `text`.
fn reply_html(id: &str, quoted: &str, text: &str) -> String {
    format!(
        "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{id}\">\
         <strong itemprop=\"mri\" itemid=\"{LAB_B}\">{B_NAME}</strong>\
         <span itemprop=\"time\" itemid=\"{id}\"></span>\
         <p itemprop=\"preview\">{quoted}</p></blockquote><p>{text}</p>"
    )
}

// --- the service ---

struct Service {
    mock: ChatServiceMock,
    trouter: TrouterMock,
    one_to_one: Vec<Seeded>,
    group: (String, Vec<Seeded>),
    /// The first post, its replies, and the second post.
    posts: Vec<Seeded>,
    replies: Vec<Seeded>,
    /// The chats of task 1204's flows.
    seeds: rest::Seeds,
}

/// The time between two seeded messages, so that each copy header shows a different time.
const SPACING_MS: i64 = 7 * 60_000;

/// The count of messages seeded so far.
static SEEDED: AtomicI64 = AtomicI64::new(0);

/// A message put on the mock: its id and its arrival time in ms.
struct Placed {
    id: String,
    arrival: i64,
}

fn iso(ms: i64) -> Value {
    DateTime::from_timestamp_millis(ms).map_or(Value::Null, |time| {
        time.to_rfc3339_opts(SecondsFormat::Millis, true).into()
    })
}

/// Puts a message of `from`'s in `conversation` with `properties`, each one some minutes after the one before.
fn put(
    mock: &ChatServiceMock,
    conversation: &str,
    (from, name): (&str, &str),
    html: &str,
    properties: Value,
) -> SandboxResult<Placed> {
    let mut arrival = 0;
    let id = mock
        .add_message_with(conversation, (from, name), "RichText/Html", html, |message| {
            let id = message["id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                .unwrap_or_default();
            arrival = id + (SEEDED.fetch_add(1, Ordering::Relaxed) + 1) * SPACING_MS;
            message["originalarrivaltime"] = iso(arrival);
            // A compose time in another minute: a header that showed it instead fails the check.
            message["composetime"] = iso(arrival - 3 * 60_000);
            message["properties"] = properties;
        })
        .ok_or_else(|| format!("no conversation {conversation} on the mock"))?;
    Ok(Placed { id, arrival })
}

impl Service {
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<Self> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        let one_to_one = Self::one_to_one(&mock)?;
        let group = Self::group(&mock)?;
        let (posts, replies) = Self::channel(&mock)?;
        let seeds = rest::seed(&mock)?;
        let _ = mock.take_events(LAB_A);
        Ok(Self {
            mock,
            trouter,
            one_to_one,
            group,
            posts,
            replies,
            seeds,
        })
    }

    /// b's message with escapes and links, a's reply to it, b's message with a file, b's with reactions.
    fn one_to_one(mock: &ChatServiceMock) -> SandboxResult<Vec<Seeded>> {
        let first = put(mock, AB_CHAT, (LAB_B, B_NAME), FIRST_HTML, json!({}))?;
        let reply = put(
            mock,
            AB_CHAT,
            (LAB_A, OWN_NAME),
            &reply_html(&first.id, "Ask Bee", "Thanks, noted"),
            json!({}),
        )?;
        let filed = put(
            mock,
            AB_CHAT,
            (LAB_B, B_NAME),
            "<p>The made-up plan file</p>",
            json!({"files": file_property()}),
        )?;
        let at = filed.arrival;
        let reacted = put(
            mock,
            AB_CHAT,
            (LAB_B, B_NAME),
            "<p>Last one from the made-up <b>review</b></p>",
            json!({"emotions": [
                {"key": "like", "users": [given(LAB_B, at + 10), given(LAB_A, at + 30)]},
                {"key": "heart", "users": [given(LAB_A, at + 20)]},
            ]}),
        )?;
        Ok(vec![
            Seeded::new(first, B_NAME, FIRST_TEXT),
            Seeded {
                quote: Some((B_NAME, "Ask Bee")),
                ..Seeded::new(reply, OWN_NAME, "Thanks, noted")
            },
            Seeded {
                file: Some(FILE_NAME),
                ..Seeded::new(filed, B_NAME, "The made-up plan file")
            },
            Seeded {
                reactions: Some("like 2 heart 1"),
                ..Seeded::new(reacted, B_NAME, "Last one from the made-up review")
            },
        ])
    }

    fn group(mock: &ChatServiceMock) -> SandboxResult<(String, Vec<Seeded>)> {
        let id = mock
            .add_group("Made-up copy group", &[LAB_A, LAB_B, LAB_C])
            .ok_or("no group made")?;
        let texts: [(&str, &'static str, &'static str); 4] = [
            (LAB_B, B_NAME, "Morning all, the made-up standup moves to ten"),
            (LAB_C, C_NAME, "Fine by me, see you then"),
            (LAB_A, OWN_NAME, "Works for me too"),
            (LAB_C, C_NAME, "I will bring the made-up notes along"),
        ];
        let mut seeded = Vec::new();
        for (from, name, text) in texts {
            let message = put(mock, &id, (from, name), &format!("<p>{text}</p>"), json!({}))?;
            seeded.push(Seeded::new(message, name, text));
        }
        Ok((id, seeded))
    }

    /// b's post with a subject, c's and a's replies to it, then c's post.
    fn channel(mock: &ChatServiceMock) -> SandboxResult<(Vec<Seeded>, Vec<Seeded>)> {
        let subject = "Made-up launch notes";
        let post = put(
            mock,
            TEAM_CHANNEL,
            (LAB_B, B_NAME),
            "<p>The made-up launch is on Friday this week</p>",
            json!({"subject": subject}),
        )?;
        let thread = format!("{TEAM_CHANNEL};messageid={}", post.id);
        let first_reply = put(
            mock,
            &thread,
            (LAB_C, C_NAME),
            "<p>Great, I will tell the made-up crew</p>",
            json!({}),
        )?;
        let own_reply = put(
            mock,
            &thread,
            (LAB_A, OWN_NAME),
            "<p>I can help with the made-up checks</p>",
            json!({}),
        )?;
        let second = put(
            mock,
            TEAM_CHANNEL,
            (LAB_C, C_NAME),
            "<p>Second made-up post about the budget</p>",
            json!({}),
        )?;
        let posts = vec![
            Seeded {
                subject: Some(subject),
                ..Seeded::new(post, B_NAME, "The made-up launch is on Friday this week")
            },
            Seeded::new(second, C_NAME, "Second made-up post about the budget"),
        ];
        let replies = vec![
            Seeded::new(first_reply, C_NAME, "Great, I will tell the made-up crew"),
            Seeded::new(own_reply, OWN_NAME, "I can help with the made-up checks"),
        ];
        Ok((posts, replies))
    }

    /// The child's environment, with `LANG` the app's locale ([`locale`]).
    fn env(&self) -> Vec<(&'static str, String)> {
        vec![
            (ORIGIN_ENV, self.mock.origin()),
            (TROUTER_ENV, self.trouter.origin().to_owned()),
            (TOKEN_ENV, self.mock.token(LAB_A).unwrap_or_default()),
            ("LANG", locale().to_owned()),
        ]
    }
}

// --- the app in the sandbox ---

/// The app running in the sandbox: its process, its directory and the user's keys and pointer.
struct AppRun {
    running: Running,
    dir: PathBuf,
    input: VirtualInput,
    asked: u32,
}

impl AppRun {
    fn launch(sandbox: &Sandbox, env: &[(&'static str, String)], dir: &Path) -> SandboxResult<Self> {
        let dir_text = dir.to_string_lossy().into_owned();
        let mut vars: Vec<(&str, &str)> = vec![(CHILD_ENV, "app"), (DIR_ENV, &dir_text)];
        vars.extend(env.iter().map(|(name, value)| (*name, value.as_str())));
        // The sandbox clears the environment; the expected headers use this process's zone.
        let zone = std::env::var("TZ").ok();
        vars.extend(zone.as_deref().map(|zone| ("TZ", zone)));
        let child = sandbox.spawn(&std::env::current_exe()?, &[], &vars)?;
        let running = Running::new(child)?;
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| format!("no ready line: {error:?}"))?;
        let mut run = Self {
            running,
            dir: dir.to_owned(),
            input: sandbox.input()?,
            asked: 0,
        };
        run.park()?;
        Ok(run)
    }

    /// Asks the child `verb`; its answer.
    fn question(&mut self, verb: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.dir.join(format!("{ASK}.staged"));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.dir.join(ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
    }

    fn json(&mut self, verb: &str) -> SandboxResult<Value> {
        let answer = self.question(verb)?;
        serde_json::from_str(&answer).map_err(|error| format!("{verb} {answer}: {error}").into())
    }

    /// Waits up to [`WAIT`] for an answer to `verb` that `wanted` takes, named `what` in the error.
    fn until(&mut self, verb: &str, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let start = Instant::now();
        loop {
            let state = self.json(verb)?;
            if wanted(&state) {
                return Ok(state);
            }
            if start.elapsed() > WAIT {
                return Err(format!("{what}: never came; last {state}").into());
            }
            thread::sleep(POLL);
        }
    }

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(640, 12)
    }

    fn press(&mut self, spec: &str) -> SandboxResult {
        let (modifiers, key) =
            ui_sandbox::input::parse_key(spec, self.input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
        self.input.key_with(&modifiers, key)?;
        thread::sleep(STEP);
        Ok(())
    }

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, BUTTON_LEFT)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// A drag with the left button from `from` to `to`, in steps, as a hand does it.
    fn drag(&mut self, from: (u32, u32), to: (u32, u32)) -> SandboxResult {
        self.input.move_to(from.0, from.1)?;
        thread::sleep(STEP);
        self.input.button_down(BUTTON_LEFT)?;
        thread::sleep(STEP);
        for part in 1..=8_i64 {
            let along = |start: u32, end: u32| {
                let (start, end) = (i64::from(start), i64::from(end));
                u32::try_from(start + (end - start) * part / 8).unwrap_or(0)
            };
            self.input.move_to(along(from.0, to.0), along(from.1, to.1))?;
            thread::sleep(Duration::from_millis(30));
        }
        self.input.button_up(BUTTON_LEFT)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// A screenshot as `qa1192-<name>.png` with the pointer where it is, under `target/ui-shots/` and the evidence
    /// dir.
    fn shot(sandbox: &Sandbox, name: &str) -> SandboxResult<PathBuf> {
        let file = format!("qa1192-{name}.png");
        let png = sandbox.screenshot(&file, false)?;
        let kept = shots_dir()?.join(&file);
        fs::copy(&png, &kept)?;
        if let Some(dir) = evidence_dir() {
            let dir = dir.join("shots");
            fs::create_dir_all(&dir)?;
            fs::copy(&png, dir.join(&file))?;
        }
        Ok(kept)
    }

    fn fail(&mut self, sandbox: &Sandbox, error: &dyn std::fmt::Display) -> Box<dyn std::error::Error> {
        let _ = self.park();
        let shot = Self::shot(sandbox, "failed-run").map_or_else(|_| String::new(), |path| path.display().to_string());
        self.running.fail(&format!("{error} (last screen: {shot})"))
    }

    fn quit(mut self) -> SandboxResult {
        self.asked += 1;
        let staged = self.dir.join(format!("{ASK}.staged"));
        fs::write(&staged, format!("{} quit", self.asked))?;
        fs::rename(&staged, self.dir.join(ASK))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        if !status.success() {
            return Err(format!("the app exited {status}: {stderr}").into());
        }
        Ok(())
    }
}

// --- the parent ---

fn parent() -> SandboxResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: NIRI_CONFIG,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("ngteams copy of several messages", &options)? else {
        return Ok(());
    };
    let service = Service::start(&runtime)?;
    let dir = tempfile::tempdir()?;
    let mut run = AppRun::launch(&sandbox, &service.env(), dir.path())?;
    let outcome = Walk {
        run: &mut run,
        sandbox: &sandbox,
        service: &service,
    }
    .all();
    if let Err(error) = outcome {
        return Err(format!("{}{}", run.fail(&sandbox, &*error), sandbox.logs()).into());
    }
    run.quit()?;
    for name in &LOCALES[1..] {
        rest::set_locale(name);
        let dir = tempfile::tempdir()?;
        let mut run = AppRun::launch(&sandbox, &service.env(), dir.path())?;
        let outcome = Walk {
            run: &mut run,
            sandbox: &sandbox,
            service: &service,
        }
        .times();
        if let Err(error) = outcome {
            return Err(format!("{}{}", run.fail(&sandbox, &*error), sandbox.logs()).into());
        }
        run.quit()?;
    }
    summary()
}

/// Says what passed and what not; an error when anything did not.
fn summary() -> SandboxResult {
    let passed = std::mem::take(&mut *PASSED.lock().unwrap_or_else(PoisonError::into_inner));
    let findings = std::mem::take(&mut *FINDINGS.lock().unwrap_or_else(PoisonError::into_inner));
    let mut summary = String::new();
    for what in &passed {
        let _ = writeln!(summary, "pass {what}");
    }
    for what in &findings {
        let _ = writeln!(summary, "FAIL {what}");
    }
    let _ = writeln!(summary, "{} passed, {} failed", passed.len(), findings.len());
    say(&summary);
    if let Some(dir) = evidence_dir() {
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("results.txt"), &summary)?;
    }
    if !findings.is_empty() {
        return Err(format!("the walk ended with findings:\n- {}", findings.join("\n- ")).into());
    }
    say("ngteams copy of several messages: ok");
    Ok(())
}

/// A point on the screen from the child's answer.
fn point(value: &Value) -> Option<(u32, u32)> {
    let coordinate = |index: usize| {
        value
            .get(index)
            .and_then(Value::as_f64)
            .and_then(|at| format!("{at:.0}").parse().ok())
    };
    Some((coordinate(0)?, coordinate(1)?))
}

/// A copy's two forms.
struct Copy {
    plain: String,
    html: String,
}

struct Walk<'a> {
    run: &'a mut AppRun,
    sandbox: &'a Sandbox,
    service: &'a Service,
}

impl Walk<'_> {
    fn all(&mut self) -> SandboxResult {
        self.clock(TimeFormat::Twelve)?;
        self.one_to_one()?;
        self.inside_one()?;
        self.clock(TimeFormat::TwentyFour)?;
        self.one_to_one_24()?;
        self.clock(TimeFormat::Twelve)?;
        self.group()?;
        self.channel()?;
        self.thread()?;
        self.rest()?;
        self.select_all()
    }

    fn clock(&mut self, format: TimeFormat) -> SandboxResult {
        let verb = match format {
            TimeFormat::TwentyFour => "clock 24",
            _ => "clock 12",
        };
        let answer = self.run.question(verb)?;
        if answer != "ok" {
            return Err(format!("{verb}: {answer}").into());
        }
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Opens chat `id`; once message `last` shows.
    fn open_chat(&mut self, id: &str, last: &str) -> SandboxResult {
        let answer = self.run.question(&format!("open-chat {id}"))?;
        if answer != "ok" {
            return Err(format!("open {id}: {answer}").into());
        }
        self.run
            .until("items chat", &format!("chat {id} with {last}"), |state| {
                state
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| item["id"] == last))
            })?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Where a drag from inside message `first` to inside message `last` starts and ends; the wheel scrolls the list
    /// up while `first` is not shown and down while `last` is not.
    fn drag_places(
        &mut self,
        view: &str,
        (first, last): (&str, &str),
        up: bool,
        name: &str,
    ) -> SandboxResult<((u32, u32), (u32, u32))> {
        let mut found = Value::Null;
        let verb = if up { "find-up" } else { "find" };
        // a message's hover bar under the pointer would hide the text that the search looks for
        self.run.park()?;
        thread::sleep(STEP);
        for _ in 0..16 {
            found = self.run.json(&format!("{verb} {view} {first} {last}"))?;
            match (point(&found["press"]), point(&found["release"])) {
                (Some(press), Some(release)) => return Ok((press, release)),
                (press, _) => {
                    let area = self.run.json(&format!("area {view}"))?;
                    let Some((x, y)) = point(&area["empty"]) else {
                        break;
                    };
                    let down = press.is_some() != up;
                    self.run.input.scroll(x, y + 200, if down { 2 } else { -5 })?;
                    thread::sleep(SETTLE);
                }
            }
        }
        Err(format!("{name}: no drag found from {first} to {last}: {found}").into())
    }

    /// Drags in `view` from inside message `first` to inside message `last` (both inside `first` when they are the
    /// same), then presses Ctrl+C; what the clipboard holds, saved as `name`.
    fn copy(&mut self, view: &str, first: &str, last: &str, name: &str) -> SandboxResult<Copy> {
        self.copy_drag(view, (first, last), false, name)
    }

    /// As [`Self::copy`]; with `up`, the drag starts in `first` and goes up into `last`, above it.
    fn copy_drag(&mut self, view: &str, (first, last): (&str, &str), up: bool, name: &str) -> SandboxResult<Copy> {
        let (press, release) = self.drag_places(view, (first, last), up, name)?;
        step(&format!("{name}: drag {press:?} -> {release:?}"));
        self.sandbox
            .set_clipboard(vec![(PLAIN.to_owned(), MARKER.as_bytes().to_vec())])?;
        thread::sleep(STEP);
        self.run.drag(press, release)?;
        let selected = self.run.json(&format!("selection {view}"))?;
        save(&format!("{name}.selection.json"), &selected.to_string())?;
        if first == last {
            check(
                &format!("{name}: a drag inside one message stays as dragged after the button goes up"),
                selected["from"] == first && selected["to"] == first && selected["whole"] == false,
                || format!("the selection is {selected}"),
            );
        } else if !up && !name.starts_with("many") {
            check(
                &format!("{name}: on mouse-up the hand's drag takes {first} to {last} whole"),
                selected["from"] == first && selected["to"] == last && selected["whole"] == true,
                || format!("the selection is {selected}"),
            );
        }
        self.run.press("ctrl+c")?;
        let read = || -> Option<Copy> {
            let offers = self.sandbox.read_clipboard().ok()?;
            let form = |kind: &str| {
                offers
                    .iter()
                    .find(|(offered, _)| offered == kind)
                    .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
            };
            let plain = form(PLAIN)?;
            (plain != MARKER).then(|| Copy {
                plain,
                html: form(HTML).unwrap_or_default(),
            })
        };
        let copy = wait_until(Duration::from_secs(5), read).unwrap_or(Copy {
            plain: MARKER.to_owned(),
            html: String::new(),
        });
        save(&format!("{name}.txt"), &copy.plain)?;
        save(&format!("{name}.html"), &copy.html)?;
        // niri puts a screenshot on its clipboard, so the shot comes after the read
        AppRun::shot(self.sandbox, name)?;
        Ok(copy)
    }

    fn one_to_one(&mut self) -> SandboxResult {
        let seeded = &self.service.one_to_one;
        let (first, last) = (seeded[0].id.clone(), seeded[3].id.clone());
        self.open_chat(AB_CHAT, &last)?;
        let copy = self.copy("chat", &first, &last, "one-to-one-12h")?;
        let wanted = expected(&seeded.iter().collect::<Vec<_>>(), HourCycle::Twelve);
        check(
            "1:1: each message whole after its [time] name, the own reply, its quote, the file and the reactions",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        Self::html_checks(&copy, seeded, HourCycle::Twelve);
        Ok(())
    }

    /// What the HTML of the 1:1 copy must and must not hold.
    fn html_checks(copy: &Copy, seeded: &[Seeded], cycle: HourCycle) {
        let html = &copy.html;
        check("1:1: the copy offers text/html", !html.is_empty(), || {
            "no HTML".to_owned()
        });
        for message in seeded {
            let header = format!("<p>{}</p>", message.header(cycle));
            check(
                &format!("1:1 HTML: the header of {}", message.id),
                html.contains(&header),
                || format!("no {header} in {html}"),
            );
        }
        for (what, wanted) in [
            ("escapes <, > and &", "Ask Bee &lt;dev&gt; &amp; "),
            ("escapes the double quotes", "&quot;ops&quot;"),
            ("escapes the apostrophe", "it&#39;s"),
            (
                "keeps the https link",
                "<a href=\"https://example.com/plan\">the plan</a>",
            ),
            (
                "keeps the javascript link's text as text",
                " and this made-up trick today",
            ),
            ("names the quote's sender", "<strong>Lab B</strong>"),
            ("keeps the bold", "<b>review</b>"),
            ("has the reactions", "<p>like 2 heart 1</p>"),
            ("has the file's name", FILE_NAME),
            ("starts with Teams' wrapper", "<span data-teams=\"true\">"),
        ] {
            check(&format!("1:1 HTML {what}"), html.contains(wanted), || {
                format!("no {wanted:?} in {html}")
            });
        }
        check(
            "1:1 HTML has no javascript: link",
            !html.to_ascii_lowercase().contains("javascript"),
            || format!("javascript in {html}"),
        );
        check(
            "1:1 HTML has no raw < or quote from the text",
            !html.contains("<dev>") && !html.contains("\"ops\""),
            || format!("raw text in {html}"),
        );
    }

    fn inside_one(&mut self) -> SandboxResult {
        let first = self.service.one_to_one[0].id.clone();
        let copy = self.copy("chat", &first, &first, "inside-one")?;
        check(
            "inside one message: only the selected text, no header",
            !copy.plain.is_empty()
                && copy.plain != MARKER
                && FIRST_TEXT.contains(copy.plain.as_str())
                && copy.plain.len() < FIRST_TEXT.len(),
            || format!("the plain text is {:?}", copy.plain),
        );
        check(
            "inside one message: the HTML has no header",
            copy.html.starts_with("<span data-teams=\"true\"><p>")
                && !copy.html.contains('[')
                && !copy.html.contains(B_NAME),
            || format!("the HTML is {}", copy.html),
        );
        Ok(())
    }

    fn one_to_one_24(&mut self) -> SandboxResult {
        let seeded = &self.service.one_to_one;
        let (first, last) = (seeded[0].id.clone(), seeded[3].id.clone());
        let copy = self.copy("chat", &first, &last, "one-to-one-24h")?;
        let wanted = expected(&seeded.iter().collect::<Vec<_>>(), HourCycle::TwentyFour);
        check(
            "1:1 on the 24-hour clock: the headers follow the setting",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        check(
            "1:1 on the 24-hour clock: no AM or PM",
            !copy.plain.contains(" AM]") && !copy.plain.contains(" PM]"),
            || copy.plain.clone(),
        );
        Ok(())
    }

    fn group(&mut self) -> SandboxResult {
        let (id, seeded) = &self.service.group;
        let (first, last) = (seeded[0].id.clone(), seeded[3].id.clone());
        self.open_chat(id, &last)?;
        let copy = self.copy("chat", &first, &last, "group")?;
        let wanted = expected(&seeded.iter().collect::<Vec<_>>(), HourCycle::Twelve);
        check(
            "group chat: each message whole after its [time] name, own included",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        Ok(())
    }

    fn channel(&mut self) -> SandboxResult {
        let answer = self.run.question(&format!("open-channel {TEAM_CHANNEL}"))?;
        if answer != "ok" {
            return Err(format!("open the channel: {answer}").into());
        }
        let (first, last) = (self.service.posts[0].id.clone(), self.service.posts[1].id.clone());
        let items = self.run.until("items posts", "the channel's posts", |state| {
            state
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == last))
        })?;
        save("channel.items.json", &items.to_string())?;
        thread::sleep(SETTLE);
        let copy = self.copy("posts", &first, &last, "channel")?;
        // the replies the posts' list shows between the posts are copied too, in their order there
        let shown: Vec<&Seeded> = items
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                self.service
                    .posts
                    .iter()
                    .chain(&self.service.replies)
                    .find(|seeded| item["id"] == seeded.id.as_str())
            })
            .collect();
        let wanted = expected(&shown, HourCycle::Twelve);
        check(
            "channel: each post whole after its [time] name, with its subject",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        check(
            "channel HTML: the subject in bold",
            copy.html.contains("<p><b>Made-up launch notes</b></p>"),
            || copy.html.clone(),
        );
        Ok(())
    }

    fn thread(&mut self) -> SandboxResult {
        let post = self.service.posts[0].clone();
        let last = self.service.replies[1].id.clone();
        let answer = self.run.question(&format!("open-thread {}", post.id))?;
        if answer != "ok" {
            return Err(format!("open the thread: {answer}").into());
        }
        let items = self.run.until("items thread", "the thread's replies", |state| {
            state
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == last))
        })?;
        save("thread.items.json", &items.to_string())?;
        thread::sleep(SETTLE);
        let copy = self.copy("thread", &post.id, &last, "thread")?;
        let mut all = vec![&post];
        all.extend(&self.service.replies);
        let wanted = expected(&all, HourCycle::Twelve);
        check(
            "thread: the post and each reply whole after its [time] name",
            copy.plain == wanted,
            || format!("the plain text is\n{}\nnot\n{wanted}", copy.plain),
        );
        Ok(())
    }

    /// Ctrl+A in the 1:1 chat's message list, then Ctrl+C: what the clipboard holds (Teams' web page selects all of
    /// the page). Noted, not checked: the app has no select all in the list.
    fn select_all(&mut self) -> SandboxResult {
        let last = self.service.one_to_one[3].id.clone();
        self.open_chat(AB_CHAT, &last)?;
        let area = self.run.json("area chat")?;
        let Some(at) = point(&area["empty"]) else {
            return Err(format!("no messages area: {area}").into());
        };
        self.sandbox
            .set_clipboard(vec![(PLAIN.to_owned(), MARKER.as_bytes().to_vec())])?;
        self.run.click(at)?;
        self.run.press("ctrl+a")?;
        let selected = self.run.json("selection chat")?;
        self.run.press("ctrl+c")?;
        thread::sleep(SETTLE);
        let plain = self
            .sandbox
            .read_clipboard()?
            .into_iter()
            .find(|(kind, _)| kind == PLAIN)
            .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        save("select-all.txt", &plain)?;
        save("select-all.selection.json", &selected.to_string())?;
        AppRun::shot(self.sandbox, "select-all")?;
        let note = if plain == MARKER {
            "Ctrl+A then Ctrl+C in the message list copied nothing (the clipboard kept its text)".to_owned()
        } else {
            format!("Ctrl+A then Ctrl+C in the message list copied {} bytes", plain.len())
        };
        step(&format!("note: {note}; the selection was {selected}"));
        save("select-all.note.txt", &note)?;
        Ok(())
    }
}

// --- the child: a's app over the mock ---

struct Tokens {
    token: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }

    fn bearer_rejected(
        &self,
        _audience: &str,
        _rejected: &Secret,
    ) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(self.access()))
    }

    fn ic3_after(&self, _old: &Secret) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(self.access()))
    }

    fn renewals(&self) -> broadcast::Receiver<Renewal> {
        self.renewals.subscribe()
    }
}

impl Tokens {
    fn access(&self) -> AccessToken {
        AccessToken {
            token: Secret::new(self.token.clone()),
            expires_at: std::time::SystemTime::now() + Duration::from_secs(7_200),
            scopes: Vec::new(),
        }
    }
}

fn engine_on_the_mock(dir: &Path) -> SandboxResult<EngineHandle> {
    let origin = std::env::var(ORIGIN_ENV)?;
    let tokens = Arc::new(Tokens {
        token: std::env::var(TOKEN_ENV)?,
        renewals: broadcast::channel(4).0,
    });
    let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin);
    let transport = Arc::new(http()?.with_middle_tier(MIDDLE_TIER_BASE)?);
    let trouter = Trouter::with_mock_origin(
        Arc::clone(&transport),
        Arc::clone(&tokens),
        &std::env::var(TROUTER_ENV)?,
    )?
    .with_options(Options {
        backoff_base: Duration::from_millis(50),
        backoff_cap: Duration::from_millis(50),
        backoff_jitter_percent: 0,
        ..Options::default()
    });
    let author = Author::new(Mri::new(LAB_A), display_name("bot-a@lab.example.test"));
    Ok(engine::start(Parts {
        calls: None,
        store: Store::open(&support::store_file(dir, Alias::A))?,
        client: Arc::new(ChatClient::new(
            http()?
                .with_ams(AMS_BASE)?
                .with_presence(PRESENCE_BASE)?
                .with_csa(CSA_BASE)?
                .with_user_profile(USER_PROFILE_BASE)?
                .with_provisioning(PROVISIONING_BASE)?
                .with_middle_tier(MIDDLE_TIER_BASE)?,
        )),
        outbox: Outbox::new(transport, author),
        push: Some(Push::new(trouter)),
        options: EngineOptions::default(),
        known_names: vec![
            (LAB_B.to_owned(), B_NAME.to_owned()),
            (LAB_C.to_owned(), C_NAME.to_owned()),
        ],
    })?)
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let dir = PathBuf::from(std::env::var(DIR_ENV)?);
    let engine = engine_on_the_mock(&dir)?;
    let first = support::started(Alias::A, engine)?;
    let runner = support::runner(&dir)?;
    let settings = teams_ui::SettingsFile::new(dir.join("ui").join("a.toml"));
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let ask = dir.join(ASK);
    let theme_file = dir.join(rest::THEME_FILE);
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        let launched = app::launch(
            cx,
            Launch {
                first,
                others: Vec::new(),
                trace: Arc::new(teams_ui::ViewTrace::off()),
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
                let settings = launched.desktop.read(cx).settings().clone();
                rest::follow_theme_file(&settings, theme_file.clone(), cx);
                let window = launched.window;
                let _ = window.update(cx, |_, window, _| {
                    after_frames(window, 3, |_, _| say("ready"));
                });
                answer(window, settings, ask.clone(), cx);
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
    Ok(())
}

/// Runs `done` once `frames` more frames of `window` have been presented.
fn after_frames(window: &Window, frames: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if frames <= 1 {
            done(window, cx);
        } else {
            after_frames(window, frames - 1, done);
        }
    });
}

/// Answers the parent's questions as they come, until it asks to quit.
fn answer(window: WindowHandle<KitRoot>, settings: Entity<teams_ui::SettingsModel>, ask: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(10)).await;
            let Ok(question) = fs::read_to_string(&ask) else {
                continue;
            };
            let _ = fs::remove_file(&ask);
            let (seq, verb) = question.split_once(' ').unwrap_or((question.as_str(), ""));
            if verb == "quit" {
                say(&format!("re {seq} ok"));
                cx.update(|cx| cx.quit());
                return;
            }
            // the window's root is not leased while the probes dispatch: a handler that reads it would panic
            let reply = cx
                .update(|cx| {
                    let shell = window
                        .read(cx)
                        .ok()?
                        .view()
                        .clone()
                        .downcast::<Root>()
                        .ok()?
                        .read(cx)
                        .shell_in(cx)
                        .cloned()?;
                    cx.update_window(window.into(), |_, window, cx| {
                        on_shell(&shell, &settings, verb, window, cx)
                    })
                    .ok()
                })
                .unwrap_or_else(|| "no shell".to_owned());
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

/// The chat view `name` names: the open chat's (`chat`), the channel's posts' (`posts`) or its thread's (`thread`).
fn view_named(shell: &Entity<teams_ui::shell::Shell>, name: &str, cx: &App) -> Option<Entity<ChatView>> {
    let shell = shell.read(cx);
    match name {
        "chat" => shell.chat().cloned(),
        "posts" => shell.channel().map(|channel| channel.read(cx).posts().clone()),
        "thread" => shell
            .channel()
            .and_then(|channel| channel.read(cx).thread().map(|(_, view)| view.clone())),
        _ => None,
    }
}

fn on_shell(
    shell: &Entity<teams_ui::shell::Shell>,
    settings: &Entity<teams_ui::SettingsModel>,
    verb: &str,
    window: &mut Window,
    cx: &mut App,
) -> String {
    let (verb, rest) = verb.split_once(' ').unwrap_or((verb, ""));
    match verb {
        "open-chat" => {
            shell.update(cx, |shell, cx| shell.open_chat(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        "open-channel" => {
            shell.update(cx, |shell, cx| shell.open_channel_id(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        "open-thread" => shell.read(cx).channel().cloned().map_or_else(
            || "no channel".to_owned(),
            |channel| {
                channel.update(cx, |channel, cx| channel.open_thread(rest.to_owned(), window, cx));
                "ok".to_owned()
            },
        ),
        "clock" => {
            let format = if rest == "24" {
                TimeFormat::TwentyFour
            } else {
                TimeFormat::Twelve
            };
            settings.update(cx, |model, cx| model.change(|chosen| chosen.time_format = format, cx));
            "ok".to_owned()
        }
        _ => on_view(shell, verb, rest, window, cx),
    }
}

/// The verbs on one chat view: `items`, `selection`, `area` and `find`.
fn on_view(
    shell: &Entity<teams_ui::shell::Shell>,
    verb: &str,
    rest: &str,
    window: &mut Window,
    cx: &mut App,
) -> String {
    let mut words = rest.split(' ');
    let Some(view) = words.next().and_then(|name| view_named(shell, name, cx)) else {
        return format!("no view {rest}");
    };
    match verb {
        "items" => items_of(&view, cx).to_string(),
        "selection" => selection_of(&view, cx).to_string(),
        "area" => view.read(cx).messages_area().get().map_or_else(
            || "{}".to_owned(),
            |area| {
                let x = f32::from(area.origin.x) + f32::from(area.size.width) / 2.0;
                json!({"empty": [x, f32::from(area.origin.y) + 4.0]}).to_string()
            },
        ),
        "find" | "find-up" => {
            let (Some(first), Some(last)) = (words.next(), words.next()) else {
                return "{}".to_owned();
            };
            let found = find(&view, (first, last), verb == "find-up", window, cx);
            view.update(cx, |view, cx| {
                let _ = view.text_selection().clear();
                cx.notify();
            });
            found.to_string()
        }
        other => format!("unknown {other}"),
    }
}

/// Each message the view holds: its id, sender's name, whether it is the account's own, and its shown text.
fn items_of(view: &Entity<ChatView>, cx: &App) -> Value {
    let items: Vec<Value> = view
        .read(cx)
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Message(message) => {
                let text = match &message.body {
                    Body::Text(rendered) => rendered
                        .0
                        .blocks
                        .iter()
                        .flat_map(Block::plain_lines)
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                Some(json!({
                    "id": message.id,
                    "sender": message.sender_name.as_ref(),
                    "own": message.own,
                    "text": text,
                }))
            }
            _ => None,
        })
        .collect();
    Value::Array(items)
}

/// The view's selection: the message it starts in and the one it ends in.
fn selection_of(view: &Entity<ChatView>, cx: &App) -> Value {
    view.read(cx).text_selection().range().map_or_else(
        || json!({}),
        |(from, to)| {
            json!({
                "from": from.message.id.as_ref(),
                "from_offset": from.offset,
                "to": to.message.id.as_ref(),
                "to_offset": to.offset,
                "whole": from == Spot::start_of(from.message.clone()) && to == Spot::end_of(to.message.clone()),
            })
        },
    )
}

/// Where a hand's drag starts inside message `first` (past its first letter, in its text) and ends inside message
/// `last` (past its first letter too), found with drags the child gives the window itself; the screen is the window.
/// With `up`, `last` is above `first` and the drag goes up.
fn find(view: &Entity<ChatView>, (first, last): (&str, &str), up: bool, window: &mut Window, cx: &mut App) -> Value {
    let Some(area) = view.read(cx).messages_area().get() else {
        return json!({"error": "no messages area"});
    };
    let step = gpui::px(4.0);
    let bottom = area.bottom() - step;
    let within = |cx: &App, id: &str, start: bool| {
        view.read(cx).text_selection().range().is_some_and(|(from, to)| {
            let spot = if start { from } else { to };
            spot.message.id.as_ref() == id && spot.offset > 0
        })
    };
    // right of the sender's name (a click on it opens a card), on the text of a message from someone else
    let press = (0..600u16)
        .flat_map(|row| (5u16..14).map(move |column| (row, column)))
        .map(|(row, column)| {
            gpui::point(
                area.origin.x + gpui::px(f32::from(column) * 30.0),
                area.origin.y + step * f32::from(row),
            )
        })
        .take_while(|at| at.y < bottom)
        .find(|at| {
            // the button goes up outside the window: a press on a link or "2 replies" must not click it
            let to = gpui::point(at.x + gpui::px(40.0), at.y);
            let outside = gpui::point(gpui::px(-50.0), gpui::px(-50.0));
            button(window, cx, gpui::MouseButton::Left, Some(*at), to);
            let found = within(cx, first, true);
            button(window, cx, gpui::MouseButton::Left, None, outside);
            found
        });
    let Some(press) = press else {
        return json!({"error": format!("no press in {first}"), "area": format!("{area:?}")});
    };
    let release = if first == last {
        same_row_release(view, press, first, window, cx)
    } else if up {
        upper_release(press, area, window, cx, &|cx| {
            within(cx, last, true) && within(cx, first, false)
        })
    } else {
        lower_release(press, area, window, cx, &|cx| {
            within(cx, last, false) && within(cx, first, true)
        })
    };
    let scale = window.scale_factor();
    let place = |at: gpui::Point<gpui::Pixels>| json!([f32::from(at.x) * scale, f32::from(at.y) * scale]);
    json!({
        "press": place(press),
        "release": release.map_or(Value::Null, place),
        "scale": scale,
    })
}

/// A release on the press's row, right of it, that keeps both ends in message `id` past the press.
fn same_row_release(
    view: &Entity<ChatView>,
    press: gpui::Point<gpui::Pixels>,
    id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui::Point<gpui::Pixels>> {
    (4u16..10)
        .rev()
        .map(|n| gpui::point(press.x + gpui::px(f32::from(n) * 20.0), press.y))
        .find(|to| {
            drag(window, cx, press, *to);
            view.read(cx).text_selection().range().is_some_and(|(from, end)| {
                from.message.id.as_ref() == id && end.message.id.as_ref() == id && end.offset > from.offset + 3
            })
        })
}

/// The lowest release from the bottom of `area` up, in any column (an own message is drawn on the right), where
/// `holds` takes the drag from `press`.
fn lower_release(
    press: gpui::Point<gpui::Pixels>,
    area: gpui::Bounds<gpui::Pixels>,
    window: &mut Window,
    cx: &mut App,
    holds: &dyn Fn(&App) -> bool,
) -> Option<gpui::Point<gpui::Pixels>> {
    let mut y = area.bottom() - gpui::px(4.0);
    while y > press.y {
        let mut x = area.origin.x + gpui::px(160.0);
        while x < area.right() {
            let to = gpui::point(x, y);
            if held_before_release(press, to, window, cx, holds) {
                return Some(to);
            }
            x += gpui::px(40.0);
        }
        y -= gpui::px(4.0);
    }
    None
}

/// The highest release from the top of `area` down to the press's row, in any column, where `holds` takes the drag
/// from `press` while the button is still down.
fn upper_release(
    press: gpui::Point<gpui::Pixels>,
    area: gpui::Bounds<gpui::Pixels>,
    window: &mut Window,
    cx: &mut App,
    holds: &dyn Fn(&App) -> bool,
) -> Option<gpui::Point<gpui::Pixels>> {
    let mut y = area.origin.y + gpui::px(4.0);
    while y < press.y {
        let mut x = area.origin.x + gpui::px(160.0);
        while x < area.right() {
            let to = gpui::point(x, y);
            if held_before_release(press, to, window, cx, holds) {
                return Some(to);
            }
            x += gpui::px(40.0);
        }
        y += gpui::px(4.0);
    }
    None
}

/// A drag from `press` to `to`: whether `holds` takes it before the button goes up, as a release over several
/// messages takes them whole.
fn held_before_release(
    press: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    window: &mut Window,
    cx: &mut App,
    holds: &dyn Fn(&App) -> bool,
) -> bool {
    button(window, cx, gpui::MouseButton::Left, Some(press), to);
    let held = holds(cx);
    button(window, cx, gpui::MouseButton::Left, None, to);
    held
}

/// A press at `down` and a move to `to` with the button held, or with `down` none, a move to `to` and the button up
/// there.
fn button(
    window: &mut Window,
    cx: &mut App,
    which: gpui::MouseButton,
    down: Option<gpui::Point<gpui::Pixels>>,
    to: gpui::Point<gpui::Pixels>,
) {
    let mut events = Vec::new();
    if let Some(at) = down {
        events.push(gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: at,
            button: which,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }));
    }
    events.push(gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
        position: to,
        pressed_button: Some(which),
        modifiers: gpui::Modifiers::none(),
    }));
    if down.is_none() {
        events.push(gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: to,
            button: which,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        }));
    }
    for event in events {
        window.dispatch_event(event, cx);
    }
}

fn drag(window: &mut Window, cx: &mut App, from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) {
    let events = [
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: from,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: to,
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: gpui::Modifiers::none(),
        }),
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: to,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        }),
    ];
    for event in events {
        window.dispatch_event(event, cx);
    }
}
