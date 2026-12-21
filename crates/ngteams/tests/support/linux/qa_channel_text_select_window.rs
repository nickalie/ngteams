//! Text selected with the pointer and copied, as a user does it in the app's window in the UI sandbox (`harness =
//! false`: GPUI runs on the process's main thread). It is the QA test of task 1553 ("I can't select and copy text in
//! channels").
//!
//! The parent runs the mock (`teams-mock`) with made-up messages and runs a's app as a child in the sandbox. The child
//! finds each word on the screen: it gives the window a double-click at each point of a grid and reads the word that
//! the double-click selects. The parent then drags with the sandbox's pointer from word to word, presses Ctrl+C (or
//! opens the right-click menu and clicks Copy) and reads the clipboard back over Wayland.
//!
//! - **A channel's post**: a part of its subject, of its text and across the subject and the text; Ctrl+C and the
//!   right-click Copy.
//! - **A card in the channel and in a 1:1 chat**: a text block, a rich text block, facts, columns, a table's cell,
//!   a text that opens a link (a drag selects, a click opens the link) and a text cut to two lines (a double-click on
//!   its "…" and a drag to it take all of it).
//! - **A double-click on a word** copies the word. A double-click that reaches the app as two single clicks (a busy
//!   host) is tried again, and is noted when no try reaches it.
//! - **A thread's reply**, and **a drag over several posts**, which copies the card post's stored content.
//! - Screenshots of the selections in Teams Light and Teams Dark.
//!
//! Every name, id and text is made up. Screenshots are kept under `target/ui-shots/qa1553-*.png`; `QA1553_EVIDENCE`
//! names a directory that gets a copy of each, each copy and the results. Without weston 15, niri or `dbus-daemon` it
//! says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, future, thread};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui::{App, AppContext as _, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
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
use teams_ui::chat_view::{ChatView, Item};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA1553_CHILD";
const ORIGIN_ENV: &str = "QA1553_ORIGIN";
const TROUTER_ENV: &str = "QA1553_TROUTER";
const TOKEN_ENV: &str = "QA1553_TOKEN";
const DIR_ENV: &str = "QA1553_DIR";
const EVIDENCE_ENV: &str = "QA1553_EVIDENCE";
/// The file the parent writes each question to.
const ASK: &str = "qa1553-ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(40);
/// The longest wait for the child's word search.
const SCAN_WAIT: Duration = Duration::from_secs(240);
const POLL: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(900);
/// A pause after each key or click, as a hand makes it.
const STEP: Duration = Duration::from_millis(120);
/// niri with no gaps, borders or hot corners: the window fills the screen from its top left.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
/// Tall enough for all the posts and the card at once.
const SCREEN: (u32, u32) = (1280, 2000);
const BUTTON_LEFT: u32 = 0x110;
const BUTTON_RIGHT: u32 = 0x111;
/// What the clipboard holds before each copy, so a copy that put nothing there shows.
const MARKER: &str = "qa1553 clipboard before the copy";
const PLAIN: &str = "text/plain;charset=utf-8";
/// The grid of the word search, in logical pixels.
const SCAN_X: f32 = 8.0;
const SCAN_Y: f32 = 5.0;

const B_NAME: &str = "Lab B";
const C_NAME: &str = "Lab C";
const WORKFLOWS: &str = "28:00000000-0000-0000-0000-00000000c0de";
const SUBJECT: &str = "Quokka launch heading";
const BODY: &str = "Walrus body sentence one\nNarwhal second paragraph";
const BUDGET: &str = "Second made-up post about the budget";
const REPLY: &str = "Great, I will tell the made-up crew";
/// A plain message in the 1:1 chat: a double-click on its text is the control of the double-clicks in a card.
const CHAT_TEXT: &str = "Capybara plain chat sentence";
const LINK: &str = "https://example.com/made-up-item";
const CARD_WORDS: &str = "Card - access it on https://go.skype.com/cards.unsupported.";

/// What the walk saw wrong that does not stop it: each is said at the end, and the test fails.
static FINDINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What the walk checked and found right, for the results file.
static PASSED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What the walk saw that is not checked, for the results file.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn main() -> ExitCode {
    let result = match std::env::var(CHILD_ENV) {
        Ok(_) => child(),
        Err(_) => parent(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_channel_text_select_window: {error}");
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

fn note(what: String) {
    step(&format!("note: {what}"));
    NOTES.lock().unwrap_or_else(PoisonError::into_inner).push(what);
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

/// Whether `copied` is a part of `full` that starts inside word `first` and ends inside word `last` (the first
/// `last` at or after `first`), as a drag from inside one word to inside the other gives it.
fn spans(copied: &str, full: &str, (first, last): (&str, &str)) -> bool {
    let Some(start) = full.find(first) else {
        return false;
    };
    let Some(end) = full[start..].find(last).map(|at| start + at) else {
        return false;
    };
    let ends = end + 1..=end + last.len();
    (start..start + first.len()).any(|from| {
        ends.clone()
            .any(|to| from < to && full.get(from..to).is_some_and(|part| part == copied))
    })
}

/// The long text of the card that is cut to two lines.
fn clamped_text() -> String {
    format!("Clamped {}hidden tail", "made-up filler words ".repeat(30))
}

fn row(left: &str, right: &str) -> Value {
    json!({"type": "TableRow", "cells": [
        {"type": "TableCell", "items": [{"type": "TextBlock", "text": left}]},
        {"type": "TableCell", "items": [{"type": "TextBlock", "text": right}]}
    ]})
}

/// The card of the channel and of the chat: each kind of card text.
fn card() -> Value {
    json!({"type": "AdaptiveCard", "version": "1.5", "body": [
        {"type": "TextBlock", "text": "Ibex card title", "weight": "Bolder", "wrap": true},
        {"type": "RichTextBlock", "inlines": [
            {"type": "TextRun", "text": "Lemur rich "},
            {"type": "TextRun", "text": "inline words", "weight": "Bolder"}
        ]},
        {"type": "FactSet", "facts": [
            {"title": "Owner", "value": "Gecko made-up team"},
            {"title": "Branch", "value": "otterbranch"}
        ]},
        {"type": "ColumnSet", "columns": [
            {"type": "Column", "width": "stretch", "items": [{"type": "TextBlock", "text": "Panda left side", "wrap": true}]},
            {"type": "Column", "width": "stretch", "items": [{"type": "TextBlock", "text": "Koala right half", "wrap": true}]}
        ]},
        {"type": "Table", "columns": [{"width": 1}, {"width": 1}], "firstRowAsHeader": true,
         "rows": [row("Area", "State"), row("Notes", "Ready"), row("Build", "Waiting")]},
        {"type": "Container", "selectAction": {"type": "Action.OpenUrl", "url": LINK},
         "items": [{"type": "TextBlock", "text": "Open the hedgehog item", "wrap": true}]},
        {"type": "TextBlock", "text": clamped_text(), "wrap": true, "maxLines": 2}
    ]})
}

/// The card message as the service stores it: Teams' words for a card, and the card in its `Swift`.
fn card_html() -> String {
    let activity = json!({"type": "message/card", "attachments": [{
        "contentType": "application/vnd.microsoft.card.adaptive",
        "content": card(),
    }]});
    let b64 = STANDARD.encode(activity.to_string());
    format!(
        "<URIObject type=\"SWIFT.1\">Card - access it on <a href=\"https://go.skype.com/cards.unsupported\">\
         https://go.skype.com/cards.unsupported</a>. <Title>Card</Title><Swift b64=\"{b64}\"></Swift></URIObject>"
    )
}

// --- the service ---

struct Service {
    mock: ChatServiceMock,
    trouter: TrouterMock,
    post: String,
    card: String,
    budget: String,
    reply: String,
    chat_card: String,
}

fn put(
    mock: &ChatServiceMock,
    conversation: &str,
    from: (&str, &str),
    (kind, html): (&str, &str),
    properties: Value,
) -> SandboxResult<String> {
    mock.add_message_with(conversation, from, kind, html, |message| {
        message["properties"] = properties;
    })
    .ok_or_else(|| format!("no conversation {conversation} on the mock").into())
}

impl Service {
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<Self> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        let html = |text: &str| -> String {
            text.lines().fold(String::new(), |mut html, line| {
                let _ = write!(html, "<p>{line}</p>");
                html
            })
        };
        let card = card_html();
        let post = put(
            &mock,
            TEAM_CHANNEL,
            (LAB_B, B_NAME),
            ("RichText/Html", &html(BODY)),
            json!({"subject": SUBJECT}),
        )?;
        let card_id = put(
            &mock,
            TEAM_CHANNEL,
            (WORKFLOWS, "Workflows"),
            ("RichText/Media_Card", &card),
            json!({}),
        )?;
        let budget = put(
            &mock,
            TEAM_CHANNEL,
            (LAB_C, C_NAME),
            ("RichText/Html", &html(BUDGET)),
            json!({}),
        )?;
        let reply = put(
            &mock,
            &format!("{TEAM_CHANNEL};messageid={budget}"),
            (LAB_C, C_NAME),
            ("RichText/Html", &html(REPLY)),
            json!({}),
        )?;
        put(
            &mock,
            AB_CHAT,
            (LAB_B, B_NAME),
            ("RichText/Html", &html(CHAT_TEXT)),
            json!({}),
        )?;
        let chat_card = put(
            &mock,
            AB_CHAT,
            (WORKFLOWS, "Workflows"),
            ("RichText/Media_Card", &card),
            json!({}),
        )?;
        let _ = mock.take_events(LAB_A);
        Ok(Self {
            mock,
            trouter,
            post,
            card: card_id,
            budget,
            reply,
            chat_card,
        })
    }

    fn env(&self) -> Vec<(&'static str, String)> {
        vec![
            (ORIGIN_ENV, self.mock.origin()),
            (TROUTER_ENV, self.trouter.origin().to_owned()),
            (TOKEN_ENV, self.mock.token(LAB_A).unwrap_or_default()),
            ("LANG", "en_US.UTF-8".to_owned()),
        ]
    }
}

// --- the app in the sandbox ---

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

    /// Asks the child `verb`; its answer within `wait`.
    fn question_within(&mut self, verb: &str, wait: Duration) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.dir.join(format!("{ASK}.staged"));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.dir.join(ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running
            .line_where(wait, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
    }

    fn question(&mut self, verb: &str) -> SandboxResult<String> {
        self.question_within(verb, WAIT)
    }

    fn json(&mut self, verb: &str) -> SandboxResult<Value> {
        let answer = self.question(verb)?;
        serde_json::from_str(&answer).map_err(|error| format!("{verb} {answer}: {error}").into())
    }

    fn ok(&mut self, verb: &str) -> SandboxResult {
        let answer = self.question(verb)?;
        if answer == "ok" {
            Ok(())
        } else {
            Err(format!("{verb}: {answer}").into())
        }
    }

    /// Waits up to [`WAIT`] for an answer to `verb` that `wanted` takes.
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

    fn click_with(&mut self, (x, y): (u32, u32), button: u32) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, button)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// A double-click with the left button, as a hand makes it.
    fn double_click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, BUTTON_LEFT)?;
        thread::sleep(Duration::from_millis(60));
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

    /// A screenshot as `qa1553-<name>.png`, under `target/ui-shots/` and the evidence dir.
    fn shot(sandbox: &Sandbox, name: &str) -> SandboxResult<PathBuf> {
        let file = format!("qa1553-{name}.png");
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
    let Some(sandbox) = sandbox_or_skip("ngteams text selection in channels", &options)? else {
        return Ok(());
    };
    let service = Service::start(&runtime)?;
    let dir = tempfile::tempdir()?;
    let mut run = AppRun::launch(&sandbox, &service.env(), dir.path())?;
    let outcome = Walk {
        run: &mut run,
        sandbox: &sandbox,
        service: &service,
        words: Vec::new(),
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
    let notes = std::mem::take(&mut *NOTES.lock().unwrap_or_else(PoisonError::into_inner));
    let mut summary = String::new();
    for what in &passed {
        let _ = writeln!(summary, "pass {what}");
    }
    for what in &findings {
        let _ = writeln!(summary, "FAIL {what}");
    }
    for what in &notes {
        let _ = writeln!(summary, "note {what}");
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
    say("ngteams text selection in channels: ok");
    Ok(())
}

/// A word the child found on the screen: its text, its message, and where a press inside it starts and ends a drag.
#[derive(Clone, Debug)]
struct Word {
    text: String,
    message: String,
    left: (u32, u32),
    right: (u32, u32),
}

impl Word {
    fn middle(&self) -> (u32, u32) {
        (u32::midpoint(self.left.0, self.right.0), self.left.1)
    }
}

fn words_of(found: &Value) -> Vec<Word> {
    let at = |value: &Value| -> Option<(u32, u32)> {
        let coordinate = |index: usize| -> Option<u32> {
            value
                .get(index)
                .and_then(Value::as_f64)
                .and_then(|at| format!("{at:.0}").parse().ok())
        };
        Some((coordinate(0)?, coordinate(1)?))
    };
    found
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|word| {
            Some(Word {
                text: word["text"].as_str()?.to_owned(),
                message: word["message"].as_str()?.to_owned(),
                left: at(&word["left"])?,
                right: at(&word["right"])?,
            })
        })
        .collect()
}

struct Walk<'a> {
    run: &'a mut AppRun,
    sandbox: &'a Sandbox,
    service: &'a Service,
    words: Vec<Word>,
}

impl Walk<'_> {
    fn all(&mut self) -> SandboxResult {
        self.open_posts()?;
        self.frame_time("channel")?;
        self.post("light")?;
        self.right_click_copy()?;
        self.card("posts", "channel")?;
        self.over_several_posts()?;
        self.thread("light")?;
        self.open_chat()?;
        self.word_double_click("Capybara", "chat", "chat-text-word")?;
        self.card("chat", "chat")?;
        self.dark()
    }

    /// Teams Dark: the same selections, for the screenshots.
    fn dark(&mut self) -> SandboxResult {
        self.run.ok("theme dark")?;
        thread::sleep(SETTLE * 2);
        self.drag_copy(("Ibex", "Gecko"), "chat", "chat-card-dark")?;
        self.open_posts()?;
        self.post("dark")?;
        self.drag_copy(("Ibex", "Panda"), "posts", "channel-card-dark")?;
        self.thread("dark")
    }

    fn open_posts(&mut self) -> SandboxResult {
        self.run.ok(&format!("open-channel {TEAM_CHANNEL}"))?;
        let last = self.service.budget.clone();
        let card = self.service.card.clone();
        self.run.until("items posts", "the channel's posts", |state| {
            state.as_array().is_some_and(|items| {
                items.iter().any(|item| item["id"] == last.as_str())
                    && items.iter().any(|item| item["id"] == card.as_str())
            })
        })?;
        thread::sleep(SETTLE);
        self.scan("posts")
    }

    fn open_chat(&mut self) -> SandboxResult {
        self.run.ok(&format!("open-chat {AB_CHAT}"))?;
        let card = self.service.chat_card.clone();
        self.run.until("items chat", "the chat's card", |state| {
            state
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == card.as_str()))
        })?;
        thread::sleep(SETTLE);
        self.scan("chat")
    }

    /// Finds the words of `view` on the screen; a click on the view's empty top first, so the window has the keyboard
    /// and a press serial for the clipboard.
    fn scan(&mut self, view: &str) -> SandboxResult {
        let area = self.run.json(&format!("area {view}"))?;
        let empty = area["empty"]
            .as_array()
            .and_then(|at| Some((at.first()?.as_f64()?, at.get(1)?.as_f64()?)))
            .ok_or_else(|| format!("no messages area: {area}"))?;
        let at = (format!("{:.0}", empty.0).parse()?, format!("{:.0}", empty.1).parse()?);
        self.run.click_with(at, BUTTON_LEFT)?;
        self.run.park()?;
        thread::sleep(SETTLE);
        let answer = self.run.question_within(&format!("scan {view}"), SCAN_WAIT)?;
        let found: Value = serde_json::from_str(&answer).map_err(|error| format!("scan {view}: {error}"))?;
        save(&format!("words-{view}.json"), &found.to_string())?;
        self.words = words_of(&found);
        step(&format!("{view}: {} words found", self.words.len()));
        if self.words.is_empty() {
            return Err(format!("no words found in {view}: {answer}").into());
        }
        Ok(())
    }

    /// How long the app takes to draw a frame of the window, noted: over 400 ms, a hand's double-click reaches it
    /// as two single clicks.
    fn frame_time(&mut self, what: &str) -> SandboxResult {
        let mut times = Vec::new();
        for _ in 0..3 {
            self.run.ok("frame")?;
            let line = self
                .run
                .running
                .line_where(WAIT, |line| line.starts_with("frame "))
                .map_err(|error| format!("no frame: {error:?}"))?;
            times.push(line.trim_start_matches("frame ").to_owned());
            thread::sleep(STEP);
        }
        note(format!("{what}: a frame of the window takes {} ms", times.join(", ")));
        Ok(())
    }

    fn word(&self, text: &str) -> SandboxResult<Word> {
        self.words
            .iter()
            .find(|word| word.text == text)
            .cloned()
            .ok_or_else(|| format!("the word {text:?} is not on the screen").into())
    }

    /// Puts the marker on the clipboard.
    fn mark(&mut self) -> SandboxResult {
        self.sandbox
            .set_clipboard(vec![(PLAIN.to_owned(), MARKER.as_bytes().to_vec())])?;
        thread::sleep(STEP);
        Ok(())
    }

    /// The clipboard's text once it is not the marker; the marker if it stays.
    fn clipboard(&self) -> String {
        let read = || -> Option<String> {
            let offers = self.sandbox.read_clipboard().ok()?;
            let plain = offers
                .iter()
                .find(|(kind, _)| kind == PLAIN)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())?;
            (plain != MARKER).then_some(plain)
        };
        wait_until(Duration::from_secs(5), read).unwrap_or_else(|| MARKER.to_owned())
    }

    /// Drags from inside word `first` to inside word `last`, then presses Ctrl+C; the copy, saved and shot as
    /// `name`.
    fn drag_copy(&mut self, (first, last): (&str, &str), view: &str, name: &str) -> SandboxResult<String> {
        let (from, to) = (self.word(first)?, self.word(last)?);
        self.mark()?;
        self.run.drag(from.left, to.right)?;
        let selected = self.run.json(&format!("selection {view}"))?;
        save(&format!("{name}.selection.json"), &selected.to_string())?;
        self.run.press("ctrl+c")?;
        let copy = self.clipboard();
        save(&format!("{name}.txt"), &copy)?;
        step(&format!(
            "{name}: drag {:?} -> {:?} copied {copy:?}",
            from.left, to.right
        ));
        // niri puts a screenshot on its clipboard, so the shot comes after the read
        AppRun::shot(self.sandbox, name)?;
        Ok(copy)
    }

    /// A double-click at `at`, then Ctrl+C; the copy, saved and shot as `name`. A busy host can take the two clicks
    /// for two single ones (the app counts a second press as a double-click only within 400 ms of the first), so a
    /// hand waits and tries again, eight times at most. `None`, noted, when no try reached the app as a double-click.
    fn double_click_copy(&mut self, at: (u32, u32), view: &str, name: &str) -> SandboxResult<Option<String>> {
        const TRIES: usize = 8;
        self.mark()?;
        let mut selected = Value::Null;
        for attempt in 1..=TRIES {
            self.run.double_click(at)?;
            selected = self.run.json(&format!("selection {view}"))?;
            if selected.get("from").is_some() {
                step(&format!("{name}: the double-click selected on try {attempt}"));
                break;
            }
            thread::sleep(SETTLE * 2);
        }
        save(&format!("{name}.selection.json"), &selected.to_string())?;
        if selected.get("from").is_none() {
            note(format!(
                "{name}: no double-click at {at:?} reached the app in {TRIES} tries (two single clicks)"
            ));
            return Ok(None);
        }
        self.run.press("ctrl+c")?;
        let copy = self.clipboard();
        save(&format!("{name}.txt"), &copy)?;
        step(&format!("{name}: double-click {at:?} copied {copy:?}"));
        AppRun::shot(self.sandbox, name)?;
        Ok(Some(copy))
    }

    /// A double-click on word `text` copies the word.
    fn word_double_click(&mut self, text: &str, view: &str, name: &str) -> SandboxResult {
        let at = self.word(text)?.middle();
        if let Some(copy) = self.double_click_copy(at, view, name)? {
            check(
                &format!("{name}: a double-click on {text:?} copies the word"),
                copy == text,
                || format!("the copy is {copy:?}"),
            );
        }
        Ok(())
    }

    /// Drags from `first` to `last` and checks the copy is the part of `full` between them.
    fn expect(&mut self, (first, last): (&str, &str), full: &str, (view, name): (&str, &str)) -> SandboxResult {
        let copy = self.drag_copy((first, last), view, name)?;
        check(
            &format!("{name}: a drag from {first:?} to {last:?} copies that part of {full:?}"),
            spans(&copy, full, (first, last)),
            || format!("the copy is {copy:?}"),
        );
        Ok(())
    }

    fn post(&mut self, theme: &str) -> SandboxResult {
        let both = format!("{SUBJECT}\n{BODY}");
        let names = |what: &str| format!("channel-{what}-{theme}");
        for word in ["launch", "body"] {
            let message = self.word(word)?.message;
            check(
                &format!("channel {theme}: the word {word:?} is found in the post"),
                message == self.service.post,
                || format!("it is in {message}"),
            );
        }
        self.word_double_click("launch", "posts", &names("subject-word"))?;
        self.word_double_click("Walrus", "posts", &names("body-word"))?;
        self.expect(("launch", "heading"), SUBJECT, ("posts", &names("subject")))?;
        self.expect(("body", "paragraph"), BODY, ("posts", &names("body")))?;
        self.expect(("launch", "sentence"), &both, ("posts", &names("subject-body")))?;
        Ok(())
    }

    /// A drag in the text, then a right-click on it and a click on Copy.
    fn right_click_copy(&mut self) -> SandboxResult {
        let copy = self.drag_copy(("Walrus", "sentence"), "posts", "channel-before-menu")?;
        let at = self.word("body")?.middle();
        self.run.click_with(at, BUTTON_RIGHT)?;
        let menu = self
            .run
            .until("menu posts", "the selection's menu", |menu| menu["open"] == true);
        // niri puts a screenshot on its clipboard, so the marker comes after the shot
        AppRun::shot(self.sandbox, "channel-menu-light")?;
        check(
            "channel: a right-click on the selected text opens its menu",
            menu.is_ok(),
            || format!("{menu:?}"),
        );
        self.mark()?;
        // the menu's one row, Copy, is under its top left corner, where the pointer is
        self.run.click_with((at.0 + 40, at.1 + 18), BUTTON_LEFT)?;
        let copied = self.clipboard();
        save("channel-menu-copy.txt", &copied)?;
        check(
            "channel: the right-click Copy copies what Ctrl+C copies",
            copied == copy && spans(&copied, BODY, ("Walrus", "sentence")),
            || format!("Copy gave {copied:?}, Ctrl+C gave {copy:?}"),
        );
        Ok(())
    }

    fn card(&mut self, view: &str, place: &str) -> SandboxResult {
        let name = |what: &str| format!("{place}-card-{what}");
        self.word_double_click("title", view, &name("word"))?;
        self.expect(("Ibex", "title"), "Ibex card title", (view, &name("text")))?;
        self.expect(("Lemur", "words"), "Lemur rich inline words", (view, &name("rich")))?;
        self.expect(
            ("Gecko", "otterbranch"),
            "Owner\nGecko made-up team\nBranch\notterbranch",
            (view, &name("facts")),
        )?;
        self.expect(("Panda", "side"), "Panda left side", (view, &name("column")))?;
        self.expect(
            ("Panda", "half"),
            "Panda left side\nKoala right half",
            (view, &name("columns")),
        )?;
        self.expect(("Ready", "Ready"), "Ready", (view, &name("cell")))?;
        self.expect(("Notes", "Notes"), "Notes", (view, &name("cell-left")))?;
        let down = self.drag_copy(("State", "Waiting"), view, &name("table-down"))?;
        note(format!(
            "{place} card: a drag down the right column from State to Waiting copies {down:?}"
        ));
        self.link(view, place)?;
        self.clamped(view, place)
    }

    /// A drag over the text that opens a link selects it and opens nothing; a click on it opens the link.
    fn link(&mut self, view: &str, place: &str) -> SandboxResult {
        let before = self.sandbox.opened()?.len();
        self.expect(
            ("Open", "item"),
            "Open the hedgehog item",
            (view, &format!("{place}-card-link")),
        )?;
        thread::sleep(SETTLE);
        let after_drag = self.sandbox.opened()?;
        check(
            &format!("{place} card: a drag over the link's text opens nothing"),
            after_drag.len() == before,
            || format!("it opened {:?}", &after_drag[before..]),
        );
        let at = self.word("hedgehog")?.middle();
        self.run.click_with(at, BUTTON_LEFT)?;
        let opened = wait_until(WAIT, || {
            self.sandbox.opened().ok().filter(|opened| opened.len() > before)
        });
        check(
            &format!("{place} card: a click on the link's text still opens the link"),
            opened
                .as_ref()
                .and_then(|opened| opened.last())
                .is_some_and(|last| last.args.iter().any(|arg| arg == LINK)),
            || format!("the click opened {opened:?}"),
        );
        self.run.park()?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The text cut to two lines: a double-click on its "…" and a drag to the "…" take all of it.
    fn clamped(&mut self, view: &str, place: &str) -> SandboxResult {
        let full = clamped_text();
        let Some(ellipsis) = self.words.iter().find(|word| word.text == full).cloned() else {
            check(
                &format!("{place} card: a double-click on the cut text's ellipsis selects all of it"),
                false,
                || "no point on the screen selects all of the cut text".to_owned(),
            );
            return Ok(());
        };
        for (spot, at) in [("middle", ellipsis.middle()), ("left", ellipsis.left)] {
            let Some(copy) = self.double_click_copy(at, view, &format!("{place}-card-ellipsis-{spot}"))? else {
                continue;
            };
            check(
                &format!("{place} card: a double-click on the cut text's ellipsis ({spot}, {at:?}) copies all of it"),
                copy == full,
                || format!("the copy is {copy:?}"),
            );
        }
        let from = self.word("Clamped")?;
        self.mark()?;
        self.run.drag(from.left, ellipsis.right)?;
        self.run.press("ctrl+c")?;
        let copy = self.clipboard();
        save(&format!("{place}-card-clamped.txt"), &copy)?;
        AppRun::shot(self.sandbox, &format!("{place}-card-clamped"))?;
        check(
            &format!("{place} card: a drag from the cut text's start to its ellipsis copies the rest of it"),
            copy.ends_with("hidden tail") && full.ends_with(&copy) && copy.len() + "Clamped".len() >= full.len(),
            || format!("the copy is {copy:?}"),
        );
        Ok(())
    }

    /// A drag from the first post's subject to the last post: each post whole, the card post as its stored content.
    fn over_several_posts(&mut self) -> SandboxResult {
        let copy = self.drag_copy(("launch", "budget"), "posts", "channel-several")?;
        for (what, wanted) in [
            ("the subject", SUBJECT),
            ("the post's text", BODY),
            ("the card post's stored content", CARD_WORDS),
            ("the last post", BUDGET),
        ] {
            check(
                &format!("channel: a drag over several posts copies {what}"),
                copy.contains(wanted),
                || format!("no {wanted:?} in {copy:?}"),
            );
        }
        check(
            "channel: a drag over several posts copies the card's stored content, not its drawn text",
            !copy.contains("Ibex card title"),
            || copy.clone(),
        );
        Ok(())
    }

    fn thread(&mut self, theme: &str) -> SandboxResult {
        let post = self.service.budget.clone();
        self.run.ok(&format!("open-thread {post}"))?;
        let reply = self.service.reply.clone();
        self.run.until("items thread", "the thread's reply", |state| {
            state
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == reply.as_str()))
        })?;
        thread::sleep(SETTLE);
        self.scan("thread")?;
        let in_reply = self
            .words
            .iter()
            .any(|word| word.text == "crew" && word.message == self.service.reply);
        check("thread: the reply's words are found in the reply", in_reply, || {
            "no word crew in the reply".to_owned()
        });
        self.expect(("will", "crew"), REPLY, ("thread", &format!("thread-reply-{theme}")))?;
        self.run.ok("close-thread")?;
        thread::sleep(SETTLE);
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
        "open-thread" | "close-thread" => shell.read(cx).channel().cloned().map_or_else(
            || "no channel".to_owned(),
            |channel| {
                channel.update(cx, |channel, cx| {
                    if verb == "open-thread" {
                        channel.open_thread(rest.to_owned(), window, cx);
                    } else {
                        channel.close_thread(cx);
                    }
                });
                "ok".to_owned()
            },
        ),
        "frame" => {
            let start = Instant::now();
            window.on_next_frame(move |_, _| say(&format!("frame {}", start.elapsed().as_millis())));
            window.refresh();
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
                    |chosen| {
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

/// The verbs on one chat view: `items`, `selection`, `menu`, `area` and `scan`.
fn on_view(
    shell: &Entity<teams_ui::shell::Shell>,
    verb: &str,
    rest: &str,
    window: &mut Window,
    cx: &mut App,
) -> String {
    let Some(view) = view_named(shell, rest, cx) else {
        return format!("no view {rest}");
    };
    match verb {
        "items" => {
            let items: Vec<Value> = view
                .read(cx)
                .items()
                .iter()
                .filter_map(|item| match item {
                    Item::Message(message) => Some(json!({"id": message.id})),
                    _ => None,
                })
                .collect();
            Value::Array(items).to_string()
        }
        "selection" => view
            .read(cx)
            .text_selection()
            .range()
            .map_or_else(
                || json!({}),
                |(from, to)| {
                    json!({
                        "from": from.message.id.as_ref(), "from_path": from.path, "from_offset": from.offset,
                        "to": to.message.id.as_ref(), "to_path": to.path, "to_offset": to.offset,
                    })
                },
            )
            .to_string(),
        "menu" => json!({"open": view.read(cx).text_selection().menu().is_some()}).to_string(),
        "area" => view.read(cx).messages_area().get().map_or_else(
            || "{}".to_owned(),
            |area| {
                let scale = window.scale_factor();
                let x = f32::from(area.origin.x) + f32::from(area.size.width) / 2.0;
                json!({"empty": [x * scale, (f32::from(area.origin.y) + 4.0) * scale]}).to_string()
            },
        ),
        "scan" => scan(&view, window, cx).to_string(),
        other => format!("unknown {other}"),
    }
}

/// A word found by [`scan`]: the points of the grid where a double-click selects it.
struct Found {
    key: (String, Vec<usize>, usize, Vec<usize>, usize),
    text: String,
    message: String,
    points: Vec<(f32, f32)>,
}

/// Each word of `view` on the screen, found by a double-click at each point of a grid over its messages: its text,
/// its message and, on the middle row of its points, the second point from each end (inside the word, off its
/// edges).
fn scan(view: &Entity<ChatView>, window: &mut Window, cx: &mut App) -> Value {
    let Some(area) = view.read(cx).messages_area().get() else {
        return json!({"error": "no messages area"});
    };
    let outside = gpui::point(gpui::px(-50.0), gpui::px(-50.0));
    let mut found: Vec<Found> = Vec::new();
    let mut seen = HashSet::new();
    let mut y = f32::from(area.top()) + SCAN_Y;
    while y < f32::from(area.bottom()) - SCAN_Y {
        let mut x = f32::from(area.left()) + SCAN_X;
        while x < f32::from(area.right()) - SCAN_X {
            let at = gpui::point(gpui::px(x), gpui::px(y));
            let _ = view.read(cx).text_selection().clear();
            press_twice(window, cx, at, outside, |cx| {
                let Some((from, to)) = view.read(cx).text_selection().range() else {
                    return;
                };
                if from.message != to.message || from == to {
                    return;
                }
                let key = (
                    from.message.id.to_string(),
                    from.path.clone(),
                    from.offset,
                    to.path.clone(),
                    to.offset,
                );
                if let Some(word) = found.iter_mut().find(|word| word.key == key) {
                    word.points.push((x, y));
                    return;
                }
                if !seen.insert(key.clone()) {
                    return;
                }
                view.update(cx, |view, cx| view.copy_selection(cx));
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if text.trim().is_empty() {
                    return;
                }
                found.push(Found {
                    message: key.0.clone(),
                    key,
                    text,
                    points: vec![(x, y)],
                });
            });
            x += SCAN_X;
        }
        y += SCAN_Y;
    }
    view.update(cx, |view, cx| {
        let _ = view.text_selection().clear();
        cx.notify();
    });
    let scale = window.scale_factor();
    let words: Vec<Value> = found.iter().map(|word| placed(word, scale)).collect();
    Value::Array(words)
}

/// The left and right points of `word` on the middle row of its points, in screen pixels.
fn placed(word: &Found, scale: f32) -> Value {
    let mut rows: Vec<f32> = word.points.iter().map(|point| point.1).collect();
    rows.dedup();
    let row = rows.get(rows.len() / 2).copied().unwrap_or_default();
    let mut xs: Vec<f32> = word
        .points
        .iter()
        .filter(|point| (point.1 - row).abs() < f32::EPSILON)
        .map(|point| point.0)
        .collect();
    xs.sort_by(f32::total_cmp);
    let inner = usize::from(xs.len() >= 3);
    let left = xs.get(inner).copied().unwrap_or_default();
    let right = xs.get(xs.len().saturating_sub(1 + inner)).copied().unwrap_or_default();
    json!({
        "text": word.text,
        "message": word.message,
        "left": [left * scale, row * scale],
        "right": [right * scale, row * scale],
    })
}

/// A second press of a double-click at `at`, `read` while the button is down, then the button up at `outside`, so
/// that no click opens a link or a card.
fn press_twice(
    window: &mut Window,
    cx: &mut App,
    at: gpui::Point<gpui::Pixels>,
    outside: gpui::Point<gpui::Pixels>,
    read: impl FnOnce(&mut App),
) {
    window.dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: at,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        }),
        cx,
    );
    read(cx);
    window.dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: outside,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
        }),
        cx,
    );
}
