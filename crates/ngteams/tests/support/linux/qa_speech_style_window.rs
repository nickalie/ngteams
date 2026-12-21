//! QA of task 1559 (round 1), in the UI sandbox: Correct cleans up a dictated draft. The real app runs as a child in
//! the sandbox, as lab account a on `teams-mock`. The parent types with the sandbox's virtual keyboard and asks the
//! child what the box holds through a file in the sandbox dir (`harness = false`: GPUI runs on the process's main
//! thread).
//!
//! The correcting tool is a made-up `claude` ([`FAKE_CLAUDE`]) first on the app's `PATH`, which holds no directory with
//! a real `claude` or `codex`. It logs its arguments and each question, and gives a fixed answer for each case: the
//! parent's `rules.sed` on the message as it came.
//!
//! - **Dictated draft** (fillers, a word said twice, a false start, a self-correction): the app sends the new
//!   instructions, the preview marks the removed words one by one and keeps the other words, Apply gives the clean
//!   text, and Enter sends it.
//! - **Bold filler**: the tool empties the bold marker of a filler; the preview shows it as removed, and Apply leaves
//!   no bold text.
//! - **Line break**: a space that the tool puts after a line break's marker does not start the new line.
//! - **Russian dictation**, pasted: the same, in Cyrillic.
//! - **Clean draft**: the tool gives it back as it was, so "No corrections needed."
//!
//! `QA_SPEECH_ONLY` (a comma list of check names) runs only those. `QA_SPEECH_EVIDENCE` names a directory that gets
//! the screenshots, the tool's logs and the results too. Screenshots also go to `target/ui-shots/qa1559-*.png`. Every
//! name, id and text is made up.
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
    AB_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, MIDDLE_TIER_BASE, PRESENCE_BASE,
    PROVISIONING_BASE, TrouterMock, USER_PROFILE_BASE,
};
use teams_proto::chat::Marks;
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::compose::Compose;
use teams_ui::shell::{Main, Shell};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA_SPEECH_CHILD";
const ONLY_ENV: &str = "QA_SPEECH_ONLY";
const EVIDENCE_ENV: &str = "QA_SPEECH_EVIDENCE";
const SETTINGS_ENV: &str = "QA_SPEECH_SETTINGS";
const TOOLS_ENV: &str = "QA_SPEECH_TOOLS";

const ASK: &str = "qa1559-ask";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(60);
const SETTLE: Duration = Duration::from_millis(800);
const STEP: Duration = Duration::from_millis(120);

const NIRI_CONFIG: &str = "layout {\n    gaps 0\n    default-column-width { proportion 1.0; }\n    focus-ring {\n        off\n    }\n    border {\n        off\n    }\n}\ngestures {\n    hot-corners {\n        off\n    }\n}\n";
const SCREEN: (u32, u32) = (1280, 800);

/// A made-up Claude Code (`__STATE__` its state directory). It logs its arguments, then answers each question with the
/// message as it came, run through `rules.sed` (`sed -E`, on the JSON-escaped line), and logs the question and answer.
const FAKE_CLAUDE: &str = r#"#!/bin/bash
state="__STATE__"
case "$1" in
  --help)
    printf '%s\n' "Usage: claude [options]" "  --model <model>  Model for the current session: an alias such as 'sonnet' or 'opus'"
    exit 0;;
esac
printf '%s\n' "$@" >> "$state/args.log"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$state/received.log"
  t=$(printf '%s' "$line" | sed 's/.*<message>\\n\(.*\)\\n<\/message>.*/\1/')
  a=$(printf '%s' "$t" | sed -E -f "$state/rules.sed")
  printf '{"type":"result","subtype":"success","is_error":false,"result":"<corrected>%s</corrected>"}\n' "$a" | tee -a "$state/answers.log"
done
"#;

// --- the cases: the draft, what the made-up model answers (sed -E), the clean text ---

const DICTATED: &str = "so um I wanted to to ask about the the release is it on Tuesday no wait Wednesday and uh can \
                        you send the notes thanks";
const DICTATED_CLEAN: &str = "I wanted to ask about the release. Is it on Wednesday? Can you send the notes? Thanks";

const BOLD_DRAFT: &str = "so um the build is green";
/// The model removes "so " and empties the bold marker around "um".
const BOLD_RULES: &str = "s#so (<x[0-9]+>)um(</x[0-9]+>) the build is green#\\1\\2The build is green#\n";
const BOLD_CLEAN: &str = "The build is green";

const BREAK_FIRST: &str = "review the PR";
const BREAK_SECOND: &str = "and uh merge it";
/// The model removes "uh" and, as a real model did in 3 of 3 runs, puts a space after the line break's marker.
const BREAK_RULES: &str = "s#(<x[0-9]+/>)and uh merge it#\\1 and merge it#\n";
const BREAK_CLEAN: &str = "review the PR\nand merge it";

const RUSSIAN: &str = "ну короче я хотел сказать что что релиз будет во вторник нет в среду";
const RUSSIAN_CLEAN: &str = "Я хотел сказать, что релиз будет в среду";

const CLEAN_DRAFT: &str = "The build is green, see you tomorrow";

/// The parts of the new instructions the app must send, and the old part that must be gone.
const SENT_RULES: [&str; 7] = [
    "speech-to-text",
    "remove filler words",
    "remove words and phrases said twice",
    "drop false starts and restarts",
    "keep only the final version",
    "never translate it",
    "<x3></x3>",
];
const OLD_RULE: &str = "fewest changes";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV) {
        Ok(_) => child(),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_speech_style_window: {error}");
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

const CHECKS: [Check; 5] = [
    ("dictated_draft", dictated_draft),
    ("bold_filler", bold_filler),
    ("line_break_space", line_break_space),
    ("russian_dictation", russian_dictation),
    ("clean_draft", clean_draft),
];

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: NIRI_CONFIG,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_speech_style_window", &options)? else {
        return Ok(());
    };
    let tool = FakeTool::install(&sandbox)?;
    let settings = sandbox.path("settings.toml");
    let child = sandbox.spawn(
        &std::env::current_exe()?,
        &[],
        &[
            (CHILD_ENV, "app"),
            (SETTINGS_ENV, &settings.display().to_string()),
            (TOOLS_ENV, &tool.bin.display().to_string()),
            ("PATH", &tool.path),
            ("CLAUDE_CONFIG_DIR", &tool.home.display().to_string()),
            ("CODEX_HOME", &tool.home.display().to_string()),
        ],
    )?;
    let running = Running::new(child)?;
    let mut user = User::start(&sandbox, running, &tool)?;
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    for (name, check) in CHECKS {
        if wanted(name) {
            user.run_check(name, check, &mut passed, &mut failed);
        }
    }
    if let Some(dir) = evidence_dir() {
        for log in ["args.log", "received.log", "answers.log"] {
            let _ = fs::copy(tool.state.join(log), dir.join(format!("tool-{log}")));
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
        "qa_speech_style_window: {} passed, {} failed",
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

/// The made-up tool as the parent sees it.
struct FakeTool {
    bin: PathBuf,
    state: PathBuf,
    home: PathBuf,
    /// The child's `PATH`: `bin`, then the sandbox's own, without any directory holding a real `claude` or `codex`.
    path: String,
}

impl FakeTool {
    fn install(sandbox: &Sandbox) -> SandboxResult<Self> {
        use std::os::unix::fs::PermissionsExt as _;
        let (bin, state, home, commands) = (
            sandbox.path("ai-bin"),
            sandbox.path("ai-state"),
            sandbox.path("ai-home"),
            sandbox.path("ai-commands"),
        );
        for dir in [&bin, &state, &home, &commands] {
            fs::create_dir_all(dir)?;
        }
        let inherited = sandbox
            .client_env()
            .into_iter()
            .find(|(name, _)| *name == "PATH")
            .map(|(_, path)| path)
            .unwrap_or_default();
        let kept: Vec<PathBuf> = std::env::split_paths(&inherited)
            .filter(|dir| !["claude", "codex"].iter().any(|tool| dir.join(tool).exists()))
            .collect();
        for command in ["sed", "tee"] {
            let found = std::env::split_paths(&inherited)
                .map(|dir| dir.join(command))
                .find(|candidate| candidate.is_file())
                .ok_or_else(|| format!("no {command} on the PATH"))?;
            std::os::unix::fs::symlink(found, commands.join(command))?;
        }
        let program = bin.join("claude");
        fs::write(&program, FAKE_CLAUDE.replace("__STATE__", &state.display().to_string()))?;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755))?;
        let path = std::env::join_paths([bin.clone(), commands].into_iter().chain(kept))?
            .into_string()
            .map_err(|_| "a PATH that isn't UTF-8")?;
        let tool = Self { bin, state, home, path };
        tool.rules("")?;
        Ok(tool)
    }

    /// What the made-up model does to the next drafts.
    fn rules(&self, rules: &str) -> SandboxResult {
        fs::write(self.state.join("rules.sed"), rules)?;
        Ok(())
    }

    fn log(&self, name: &str) -> String {
        fs::read_to_string(self.state.join(name)).unwrap_or_default()
    }

    fn answers(&self) -> Vec<String> {
        self.log("answers.log").lines().map(str::to_owned).collect()
    }
}

struct User<'a> {
    sandbox: &'a Sandbox,
    running: Running,
    input: VirtualInput,
    tool: &'a FakeTool,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, running: Running, tool: &'a FakeTool) -> SandboxResult<Self> {
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| format!("no ready line: {error:?}"))?;
        let mut user = Self {
            sandbox,
            running,
            input: sandbox.input()?,
            tool,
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
        let outcome = self.home().and_then(|()| check(self));
        match outcome {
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

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(300, 23)
    }

    /// A screenshot as `qa1559-<name>.png`, under `target/ui-shots/` and the evidence dir.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        let file = format!("qa1559-{name}.png");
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

    /// Back to the start of a check: a's chat with b, an empty, focused small box, Teams Light, the model with no rules.
    fn home(&mut self) -> SandboxResult {
        self.press("escape")?;
        self.press("escape")?;
        self.answer_ok("theme-light")?;
        self.answer_ok("open-ab")?;
        if self.state()?["box"]["expanded"] == true {
            self.answer_ok("focus")?;
            self.press("ctrl+shift+x")?;
        }
        self.answer_ok("focus")?;
        self.press("ctrl+a")?;
        self.press("backspace")?;
        self.tool.rules("")?;
        self.until("an empty, focused box", |state| {
            text(state).is_empty() && state["box"]["focused"] == true && state["box"]["correction"] == "Idle"
        })?;
        Ok(())
    }

    fn type_draft(&mut self, draft: &str) -> SandboxResult {
        self.input.type_text(draft)?;
        self.until("the draft typed", |state| text(state) == draft)?;
        Ok(())
    }

    /// Pastes `draft` with Ctrl+V, as a copy from a speech-to-text tool put it on the clipboard.
    fn paste_draft(&mut self, draft: &str) -> SandboxResult {
        let bytes = draft.as_bytes().to_vec();
        self.sandbox.set_clipboard(vec![
            ("text/plain;charset=utf-8".to_owned(), bytes.clone()),
            ("text/plain".to_owned(), bytes),
        ])?;
        self.press("ctrl+v")?;
        self.until("the draft pasted", |state| text(state) == draft)?;
        Ok(())
    }

    /// Presses Ctrl+Shift+G with the model on `rules`; the box's state when the answer is in.
    fn correct(&mut self, rules: &str) -> SandboxResult<Value> {
        self.tool.rules(rules)?;
        let before = self.tool.answers().len();
        self.press("ctrl+shift+g")?;
        let tool = self.tool;
        wait_until(WAIT, || (tool.answers().len() > before).then_some(()))
            .ok_or("the made-up model was never asked")?;
        let state = self.until("the correction's outcome", |state| {
            state["box"]["correction"] != "Running"
        })?;
        if let Some(answer) = self.tool.answers().last() {
            say(&format!("  answer: {answer}"));
        }
        say(&format!(
            "  outcome {}, preview {}, marks {}",
            state["box"]["correction"], state["box"]["preview"], state["box"]["marks"]
        ));
        Ok(state)
    }

    /// Takes the proposal shown (Ctrl+Shift+G gives it the keys, Enter applies it); the box's state after.
    fn take(&mut self) -> SandboxResult<Value> {
        self.press("ctrl+shift+g")?;
        self.press("enter")?;
        self.until("the correction taken", |state| state["box"]["correction"] == "Idle")
    }

    /// Corrects the draft in the box with the model on `rules`: the proposal must be `clean`, the preview must mark
    /// each of `removed` as taken out and none of `kept`, and Apply must leave `clean` in the box.
    fn cleaned(
        &mut self,
        name: &str,
        rules: &str,
        clean: &str,
        removed: &[&str],
        kept: &[&str],
    ) -> SandboxResult<Value> {
        let draft = text(&self.state()?);
        self.shots_in_both_themes(&format!("{name}-1-draft"))?;
        let state = self.correct(rules)?;
        self.shots_in_both_themes(&format!("{name}-2-preview"))?;
        ensure(state["box"]["correction"] == "Proposed", || {
            format!("{draft:?}: wanted a proposal, got {}", state["box"])
        })?;
        ensure(state["box"]["proposal"] == clean, || {
            format!("the proposal is {}, wanted {clean:?}", state["box"]["proposal"])
        })?;
        let out = marked_words(&state, "Removed");
        let marked: Vec<String> = marked_words(&state, "Removed")
            .into_iter()
            .chain(marked_words(&state, "Added"))
            .collect();
        for word in removed {
            ensure(out.iter().any(|one| one == word), || {
                format!(
                    "the preview does not show {word:?} as removed: {}",
                    state["box"]["marks"]
                )
            })?;
        }
        for word in kept {
            ensure(!marked.iter().any(|one| one == word), || {
                format!("the preview marks the kept word {word:?}: {}", state["box"]["marks"])
            })?;
        }
        let after = self.take()?;
        self.shots_in_both_themes(&format!("{name}-3-applied"))?;
        ensure(text(&after) == clean, || {
            format!("the box holds {:?} after Apply, wanted {clean:?}", text(&after))
        })?;
        Ok(after)
    }

    fn wait_sent(&mut self, mark: &str) -> SandboxResult<String> {
        let start = Instant::now();
        loop {
            let answer = self.ask(&format!("sent POST {mark}"))?;
            let bodies: Vec<String> = serde_json::from_str(&answer)?;
            if let Some(body) = bodies.into_iter().next() {
                return Ok(body);
            }
            if start.elapsed() > WAIT {
                return Err(format!("the mock got no POST with {mark:?}").into());
            }
            thread::sleep(POLL);
        }
    }
}

fn text(state: &Value) -> String {
    state["box"]["text"].as_str().unwrap_or_default().to_owned()
}

/// The words of the preview's marks of `change` ("Removed" or "Added"), punctuation cut off.
fn marked_words(state: &Value, change: &str) -> Vec<String> {
    state["box"]["marks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|mark| mark["change"] == change)
        .filter_map(|mark| mark["t"].as_str())
        .flat_map(str::split_whitespace)
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_owned())
        .filter(|word| !word.is_empty())
        .collect()
}

/// The text of the box's bold runs.
fn bold_text(state: &Value) -> String {
    let mut bold = String::new();
    for block in state["box"]["blocks"].as_array().into_iter().flatten() {
        for run in block["runs"].as_array().into_iter().flatten() {
            if run["bold"] == true {
                bold.push_str(run["t"].as_str().unwrap_or_default());
            }
        }
    }
    bold
}

/// The rule of the made-up model that replaces the whole `draft` with `clean`.
fn replace(draft: &str, clean: &str) -> String {
    format!("s#{draft}#{clean}#\n")
}

// --- the checks ---

/// A typed dictated draft: the app sends the new instructions, the preview marks each removed word, Apply gives the
/// clean text, and Enter sends it.
fn dictated_draft(user: &mut User<'_>) -> SandboxResult {
    user.type_draft(DICTATED)?;
    user.cleaned(
        "dictated",
        &replace(DICTATED, DICTATED_CLEAN),
        DICTATED_CLEAN,
        &["so", "um", "Tuesday", "no", "wait", "uh"],
        &["wanted", "ask", "about", "release", "Wednesday", "send", "notes"],
    )?;
    let args = user.tool.log("args.log");
    for rule in SENT_RULES {
        ensure(args.contains(rule), || {
            format!("the instructions sent to the tool do not have {rule:?}")
        })?;
    }
    ensure(!args.contains(OLD_RULE), || {
        format!("the instructions sent to the tool still have {OLD_RULE:?}")
    })?;
    let received = user.tool.log("received.log");
    ensure(received.contains(DICTATED), || {
        "the tool did not get the dictated draft".to_owned()
    })?;
    user.answer_ok("focus")?;
    user.press("enter")?;
    let body = user.wait_sent("Is it on Wednesday?")?;
    say(&format!("  the POST: {body}"));
    ensure(body.contains(DICTATED_CLEAN), || {
        format!("the clean text did not go out: {body}")
    })?;
    ensure(!body.contains("um ") && !body.contains("Tuesday"), || {
        format!("removed words went out: {body}")
    })?;
    user.until("the box empty after Send", |state| text(state).is_empty())?;
    user.settled_shot("dictated-4-sent")?;
    Ok(())
}

/// A bold filler: the tool empties its marker, the preview shows it as removed, Apply leaves no bold text.
fn bold_filler(user: &mut User<'_>) -> SandboxResult {
    user.type_draft(BOLD_DRAFT)?;
    // "um" is the 4th and 5th character: select it and make it bold
    user.press("home")?;
    for _ in 0..3 {
        user.press("right")?;
    }
    user.press("shift+right")?;
    user.press("shift+right")?;
    user.press("ctrl+b")?;
    user.press("end")?;
    user.until("the filler in bold", |state| bold_text(state) == "um")?;
    user.cleaned(
        "bold-filler",
        BOLD_RULES,
        BOLD_CLEAN,
        &["so", "um"],
        &["build", "is", "green"],
    )?;
    let after = user.state()?;
    ensure(bold_text(&after).is_empty(), || {
        format!("bold text stays after Apply: {}", after["box"]["blocks"])
    })?;
    let received = user.tool.log("received.log");
    ensure(
        received.lines().last().is_some_and(|line| line.contains("um</x")),
        || "the tool did not get the filler in its own marker".to_owned(),
    )?;
    Ok(())
}

/// A Shift+Enter line break: a space that the answer puts after the line break's marker does not start the new line.
fn line_break_space(user: &mut User<'_>) -> SandboxResult {
    // Shift+Enter makes a line break only in the expanded box; in the small box it starts a paragraph
    user.press("ctrl+shift+x")?;
    user.until("the expanded box", |state| state["box"]["expanded"] == true)?;
    user.answer_ok("focus")?;
    user.type_draft(BREAK_FIRST)?;
    user.press("shift+enter")?;
    user.input.type_text(BREAK_SECOND)?;
    user.until("the second line typed", |state| {
        text(state) == format!("{BREAK_FIRST}\n{BREAK_SECOND}")
    })?;
    user.cleaned("line-break", BREAK_RULES, BREAK_CLEAN, &["uh"], &["review", "merge"])?;
    Ok(())
}

/// A pasted Russian dictation: the same as in English.
fn russian_dictation(user: &mut User<'_>) -> SandboxResult {
    user.paste_draft(RUSSIAN)?;
    user.cleaned(
        "russian",
        &replace(RUSSIAN, RUSSIAN_CLEAN),
        RUSSIAN_CLEAN,
        &["ну", "короче", "вторник", "нет"],
        &["хотел", "релиз", "будет", "среду"],
    )?;
    Ok(())
}

/// A clean draft that the tool gives back as it was: "No corrections needed.", the draft as it was.
fn clean_draft(user: &mut User<'_>) -> SandboxResult {
    user.type_draft(CLEAN_DRAFT)?;
    let state = user.correct("")?;
    user.shots_in_both_themes("clean-outcome")?;
    ensure(state["box"]["correction"] == "NothingToCorrect", || {
        format!("wanted \"No corrections needed.\", got {}", state["box"])
    })?;
    ensure(text(&state) == CLEAN_DRAFT, || {
        format!("the draft changed: {}", state["box"])
    })?;
    Ok(())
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

/// The mock and a's engine on it.
struct MockLab {
    runtime: tokio::runtime::Runtime,
    mock: ChatServiceMock,
    _trouter: TrouterMock,
    dir: tempfile::TempDir,
}

impl MockLab {
    fn start() -> SandboxResult<(Self, EngineHandle)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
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

/// The child's `PATH` holds no tool but the made-up one.
fn only_the_made_up_tool() -> SandboxResult {
    let made_up = PathBuf::from(std::env::var_os(TOOLS_ENV).ok_or("no made-up tool's directory")?);
    let found = teams_ui::local_ai::Tools::detect();
    for backend in [teams_ui::local_ai::Backend::Claude, teams_ui::local_ai::Backend::Codex] {
        if let Some(program) = found.program(backend)
            && !program.starts_with(&made_up)
        {
            return Err(format!("a real tool is on the PATH: {}", program.display()).into());
        }
    }
    Ok(())
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    only_the_made_up_tool()?;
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
            } else if let Some(rest) = verb.strip_prefix("sent ") {
                let (method, mark) = rest.split_once(' ').unwrap_or((rest, ""));
                lab.sent(method, mark)
            } else {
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
                        Some(on_shell(&shell, verb, window, cx))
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

fn chat_box(shell: &Entity<Shell>, cx: &App) -> Option<Entity<Compose>> {
    let shell = shell.read(cx);
    shell
        .chat()
        .filter(|_| matches!(shell.main(), Main::Chat(_)))
        .map(|chat| chat.read(cx).compose().clone())
}

fn on_shell(shell: &Entity<Shell>, verb: &str, window: &mut Window, cx: &mut App) -> String {
    match verb {
        "open-ab" => {
            shell.update(cx, |shell, cx| shell.open_chat(AB_CHAT.to_owned(), window, cx));
            "ok".to_owned()
        }
        "focus" => chat_box(shell, cx).map_or_else(
            || "no box".to_owned(),
            |compose| {
                compose.update(cx, |compose, cx| compose.focus(window, cx));
                "ok".to_owned()
            },
        ),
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
        "state" => chat_box(shell, cx).map_or_else(
            || json!({ "box": null }).to_string(),
            |compose| json!({ "box": box_state(&compose, window, cx) }).to_string(),
        ),
        other => format!("unknown {other}"),
    }
}

fn box_state(compose: &Entity<Compose>, window: &Window, cx: &App) -> Value {
    let compose = compose.read(cx);
    let doc = compose.editor().read(cx).doc();
    let blocks: Vec<Value> = doc
        .blocks
        .iter()
        .map(|block| {
            let runs: Vec<Value> = block
                .runs
                .iter()
                .map(|run| json!({ "t": run.text, "bold": run.attrs.marks.contains(Marks::BOLD) }))
                .collect();
            json!({ "runs": runs })
        })
        .collect();
    let marks: Vec<Value> = compose
        .correction_proposal()
        .map(|proposal| {
            let changes = &proposal.preview.changes;
            proposal
                .preview
                .marks
                .iter()
                .map(|(range, change)| {
                    json!({ "t": changes.get(range.clone()).unwrap_or_default(), "change": format!("{change:?}") })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "text": doc.plain_text(),
        "blocks": blocks,
        "correction": format!("{:?}", compose.correction_status()),
        "preview": compose.correction_preview_text(),
        "proposal": compose.correction_proposal().map(|proposal| proposal.corrected.plain_text()),
        "marks": marks,
        "focused": compose.focused(window, cx),
        "expanded": compose.is_expanded(),
    })
}
