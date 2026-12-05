//! QA of tasks 1174 and 1195, in the UI sandbox: "When I press Ctrl-F while in chat I expect chat search to open like
//! in ms teams". The real app runs mock account a as a child in the sandbox ([`child`]). The user presses the keys on
//! the sandbox's keyboard and turns the sandbox's mouse wheel. The parent reads from the child what changed.
//!
//! - Ctrl+F on Activity and Calendar opens nothing.
//! - In a 1:1 chat, while the compose box has the keyboard, Ctrl+F opens "Find in chat" with the keyboard in its box.
//!   A word and Enter show the hits with the sender ("You" for a's own messages) and the marked word. The wheel over
//!   the list brings the older hits. Down goes from the box to the hits, Enter goes to a message, the pane stays open
//!   and the hits keep the keyboard. A word with no hit then shows no hits, and the chat holds no new message. Ctrl+F from the compose box gives the box of the pane the keyboard again. Escape closes the pane and
//!   gives the keyboard to the compose box.
//! - Another chat shown hides the pane, and back in the chat it shows again. Ctrl+F in a group chat finds its message. Another page closes the pane.
//! - In a channel, Ctrl+F opens "Find in channel". A reply found opens its thread; the hits keep the keyboard,
//!   and a next word searches again and sends nothing to the thread.
//! - The pane in Teams Light and Dark.
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1174-*.png`; `QA_CF_EVIDENCE` names a
//! directory that gets a copy of each and the notes. Without weston 15, niri or `dbus-daemon` it says so and passes,
//! unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::Value;
use teams_mock::{AB_CHAT, ABC_CHAT, ChatServiceMock, LAB_A, LAB_B, LAB_C, TEAM_CHANNEL};
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_chat_find_child.rs"]
mod child;

const EVIDENCE_ENV: &str = "QA_CF_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const STEP: Duration = Duration::from_millis(250);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
/// The pane's width (`teams_ui::chat_find::WIDTH`), px.
const PANE: u32 = 420;
/// b's messages in the 1:1 chat that hold the word, and a's own: more than one page of hits (50).
const B_HITS: usize = 52;
const A_HITS: usize = 6;
/// The channel's post whose replies the fixture holds, and a's own reply in it (`channel-messages.json`).
const CHANNEL_POST: &str = "1760000300000";
const OWN_REPLY: &str = "1760000300200";

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_chat_find_window: {error}");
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

fn evidence() -> Option<PathBuf> {
    std::env::var_os(EVIDENCE_ENV).map(PathBuf::from)
}

/// Adds `line` to the evidence notes and says it.
fn note(line: &str) {
    say(&format!("note {line}"));
    if let Some(dir) = evidence() {
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("notes.txt"))
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: WIDTH,
        height: HEIGHT,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_chat_find_window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    seed(&mock)?;
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (
            child::TOKEN_ENV.to_owned(),
            mock.token(LAB_A).ok_or("the mock's token")?,
        ),
    ];
    let root = tempfile::tempdir()?;
    let mut user = User::start(&sandbox, root.path(), &env)?;
    let outcome = flows(&mut user);
    user.finish(outcome)?;
    drop(trouter);
    say("qa_chat_find_window: ok");
    Ok(())
}

/// The made-up messages: in the 1:1 chat, more than a page of hits of "zebra" from b and a; in the group chat, one
/// "giraffe" from c.
fn seed(mock: &ChatServiceMock) -> SandboxResult {
    for at in 0..B_HITS {
        ensure(
            mock.post_as(LAB_B, AB_CHAT, &format!("<p>Made-up zebra note {at}</p>"))
                .is_some(),
            || "the mock refused b's message".to_owned(),
        )?;
    }
    for at in 0..A_HITS {
        ensure(
            mock.post_as(LAB_A, AB_CHAT, &format!("<p>My own zebra line {at}</p>"))
                .is_some(),
            || "the mock refused a's message".to_owned(),
        )?;
    }
    ensure(
        mock.post_as(LAB_B, AB_CHAT, "<p>The newest made-up line</p>").is_some(),
        || "the mock refused b's last message".to_owned(),
    )?;
    ensure(
        mock.post_as(LAB_C, ABC_CHAT, "<p>A made-up giraffe in the group</p>")
            .is_some(),
        || "the mock refused c's message".to_owned(),
    )?;
    Ok(())
}

// --- the user ---

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, env: &[(String, String)]) -> SandboxResult<Self> {
        let root = root.to_string_lossy().into_owned();
        let mut vars: Vec<(&str, &str)> = vec![(child::CHILD_ENV, "1"), (child::ROOT_ENV, &root)];
        vars.extend(env.iter().map(|(name, value)| (name.as_str(), value.as_str())));
        let spawned = sandbox.spawn(&std::env::current_exe()?, &[], &vars)?;
        let mut running = Running::new(spawned)?;
        if let Err(error) = running.line_where(STARTUP, |line| line == "ready") {
            return Err(running.fail(&format!("no ready line: {error:?}{}", sandbox.logs())));
        }
        let mut user = Self {
            sandbox,
            running: Some(running),
            input: sandbox.input()?,
            asked: 0,
        };
        user.park()?;
        thread::sleep(SETTLE);
        Ok(user)
    }

    fn finish(&mut self, outcome: SandboxResult) -> SandboxResult {
        if outcome.is_err() {
            let _ = self.shot("failed");
        }
        let quit = self.quit();
        outcome?;
        quit
    }

    fn running(&self) -> SandboxResult<&Running> {
        self.running.as_ref().ok_or_else(|| "the app has quit".into())
    }

    fn ask(&mut self, verb: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.sandbox.path(&format!("{}.staged", child::ASK));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.sandbox.path(child::ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running()?
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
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

    fn quit(&mut self) -> SandboxResult {
        if self.running.is_none() {
            return Ok(());
        }
        self.ask("quit")?;
        let running = self.running.take().ok_or("the app has quit")?;
        let (status, stderr) = running.finish(WAIT)?;
        ensure(status.success(), || format!("the app exited {status}: {stderr}"))
    }

    fn keys(&mut self, specs: &[&str]) -> SandboxResult {
        for spec in specs {
            let (modifiers, key) =
                ui_sandbox::input::parse_key(spec, self.input.keymap()).ok_or_else(|| format!("no key {spec}"))?;
            self.input.key_with(&modifiers, key)?;
            thread::sleep(STEP);
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> SandboxResult {
        self.input.type_text(text)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// The pointer rests on the rail, away from the pane.
    fn park(&mut self) -> SandboxResult {
        self.input.move_to(30, HEIGHT - 60)
    }

    /// A screenshot as `qa1174-<name>.png`, under `target/ui-shots/` and the evidence dir's `shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.park()?;
        thread::sleep(SETTLE);
        let file = format!("qa1174-{name}.png");
        let png = self.sandbox.screenshot(&file, false)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        let kept = dir.join(&file);
        fs::copy(&png, &kept)?;
        if let Some(dir) = evidence() {
            let dir = dir.join("shots");
            fs::create_dir_all(&dir)?;
            fs::copy(&png, dir.join(&file))?;
        }
        Ok(kept)
    }

    /// Shows chat `id` and waits until its compose box has the keyboard, as when a user opens a chat.
    fn open_chat(&mut self, id: &str) -> SandboxResult<Value> {
        self.ask(&format!("open-chat {id}"))?;
        self.until(&format!("chat {id} shown"), |state| state["chat"] == id)?;
        self.ask("focus-compose")?;
        self.until("the compose box has the keyboard", |state| {
            state["compose_focused"] == true
        })
    }

    /// Ctrl+F: the pane opens over `conversation` with `title`, and its box has the keyboard.
    fn ctrl_f(&mut self, conversation: &str, title: &str) -> SandboxResult<Value> {
        self.keys(&["ctrl+f"])?;
        self.until(&format!("Ctrl+F opened {title}"), |state| {
            state["find"]["conversation"] == conversation
                && state["find"]["title"] == title
                && state["find"]["focused"] == true
        })
    }

    /// `query` typed in the box, then Enter: waits until the hits are as `done` wants (an earlier search's hits stay
    /// shown until this one answers).
    fn search(&mut self, query: &str, done: impl Fn(&[Value]) -> bool) -> SandboxResult<Value> {
        // Ctrl+F gives the box the keyboard back from the results, what it holds selected
        self.keys(&["ctrl+f"])?;
        thread::sleep(STEP);
        self.keys(&["ctrl+a"])?;
        self.type_text(query)?;
        self.keys(&["enter"])?;
        self.until(&format!("the search for {query:?} answered"), |state| {
            state["find"]["found"] == "hits" && done(&hits(state))
        })
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

fn hits(state: &Value) -> Vec<Value> {
    state["find"]["hits"].as_array().cloned().unwrap_or_default()
}

// --- the flows ---

fn flows(user: &mut User<'_>) -> SandboxResult {
    user.until("the shell shown", |state| state["main"].is_string())?;
    nothing_without_a_conversation(user)?;
    one_to_one(user)?;
    other_chat_and_page(user)?;
    channel(user)?;
    Ok(())
}

/// Ctrl+F on Activity and on Calendar opens nothing.
fn nothing_without_a_conversation(user: &mut User<'_>) -> SandboxResult {
    for (key, page) in [("ctrl+1", "Activity"), ("ctrl+4", "Calendar")] {
        user.keys(&[key])?;
        thread::sleep(SETTLE);
        user.keys(&["ctrl+f"])?;
        thread::sleep(SETTLE);
        let state = user.state()?;
        note(&format!("{page}: main {}, find {}", state["main"], state["find"]));
        ensure(state["find"].is_null(), || {
            format!("Ctrl+F on {page} opened {}", state["find"])
        })?;
    }
    user.keys(&["ctrl+2"])?;
    Ok(())
}

fn one_to_one(user: &mut User<'_>) -> SandboxResult {
    user.open_chat(AB_CHAT)?;
    user.ctrl_f(AB_CHAT, "Find in chat")?;
    user.shot("1-open-light")?;
    first_page(user)?;
    older_hits(user)?;
    keyboard(user)
}

/// "zebra": the first page of hits, each with its sender ("You" for a's) and the word marked.
fn first_page(user: &mut User<'_>) -> SandboxResult {
    let state = user.search("zebra", |found| !found.is_empty())?;
    let first = hits(&state);
    note(&format!(
        "zebra: {} hits, more {}, first {}",
        first.len(),
        state["find"]["more"],
        first.first().cloned().unwrap_or_default()
    ));
    ensure(state["find"]["found"] == "hits" && first.len() == 50, || {
        format!("the first page is not 50 hits: {}", state["find"])
    })?;
    ensure(state["find"]["more"] == true, || "no more hits are told".to_owned())?;
    ensure(
        first.iter().all(|hit| {
            hit["marked"].as_array().is_some_and(|marked| {
                marked
                    .iter()
                    .any(|word| word.as_str().is_some_and(|word| word.eq_ignore_ascii_case("zebra")))
            })
        }),
        || "a hit does not mark the word".to_owned(),
    )?;
    ensure(
        first
            .iter()
            .all(|hit| hit["snippet"].as_str().is_some_and(|text| text.trim() == text)),
        || "a row keeps its paragraph's line break".to_owned(),
    )?;
    let own = first.iter().filter(|hit| hit["sender"] == "You").count();
    ensure(own == A_HITS, || format!("{own} hits say \"You\"; expected {A_HITS}"))?;
    ensure(
        first
            .iter()
            .any(|hit| hit["sender"] != "You" && hit["sender"].as_str().is_some_and(|name| !name.is_empty())),
        || "b's hits have no sender".to_owned(),
    )?;
    user.shot("2-results-light")?;
    user.ask("theme dark")?;
    user.shot("3-results-dark")?;
    user.ask("theme light")?;
    Ok(())
}

/// The wheel over the list, to its end: the older hits come.
fn older_hits(user: &mut User<'_>) -> SandboxResult {
    let (x, y) = (WIDTH - PANE / 2, HEIGHT / 2);
    user.input.move_to(x, y)?;
    thread::sleep(STEP);
    let start = Instant::now();
    let state = loop {
        user.input.scroll(x, y, 10)?;
        thread::sleep(STEP);
        let state = user.state()?;
        if hits(&state).len() > 50 || start.elapsed() > WAIT {
            break state;
        }
    };
    note(&format!(
        "after the wheel: {} hits, more {}",
        hits(&state).len(),
        state["find"]["more"]
    ));
    ensure(hits(&state).len() == B_HITS + A_HITS, || {
        format!(
            "the wheel brought {} hits; expected {}",
            hits(&state).len(),
            B_HITS + A_HITS
        )
    })?;
    user.shot("4-older-light")?;
    Ok(())
}

/// Down, Enter, a word with no hit, Ctrl+F again, Escape.
fn keyboard(user: &mut User<'_>) -> SandboxResult {
    // Down from the box goes to the first hit, Down again to the second, Enter opens it; the pane stays
    user.keys(&["down", "down"])?;
    let state = user.until("the second hit highlighted", |state| state["find"]["highlighted"] == 1)?;
    let second = hits(&state)[1]["message"].as_str().unwrap_or_default().to_owned();
    user.keys(&["enter"])?;
    let state = user.until("the chat at the second hit", |state| {
        state["selected"] == second.as_str()
    })?;
    ensure(!state["find"].is_null(), || "Enter on a hit closed the pane".to_owned())?;
    note(&format!("Enter on the second hit: selected {second}, the pane stays"));
    let state = user.state()?;
    ensure(
        state["find"]["results_focused"] == true && state["compose_focused"] != true,
        || format!("after Enter on a hit the results lost the keyboard: {state}"),
    )?;
    note("the results keep the keyboard after Enter on a hit");
    user.shot("5-went-to-hit")?;
    // the next word searches again; nothing goes to the chat
    let held = state["held"].clone();
    let state = user.search("qwertyzzx", <[Value]>::is_empty)?;
    ensure(hits(&state).is_empty(), || {
        format!("a word with no hit found {}", state["find"])
    })?;
    // a send shows its pending row at once; held counts pending rows too
    thread::sleep(SETTLE);
    let state = user.state()?;
    ensure(state["held"] == held && state["find"]["focused"] == true, || {
        format!("a word typed after Enter on a hit went to the chat: held {held} before, now {state}")
    })?;
    note("a word typed after Enter on a hit searches again; the chat holds no new message");
    user.shot("6-no-hits-light")?;
    // Ctrl+F again from the compose box
    user.ask("focus-compose")?;
    user.until("the compose box has the keyboard", |state| {
        state["compose_focused"] == true
    })?;
    user.ctrl_f(AB_CHAT, "Find in chat")?;
    note("Ctrl+F from the compose box gives the pane's box the keyboard again");
    user.keys(&["escape"])?;
    let state = user.until("Escape closed the pane", |state| state["find"].is_null())?;
    ensure(state["compose_focused"] == true, || {
        format!("after Escape the compose box has no keyboard: {state}")
    })?;
    note("Escape closes the pane; the compose box has the keyboard");
    Ok(())
}

fn other_chat_and_page(user: &mut User<'_>) -> SandboxResult {
    user.ctrl_f(AB_CHAT, "Find in chat")?;
    user.open_chat(ABC_CHAT)?;
    user.until("another chat hid the pane", |state| state["find"].is_null())?;
    user.ctrl_f(ABC_CHAT, "Find in chat")?;
    let state = user.search("giraffe", |found| !found.is_empty())?;
    let found = hits(&state);
    note(&format!("group chat, giraffe: {found:?}"));
    ensure(found.len() == 1 && found[0]["sender"] != "You", || {
        format!("the group chat's hit: {found:?}")
    })?;
    user.shot("7-group-light")?;
    user.keys(&["ctrl+4"])?;
    let state = user.until("Calendar shown", |state| {
        state["main"].as_str().is_some_and(|main| !main.starts_with("Chat"))
    })?;
    ensure(state["find"].is_null(), || {
        format!("Calendar kept the pane: {}", state["find"])
    })?;
    user.open_chat(AB_CHAT)?;
    let state = user.until("back in the 1:1 chat, its pane shows again", |state| {
        state["find"]["conversation"] == AB_CHAT
    })?;
    note(&format!(
        "another chat and another page hide the pane; back in the chat it shows: {}",
        state["find"]["title"]
    ));
    user.keys(&["ctrl+f", "escape"])?;
    user.until("Escape closed the pane", |state| state["find"].is_null())?;
    Ok(())
}

fn channel(user: &mut User<'_>) -> SandboxResult {
    user.ask(&format!("open-channel {TEAM_CHANNEL}"))?;
    user.until("the channel's posts shown", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
            && state["channel"]["posts"]
                .as_array()
                .is_some_and(|posts| posts.iter().any(|post| post == CHANNEL_POST))
    })?;
    user.ask("focus-compose")?;
    user.until("the posts' box has the keyboard", |state| {
        state["compose_focused"] == true
    })?;
    user.ctrl_f(TEAM_CHANNEL, "Find in channel")?;
    let state = user.search("reply", |found| !found.is_empty())?;
    let found = hits(&state);
    note(&format!("channel, reply: {found:?}"));
    let own = found
        .iter()
        .position(|hit| hit["message"] == OWN_REPLY)
        .ok_or_else(|| format!("a's own reply is not found: {found:?}"))?;
    ensure(found[own]["sender"] == "You", || {
        format!("a's reply says {}", found[own]["sender"])
    })?;
    user.shot("8-channel-light")?;
    for _ in 0..=own {
        user.keys(&["down"])?;
    }
    user.until("a's reply highlighted", |state| state["find"]["highlighted"] == own)?;
    user.keys(&["enter"])?;
    let state = user.until("the reply's thread open", |state| {
        state["channel"]["thread"] == CHANNEL_POST
    })?;
    ensure(!state["find"].is_null(), || {
        "Enter on a reply closed the pane".to_owned()
    })?;
    user.shot("9-channel-thread-light")?;
    user.ask("theme dark")?;
    user.shot("10-channel-thread-dark")?;
    user.ask("theme light")?;
    let state = user.state()?;
    ensure(
        state["find"]["results_focused"] == true && state["compose_focused"] != true,
        || format!("after Enter on a reply the results lost the keyboard: {state}"),
    )?;
    note("the results keep the keyboard after Enter on a reply");
    let thread_held = state["channel"]["thread_held"].clone();
    user.search("qwertyzzx", <[Value]>::is_empty)?;
    thread::sleep(SETTLE);
    let state = user.state()?;
    ensure(
        state["channel"]["thread_held"] == thread_held && state["channel"]["thread"] == CHANNEL_POST,
        || format!("a word typed after Enter on a reply went to the thread: held {thread_held} before, now {state}"),
    )?;
    note("a word typed after Enter on a reply searches again; the thread holds no new message");
    user.ctrl_f(TEAM_CHANNEL, "Find in channel")?;
    user.keys(&["escape"])?;
    let state = user.until("Escape closed the pane", |state| state["find"].is_null())?;
    ensure(state["compose_focused"] == true, || {
        format!("after Escape in the channel the box has no keyboard: {state}")
    })?;
    note("channel: Find in channel, a reply opens its thread, Escape gives the thread's box the keyboard");
    Ok(())
}
