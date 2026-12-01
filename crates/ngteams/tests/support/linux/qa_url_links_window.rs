//! QA of task 1189 (round 1), in the UI sandbox: a web address in a message shows as a link ("When I send url in a
//! message it doesn't show as url in the chat"). The real app runs as a child in the sandbox, as lab account a on
//! `teams-mock`. The parent types with the sandbox's virtual keyboard, pastes through the sandbox's clipboard, clicks
//! with its pointer, and asks the child what the views show through a file in the sandbox dir (`harness = false`: GPUI
//! runs on the process's main thread).
//!
//! - **Sent**: `https://`, `http://` and `www.` addresses typed and sent with Enter, in a 1:1 chat, a group chat, a
//!   reply and a channel post. Each is a link at once (the row that waits for the service) and after the echo, and the
//!   POST carries an anchor for each.
//! - **Forms**: a pasted address then a space, an address at the very end before Enter, several in one message, an
//!   address before `.`, `,` and `)`.
//! - **No link**: an address in inline code and in a block of code; `javascript:`, `data:` and `file:`.
//! - **Received**: b's plain-text address is a link; a click asks the sandbox's no-op opener to open it; a right-click
//!   opens the link menu.
//! - **Shots** of the sent and the received links in Teams Light and Teams Dark.
//!
//! `QA_URL_LINKS_ONLY` (a comma list of check names) runs only those. `QA_URL_LINKS_EVIDENCE` names a directory that
//! gets the screenshots and the results too. Screenshots also go to `target/ui-shots/qa1189-*.png`. Every name, id,
//! address and text is made up.
//!
//! Without weston 15, niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, future, thread};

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
    AB_CHAT, ABC_CHAT, AMS_BASE, CHANNEL, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, MIDDLE_TIER_BASE,
    PRESENCE_BASE, PROVISIONING_BASE, TrouterMock, USER_PROFILE_BASE,
};
use teams_proto::chat::Marks;
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::chat_view::{Body, ChatView, RenderedText};
use teams_ui::compose::{Compose, Mode};
use teams_ui::rich_text::{Block, Rendered};
use teams_ui::shell::{Main, Shell};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA_URL_LINKS_CHILD";
const ONLY_ENV: &str = "QA_URL_LINKS_ONLY";
const EVIDENCE_ENV: &str = "QA_URL_LINKS_EVIDENCE";
const SETTINGS_ENV: &str = "QA_URL_LINKS_SETTINGS";
/// The file in the sandbox dir the parent writes a question to (`<n> <verb>`); the child answers `re <n> <answer>`.
const ASK: &str = "qa1189-ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(40);
const SETTLE: Duration = Duration::from_millis(800);
/// The time between a key and the next, so the app sees each.
const STEP: Duration = Duration::from_millis(120);
/// niri's layout: each window takes the whole screen, and no hot corner.
const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
const SCREEN: (u32, u32) = (1280, 800);
/// The pointer's left and right buttons (`BTN_LEFT`, `BTN_RIGHT`).
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

/// b's message from another client: a plain-text address and no anchor.
const RECEIVED: &str = "<p>qa1189-received the build is at https://example.com/qa/build-7 today</p>";
const RECEIVED_HREF: &str = "https://example.com/qa/build-7";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV) {
        Ok(_) => child(),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_url_links_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn ensure(holds: bool, what: impl FnOnce() -> String) -> SandboxResult {
    if holds { Ok(()) } else { Err(what().into()) }
}

fn shots_dir() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn evidence_dir() -> Option<PathBuf> {
    std::env::var_os(EVIDENCE_ENV).map(PathBuf::from)
}

fn wanted(name: &str) -> bool {
    std::env::var(ONLY_ENV)
        .ok()
        .is_none_or(|list| list.split(',').map(str::trim).any(|one| one == name))
}

// --- the parent ---

type Check = (&'static str, fn(&mut User<'_>) -> SandboxResult);

const CHECKS: [Check; 10] = [
    ("typed_in_a_1on1", typed_in_a_1on1),
    ("typed_in_a_group_chat", typed_in_a_group_chat),
    ("typed_in_a_reply", typed_in_a_reply),
    ("typed_in_a_channel_post", typed_in_a_channel_post),
    ("pasted_then_space", pasted_then_space),
    ("last_before_enter", last_before_enter),
    ("trailing_marks", trailing_marks),
    ("code_keeps_text", code_keeps_text),
    ("other_schemes", other_schemes),
    ("received_link", received_link),
];

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: NIRI_CONFIG,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_url_links_window", &options)? else {
        return Ok(());
    };
    let settings = sandbox.path("settings.toml");
    let child = sandbox.spawn(
        &std::env::current_exe()?,
        &[],
        &[(CHILD_ENV, "app"), (SETTINGS_ENV, &settings.display().to_string())],
    )?;
    let running = Running::new(child)?;
    let mut user = User::start(&sandbox, running)?;
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    for (name, check) in CHECKS {
        if wanted(name) {
            user.run_check(name, check, &mut passed, &mut failed);
        }
    }
    let quit = user.ask("quit").and_then(|_| {
        let (status, stderr) = user.running.finish(WAIT)?;
        ensure(status.success(), || format!("the app exited {status}: {stderr}"))
    });
    let mut summary = String::new();
    for name in &passed {
        let _ = writeln!(summary, "pass {name}");
    }
    for (name, why) in &failed {
        let _ = writeln!(summary, "FAIL {name}: {why}");
    }
    say(&summary);
    if let Some(dir) = evidence_dir() {
        let _ = fs::write(dir.join("results.txt"), &summary);
    }
    say(&format!(
        "qa_url_links_window: {} passed, {} failed",
        passed.len(),
        failed.len()
    ));
    quit?;
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("{} checks failed", failed.len()).into())
    }
}

/// A link as the view draws it, or as the parent expects it: its text and its `href`.
type Link = (String, String);

fn links(pairs: &[(&str, &str)]) -> Vec<Link> {
    pairs
        .iter()
        .map(|(text, href)| ((*text).to_owned(), (*href).to_owned()))
        .collect()
}

fn links_of(value: &Value) -> Vec<Link> {
    value["links"]
        .as_array()
        .map(|all| {
            all.iter()
                .map(|pair| {
                    (
                        pair[0].as_str().unwrap_or_default().to_owned(),
                        pair[1].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The first message (or waiting row) in `list` whose text holds `mark`.
fn row_with<'v>(state: &'v Value, list: &str, mark: &str) -> Option<&'v Value> {
    state[list]
        .as_array()?
        .iter()
        .find(|row| row["text"].as_str().is_some_and(|text| text.contains(mark)))
}

struct User<'a> {
    sandbox: &'a Sandbox,
    running: Running,
    input: VirtualInput,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, running: Running) -> SandboxResult<Self> {
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| format!("no ready line: {error:?}"))?;
        let mut user = Self {
            sandbox,
            running,
            input: sandbox.input()?,
            asked: 0,
        };
        user.park()?;
        user.answer_ok("open-ab")?;
        thread::sleep(SETTLE);
        Ok(user)
    }

    fn run_check(
        &mut self,
        name: &str,
        check: fn(&mut User<'_>) -> SandboxResult,
        passed: &mut Vec<String>,
        failed: &mut Vec<(String, String)>,
    ) {
        say(&format!("check {name}"));
        match check(self) {
            Ok(()) => {
                say(&format!("  pass {name}"));
                passed.push(name.to_owned());
            }
            Err(error) => {
                say(&format!("  FAIL {name}: {error}"));
                let _ = self.shot(&format!("failed-{name}"));
                failed.push((name.to_owned(), error.to_string()));
            }
        }
        // the next check starts in the a–b chat, Teams Light, with an empty box
        let _ = self.press("escape");
        let _ = self.answer_ok("theme-light");
        let _ = self.answer_ok("open-ab");
        thread::sleep(SETTLE);
    }

    fn ask(&mut self, verb: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.sandbox.path(&format!("{ASK}.staged"));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.sandbox.path(ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
    }

    fn answer_ok(&mut self, verb: &str) -> SandboxResult {
        let answer = self.ask(verb)?;
        ensure(answer == "ok", || format!("{verb}: {answer}"))
    }

    fn state(&mut self) -> SandboxResult<Value> {
        Ok(serde_json::from_str(&self.ask("state")?)?)
    }

    fn until(&mut self, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let start = Instant::now();
        loop {
            let state = self.state()?;
            if wanted(&state) {
                return Ok(state);
            }
            if start.elapsed() > WAIT {
                return Err(format!("{what}: never came; last {state}").into());
            }
            thread::sleep(POLL);
        }
    }

    fn press(&mut self, spec: &str) -> SandboxResult {
        let (modifiers, key) =
            ui_sandbox::input::parse_key(spec, self.input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
        self.input.key_with(&modifiers, key)?;
        thread::sleep(STEP);
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> SandboxResult {
        self.input.type_text(text)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// Pastes `text` with Ctrl+V, as a copy in another program put it on the clipboard.
    fn paste(&mut self, text: &str) -> SandboxResult {
        let bytes = text.as_bytes().to_vec();
        self.sandbox.set_clipboard(vec![
            ("text/plain;charset=utf-8".to_owned(), bytes.clone()),
            ("text/plain".to_owned(), bytes),
        ])?;
        self.press("ctrl+v")
    }

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(300, 23)
    }

    /// A screenshot as `qa1189-<name>.png`, under `target/ui-shots/` and the evidence dir.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        let file = format!("qa1189-{name}.png");
        let png = self.sandbox.screenshot(&file, false)?;
        let kept = shots_dir()?.join(&file);
        fs::copy(&png, &kept)?;
        if let Some(dir) = evidence_dir() {
            let dir = dir.join("shots");
            fs::create_dir_all(&dir)?;
            fs::copy(&png, dir.join(&file))?;
        }
        Ok(kept)
    }

    fn settled_shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.park()?;
        thread::sleep(SETTLE);
        self.shot(name)
    }

    /// The same screen in Teams Light and Teams Dark; Teams Light after.
    fn shots_in_both_themes(&mut self, name: &str) -> SandboxResult {
        self.settled_shot(&format!("{name}-light"))?;
        self.answer_ok("theme-dark")?;
        self.settled_shot(&format!("{name}-dark"))?;
        self.answer_ok("theme-light")?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The box of the view shown takes the keys.
    fn focus_box(&mut self) -> SandboxResult {
        self.answer_ok("focus")?;
        self.until("the box focused", |state| state["box"]["focused"] == true)?;
        Ok(())
    }

    /// The bodies of the POSTs to the service that hold `mark`, the newest last.
    fn posted(&mut self, mark: &str) -> SandboxResult<Vec<String>> {
        let bodies: Value = serde_json::from_str(&self.ask(&format!("sent POST {mark}"))?)?;
        Ok(bodies
            .as_array()
            .map(|all| all.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default())
    }

    /// The `content` of the newest POST that holds `mark`.
    fn posted_content(&mut self, mark: &str) -> SandboxResult<String> {
        let start = Instant::now();
        loop {
            if let Some(body) = self.posted(mark)?.last() {
                let body: Value = serde_json::from_str(body)?;
                return Ok(body["content"].as_str().unwrap_or_default().to_owned());
            }
            if start.elapsed() > WAIT {
                return Err(format!("no POST with {mark}").into());
            }
            thread::sleep(POLL);
        }
    }

    /// Types `text` in the box of the view shown and sends it with Enter. Then it checks that the message shows
    /// `want` as its links, at once and after the service's echo, and that the POST has an anchor for each.
    fn send_and_check(&mut self, mark: &str, text: &str, want: &[Link]) -> SandboxResult<String> {
        self.focus_box()?;
        self.type_text(text)?;
        self.press("enter")?;
        self.check_sent(mark, want)
    }

    fn check_sent(&mut self, mark: &str, want: &[Link]) -> SandboxResult<String> {
        // at once: the row that waits for the service, or the message if the echo came first
        let first = self.until(&format!("{mark} shown"), |state| {
            row_with(state, "pending", mark).is_some() || row_with(state, "items", mark).is_some()
        })?;
        let (where_first, row) = row_with(&first, "pending", mark)
            .map(|row| ("waiting row", row))
            .or_else(|| row_with(&first, "items", mark).map(|row| ("message", row)))
            .ok_or("no row")?;
        let at_once = links_of(row);
        say(&format!("  {mark}: first seen as the {where_first}: {at_once:?}"));
        ensure(at_once == want, || {
            format!("{mark} at once ({where_first}): links {at_once:?}, expected {want:?}")
        })?;
        let echoed = self.until(&format!("{mark} echoed"), |state| {
            row_with(state, "items", mark).is_some_and(|row| row["own"] == true)
                && row_with(state, "pending", mark).is_none()
        })?;
        let after = links_of(row_with(&echoed, "items", mark).ok_or("no message")?);
        ensure(after == want, || {
            format!("{mark} after the echo: links {after:?}, expected {want:?}")
        })?;
        let content = self.posted_content(mark)?;
        let anchors = content.matches("<a ").count();
        ensure(anchors == want.len(), || {
            format!(
                "{mark}: the POST has {anchors} anchors, expected {}: {content}",
                want.len()
            )
        })?;
        for (_, href) in want {
            let attribute = format!("href=\"{}\"", href.replace('&', "&amp;"));
            ensure(content.contains(&attribute), || {
                format!("{mark}: the POST has no {attribute}: {content}")
            })?;
        }
        ensure(echoed["box"]["text"].as_str().is_some_and(str::is_empty), || {
            format!("{mark}: the box is not empty after Enter: {}", echoed["box"])
        })?;
        Ok(content)
    }
}

// --- the checks ---

/// The user's own case: each form typed, Enter, in the a–b chat; shots in both themes.
fn typed_in_a_1on1(user: &mut User<'_>) -> SandboxResult {
    let want = links(&[
        ("https://example.com/qa/one", "https://example.com/qa/one"),
        ("http://example.org/qa/two", "http://example.org/qa/two"),
        ("www.example.net/qa/three", "https://www.example.net/qa/three"),
    ]);
    user.send_and_check(
        "qa1189-typed",
        "qa1189-typed see https://example.com/qa/one and http://example.org/qa/two and www.example.net/qa/three ok",
        &want,
    )?;
    user.shots_in_both_themes("sent")
}

fn typed_in_a_group_chat(user: &mut User<'_>) -> SandboxResult {
    user.answer_ok("open-abc")?;
    thread::sleep(SETTLE);
    let want = links(&[
        ("https://example.com/qa/group", "https://example.com/qa/group"),
        ("www.example.org/qa/group", "https://www.example.org/qa/group"),
    ]);
    user.send_and_check(
        "qa1189-group",
        "qa1189-group plan at https://example.com/qa/group and www.example.org/qa/group thanks",
        &want,
    )?;
    user.settled_shot("group").map(|_| ())
}

fn typed_in_a_reply(user: &mut User<'_>) -> SandboxResult {
    user.answer_ok("reply-to-b")?;
    user.until("the reply box", |state| state["box"]["mode"] == "reply")?;
    let want = links(&[("https://example.com/qa/reply", "https://example.com/qa/reply")]);
    let content = user.send_and_check(
        "qa1189-reply",
        "qa1189-reply the answer is at https://example.com/qa/reply now",
        &want,
    )?;
    ensure(content.contains("<blockquote"), || {
        format!("the reply's POST has no quote: {content}")
    })?;
    user.settled_shot("reply").map(|_| ())
}

fn typed_in_a_channel_post(user: &mut User<'_>) -> SandboxResult {
    user.answer_ok("open-channel")?;
    user.until("the channel", |state| state["view"] == "channel")?;
    thread::sleep(SETTLE);
    let want = links(&[
        ("https://example.com/qa/post", "https://example.com/qa/post"),
        ("http://example.org/qa/post", "http://example.org/qa/post"),
    ]);
    user.send_and_check(
        "qa1189-post",
        "qa1189-post read https://example.com/qa/post or http://example.org/qa/post please",
        &want,
    )?;
    user.settled_shot("channel").map(|_| ())
}

/// A pasted address is a link in the box once a space ends it; then the message has it.
fn pasted_then_space(user: &mut User<'_>) -> SandboxResult {
    user.focus_box()?;
    user.type_text("qa1189-paste copy ")?;
    user.paste("https://example.com/qa/pasted")?;
    user.type_text(" more")?;
    let state = user.until("the pasted address in the box", |state| {
        state["box"]["text"]
            .as_str()
            .is_some_and(|text| text.ends_with(" more"))
    })?;
    let linked: Vec<&Value> = state["box"]["runs"]
        .as_array()
        .map(|runs| runs.iter().filter(|run| !run["link"].is_null()).collect())
        .unwrap_or_default();
    ensure(
        linked.len() == 1 && linked[0]["t"] == "https://example.com/qa/pasted",
        || format!("the box after paste and space: {}", state["box"]),
    )?;
    user.settled_shot("pasted-in-box")?;
    user.press("enter")?;
    user.check_sent(
        "qa1189-paste",
        &links(&[("https://example.com/qa/pasted", "https://example.com/qa/pasted")]),
    )
    .map(|_| ())
}

/// The address at the very end, then Enter with no space; and several in one message.
fn last_before_enter(user: &mut User<'_>) -> SandboxResult {
    user.send_and_check(
        "qa1189-last",
        "qa1189-last first www.example.com/qa/a then http://example.com/qa/b and https://example.com/qa/end",
        &links(&[
            ("www.example.com/qa/a", "https://www.example.com/qa/a"),
            ("http://example.com/qa/b", "http://example.com/qa/b"),
            ("https://example.com/qa/end", "https://example.com/qa/end"),
        ]),
    )
    .map(|_| ())
}

/// `.`, `,` and `)` after an address stay text.
fn trailing_marks(user: &mut User<'_>) -> SandboxResult {
    let content = user.send_and_check(
        "qa1189-marks",
        "qa1189-marks see https://example.com/qa/dot. and https://example.com/qa/comma, and (https://example.com/qa/paren) end",
        &links(&[
            ("https://example.com/qa/dot", "https://example.com/qa/dot"),
            ("https://example.com/qa/comma", "https://example.com/qa/comma"),
            ("https://example.com/qa/paren", "https://example.com/qa/paren"),
        ]),
    )?;
    for after in ["</a>. and", "</a>, and", "</a>) end"] {
        ensure(content.contains(after), || {
            format!("no {after:?} in the POST: {content}")
        })?;
    }
    Ok(())
}

/// An address in inline code and in a block of code stays text.
fn code_keeps_text(user: &mut User<'_>) -> SandboxResult {
    user.focus_box()?;
    user.type_text("qa1189-code run ")?;
    user.until("the text typed", |state| {
        state["box"]["text"].as_str().is_some_and(|text| text.ends_with("run "))
    })?;
    user.answer_ok("inline-code")?;
    user.type_text("curl https://example.com/qa/inline")?;
    user.until("the code typed", |state| {
        state["box"]["text"]
            .as_str()
            .is_some_and(|text| text.ends_with("/qa/inline"))
    })?;
    user.answer_ok("inline-code")?;
    user.type_text(" then")?;
    user.press("shift+enter")?;
    user.press("ctrl+shift+b")?;
    user.type_text("wget https://example.com/qa/block ")?;
    let state = user.until("the block typed", |state| {
        state["box"]["text"]
            .as_str()
            .is_some_and(|text| text.ends_with("/qa/block "))
    })?;
    let linked = state["box"]["runs"]
        .as_array()
        .map_or(0, |runs| runs.iter().filter(|run| !run["link"].is_null()).count());
    ensure(linked == 0, || format!("a link in code in the box: {}", state["box"]))?;
    user.settled_shot("code-in-box")?;
    user.press("ctrl+enter")?;
    let content = user.check_sent("qa1189-code", &[])?;
    ensure(
        content.contains("<code>curl https://example.com/qa/inline</code> then")
            && content.contains("https://example.com/qa/block"),
        || format!("the code lost its text: {content}"),
    )?;
    user.settled_shot("code-sent").map(|_| ())
}

/// `javascript:`, `data:` and `file:` never become links.
fn other_schemes(user: &mut User<'_>) -> SandboxResult {
    user.send_and_check(
        "qa1189-schemes",
        "qa1189-schemes javascript:alert(1) data:text/html,hi file:///etc/hosts ftp://example.com/qa end",
        &[],
    )
    .map(|_| ())
}

/// b's plain-text address: a link; a click opens it through the opener; a right-click opens the link menu.
fn received_link(user: &mut User<'_>) -> SandboxResult {
    user.answer_ok("b-posts")?;
    let state = user.until("b's message", |state| {
        row_with(state, "items", "qa1189-received").is_some()
    })?;
    let row = row_with(&state, "items", "qa1189-received").ok_or("no row")?;
    let want = links(&[(RECEIVED_HREF, RECEIVED_HREF)]);
    ensure(links_of(row) == want, || format!("b's message: {row}"))?;
    let id = row["id"].as_str().unwrap_or_default().to_owned();
    user.shots_in_both_themes("received")?;
    let mut at = (0, 0);
    for theme in ["dark", "light"] {
        user.answer_ok(&format!("theme-{theme}"))?;
        let png = user.settled_shot(&format!("received-find-{theme}"))?;
        let state = user.state()?;
        at = link_on_screen(&png, &state, &id)?;
        say(&format!("  the link in {theme}: at {},{}", at.0, at.1));
    }
    let (x, y) = at;
    let before = user.sandbox.opened()?.len();
    user.input.click(x, y, LEFT)?;
    let opened = wait_until(WAIT, || {
        user.sandbox.opened().ok().filter(|opened| opened.len() > before)
    })
    .ok_or("a click on the link opened nothing")?;
    let last = opened.last().ok_or("no open")?;
    ensure(last.args.iter().any(|arg| arg == RECEIVED_HREF), || {
        format!("the click opened {last:?}, expected {RECEIVED_HREF}")
    })?;
    say(&format!("  the click asked {} to open {:?}", last.launcher, last.args));
    user.input.click(x, y, RIGHT)?;
    let state = user.until("the link menu", |state| !state["menu"].is_null())?;
    ensure(state["menu"] == RECEIVED_HREF, || {
        format!("the link menu is for {}", state["menu"])
    })?;
    user.shot("received-menu")?;
    user.press("escape")?;
    user.input.click(640, 23, LEFT)?;
    Ok(())
}

/// The face of the group that holds message `id`: its own, or the nearest one above it, as a message under the
/// same header has none.
fn group_face<'s>(state: &'s Value, id: &str) -> Option<&'s Vec<Value>> {
    let items = state["items"].as_array()?;
    let at = items.iter().position(|item| item["id"] == id)?;
    items[..=at]
        .iter()
        .rev()
        .find_map(|item| state["faces"][item["id"].as_str()?].as_array())
}

/// Where a's pointer finds the link of message `id`: the middle of the longest run of the brand colour (the link's
/// underline) right of its group's face, in the rows under its header.
fn link_on_screen(png: &Path, state: &Value, id: &str) -> SandboxResult<(u32, u32)> {
    let shot = image::open(png)?.to_rgb8();
    let face = group_face(state, id).ok_or("no face for the message's group")?;
    let number = |at: usize| face.get(at).and_then(Value::as_f64).unwrap_or_default();
    let (left, top) = (number(0) + number(2), number(1));
    let brand = u32::try_from(state["brand"].as_u64().ok_or("no brand colour")?)?;
    let [_, red, green, blue] = brand.to_be_bytes();
    let near = |pixel: &image::Rgb<u8>| {
        pixel.0[0].abs_diff(red) < 24 && pixel.0[1].abs_diff(green) < 24 && pixel.0[2].abs_diff(blue) < 24
    };
    let mut best: Option<(u32, u32, u32)> = None;
    let (from_y, to_y) = (to_px(top), (to_px(top) + 120).min(shot.height()));
    for y in from_y..to_y {
        let mut run = 0;
        for x in to_px(left)..shot.width() {
            if near(shot.get_pixel(x, y)) {
                run += 1;
            } else {
                if run > best.map_or(0, |(_, _, length)| length) {
                    best = Some((x - run / 2, y, run));
                }
                run = 0;
            }
        }
    }
    let (x, y, length) = best.ok_or("no brand-coloured run beside the message")?;
    ensure(length >= 40, || format!("the longest brand run is {length} px"))?;
    // the underline sits under the text: its middle is a few px higher
    Ok((x, y.saturating_sub(5)))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a place on the screen, non-negative and small"
)]
fn to_px(value: f64) -> u32 {
    value.max(0.0).round() as u32
}

// --- the child: the app on the mock, answering the parent ---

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

/// The mock, with b's message to reply to, and a's engine on it.
struct MockLab {
    runtime: tokio::runtime::Runtime,
    mock: ChatServiceMock,
    _trouter: TrouterMock,
    dir: tempfile::TempDir,
    /// b's message in the a–b chat that a replies to.
    from_b: String,
}

impl MockLab {
    fn start() -> SandboxResult<(Self, EngineHandle)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        let from_b = mock
            .post_as(LAB_B, AB_CHAT, "<p>Where are the notes?</p>")
            .ok_or("b's post refused")?;
        mock.post_as(LAB_B, ABC_CHAT, "<p>Hi all</p>")
            .ok_or("b's group post refused")?;
        let dir = tempfile::tempdir()?;
        let tokens = Arc::new(Tokens {
            token: mock.token(LAB_A).ok_or("the mock's token for a")?,
            renewals: broadcast::channel(4).0,
        });
        let origin = mock.origin();
        let http = || HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin);
        let transport = Arc::new(http()?);
        let trouter_client = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), trouter.origin())?
            .with_options(Options {
                backoff_base: Duration::from_millis(50),
                backoff_cap: Duration::from_millis(50),
                backoff_jitter_percent: 0,
                ..Options::default()
            });
        let author = Author::new(Mri::new(LAB_A), display_name("bot-a@lab.example.test"));
        let engine = engine::start(Parts {
            calls: None,
            store: Store::open(&support::store_file(dir.path(), Alias::A))?,
            client: Arc::new(Client::new(
                http()?
                    .with_ams(AMS_BASE)?
                    .with_presence(PRESENCE_BASE)?
                    .with_csa(CSA_BASE)?
                    .with_user_profile(USER_PROFILE_BASE)?
                    .with_provisioning(PROVISIONING_BASE)?
                    .with_middle_tier(MIDDLE_TIER_BASE)?,
            )),
            outbox: Outbox::new(transport, author),
            push: Some(Push::new(trouter_client)),
            options: EngineOptions::default(),
            known_names: vec![
                (LAB_B.to_owned(), "Lab B".to_owned()),
                (LAB_C.to_owned(), "Lab C".to_owned()),
            ],
        })?;
        let lab = Self {
            runtime,
            mock,
            _trouter: trouter,
            dir,
            from_b,
        };
        Ok((lab, engine))
    }

    /// The bodies of the requests of `method` the mock got with `mark` in them, as a JSON list.
    fn sent(&self, method: &str, mark: &str) -> String {
        let bodies: Vec<String> = self
            .runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == method)
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .filter(|body| body.contains(mark))
            .collect();
        json!(bodies).to_string()
    }
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let settings_path = PathBuf::from(std::env::var_os(SETTINGS_ENV).ok_or("no settings path")?);
    let (lab, engine) = MockLab::start()?;
    let lab = Arc::new(lab);
    let first = support::started(Alias::A, engine)?;
    let settings = teams_ui::SettingsFile::new(settings_path);
    let runner = support::runner(lab.dir.path())?;
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let in_app = Arc::clone(&lab);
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
                let window = launched.window;
                let _ = window.update(cx, |_, window, _| {
                    after_frames(window, 3, |_, _| say("ready"));
                });
                answer(window, Arc::clone(&in_app), cx);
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
    drop(lab);
    Ok(())
}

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
fn answer(window: WindowHandle<KitRoot>, lab: Arc<MockLab>, cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let ask = PathBuf::from(dir).join(ASK);
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(10)).await;
            let Ok(question) = fs::read_to_string(&ask) else {
                continue;
            };
            let _ = fs::remove_file(&ask);
            let (seq, verb) = question.split_once(' ').unwrap_or((question.as_str(), ""));
            let reply = if verb == "quit" {
                say(&format!("re {seq} ok"));
                cx.update(|cx| cx.quit());
                return;
            } else if verb == "b-posts" {
                lab.mock
                    .post_as(LAB_B, AB_CHAT, RECEIVED)
                    .map_or_else(|| "b's post refused".to_owned(), |_| "ok".to_owned())
            } else if let Some(rest) = verb.strip_prefix("sent ") {
                let (method, mark) = rest.split_once(' ').unwrap_or((rest, ""));
                lab.sent(method, mark)
            } else {
                let from_b = lab.from_b.clone();
                window
                    .update(cx, |kit, window, cx| {
                        let shell = kit
                            .view()
                            .clone()
                            .downcast::<Root>()
                            .ok()?
                            .read(cx)
                            .shell_in(cx)
                            .cloned()?;
                        Some(on_shell(&shell, verb, &from_b, window, cx))
                    })
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "no shell".to_owned())
            };
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

/// The messages view shown: the chat's, or the channel's posts.
fn shown_view(shell: &Entity<Shell>, cx: &App) -> Option<(&'static str, Entity<ChatView>)> {
    let shell = shell.read(cx);
    match shell.main() {
        Main::Chat(_) => shell.chat().map(|chat| ("chat", chat.clone())),
        Main::Channel(_) => shell
            .channel()
            .map(|channel| ("channel", channel.read(cx).posts().clone())),
        _ => None,
    }
}

fn on_shell(shell: &Entity<Shell>, verb: &str, from_b: &str, window: &mut Window, cx: &mut App) -> String {
    match verb {
        "open-ab" | "open-abc" => {
            let chat = if verb == "open-ab" { AB_CHAT } else { ABC_CHAT };
            shell.update(cx, |shell, cx| shell.open_chat(chat.to_owned(), window, cx));
            "ok".to_owned()
        }
        "open-channel" => {
            shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx));
            "ok".to_owned()
        }
        "focus" => shown_view(shell, cx).map_or_else(
            || "no view".to_owned(),
            |(_, view)| {
                let compose = view.read(cx).compose().clone();
                compose.update(cx, |compose, cx| compose.focus(window, cx));
                "ok".to_owned()
            },
        ),
        // as the Reply button of b's message does
        "reply-to-b" => shown_view(shell, cx).map_or_else(
            || "no view".to_owned(),
            |(_, view)| {
                view.update(cx, |view, cx| {
                    view.act(teams_ui::chat_view::MessageAction::Reply, from_b, window, cx);
                });
                "ok".to_owned()
            },
        ),
        // as the formatting bar's inline code button does
        "inline-code" => {
            window.dispatch_action(Box::new(teams_ui::editor::InlineCode), cx);
            "ok".to_owned()
        }
        "theme-dark" | "theme-light" => {
            let key = if verb == "theme-dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            };
            let model = shell.read(cx).settings().clone();
            model.update(cx, |model, cx| {
                model.change(
                    |settings| {
                        settings.appearance.follow_system = false;
                        settings.appearance.theme = key;
                    },
                    cx,
                );
            });
            "ok".to_owned()
        }
        "state" => state_of(shell, window, cx).to_string(),
        other => format!("unknown {other}"),
    }
}

fn state_of(shell: &Entity<Shell>, window: &Window, cx: &App) -> Value {
    let mut state = json!({
        "view": Value::Null,
        "box": Value::Null,
        "items": [],
        "pending": [],
        "faces": {},
        "menu": teams_ui::selection::link_menu(window, cx),
        "brand": teams_ui::theme::current(cx).brand,
    });
    if let Some((kind, view)) = shown_view(shell, cx) {
        let view = view.read(cx);
        state["view"] = json!(kind);
        state["box"] = box_state(view.compose(), window, cx);
        let items: Vec<&teams_ui::chat_view::MessageItem> = view.message_items().collect();
        let newest = &items[items.len().saturating_sub(12)..];
        state["items"] = newest
            .iter()
            .map(|item| match &item.body {
                Body::Text(RenderedText(rendered)) => {
                    json!({"id": item.id, "own": item.own, "text": text_of(rendered), "links": links_in(rendered)})
                }
                _ => json!({"id": item.id, "own": item.own, "text": "", "links": []}),
            })
            .collect();
        state["pending"] = view
            .pending_items()
            .map(|item| {
                item.body.as_ref().map_or_else(
                    || json!({"text": "", "links": []}),
                    |RenderedText(rendered)| json!({"text": text_of(rendered), "links": links_in(rendered)}),
                )
            })
            .collect();
        let mut faces = serde_json::Map::new();
        for item in newest {
            if let Some(bounds) = view.face_bounds(&item.id) {
                faces.insert(
                    item.id.clone(),
                    json!([
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                    ]),
                );
            }
        }
        state["faces"] = Value::Object(faces);
    }
    state
}

/// Every unit's text of a message, one after the other.
fn text_of(rendered: &Rendered) -> String {
    let mut text = String::new();
    walk(&rendered.blocks, &mut |block| match block {
        Block::Text(block) => {
            text.push_str(&block.text);
            text.push('\n');
        }
        Block::Code(code) => {
            for line in &code.lines {
                text.push_str(&line.text);
                text.push('\n');
            }
        }
        _ => {}
    });
    text
}

/// Every link of a message as drawn: its text and its `href`.
fn links_in(rendered: &Rendered) -> Vec<(String, String)> {
    let mut found = Vec::new();
    walk(&rendered.blocks, &mut |block| {
        if let Block::Text(block) = block {
            for link in &block.links {
                let text = block.text.get(link.range.clone()).unwrap_or_default().to_owned();
                found.push((text, link.href.clone()));
            }
        }
    });
    found
}

/// Each block of `blocks`, and of the quotes, lists, forwards and tables in them, in order. A reply's quote is not
/// counted: it is the message replied to.
fn walk(blocks: &[Block], each: &mut impl FnMut(&Block)) {
    for block in blocks {
        match block {
            Block::Quote(_) => {}
            Block::List(list) => list.items.iter().for_each(|item| walk(item, each)),
            Block::Forward(forward) => walk(&forward.blocks, each),
            Block::Table(table) => table.rows.iter().flatten().for_each(|cell| walk(&cell.blocks, each)),
            other => each(other),
        }
    }
}

fn box_state(compose: &Entity<Compose>, window: &Window, cx: &App) -> Value {
    let compose = compose.read(cx);
    let doc = compose.editor().read(cx).doc();
    let mut runs = Vec::new();
    let mut kinds = Vec::new();
    for block in &doc.blocks {
        kinds.push(format!("{:?}", block.kind));
        for run in &block.runs {
            runs.push(json!({
                "t": run.text,
                "link": run.attrs.link,
                "code": run.attrs.marks.contains(Marks::CODE),
            }));
        }
    }
    let mode = match compose.mode() {
        Mode::New => "new",
        Mode::Reply(_) => "reply",
        Mode::Edit { .. } => "edit",
    };
    json!({
        "text": doc.plain_text(),
        "runs": runs,
        "kinds": kinds,
        "mode": mode,
        "focused": compose.focused(window, cx),
    })
}
