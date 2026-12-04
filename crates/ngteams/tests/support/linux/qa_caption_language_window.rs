//! QA of task 1313 (round 1), in the UI sandbox: the card "Spoken language has been changed" in the call window, as a
//! user meets it. The real app runs as a child in the sandbox as mock account a ([`child`]). The child tells the app
//! made-up calls and the changes of their spoken language as the engine tells them. The parent finds the card as the
//! part of the stage that changes when the card comes, and clicks its Close and its Undo with the sandbox's pointer.
//! The view trace says what the app asked the engine.
//!
//! - **kinds**: a 1:1 call, a group call and a meeting, in Teams Light and Teams Dark: a change to German shows the
//!   card; a caption line said after it is drawn in the caption pane while the card shows (captions continue).
//! - **close**: Close puts the card away and asks the engine nothing.
//! - **undo**: Undo puts the card away and asks the engine `caption-language-undo` once.
//! - **time**: the card still shows after 6 s and is gone after 14 s (it shows for 12 s).
//! - **again**: the same change told again does not bring the card back; a change to a third language does.
//! - **next call**: each call is a new call after the previous one ended; its first change shows the card.
//!
//! `QA1313_EVIDENCE` names a directory that gets the screenshots and the notes too; the shots also go to
//! `target/ui-shots/qa1313-*.png`. Without weston 15, niri or `dbus-daemon` it says so and passes, unless
//! `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, thread};

use image::RgbImage;
use serde_json::Value;
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_caption_language_child.rs"]
mod child;

const EVIDENCE_ENV: &str = "QA1313_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(900);
const STEP: Duration = Duration::from_millis(250);
/// The output's size.
const SCREEN: (u32, u32) = (1280, 800);
/// The band over the stage's top where the notices show, px.
const BAND: (u32, u32) = (40, 330);
/// The columns where the card shows: it is in the middle of the stage, px.
const MIDDLE: (u32, u32) = (400, 880);
/// A pixel whose channels change by more than this in sum is part of what changed.
const CHANGED: u32 = 12;
/// The least changed pixels of a row, and of a column, of the card.
const ROW_DENSE: usize = 20;
const COLUMN_DENSE: usize = 8;
/// The card's width as drawn, px, with some slack.
const CARD_WIDTH: (u32, u32) = (300, 345);
/// The caption pane's text, below the stage's tiles and left of its scroll bar, px.
const CAPTION_ROWS: (u32, u32) = (585, 790);
const CAPTION_COLUMNS: (u32, u32) = (20, 1240);
/// The least changed pixels of the caption pane when it draws a new line.
const CAPTION_DRAWN: usize = 300;

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var_os(child::CHILD_ENV).is_some() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_caption_language_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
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

/// The checks: each passed or failed one is noted; a failed one fails the test at the end.
static CHECKS: Mutex<(usize, Vec<String>)> = Mutex::new((0, Vec::new()));

fn check(name: &str, holds: bool, detail: impl FnOnce() -> String) {
    let detail = detail();
    let mut checks = CHECKS.lock().unwrap_or_else(PoisonError::into_inner);
    if holds {
        checks.0 += 1;
        note(&format!("PASS {name}: {detail}"));
    } else {
        checks.1.push(format!("{name}: {detail}"));
        note(&format!("FAIL {name}: {detail}"));
    }
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: SCREEN.0,
        height: SCREEN.1,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_caption_language_window", &options)? else {
        return Ok(());
    };
    let root = tempfile::tempdir()?;
    let mut user = User::start(&sandbox, root.path())?;
    let outcome = walk(&mut user);
    let outcome = user.finish(outcome);
    let (passed, failed) = {
        let checks = CHECKS.lock().unwrap_or_else(PoisonError::into_inner);
        (checks.0, checks.1.clone())
    };
    note(&format!("checks: {passed} passed, {} failed", failed.len()));
    outcome.map_err(|error| format!("{error}{}", sandbox.logs()))?;
    if failed.is_empty() {
        say("qa_caption_language_window: ok");
        Ok(())
    } else {
        Err(failed.join("\n").into())
    }
}

fn walk(user: &mut User<'_>) -> SandboxResult {
    for (number, kind) in [(1, "one"), (2, "group"), (3, "meeting")] {
        user.open_call(kind, number)?;
        light_then_close(user, kind)?;
        dark_then_undo(user, kind)?;
        if kind == "one" {
            by_itself(user)?;
        }
        user.ask_ok("end")?;
        user.ask_ok("theme light")?;
        thread::sleep(SETTLE);
    }
    Ok(())
}

/// Teams Light: German shows the card, a line said after it shows under it, Close puts it away and asks nothing.
fn light_then_close(user: &mut User<'_>, kind: &str) -> SandboxResult {
    let before = user.image()?;
    user.ask_ok("switch en-us de-de 1")?;
    let card = user.card_against(&before)?;
    check(&format!("{kind} light: the card shows"), card.is_some(), || {
        format!("{card:?}")
    });
    let lines = user.state()?["lines"].as_u64().unwrap_or(0);
    let with_card = user.image()?;
    user.ask_ok("say Ein Satz auf Deutsch nach dem Wechsel")?;
    user.until("the line after the change", |state| {
        state["lines"].as_u64().is_some_and(|now| now > lines)
    })?;
    thread::sleep(SETTLE);
    let after = user.image()?;
    let drawn = changed_in(&with_card, &after, CAPTION_ROWS, CAPTION_COLUMNS);
    let (still, _) = card_in(&before, &after);
    check(
        &format!("{kind} light: captions continue under the card"),
        drawn >= CAPTION_DRAWN && still.is_some(),
        || format!("{drawn} caption pixels changed, card {still:?}"),
    );
    user.shot(&format!("{kind}-light-card"))?;
    let Some(card) = card else { return Ok(()) };
    let undos = user.undos();
    user.click(card.close())?;
    let gone = user
        .card_against(&before)?
        .is_none_or(|left| left.width() < CARD_WIDTH.0);
    check(&format!("{kind} light: Close puts the card away"), gone, String::new);
    check(
        &format!("{kind} light: Close asks the engine nothing"),
        user.undos() == undos,
        || format!("undos {} then {}", undos, user.undos()),
    );
    user.shot(&format!("{kind}-light-closed"))?;
    // the same change told again: no card again
    let closed = user.image()?;
    user.ask_ok("switch en-us de-de 1")?;
    let again = user.card_against(&closed)?;
    check(
        &format!("{kind}: the same change does not show again"),
        again.is_none(),
        || format!("{again:?}"),
    );
    Ok(())
}

/// Teams Dark: back to English as an Undo leaves it, then a change to German shows the card; Undo asks the engine
/// once and puts the card away; then a change to a third language shows a card again.
fn dark_then_undo(user: &mut User<'_>, kind: &str) -> SandboxResult {
    user.ask_ok("undone en-us")?;
    user.ask_ok("theme dark")?;
    thread::sleep(SETTLE);
    user.park()?;
    let before = user.image()?;
    user.ask_ok("switch en-us de-de 2")?;
    let card = user.card_against(&before)?;
    check(&format!("{kind} dark: the card shows"), card.is_some(), || {
        format!("{card:?}")
    });
    user.shot(&format!("{kind}-dark-card"))?;
    let Some(card) = card else { return Ok(()) };
    let undos = user.undos();
    user.click(card.undo())?;
    let gone = user
        .card_against(&before)?
        .is_none_or(|left| left.width() < CARD_WIDTH.0);
    check(&format!("{kind} dark: Undo puts the card away"), gone, String::new);
    check(
        &format!("{kind} dark: Undo asks the engine once"),
        user.undos() == undos + 1,
        || format!("undos {} then {}", undos, user.undos()),
    );
    user.shot(&format!("{kind}-dark-undone"))?;
    // the engine's answer: English back; then the service hears French
    user.ask_ok("undone en-us")?;
    thread::sleep(SETTLE);
    let back = user.image()?;
    user.ask_ok("switch en-us fr-fr 3")?;
    let third = user.card_against(&back)?;
    check(
        &format!("{kind} dark: a third language shows the card again"),
        third.is_some(),
        || format!("{third:?}"),
    );
    user.shot(&format!("{kind}-dark-third"))?;
    if let Some(third) = third {
        user.click(third.close())?;
    }
    Ok(())
}

/// The card goes by itself: still there after 6 s, gone after 14 s.
fn by_itself(user: &mut User<'_>) -> SandboxResult {
    user.ask_ok("theme light")?;
    user.ask_ok("undone en-us")?;
    thread::sleep(SETTLE);
    user.park()?;
    let before = user.image()?;
    user.ask_ok("switch en-us ja-jp 4")?;
    let shown = Instant::now();
    let card = user.card_against(&before)?;
    check("time: the card shows", card.is_some(), || format!("{card:?}"));
    thread::sleep(Duration::from_secs(6).saturating_sub(shown.elapsed()));
    let at_six = user.card_against(&before)?;
    check("time: the card still shows after 6 s", at_six.is_some(), || {
        format!("{at_six:?}")
    });
    thread::sleep(Duration::from_secs(14).saturating_sub(shown.elapsed()));
    let at_fourteen = user.card_against(&before)?;
    check("time: the card is gone after 14 s", at_fourteen.is_none(), || {
        format!("{at_fourteen:?}")
    });
    user.shot("one-light-after-time")?;
    Ok(())
}

/// The card's box on the screen, px.
#[derive(Clone, Copy, Debug)]
struct Card {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Card {
    fn width(self) -> u32 {
        self.right - self.left
    }

    /// The card's Close: the small X at the end of its heading.
    fn close(self) -> (u32, u32) {
        (self.right - 22, self.top + 18)
    }

    /// The card's Undo: the small button at the end of its last row.
    fn undo(self) -> (u32, u32) {
        (self.right - 36, self.bottom - 20)
    }
}

/// How many pixels in `rows` and `columns` changed between `before` and `after`.
fn changed_in(before: &RgbImage, after: &RgbImage, rows: (u32, u32), columns: (u32, u32)) -> usize {
    let rows = rows.0..rows.1.min(after.height()).min(before.height());
    let columns = columns.0..columns.1.min(after.width()).min(before.width());
    rows.flat_map(|y| columns.clone().map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let (a, b) = (before.get_pixel(x, y).0, after.get_pixel(x, y).0);
            a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).sum::<u32>() > CHANGED
        })
        .count()
}

/// The box of what changed in the band's middle between `before` and `after`: the rows and the columns where many
/// pixels changed, so that a stray change elsewhere does not count. `None` unless it is as wide as a card.
fn card_in(before: &RgbImage, after: &RgbImage) -> (Option<Card>, String) {
    let rows = BAND.0..BAND.1.min(after.height()).min(before.height());
    let columns = MIDDLE.0..MIDDLE.1.min(after.width()).min(before.width());
    let changed = |x: u32, y: u32| {
        let (a, b) = (before.get_pixel(x, y).0, after.get_pixel(x, y).0);
        a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).sum::<u32>() > CHANGED
    };
    let dense_rows: Vec<u32> = rows
        .clone()
        .filter(|y| columns.clone().filter(|x| changed(*x, *y)).count() >= ROW_DENSE)
        .collect();
    let dense_columns: Vec<u32> = columns
        .filter(|x| rows.clone().filter(|y| changed(*x, *y)).count() >= COLUMN_DENSE)
        .collect();
    let card = match (
        dense_rows.first(),
        dense_rows.last(),
        dense_columns.first(),
        dense_columns.last(),
    ) {
        (Some(&top), Some(&bottom), Some(&left), Some(&right)) => Some(Card {
            left,
            top,
            right,
            bottom,
        }),
        _ => None,
    };
    let seen = format!(
        "{} dense rows, {} dense columns, box {card:?}",
        dense_rows.len(),
        dense_columns.len()
    );
    let card =
        card.filter(|card| (CARD_WIDTH.0..=CARD_WIDTH.1).contains(&card.width()) && card.bottom - card.top >= 60);
    (card, seen)
}

struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
    root: PathBuf,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path) -> SandboxResult<Self> {
        let root_text = root.to_string_lossy().into_owned();
        let spawned = sandbox.spawn(
            &std::env::current_exe()?,
            &[],
            &[(child::CHILD_ENV, "a"), (child::ROOT_ENV, &root_text)],
        )?;
        let mut running = Running::new(spawned)?;
        if let Err(error) = running.line_where(STARTUP, |line| line == "ready") {
            return Err(running.fail(&format!("no ready line: {error:?}{}", sandbox.logs())));
        }
        let user = Self {
            sandbox,
            running: Some(running),
            input: sandbox.input()?,
            asked: 0,
            root: root.to_owned(),
        };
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

    fn ask_ok(&mut self, verb: &str) -> SandboxResult {
        let reply = self.ask(verb)?;
        if reply == "ok" {
            Ok(())
        } else {
            Err(format!("{verb}: {reply}").into())
        }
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

    /// The made-up call of `kind`, its captions on in English with two lines, the call window active.
    fn open_call(&mut self, kind: &str, number: u64) -> SandboxResult {
        self.ask_ok(&format!("call {kind} {number}"))?;
        self.until("the call window", |state| state["stage"] == true)?;
        self.ask_ok("say A first made-up line in English")?;
        self.ask_ok("say A second made-up line in English")?;
        self.until("the captions", |state| {
            state["shown"] == true && state["lines"].as_u64().is_some_and(|lines| lines >= 2)
        })?;
        self.ask_ok("activate")?;
        thread::sleep(SETTLE);
        self.park()?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The card that showed since `before`, once the screen settled.
    fn card_against(&mut self, before: &RgbImage) -> SandboxResult<Option<Card>> {
        thread::sleep(SETTLE);
        let (card, seen) = card_in(before, &self.image()?);
        note(&format!("probe: {seen}"));
        Ok(card)
    }

    /// How many times the app asked the engine for an Undo of the spoken language.
    fn undos(&self) -> usize {
        fs::read_to_string(child::trace_file(&self.root))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("\"asked\"") && line.contains("caption-language-undo"))
            .count()
    }

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.button_down(keys::BTN_LEFT)?;
        thread::sleep(Duration::from_millis(60));
        self.input.button_up(keys::BTN_LEFT)?;
        thread::sleep(STEP);
        self.park()?;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn quit(&mut self) -> SandboxResult {
        if self.running.is_none() {
            return Ok(());
        }
        self.ask("quit")?;
        let running = self.running.take().ok_or("the app has quit")?;
        let (status, stderr) = running.finish(WAIT)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("the app exited {status}: {stderr}").into())
        }
    }

    /// The pointer at the stage's bottom left, away from the notices and the call's bar.
    fn park(&mut self) -> SandboxResult {
        self.input.move_to(60, SCREEN.1 / 2)
    }

    fn image(&mut self) -> SandboxResult<RgbImage> {
        let png = self.sandbox.screenshot("qa1313-probe.png", false)?;
        Ok(image::open(&png)?.to_rgb8())
    }

    /// A screenshot of the screen as `qa1313-<name>.png`, under `target/ui-shots/` and the evidence dir.
    fn shot(&mut self, name: &str) -> SandboxResult {
        thread::sleep(SETTLE);
        let png = self.sandbox.screenshot(&format!("qa1313-{name}.png"), false)?;
        let file = format!("qa1313-{name}.png");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        fs::copy(&png, dir.join(&file))?;
        if let Some(dir) = evidence() {
            let dir = dir.join("shots");
            fs::create_dir_all(&dir)?;
            fs::copy(&png, dir.join(&file))?;
        }
        Ok(())
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}
