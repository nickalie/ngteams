//! A message's right-click menu as a user opens it in the app's window in the UI sandbox (`harness = false`: GPUI runs
//! on the process's main thread). It is the QA test of task 1201 ("there is no right click menu for chat messages").
//!
//! The parent runs the mock (`teams-mock`) with made-up messages and runs a's app as a child in the sandbox. The child
//! finds where a right click lands on each message with clicks it gives the window itself, and says it. The parent
//! clicks there with the sandbox's pointer and presses the sandbox's keys, and the child says what the app shows.
//!
//! - **A 1:1 chat**: someone else's message and the account's own. Each row acts: Reply, Edit, Copy text, Delete, a
//!   quick reaction, Mark as unread, Translation and "More actions"; the last two open their list beside the menu, in
//!   the window, and the menu stays. Escape, a click outside and a row close the menu, and Up and Down move through
//!   its rows.
//! - **The window's edges**: the menu opens at the pointer and stays in the window at the bottom right corner, the
//!   bottom, the top and the top right of the messages.
//! - **Their own menus**: a right click on a link, on selected text, on a file card and on an image preview opens no
//!   message menu. With text selected, a right click on the text next to it, on the text away from it, on another
//!   message's text and in each bubble's margin opens the message's menu.
//! - **A channel's post** offers "Reply in thread", and **a thread's reply** its own rows.
//! - Teams Light and Teams Dark.
//!
//! Every name, id and text is made up. Screenshots are kept under `target/ui-shots/qa1201-*.png`; `QA1201_EVIDENCE`
//! names a directory that gets a copy of each and the results. Without weston 15, niri or `dbus-daemon` it says so and
//! passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, future, thread};

use chrono::{DateTime, SecondsFormat};
use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use ngteams::app::{self, Launch};
#[path = "../window.rs"]
mod support;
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
use teams_ui::compose::Mode;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA1201_CHILD";
const ORIGIN_ENV: &str = "QA1201_ORIGIN";
const TROUTER_ENV: &str = "QA1201_TROUTER";
const TOKEN_ENV: &str = "QA1201_TOKEN";
const DIR_ENV: &str = "QA1201_DIR";
const EVIDENCE_ENV: &str = "QA1201_EVIDENCE";
/// The file the parent writes each question to.
const ASK: &str = "qa1201-ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(900);
/// A pause after each key or click, as a hand makes it.
const STEP: Duration = Duration::from_millis(250);
/// niri with no gaps, borders or hot corners: the window fills the screen from its top left.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
/// Short enough that a menu at the last messages has no room below them.
const SCREEN: (u32, u32) = (1200, 760);
const BUTTON_LEFT: u32 = 0x110;
const BUTTON_RIGHT: u32 = 0x111;
const MARKER: &str = "qa1201 clipboard before the copy";
const PLAIN: &str = "text/plain;charset=utf-8";
/// How far the menu's corner may be from the pointer, in output pixels: its holder's top padding and its border.
const AT_POINTER: f64 = 14.0;
/// The menu panel's border outside its drawn bounds, px (`MENU_BORDER` in `teams-ui`).
const MENU_BORDER: f64 = 1.0;
/// The space between the menu panel and its open list, px (`SIDE_GAP` in `teams-ui`).
const SIDE_GAP: f64 = 4.0;
/// How far from the window's right edge a spot for the top right corner may be, in output pixels.
const NEAR_THE_RIGHT: u32 = 200;

const OWN_NAME: &str = "Lab A";
const B_NAME: &str = "Lab B";
const C_NAME: &str = "Lab C";
const OTHER_TEXT: &str = "Theirs: a made-up question about the launch";
const OWN_TEXT: &str = "Mine: the made-up plan is ready";
const LINK: &str = "https://example.com/made-up-plan";
const FILE_NAME: &str = "made-up-plan.pdf";
const PHOTO_NAME: &str = "made-up-photo.png";
const PHOTO_OBJECT: &str = "0-made-up-qa1201-photo";

/// The menu's rows from its top left corner, in logical pixels: the middle of the first quick reaction, then each row
/// as the menu of someone else's message and of the account's own draw it.
const FIRST_REACTION: f64 = 21.0;
const ROW_X: f64 = 70.0;
const OTHER_ROWS: [(&str, f64); 5] = [
    ("reply", 65.0),
    ("copy", 99.0),
    ("unread", 142.0),
    ("translation", 176.0),
    ("more", 219.0),
];
const OWN_ROWS: [(&str, f64); 7] = [
    ("reply", 65.0),
    ("edit", 99.0),
    ("copy", 133.0),
    ("delete", 167.0),
    ("unread", 210.0),
    ("translation", 244.0),
    ("more", 287.0),
];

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
            eprintln!("qa_message_menu_window: {error}");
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

// --- the service ---

/// The made-up messages: the 1:1 chat's, the channel's post and its thread's replies.
struct Seeded {
    other: String,
    own: String,
    file: String,
    photo: String,
    post: String,
    reply: String,
    own_reply: String,
}

struct Service {
    mock: ChatServiceMock,
    trouter: TrouterMock,
    seeded: Seeded,
}

/// The time between two seeded messages.
const SPACING_MS: i64 = 7 * 60_000;
/// After the messages the mock has of its own (1 January 2026), so the made-up ones are the newest.
const AFTER_THE_MOCK: i64 = 1_767_300_000_000;
static SEEDED: AtomicI64 = AtomicI64::new(0);

fn iso(ms: i64) -> Value {
    DateTime::from_timestamp_millis(ms).map_or(Value::Null, |time| {
        time.to_rfc3339_opts(SecondsFormat::Millis, true).into()
    })
}

/// Puts a message of `from`'s in `conversation` with `properties`, each one some minutes after the one before; its id.
fn put(
    mock: &ChatServiceMock,
    conversation: &str,
    (from, name): (&str, &str),
    html: &str,
    properties: Value,
) -> SandboxResult<String> {
    mock.add_message_with(conversation, (from, name), "RichText/Html", html, |message| {
        let arrival = AFTER_THE_MOCK + (SEEDED.fetch_add(1, Ordering::Relaxed) + 1) * SPACING_MS;
        message["originalarrivaltime"] = iso(arrival);
        message["composetime"] = iso(arrival);
        message["properties"] = properties;
    })
    .ok_or_else(|| format!("no conversation {conversation} on the mock").into())
}

/// A file as the service puts it in a message's `properties.files`: a document, or a picture with its preview on AMS.
fn file_entry(name: &str, kind: &str, preview: bool) -> Value {
    let base = "https://contoso-my.sharepoint.com/personal/made_up_user_contoso_test/";
    let object = format!("{base}Documents/Microsoft Teams Chat Files/{name}");
    let id = if preview {
        "00000000-0000-4000-8000-0000000012f2"
    } else {
        "00000000-0000-4000-8000-0000000012f1"
    };
    let shown = if preview {
        json!({"previewUrl": format!("{AMS_BASE}/v1/objects/{PHOTO_OBJECT}/views/imgo"), "previewWidth": 480,
               "previewHeight": 300})
    } else {
        json!({"previewUrl": "", "previewHeight": 0, "previewWidth": 0})
    };
    json!({
        "itemid": id, "fileName": name, "fileType": kind,
        "fileInfo": {
            "itemId": null, "fileUrl": object, "siteUrl": base, "serverRelativeUrl": "",
            "shareUrl": format!("https://contoso-my.sharepoint.com/:b:/g/personal/made_up_user_contoso_test/MadeUp{kind}1201"),
            "shareId": "00000000-0000-4000-8000-0000000012f3",
        },
        "fileChicletState": {"serviceName": "p2p", "state": "active"},
        "@type": "http://schema.skype.com/File", "version": 2, "id": id, "baseUrl": base, "objectUrl": object,
        "openUrl": null, "type": kind, "title": name, "state": "active", "chicletBreadcrumbs": null,
        "providerData": "", "botFileProperties": {}, "isUploadError": null, "progressComplete": null,
        "permissionScope": "Anyone", "filePreview": shown,
    })
}

fn files(entry: Value) -> Value {
    json!({"files": Value::Array(vec![entry]).to_string()})
}

/// A made-up picture in two colours, so that a shot shows it plainly.
fn photo() -> SandboxResult<Vec<u8>> {
    let picture = image::RgbaImage::from_fn(480, 300, |x, _| {
        if x < 240 {
            image::Rgba([40, 140, 90, 255])
        } else {
            image::Rgba([240, 200, 60, 255])
        }
    });
    let mut png = Vec::new();
    picture.write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

impl Service {
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<Self> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        runtime.block_on(mock.serve_bytes(&format!("/v1/objects/{PHOTO_OBJECT}/views/imgo"), "image/png", photo()?));
        let seeded = Self::seed(&mock)?;
        let _ = mock.take_events(LAB_A);
        Ok(Self { mock, trouter, seeded })
    }

    /// Older notes, then b's link, file, photo and question, then a's own message last.
    fn seed(mock: &ChatServiceMock) -> SandboxResult<Seeded> {
        let b = (LAB_B, B_NAME);
        let a = (LAB_A, OWN_NAME);
        for n in 1..=6 {
            let from = if n % 2 == 0 { a } else { b };
            put(
                mock,
                AB_CHAT,
                from,
                &format!("<p>Made-up note number {n}</p>"),
                json!({}),
            )?;
        }
        put(
            mock,
            AB_CHAT,
            b,
            &format!("<p>See <a href=\"{LINK}\">the made-up plan</a> today</p>"),
            json!({}),
        )?;
        let file = put(
            mock,
            AB_CHAT,
            b,
            "<p>The made-up plan file</p>",
            files(file_entry(FILE_NAME, "pdf", false)),
        )?;
        let photo = put(
            mock,
            AB_CHAT,
            b,
            "<p>The made-up photo</p>",
            files(file_entry(PHOTO_NAME, "png", true)),
        )?;
        let other = put(mock, AB_CHAT, b, &format!("<p>{OTHER_TEXT}</p>"), json!({}))?;
        let own = put(mock, AB_CHAT, a, &format!("<p>{OWN_TEXT}</p>"), json!({}))?;
        let post = put(
            mock,
            TEAM_CHANNEL,
            b,
            "<p>The made-up launch is on Friday this week</p>",
            json!({"subject": "Made-up launch notes"}),
        )?;
        let thread = format!("{TEAM_CHANNEL};messageid={post}");
        let reply = put(
            mock,
            &thread,
            (LAB_C, C_NAME),
            "<p>Great, I will tell the made-up crew</p>",
            json!({}),
        )?;
        let own_reply = put(mock, &thread, a, "<p>I can help with the made-up checks</p>", json!({}))?;
        Ok(Seeded {
            other,
            own,
            file,
            photo,
            post,
            reply,
            own_reply,
        })
    }

    fn env(&self) -> Vec<(&'static str, String)> {
        vec![
            (ORIGIN_ENV, self.mock.origin()),
            (TROUTER_ENV, self.trouter.origin().to_owned()),
            (TOKEN_ENV, self.mock.token(LAB_A).unwrap_or_default()),
        ]
    }
}

// --- the app in the sandbox ---

/// A point on the screen, in output pixels.
type At = (u32, u32);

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
        let mut vars: Vec<(&str, &str)> = vec![(CHILD_ENV, "app"), (DIR_ENV, &dir_text), ("RUST_BACKTRACE", "1")];
        vars.extend(env.iter().map(|(name, value)| (*name, value.as_str())));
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

    fn ok(&mut self, verb: &str) -> SandboxResult {
        let answer = self.question(verb)?;
        if answer != "ok" {
            return Err(format!("{verb}: {answer}").into());
        }
        Ok(())
    }

    /// Asks `verb` until `wanted` takes its answer, up to `wait`; the last answer, and whether it came.
    fn until(&mut self, verb: &str, wait: Duration, wanted: impl Fn(&Value) -> bool) -> SandboxResult<(Value, bool)> {
        let start = Instant::now();
        loop {
            let state = self.json(verb)?;
            if wanted(&state) {
                return Ok((state, true));
            }
            if start.elapsed() > wait {
                return Ok((state, false));
            }
            thread::sleep(POLL);
        }
    }

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(600, 12)
    }

    fn press(&mut self, spec: &str) -> SandboxResult {
        let (modifiers, key) =
            ui_sandbox::input::parse_key(spec, self.input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
        self.input.key_with(&modifiers, key)?;
        thread::sleep(STEP);
        Ok(())
    }

    fn presses(&mut self, spec: &str, times: usize) -> SandboxResult {
        for _ in 0..times {
            self.press(spec)?;
        }
        Ok(())
    }

    fn click_with(&mut self, (x, y): At, button: u32) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, button)?;
        thread::sleep(STEP);
        Ok(())
    }

    fn click(&mut self, at: At) -> SandboxResult {
        self.click_with(at, BUTTON_LEFT)
    }

    fn right_click(&mut self, at: At) -> SandboxResult {
        self.click_with(at, BUTTON_RIGHT)
    }

    fn double_click(&mut self, (x, y): At) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, BUTTON_LEFT)?;
        thread::sleep(Duration::from_millis(60));
        self.input.click(x, y, BUTTON_LEFT)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// A screenshot as `qa1201-<name>.png` with the pointer where it is, under `target/ui-shots/` and the evidence
    /// dir; the file the sandbox wrote.
    fn shot(sandbox: &Sandbox, name: &str) -> SandboxResult<PathBuf> {
        let file = format!("qa1201-{name}.png");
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
    let Some(sandbox) = sandbox_or_skip("ngteams message menu", &options)? else {
        return Ok(());
    };
    let service = Service::start(&runtime)?;
    let dir = tempfile::tempdir()?;
    let mut run = AppRun::launch(&sandbox, &service.env(), dir.path())?;
    let outcome = Walk {
        run: &mut run,
        sandbox: &sandbox,
        seeded: &service.seeded,
        scan: Value::Null,
    }
    .all();
    if let Err(error) = outcome {
        return Err(format!("{}{}", run.fail(&sandbox, &*error), sandbox.logs()).into());
    }
    run.quit()?;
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
    say("ngteams message menu: ok");
    Ok(())
}

/// A point on the screen from the child's answer.
fn point(value: &Value) -> Option<At> {
    let coordinate = |index: usize| {
        value
            .get(index)
            .and_then(Value::as_f64)
            .and_then(|at| format!("{at:.0}").parse().ok())
    };
    Some((coordinate(0)?, coordinate(1)?))
}

/// A rectangle `[x, y, w, h]` from the child's answer.
fn rect(value: &Value) -> Option<[f64; 4]> {
    let part = |index: usize| value.get(index).and_then(Value::as_f64);
    Some([part(0)?, part(1)?, part(2)?, part(3)?])
}

/// The fewest pixels a card's menu changes where it shows: its border, icons and names (its white face on a light card
/// changes too little to count).
const MENU_PIXELS: usize = 800;

/// How many pixels differ between two shots where a menu opened at `at` shows: right of the pointer, above or below
/// it (clear of the card's focus ring, which Escape shows).
fn changed(before: &Path, after: &Path, at: At) -> SandboxResult<usize> {
    let (before, after) = (image::open(before)?.to_rgba8(), image::open(after)?.to_rgba8());
    let xs = at.0..(at.0 + 160).min(before.width().min(after.width()));
    let ys = at.1.saturating_sub(130)..(at.1 + 130).min(before.height().min(after.height()));
    let mut count = 0;
    for y in ys {
        for x in xs.clone() {
            let (a, b) = (before.get_pixel(x, y).0, after.get_pixel(x, y).0);
            if a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 24) {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Whether the list in `after` is on side `beside` (`right` or `left`) of the menu, in the window and `SIDE_GAP` from
/// the menu's border, and the menu is where it was in `before`; or what is wrong.
fn beside_the_menu(before: &Value, after: &Value, beside: &str) -> Result<(), String> {
    let menu = rect(&before["menu"]).ok_or("no menu before the list")?;
    let moved = rect(&after["menu"]).ok_or("no menu with the list")?;
    let list = rect(&after["side"]).ok_or("no list drawn")?;
    let window = point(&after["window"]).ok_or("no window size")?;
    let said = format!("list {list:?}, menu {moved:?} (before {menu:?}), window {window:?}");
    let [x, y, w, h] = list;
    if x < 0.0 || y < 0.0 || x + w > f64::from(window.0) || y + h > f64::from(window.1) {
        return Err(format!("the list is not in the window: {said}"));
    }
    if menu.iter().zip(moved).any(|(a, b)| (a - b).abs() > 1.0) {
        return Err(format!("the menu moved: {said}"));
    }
    let scale = after["scale"].as_f64().ok_or("no scale")?;
    let (border, gap) = (MENU_BORDER * scale, SIDE_GAP * scale);
    let space = match beside {
        "right" => x - (menu[0] + menu[2] + border),
        _ => menu[0] - border - (x + w),
    };
    if (space - gap).abs() > 0.5 {
        return Err(format!(
            "the list is not {gap} px from the menu's border on its {beside}, but {space}: {said}"
        ));
    }
    Ok(())
}

struct Walk<'a> {
    run: &'a mut AppRun,
    sandbox: &'a Sandbox,
    seeded: &'a Seeded,
    /// The last scan of the open view: each message's spots, the link's and the window.
    scan: Value,
}

/// Where the menu is: placed at the pointer and in the window, or what is wrong.
fn placement(state: &Value, at: At) -> Result<String, String> {
    let menu = rect(&state["menu"]).ok_or_else(|| format!("no menu drawn: {state}"))?;
    let window = point(&state["window"]).ok_or("no window size")?;
    let [x, y, w, h] = menu;
    let (px, py) = (f64::from(at.0), f64::from(at.1));
    let inside = x >= 0.0 && y >= 0.0 && x + w <= f64::from(window.0) && y + h <= f64::from(window.1);
    let near = |a: f64, b: f64| (a - b).abs() <= AT_POINTER;
    let side_x = if near(x, px) {
        "right of"
    } else if near(x + w, px) {
        "left of"
    } else {
        ""
    };
    let side_y = if near(y, py) {
        "below"
    } else if near(y + h, py) {
        "above"
    } else {
        ""
    };
    let said = format!("menu {menu:?} in window {window:?}, pointer {at:?}");
    if !inside {
        return Err(format!("not in the window: {said}"));
    }
    if side_x.is_empty() || side_y.is_empty() {
        return Err(format!("not at the pointer: {said}"));
    }
    Ok(format!("{side_y} and {side_x} the pointer"))
}

impl Walk<'_> {
    fn all(&mut self) -> SandboxResult {
        self.open_chat(&self.seeded.own.clone())?;
        self.other_rows()?;
        self.own_rows()?;
        self.closes()?;
        self.own_menus()?;
        self.edges()?;
        self.dark()?;
        self.channel()?;
        self.delete()
    }

    fn state(&mut self, view: &str) -> SandboxResult<Value> {
        self.run.json(&format!("state {view}"))
    }

    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        AppRun::shot(self.sandbox, name)
    }

    /// Opens the 1:1 chat; once message `last` shows, a scan of it.
    fn open_chat(&mut self, last: &str) -> SandboxResult {
        self.run.ok(&format!("open-chat {AB_CHAT}"))?;
        let (state, shown) = self.run.until("state chat", WAIT, |state| {
            state["ids"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == last))
        })?;
        if !shown {
            return Err(format!("the chat never showed {last}: {state}").into());
        }
        thread::sleep(SETTLE);
        self.rescan("chat")
    }

    fn rescan(&mut self, view: &str) -> SandboxResult {
        self.run.park()?;
        thread::sleep(STEP);
        self.scan = self.run.json(&format!("scan {view}"))?;
        // the scan's own right clicks open the cards' menus too; a click on the header's blank middle closes them
        thread::sleep(STEP);
        let header = point(&self.scan["header"]).ok_or("no header in the scan")?;
        self.run.click(header)?;
        self.run.park()?;
        thread::sleep(STEP);
        if let Some(dir) = evidence_dir() {
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(format!("scan-{view}.json")), self.scan.to_string())?;
        }
        Ok(())
    }

    /// Spot `which` (`left`, `right`, `top` or `hole`) of message `id` in the last scan.
    fn spot(&self, id: &str, which: &str) -> SandboxResult<At> {
        point(&self.scan["ids"][id][which]).ok_or_else(|| format!("no {which} spot on {id}: {}", self.scan).into())
    }

    /// A right click on spot `side` of message `id` in `view`, after a new scan: its menu opens at the pointer and in the window; the state.
    fn open_menu(&mut self, view: &str, id: &str, side: &str, what: &str) -> SandboxResult<Value> {
        self.rescan(view)?;
        let at = self.spot(id, side)?;
        self.run.right_click(at)?;
        let (state, opened) = self
            .run
            .until(&format!("state {view}"), Duration::from_secs(5), |state| {
                state["options"] == id && !state["menu"].is_null()
            })?;
        if !opened {
            return Err(format!("{what}: a right click at {at:?} opened no menu of {id}: {state}").into());
        }
        let placed = placement(&state, at);
        check(
            &format!("{what}: the menu opens at the pointer, in the window"),
            placed.is_ok(),
            || placed.clone().err().unwrap_or_default(),
        );
        if let Ok(placed) = placed {
            step(&format!("{what}: {placed}"));
        }
        Ok(state)
    }

    /// Waits for the menu of `view` to close; whether it did, noted as `what`.
    fn closed(&mut self, view: &str, what: &str) -> SandboxResult<bool> {
        let (state, closed) = self
            .run
            .until(&format!("state {view}"), Duration::from_secs(5), |state| {
                state["options"].is_null()
            })?;
        check(what, closed, || format!("the menu stays: {state}"));
        Ok(closed)
    }

    /// Presses Escape until the menu of `view` closes, three times at most.
    fn escape_all(&mut self, view: &str) -> SandboxResult {
        for _ in 0..3 {
            if self.state(view)?["options"].is_null() {
                return Ok(());
            }
            self.run.press("Escape")?;
        }
        Ok(())
    }

    /// A spot in the messages with nothing on it: beside the narrowest bubble in the last scan, on its middle row.
    fn empty(&self) -> SandboxResult<At> {
        let narrowest = self.scan["ids"]
            .as_object()
            .into_iter()
            .flat_map(|ids| ids.values())
            .filter_map(|spots| point(&spots["right"]))
            .min_by_key(|at| at.0)
            .ok_or_else(|| format!("no bubble in the scan: {}", self.scan))?;
        Ok((narrowest.0 + 150, narrowest.1))
    }

    /// The point on row `row` of the open menu (`rows` of someone else's or the account's own).
    fn row(state: &Value, rows: &[(&str, f64)], row: &str) -> SandboxResult<At> {
        let [x, y, _, _] = rect(&state["menu"]).ok_or("no menu drawn")?;
        let scale = state["scale"].as_f64().unwrap_or(1.0);
        let offset = if row == "reaction" {
            FIRST_REACTION
        } else {
            rows.iter()
                .find(|(name, _)| *name == row)
                .map(|(_, at)| *at)
                .ok_or_else(|| format!("no row {row}"))?
        };
        let x_at = if row == "reaction" { FIRST_REACTION } else { ROW_X };
        point(&json!([x + x_at * scale, y + offset * scale])).ok_or_else(|| "no row point".into())
    }

    fn read_clipboard(&self) -> Option<String> {
        let offers = self.sandbox.read_clipboard().ok()?;
        offers
            .into_iter()
            .find(|(kind, _)| kind.starts_with("text/plain"))
            .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Someone else's message: Reply with the pointer, Copy text with Down and Up, a reaction, Mark as unread,
    /// Translation and "More actions".
    fn other_rows(&mut self) -> SandboxResult {
        let other = self.seeded.other.clone();
        let state = self.open_menu("chat", &other, "left", "someone else's message")?;
        let actions = state["actions"].to_string();
        check(
            "someone else's message: Reply, Copy text, Mark as unread, no Edit or Delete",
            ["reply", "copy", "mark-unread"]
                .iter()
                .all(|name| actions.contains(name))
                && !actions.contains("\"edit\"")
                && !actions.contains("\"delete\""),
            || actions.clone(),
        );
        let middle = Self::row(&state, &OTHER_ROWS, "copy")?;
        self.run.input.move_to(middle.0, middle.1)?;
        thread::sleep(STEP);
        let still = self.state("chat")?;
        check(
            "the menu stays open while the pointer is on it",
            still["options"] == other.as_str(),
            || still.to_string(),
        );
        self.shot("other-light")?;
        let reply = Self::row(&state, &OTHER_ROWS, "reply")?;
        self.run.click(reply)?;
        self.closed("chat", "Reply closes the menu")?;
        let mode = self.state("chat")?["mode"].clone();
        check("Reply starts a reply in the compose box", mode == "reply", || {
            mode.to_string()
        });
        self.shot("other-reply")?;
        self.run.press("Escape")?;
        self.copy_with_keys(&other)?;
        self.react(&other)?;
        self.mark_unread(&other)?;
        self.side_lists(&other, ("left", "right"), &OTHER_ROWS, "other")
    }

    /// Down to Translation, Up twice to Copy text, Enter: the text on the clipboard.
    fn copy_with_keys(&mut self, other: &str) -> SandboxResult {
        self.sandbox
            .set_clipboard(vec![(PLAIN.to_owned(), MARKER.as_bytes().to_vec())])?;
        self.open_menu("chat", other, "left", "the keys")?;
        // five reactions, Reply, Copy text, Mark as unread, Translation; then back to Copy text
        self.run.presses("Down", 9)?;
        self.run.presses("Up", 2)?;
        self.run.press("Return")?;
        self.closed("chat", "Enter on a row closes the menu")?;
        let copied = wait_until(Duration::from_secs(5), || {
            self.read_clipboard().filter(|text| text != MARKER)
        });
        check(
            "Down and Up move through the rows, and Enter on Copy text copies the text",
            copied.as_deref() == Some(OTHER_TEXT),
            || format!("the clipboard holds {copied:?}"),
        );
        Ok(())
    }

    /// The first quick reaction with the pointer: the account's like on the message.
    fn react(&mut self, other: &str) -> SandboxResult {
        let state = self.open_menu("chat", other, "left", "a quick reaction")?;
        self.run.click(Self::row(&state, &OTHER_ROWS, "reaction")?)?;
        self.closed("chat", "a quick reaction closes the menu")?;
        let (state, liked) = self.run.until("state chat", Duration::from_secs(10), |state| {
            state["mine"][other]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|key| key == "like"))
        })?;
        check("the first quick reaction puts the account's like", liked, || {
            state["mine"].to_string()
        });
        Ok(())
    }

    fn mark_unread(&mut self, other: &str) -> SandboxResult {
        let state = self.open_menu("chat", other, "left", "Mark as unread")?;
        self.run.click(Self::row(&state, &OTHER_ROWS, "unread")?)?;
        self.closed("chat", "Mark as unread closes the menu")?;
        let (state, unread) = self.run.until("state chat", Duration::from_secs(10), |state| {
            state["unread"].as_u64() > Some(0)
        })?;
        self.shot("other-mark-unread")?;
        check("Mark as unread marks the chat unread", unread, || {
            format!("the chat's count is {}", state["unread"])
        });
        Ok(())
    }

    /// Translation and "More actions": each opens its list beside the menu, on the side `beside` (`right` or
    /// `left`), in the window and `SIDE_GAP` from the menu's border, which keeps its place; Escape closes them.
    fn side_lists(
        &mut self,
        id: &str,
        (side, beside): (&str, &str),
        rows: &[(&str, f64)],
        name: &str,
    ) -> SandboxResult {
        for (row, what) in [("translation", "Translation"), ("more", "More actions")] {
            let state = self.open_menu("chat", id, side, what)?;
            self.run.click(Self::row(&state, rows, row)?)?;
            let (after, shown) = self.run.until("state chat", Duration::from_secs(5), |state| {
                state["options"] == id && !state["side"].is_null()
            })?;
            check(
                &format!("{name}: {what} keeps the menu open and shows its list"),
                shown,
                || after.to_string(),
            );
            if shown {
                let placed = beside_the_menu(&state, &after, beside);
                check(
                    &format!("{name}: the {what} list is {beside} of the menu, in the window, and the menu stays"),
                    placed.is_ok(),
                    || placed.err().unwrap_or_default(),
                );
            }
            self.shot(&format!("{name}-{row}"))?;
            self.escape_all("chat")?;
            self.closed("chat", &format!("{name}: Escape closes the menu and the {what} list"))?;
        }
        Ok(())
    }

    /// The account's own message at the window's bottom right corner: Edit with the keys.
    fn own_rows(&mut self) -> SandboxResult {
        let own = self.seeded.own.clone();
        let state = self.open_menu("chat", &own, "right", "the own message at the bottom right")?;
        let actions = state["actions"].to_string();
        check(
            "the own message: Reply, Edit, Copy text and Delete",
            ["reply", "edit", "copy", "delete"]
                .iter()
                .all(|name| actions.contains(name)),
            || actions.clone(),
        );
        self.shot("own-light")?;
        // five reactions, Reply, Edit
        self.run.presses("Down", 7)?;
        self.run.press("Return")?;
        self.closed("chat", "Edit closes the menu")?;
        let mode = self.state("chat")?["mode"].clone();
        check(
            "Edit starts an edit of the own message",
            mode == format!("edit:{own}").as_str(),
            || mode.to_string(),
        );
        self.shot("own-edit")?;
        self.run.press("Escape")?;
        self.side_lists(&own, ("right", "left"), &OWN_ROWS, "own")
    }

    /// Escape and a click outside close the menu.
    fn closes(&mut self) -> SandboxResult {
        let other = self.seeded.other.clone();
        self.open_menu("chat", &other, "left", "Escape")?;
        self.run.press("Escape")?;
        self.closed("chat", "Escape closes the menu")?;
        let outside = self.empty()?;
        self.open_menu("chat", &other, "left", "a click outside")?;
        self.run.click(outside)?;
        self.closed("chat", "a click outside closes the menu")?;
        Ok(())
    }

    /// A link, selected text, a file card and an image preview open their own menu.
    fn own_menus(&mut self) -> SandboxResult {
        self.selection()?;
        self.link("light")?;
        let (file, photo) = (self.seeded.file.clone(), self.seeded.photo.clone());
        self.card(&file, "file-card", "light")?;
        self.card(&photo, "image-preview", "light")?;
        self.scroll_down()
    }

    /// From the newest message, scrolls the chat up a step at a time until the scan has `pointer` (a JSON pointer into
    /// it), at most twelve steps.
    fn scroll_to(&mut self, pointer: &str) -> SandboxResult<At> {
        self.rescan("chat")?;
        self.wheel(40)?;
        for _ in 0..12 {
            self.rescan("chat")?;
            if let Some(at) = self.scan.pointer(pointer).and_then(point) {
                return Ok(at);
            }
            self.wheel(-3)?;
        }
        Err(format!("never saw {pointer}: {}", self.scan).into())
    }

    /// Turns the wheel `steps` notches on an empty spot of the messages (negative scrolls up).
    fn wheel(&mut self, steps: i32) -> SandboxResult {
        let at = self.empty()?;
        self.run.input.move_to(at.0, at.1)?;
        thread::sleep(STEP);
        self.run.input.scroll(at.0, at.1, steps)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Scrolls the chat back to its newest message.
    fn scroll_down(&mut self) -> SandboxResult {
        self.wheel(40)?;
        self.rescan("chat")
    }

    fn link(&mut self, theme: &str) -> SandboxResult {
        let at = self.scroll_to("/link")?;
        self.run.right_click(at)?;
        let (state, opened) = self
            .run
            .until("state chat", Duration::from_secs(5), |state| state["link_menu"] == true)?;
        check(
            &format!("{theme}: a right click on a link opens the link's menu, not the message's"),
            opened && state["options"].is_null(),
            || state.to_string(),
        );
        self.shot(&format!("link-{theme}"))?;
        let outside = self.empty()?;
        self.run.click(outside)?;
        let (state, closed) = self.run.until("state chat", Duration::from_secs(5), |state| {
            state["link_menu"] == false
        })?;
        check(
            &format!("{theme}: a click outside closes the link's menu"),
            closed,
            || state.to_string(),
        );
        Ok(())
    }

    fn selection(&mut self) -> SandboxResult {
        let other = self.seeded.other.clone();
        self.rescan("chat")?;
        // the bubble's left edge, then into its first word
        let edge = self.spot(&other, "left")?;
        let at = (edge.0 + 30, edge.1);
        self.select_word(at)?;
        self.run.right_click(at)?;
        let (state, opened) = self.run.until("state chat", Duration::from_secs(5), |state| {
            state["selection_menu"] == true
        })?;
        check(
            "a right click on selected text opens its Copy menu, not the message's",
            opened && state["options"].is_null(),
            || state.to_string(),
        );
        self.shot("selection-light")?;
        let outside = self.empty()?;
        self.run.click(outside)?;
        let (state, closed) = self.run.until("state chat", Duration::from_secs(5), |state| {
            state["selection_menu"] == false && state["options"].is_null()
        })?;
        check("a click outside closes the selected text's menu", closed, || {
            state.to_string()
        });
        let own = self.seeded.own.clone();
        self.select_word(at)?;
        let answer = self.run.json(&format!("past chat {} {}", at.0, at.1))?;
        let next = point(&answer).ok_or_else(|| format!("no spot after the selected word: {answer}"))?;
        let end = self.spot(&other, "right")?;
        let own_edge = self.spot(&own, "left")?;
        let text_spots = [
            (next, &other, "on the text next to the selected text"),
            (
                (u32::midpoint(next.0, end.0).min(next.0 + 60), next.1),
                &other,
                "on the same message's text away from the selected text",
            ),
            ((own_edge.0 + 30, own_edge.1), &own, "on another message's text"),
        ];
        let margin_spots = [
            (edge, &other, "in the bubble's margin before the selected text"),
            (end, &other, "in the same message's margin away from the selected text"),
            (self.spot(&own, "right")?, &own, "in another message's margin"),
        ];
        for (spot, id, what) in text_spots.into_iter().chain(margin_spots) {
            self.select_word(at)?;
            self.run.right_click(spot)?;
            let (state, opened) = self.run.until("state chat", Duration::from_secs(5), |state| {
                state["options"] == id.as_str()
            })?;
            check(
                &format!("with text selected, a right click {what} opens the message's menu, not the Copy menu"),
                opened && state["selection_menu"] == false,
                || format!("a right click at {spot:?}: {state}"),
            );
            self.escape_all("chat")?;
            self.closed("chat", &format!("Escape closes the menu opened {what}"))?;
        }
        let outside = self.empty()?;
        self.run.click(outside)?;
        Ok(())
    }

    /// A double click on the word at `at` selects it; a busy host can take two clicks for two single ones, so a hand
    /// waits and tries again, six times at most.
    fn select_word(&mut self, at: At) -> SandboxResult {
        const TRIES: usize = 6;
        // an old selection would pass the wait below before the double click lands
        let outside = self.empty()?;
        self.run.click(outside)?;
        let (mut state, cleared) = self
            .run
            .until("state chat", Duration::from_secs(5), |state| state["selected"] == false)?;
        if !cleared {
            return Err(format!("a click at {outside:?} kept the selection: {state}").into());
        }
        for _ in 0..TRIES {
            self.run.double_click(at)?;
            let (now, selected) = self
                .run
                .until("state chat", Duration::from_secs(5), |state| state["selected"] == true)?;
            if selected {
                return Ok(());
            }
            state = now;
            thread::sleep(SETTLE * 2);
        }
        Err(format!("{TRIES} double clicks at {at:?} selected nothing: {state}").into())
    }

    /// A right click on the card (or preview) of message `id`: a menu shows at the pointer, but not the message's.
    fn card(&mut self, id: &str, name: &str, theme: &str) -> SandboxResult {
        let at = self.scroll_to(&format!("/ids/{id}/hole"))?;
        self.run.input.move_to(at.0, at.1)?;
        thread::sleep(SETTLE);
        let before = self.shot(&format!("{name}-{theme}-before"))?;
        self.run.right_click(at)?;
        thread::sleep(SETTLE);
        let state = self.state("chat")?;
        let after = self.shot(&format!("{name}-{theme}"))?;
        let shown = changed(&before, &after, at)?;
        check(
            &format!("{theme}: a right click on the {name} opens no message menu"),
            state["options"].is_null() && state["link_menu"] == false && state["selection_menu"] == false,
            || state.to_string(),
        );
        check(
            &format!("{theme}: a right click on the {name} opens its own menu at the pointer"),
            shown > MENU_PIXELS,
            || format!("only {shown} pixels changed near {at:?}"),
        );
        self.run.press("Escape")?;
        thread::sleep(SETTLE);
        let gone = self.shot(&format!("{name}-{theme}-closed"))?;
        // the menu's pixels change back (the picture's hover tint may differ from the shot before)
        let cleared = changed(&after, &gone, at)?;
        check(
            &format!("{theme}: Escape closes the {name}'s menu"),
            cleared > MENU_PIXELS,
            || format!("only {cleared} pixels changed back (the menu showed {shown})"),
        );
        Ok(())
    }

    /// The menu near the window's edges: the bottom (someone else's last message), the top and the top right.
    fn edges(&mut self) -> SandboxResult {
        let other = self.seeded.other.clone();
        self.open_menu("chat", &other, "left", "the bottom of the messages")?;
        self.shot("edge-bottom")?;
        self.escape_all("chat")?;
        self.wheel(-6)?;
        thread::sleep(SETTLE);
        self.rescan("chat")?;
        let width = point(&self.state("chat")?["window"]).map_or(0, |window| window.0);
        for (side, name) in [("top", "edge-top"), ("top_right", "edge-top-right")] {
            let found = if side == "top" {
                self.topmost(side)
            } else {
                self.topmost_right()
            };
            if let Some((_, at)) = found.as_ref().filter(|_| side == "top_right") {
                check(
                    "the top right spot is near the window's right edge",
                    at.0 + NEAR_THE_RIGHT >= width,
                    || format!("the spot {at:?} in a window {width} wide"),
                );
            }
            let Some((id, _)) = found else {
                check(&format!("a message near the top ({side})"), false, || {
                    self.scan.to_string()
                });
                continue;
            };
            self.open_menu("chat", &id, side, &format!("the top of the messages ({side})"))?;
            self.shot(name)?;
            self.escape_all("chat")?;
        }
        self.wheel(40)?;
        self.rescan("chat")
    }

    /// Of the messages whose top row ends at the right (the account's own), the highest in the last scan, and that
    /// spot.
    fn topmost_right(&self) -> Option<(String, At)> {
        let spots: Vec<(String, At)> = self.scan["ids"]
            .as_object()?
            .iter()
            .filter_map(|(id, spots)| point(&spots["top_right"]).map(|at| (id.clone(), at)))
            .collect();
        let right = spots.iter().map(|(_, at)| at.0).max()?;
        spots
            .into_iter()
            .filter(|(_, at)| at.0 + 16 >= right)
            .min_by_key(|(_, at)| at.1)
    }

    /// The message whose spot `side` is highest in the last scan, and that spot.
    fn topmost(&self, side: &str) -> Option<(String, At)> {
        self.scan["ids"]
            .as_object()?
            .iter()
            .filter_map(|(id, spots)| point(&spots[side]).map(|at| (id.clone(), at)))
            .min_by_key(|(_, at)| at.1)
    }

    fn dark(&mut self) -> SandboxResult {
        self.run.ok("theme dark")?;
        thread::sleep(SETTLE);
        self.rescan("chat")?;
        let (other, own) = (self.seeded.other.clone(), self.seeded.own.clone());
        self.open_menu("chat", &other, "left", "dark: someone else's message")?;
        self.shot("other-dark")?;
        self.escape_all("chat")?;
        self.open_menu("chat", &own, "right", "dark: the own message")?;
        self.shot("own-dark")?;
        self.escape_all("chat")?;
        self.link("dark")?;
        let file = self.seeded.file.clone();
        self.card(&file, "file-card", "dark")?;
        self.scroll_down()?;
        self.run.ok("theme light")?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The channel's post offers "Reply in thread"; in its thread, c's reply and the own reply.
    fn channel(&mut self) -> SandboxResult {
        let (post, reply, own_reply) = (
            self.seeded.post.clone(),
            self.seeded.reply.clone(),
            self.seeded.own_reply.clone(),
        );
        self.run.ok(&format!("open-channel {TEAM_CHANNEL}"))?;
        let (state, shown) = self.run.until("state posts", WAIT, |state| {
            state["ids"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| *id == post.as_str()))
        })?;
        if !shown {
            return Err(format!("the channel never showed its post: {state}").into());
        }
        thread::sleep(SETTLE);
        self.rescan("posts")?;
        let state = self.open_menu("posts", &post, "left", "a channel's post")?;
        let actions = state["actions"].to_string();
        check(
            "a post offers Reply in thread",
            actions.contains("reply-in-thread"),
            || actions.clone(),
        );
        self.shot("post-light")?;
        // five reactions, then Reply in thread
        self.run.presses("Down", 6)?;
        self.run.press("Return")?;
        let (state, opened) = self
            .run
            .until("state posts", WAIT, |state| state["thread"] == post.as_str())?;
        check("Reply in thread opens the post's thread", opened, || state.to_string());
        self.thread(&reply, &own_reply)
    }

    fn thread(&mut self, reply: &str, own_reply: &str) -> SandboxResult {
        let (state, shown) = self.run.until("state thread", WAIT, |state| {
            state["ids"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| *id == own_reply))
        })?;
        if !shown {
            return Err(format!("the thread never showed the replies: {state}").into());
        }
        thread::sleep(SETTLE);
        self.rescan("thread")?;
        let state = self.open_menu("thread", reply, "left", "a thread's reply")?;
        let actions = state["actions"].to_string();
        check(
            "someone else's reply: no Reply in thread, Edit or Delete",
            actions.contains("copy") && !actions.contains("reply-in-thread") && !actions.contains("\"edit\""),
            || actions.clone(),
        );
        self.shot("thread-reply-light")?;
        self.run.click(Self::row(&state, &OTHER_ROWS, "reaction")?)?;
        self.closed("thread", "a reaction on a reply closes the menu")?;
        let (state, liked) = self.run.until("state thread", Duration::from_secs(10), |state| {
            state["mine"][reply]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|key| key == "like"))
        })?;
        check("the reply takes the account's like", liked, || {
            state["mine"].to_string()
        });
        let state = self.open_menu("thread", own_reply, "right", "the own reply")?;
        let actions = state["actions"].to_string();
        check(
            "the own reply offers Edit and Delete",
            actions.contains("edit") && actions.contains("delete"),
            || actions.clone(),
        );
        self.shot("thread-own-reply-light")?;
        self.run.press("Escape")?;
        self.closed("thread", "Escape closes the reply's menu")?;
        Ok(())
    }

    /// Delete on the own message with the pointer: its confirmation, then Enter deletes it.
    fn delete(&mut self) -> SandboxResult {
        let own = self.seeded.own.clone();
        self.open_chat(&own)?;
        let state = self.open_menu("chat", &own, "right", "Delete")?;
        self.run.click(Self::row(&state, &OWN_ROWS, "delete")?)?;
        self.closed("chat", "Delete closes the menu")?;
        let asked = self.state("chat")?;
        check(
            "Delete asks to confirm the delete of the own message",
            asked["deleting"] == own.as_str(),
            || asked.to_string(),
        );
        self.shot("own-delete-confirm")?;
        self.run.press("Return")?;
        let (state, deleted) = self.run.until("state chat", Duration::from_secs(10), |state| {
            state["deleted"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| *id == own.as_str()))
        })?;
        check("Enter after Delete deletes the own message", deleted, || {
            state.to_string()
        });
        self.shot("own-deleted")?;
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
            let shell = window
                .read_with(cx, |kit, cx| {
                    kit.view()
                        .clone()
                        .downcast::<Root>()
                        .ok()?
                        .read(cx)
                        .shell_in(cx)
                        .cloned()
                })
                .ok()
                .flatten();
            // through the window alone: the kit's text inputs read its root on a press, so the root is not held
            let any: gpui::AnyWindowHandle = window.into();
            let reply = shell
                .and_then(|shell| {
                    any.update(cx, |_, window, cx| on_shell(&shell, &settings, verb, window, cx))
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
        "theme" => {
            let key = if rest == "dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            };
            settings.update(cx, |model, cx| {
                model.change(
                    move |chosen| {
                        chosen.appearance.follow_system = false;
                        chosen.appearance.theme = key;
                    },
                    cx,
                );
            });
            "ok".to_owned()
        }
        _ => on_view(shell, verb, rest, window, cx),
    }
}

/// The verbs on one chat view: `state`, `scan` and `past`.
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
        "state" => state_of(shell, &view, window, cx).to_string(),
        "scan" => scan(&view, window, cx).to_string(),
        "past" => {
            let at: Vec<f32> = words.filter_map(|word| word.parse().ok()).collect();
            match at[..] {
                [x, y] => past_selection(&view, (x, y), window, cx).to_string(),
                _ => format!("past needs x and y: {rest}"),
            }
        }
        other => format!("unknown {other}"),
    }
}

/// What the view shows: its open menu and its list and where, the other menus, the compose box's mode and the chat's count.
fn state_of(shell: &Entity<teams_ui::shell::Shell>, view: &Entity<ChatView>, window: &Window, cx: &App) -> Value {
    let scale = f64::from(window.scale_factor());
    let read = view.read(cx);
    let scaled = |drawn: gpui::Bounds<gpui::Pixels>| {
        json!([
            f64::from(f32::from(drawn.origin.x)) * scale,
            f64::from(f32::from(drawn.origin.y)) * scale,
            f64::from(f32::from(drawn.size.width)) * scale,
            f64::from(f32::from(drawn.size.height)) * scale,
        ])
    };
    let menu = read.message_menu_bounds().map(scaled);
    let side = read.message_side_list_bounds().map(scaled);
    let actions: Vec<&str> = read
        .options()
        .and_then(|id| read.message_items().find(|item| item.id == id))
        .map(|item| item.actions().into_iter().map(teams_ui::MessageAction::name).collect())
        .unwrap_or_default();
    let mode = match read.compose().read(cx).mode() {
        Mode::New => "new".to_owned(),
        Mode::Reply(_) => "reply".to_owned(),
        Mode::Edit { message_id, .. } => format!("edit:{message_id}"),
    };
    let viewport = window.viewport_size();
    let list = shell.read(cx).list().read(cx);
    json!({
        "options": read.options(),
        "menu": menu,
        "side": side,
        "actions": actions,
        "link_menu": teams_ui::selection::link_menu(window, cx).is_some(),
        "selection_menu": read.text_selection().menu().is_some(),
        "selected": !read.text_selection().is_empty(),
        "mode": mode,
        "deleting": read.deleting(),
        "thread": shell.read(cx).channel().and_then(|channel| channel.read(cx).thread().map(|(post, _)| post.to_owned())),
        "unread": list.rows().iter().find(|row| row.id == AB_CHAT).map(|row| row.unread),
        "window": [f64::from(f32::from(viewport.width)) * scale, f64::from(f32::from(viewport.height)) * scale],
        "scale": scale,
        "ids": read.message_items().map(|item| item.id.clone()).collect::<Vec<_>>(),
        "mine": mine(view, cx),
        "deleted": read.items().iter().filter_map(|item| match item {
            Item::Message(message) if matches!(message.body, Body::Deleted) => Some(message.id.clone()),
            _ => None,
        }).collect::<Vec<_>>(),
    })
}

/// The account's own reactions on each message.
fn mine(view: &Entity<ChatView>, cx: &App) -> Value {
    let mut mine = serde_json::Map::new();
    for item in view.read(cx).message_items() {
        let keys: Vec<&str> = item
            .reactions
            .iter()
            .filter(|reaction| reaction.mine)
            .map(|reaction| reaction.key.as_str())
            .collect();
        if !keys.is_empty() {
            mine.insert(item.id.clone(), json!(keys));
        }
    }
    Value::Object(mine)
}

/// A press of `button` at `at` in the window with `modifiers` held, as the platform gives it, `count` clicks in a row.
fn press(
    window: &mut Window,
    cx: &mut App,
    at: gpui::Point<gpui::Pixels>,
    button: gpui::MouseButton,
    count: usize,
    modifiers: gpui::Modifiers,
) {
    let events = [
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: at,
            button,
            modifiers,
            click_count: count,
            first_mouse: false,
        }),
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: at,
            button,
            modifiers,
            click_count: count,
        }),
    ];
    for event in events {
        window.dispatch_event(event, cx);
    }
}

/// What a right click at one point opened.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Hit {
    Message(String),
    Link,
    Nothing,
}

/// A right click at `at` that the child gives the window itself, and what it opened, closed again.
fn probe(view: &Entity<ChatView>, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) -> Hit {
    press(window, cx, at, gpui::MouseButton::Right, 1, gpui::Modifiers::none());
    let hit = if let Some(id) = view.read(cx).options() {
        Hit::Message(id.to_owned())
    } else if teams_ui::selection::link_menu(window, cx).is_some() {
        Hit::Link
    } else {
        Hit::Nothing
    };
    view.update(cx, ChatView::close_message_menu);
    teams_ui::selection::close_link_menu(cx);
    view.read(cx).text_selection().close_menu();
    hit
}

/// A spot right of `at` (output pixels) on the same line, on the left half of the character just after the
/// selection, as a hand clicks next to it. On this half the nearest boundary is still the selection's end, so only
/// here a right click that took the nearest boundary for the character under it opens the Copy menu. A shift-click extends the selection to the nearest boundary,
/// so the first spot where it ends one character past the selection is that character's middle; the right click's
/// own logic does not find it.
fn past_selection(view: &Entity<ChatView>, at: (f32, f32), window: &mut Window, cx: &mut App) -> Value {
    const STEP: f32 = 0.25;
    let selection = view.read(cx).text_selection().clone();
    let Some((start, end)) = selection.range() else {
        return json!({"error": "nothing selected"});
    };
    let scale = window.scale_factor();
    let y = gpui::px(at.1 / scale);
    let head_at = |x: f32, window: &mut Window, cx: &mut App| {
        press(
            window,
            cx,
            gpui::point(gpui::px(x / scale), y),
            gpui::MouseButton::Left,
            1,
            gpui::Modifiers::shift(),
        );
        let head = selection.range().map(|(_, head)| head);
        selection.select(start.clone(), end.clone());
        head.map(|head| head.path.cmp(&end.path).then(head.offset.cmp(&end.offset)))
    };
    let mut x = at.0;
    let limit = x + 300.0 * scale;
    while x < limit {
        x += STEP * scale;
        if head_at(x, window, cx) != Some(std::cmp::Ordering::Greater) {
            continue;
        }
        // the last whole output pixel before the middle, which is after the previous step
        let spot = ((x - STEP * scale).ceil() - 1.0).max(at.0);
        return if head_at(spot, window, cx) == Some(std::cmp::Ordering::Equal) {
            json!([f64::from(spot), f64::from(at.1)])
        } else {
            json!({"error": format!("the spot {spot} before the middle at {x} is not at the selection's end")})
        };
    }
    json!({"error": "the selection does not end on the line"})
}

/// Each message's spots where a right click opens its menu (`left`, `right`, `top`, `top_right`), and a `hole` in
/// it where none opens (its card or preview); a spot on a link, the area's middle and the header's middle above it.
fn scan(view: &Entity<ChatView>, window: &mut Window, cx: &mut App) -> Value {
    let Some(area) = view.read(cx).messages_area().get() else {
        return json!({"error": "no messages area"});
    };
    let scale = f64::from(window.scale_factor());
    let step = gpui::px(8.0);
    let mut hits: BTreeMap<String, Vec<gpui::Point<gpui::Pixels>>> = BTreeMap::new();
    let mut nothing = Vec::new();
    let mut link = None;
    let mut y = area.origin.y + gpui::px(4.0);
    while y < area.bottom() - gpui::px(4.0) {
        let mut x = area.origin.x + gpui::px(4.0);
        while x < area.right() - gpui::px(4.0) {
            let at = gpui::point(x, y);
            match probe(view, at, window, cx) {
                Hit::Message(id) => hits.entry(id).or_default().push(at),
                Hit::Link => link = link.or(Some(at)),
                Hit::Nothing => nothing.push(at),
            }
            x += step;
        }
        y += step;
    }
    let place =
        |at: gpui::Point<gpui::Pixels>| json!([f64::from(f32::from(at.x)) * scale, f64::from(f32::from(at.y)) * scale]);
    let ids: serde_json::Map<String, Value> = hits
        .iter()
        .map(|(id, points)| (id.clone(), spots(points, &nothing, &place)))
        .collect();
    json!({
        "ids": ids,
        "link": link.map(place),
        "area": place(area.center()),
        "header": place(gpui::point(area.center().x, area.origin.y - gpui::px(24.0))),
    })
}

/// The spots of one message from the points where its menu opened, and the points where nothing did.
fn spots(
    points: &[gpui::Point<gpui::Pixels>],
    nothing: &[gpui::Point<gpui::Pixels>],
    place: &dyn Fn(gpui::Point<gpui::Pixels>) -> Value,
) -> Value {
    let plain = |at: &gpui::Point<gpui::Pixels>| (f32::from(at.x), f32::from(at.y));
    let all: Vec<(f32, f32)> = points.iter().map(plain).collect();
    let top = all.iter().map(|at| at.1).fold(f32::MAX, f32::min);
    let bottom = all.iter().map(|at| at.1).fold(f32::MIN, f32::max);
    let left = all.iter().map(|at| at.0).fold(f32::MAX, f32::min);
    let right = all.iter().map(|at| at.0).fold(f32::MIN, f32::max);
    let middle = f32::midpoint(top, bottom);
    let row = all
        .iter()
        .map(|at| at.1)
        .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))
        .unwrap_or(middle);
    let back = |at: (f32, f32)| place(gpui::point(gpui::px(at.0), gpui::px(at.1)));
    let ends = |y: f32| {
        let on: Vec<(f32, f32)> = all.iter().copied().filter(|at| (at.1 - y).abs() < 0.5).collect();
        let first = on.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0)).map(back);
        let last = on.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0)).map(back);
        (first, last)
    };
    let (first, last) = ends(row);
    let (highest, highest_right) = ends(top);
    let inside: Vec<(f32, f32)> = nothing
        .iter()
        .map(plain)
        .filter(|at| at.0 > left && at.0 < right && at.1 > top && at.1 < bottom)
        .collect();
    let hole = (!inside.is_empty()).then(|| {
        #[expect(clippy::cast_precision_loss, reason = "a few thousand points at most")]
        let n = inside.len() as f32;
        let (sx, sy) = inside.iter().fold((0.0, 0.0), |(sx, sy), at| (sx + at.0, sy + at.1));
        let centre = (sx / n, sy / n);
        let distance = |at: &(f32, f32)| (at.0 - centre.0).powi(2) + (at.1 - centre.1).powi(2);
        inside
            .iter()
            .copied()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map(back)
    });
    json!({
        "left": first,
        "right": last,
        "top": highest,
        "top_right": highest_right,
        "hole": hole.flatten(),
        "bounds": [back((left, top)), back((right, bottom))],
    })
}
