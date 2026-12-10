//! "Leave" of a group chat and "Remove chat history" as a user does them in the app's window in the UI sandbox
//! (`harness = false`: GPUI runs on the process's main thread). It is the QA test of task 1371.
//!
//! The parent runs the mock (`teams-mock`) with made-up group chats of a, b and c, and runs the app of account a as a
//! child in the sandbox, its store and settings in one directory, so a later run is a restart of the same app. The
//! parent moves the sandbox's pointer and finds the menus, the people flyout and the dialog on the screen. It reads
//! the views from the child and the writes from the mock.
//!
//! - **The menus**: a group chat's row menu and header menu offer "Mark as read" or "Mark as unread", "Mute", then
//!   "Leave" under a rule. A 1:1 chat's and a meeting chat's offer no Leave.
//! - **The people flyout**: its "Leave" asks "Leave this chat?". The chat stays, without the account: the box says
//!   why it takes nothing, the flyout counts the others, and the header menu offers "Remove chat history" and no Mute.
//!   That removal takes the chat out of the list, and no other chat opens.
//! - **The row menu**: its "Leave" with the box ticked sends the leave and the removal, and the chat goes.
//! - **A refused leave** from the header menu: the dialog says so and the chat stays. Then a leave that goes.
//! - **Another member's leave**: b leaves a chat; a sees the line and the new count.
//! - **A roster change with the flyout open**: c takes a out of that chat, then adds a again. The open flyout follows
//!   each change, and lists the account only while it is a member.
//! - **A restart** keeps the chat left and keeps the removed chats out. b adds a again to a removed chat and writes:
//!   the chat comes back.
//!
//! Every name, id and text is made up. Screenshots are kept under `target/ui-shots/qa1371-*.png`. `QA1371_ONLY`
//! (`walk`, or `walk,restart`: the restart needs the walk's store) runs only those runs; `QA1371_EVIDENCE` names a
//! directory that gets a copy of each screenshot. Without weston 15, niri or `dbus-daemon` it says so and passes,
//! unless `GPUI_SMOKE_REQUIRE=1`.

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
    AB_CHAT, ABC_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, ChatEvent, ChatServiceMock, EventKind, LAB_A, LAB_B, LAB_C,
    MIDDLE_TIER_BASE, PRESENCE_BASE, PROVISIONING_BASE, TrouterMock, USER_PROFILE_BASE,
};
use teams_proto::{Author, Client as ChatClient, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::chat_leave::{LeaveChatDialog, LeaveKind};
use teams_ui::shell::{Main, Shell};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA1371_CHILD";
const ORIGIN_ENV: &str = "QA1371_ORIGIN";
const TROUTER_ENV: &str = "QA1371_TROUTER";
const TOKEN_ENV: &str = "QA1371_TOKEN";
const DIR_ENV: &str = "QA1371_DIR";
const ONLY_ENV: &str = "QA1371_ONLY";
const EVIDENCE_ENV: &str = "QA1371_EVIDENCE";
/// The file in the app's directory the parent asks the child about its views through.
const ASK: &str = "qa1371-ask";
/// The file in the app's directory the child reads the theme to show from (`light` or `dark`).
const THEME_FILE: &str = "theme";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
/// How long the screen gets to settle before a shot.
const SETTLE: Duration = Duration::from_millis(900);
const SCREEN: (u32, u32) = (1280, 800);

/// Teams Light's surface: menus, the flyout and the dialog.
const SURFACE: [u8; 3] = [255, 255, 255];
/// The chat list's rows on the 1280×800 screen: their height, a point inside the list's column, the first row's middle.
const ROW: u32 = 64;
const ROW_X: u32 = 200;
const FIRST_ROW: u32 = 160;
/// The conversation header's band on the 1280×800 screen.
const HEADER: (u32, u32) = (52, 92);
/// The made-up meeting chat.
const MEETING: &str = "19:meeting_made-up-qa1371@thread.v2";
/// What Teams' box says in a chat the account left.
const NOT_A_MEMBER: &str = "You can't send messages because you are not a member of the chat.";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV).as_deref() {
        Ok("app") => child(),
        Ok(other) => Err(format!("unknown mode {other}").into()),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_leave_chat_window: {error}");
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

/// What the walk saw wrong that does not stop it: each is said at the end, and the test fails.
static FINDINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn note(finding: String) {
    step(&format!("FINDING: {finding}"));
    FINDINGS.lock().unwrap_or_else(PoisonError::into_inner).push(finding);
}

/// Notes `finding` unless `ok`.
fn expect(ok: bool, finding: impl FnOnce() -> String) {
    if !ok {
        note(finding());
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn wanted(run: &str) -> bool {
    let only = std::env::var(ONLY_ENV).unwrap_or_default();
    only.is_empty() || only.split(',').any(|name| name.trim() == run)
}

/// The made-up group chats besides [`ABC_CHAT`], each of a, b and c.
struct Groups {
    /// Left from the people flyout, then its history removed from the header menu.
    flyout: String,
    /// Left from the row menu with the box ticked.
    row: String,
    /// The chat b leaves.
    other: String,
}

// --- the parent ---

fn parent() -> SandboxResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let options = SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("ngteams leave a group chat", &options)? else {
        return Ok(());
    };
    let (service, groups) = Service::start(&runtime)?;
    let dir = tempfile::tempdir()?;
    if let Err(error) = runs(&sandbox, &runtime, &service, &groups, dir.path()) {
        return Err(format!("{error}{}", sandbox.logs()).into());
    }
    let findings = std::mem::take(&mut *FINDINGS.lock().unwrap_or_else(PoisonError::into_inner));
    if !findings.is_empty() {
        return Err(format!("the walk ended with findings:\n- {}", findings.join("\n- ")).into());
    }
    say("ngteams leave a group chat: ok");
    Ok(())
}

fn runs(
    sandbox: &Sandbox,
    runtime: &tokio::runtime::Runtime,
    service: &Service,
    groups: &Groups,
    dir: &Path,
) -> SandboxResult {
    if wanted("restart") && !wanted("walk") {
        return Err("the restart run needs the walk run before it, in the same process".into());
    }
    if wanted("walk") {
        step("--- run walk ---");
        let mut run = AppRun::launch(sandbox, &service.env(), dir)?;
        let outcome = (|| -> SandboxResult {
            let mut walk = Walk::new(&mut run, sandbox, runtime, service, groups);
            walk.menus_of_each_kind()?;
            walk.flyout_leave()?;
            walk.header_remove_history()?;
            walk.row_menu_leave_ticked()?;
            walk.refused_then_header_leave()?;
            walk.other_member_leaves()?;
            walk.roster_changes_with_the_flyout_open()
        })();
        if let Err(error) = outcome {
            return Err(run.fail(sandbox, &*error));
        }
        run.quit()?;
    }
    if wanted("restart") {
        step("--- run restart ---");
        let mut run = AppRun::launch(sandbox, &service.env(), dir)?;
        let outcome = Walk::new(&mut run, sandbox, runtime, service, groups).after_restart();
        if let Err(error) = outcome {
            return Err(run.fail(sandbox, &*error));
        }
        run.quit()?;
    }
    Ok(())
}

/// What one step of the walk works with.
struct Walk<'a> {
    run: &'a mut AppRun,
    sandbox: &'a Sandbox,
    runtime: &'a tokio::runtime::Runtime,
    service: &'a Service,
    groups: &'a Groups,
}

/// Where the parts of a screen are.
#[derive(Clone, Copy, Debug)]
struct Rect {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Rect {
    const fn centre(&self) -> (u32, u32) {
        (self.x0 + (self.x1 - self.x0) / 2, self.y0 + (self.y1 - self.y0) / 2)
    }
}

impl<'a> Walk<'a> {
    fn new(
        run: &'a mut AppRun,
        sandbox: &'a Sandbox,
        runtime: &'a tokio::runtime::Runtime,
        service: &'a Service,
        groups: &'a Groups,
    ) -> Self {
        Self {
            run,
            sandbox,
            runtime,
            service,
            groups,
        }
    }
}

impl Walk<'_> {
    /// The shots of `name` in Teams Light, then Teams Dark, then back to Light; the pointer at rest.
    fn shots(&mut self, name: &str) -> SandboxResult<PathBuf> {
        let light = self.run.shot(self.sandbox, &format!("qa1371-{name}-light.png"))?;
        self.run.theme(true)?;
        thread::sleep(SETTLE);
        self.run.shot(self.sandbox, &format!("qa1371-{name}-dark.png"))?;
        self.run.theme(false)?;
        thread::sleep(SETTLE);
        Ok(light)
    }

    /// The shots of the screen as it is now, in Light, then Dark, then back to Light (the pointer does not move, so
    /// a menu open stays open); the Light shot.
    fn stills(&mut self, name: &str) -> SandboxResult<PathBuf> {
        let light = self.still(&format!("qa1371-{name}-light.png"))?;
        self.run.theme(true)?;
        thread::sleep(SETTLE);
        self.still(&format!("qa1371-{name}-dark.png"))?;
        self.run.theme(false)?;
        thread::sleep(SETTLE);
        Ok(light)
    }

    fn still(&self, name: &str) -> SandboxResult<PathBuf> {
        let png = self.sandbox.screenshot(name, false)?;
        keep(&png, name)?;
        Ok(png)
    }

    /// Opens `chat` as a click on its row does.
    fn open_chat(&mut self, chat: &str) -> SandboxResult {
        self.run.question(&format!("open {chat}"))?;
        self.run
            .until(&format!("the chat {chat} shown"), |state| state["conversation"] == chat)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn escape(&mut self) -> SandboxResult {
        self.run.input.key(keys::ESC)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The y of the row `chat` (its middle): a favourite's from the top of the list, a chat's under the "Chats" header.
    fn row_y(&mut self, chat: &str) -> SandboxResult<u32> {
        let state = self.run.state()?;
        let favorites: Vec<Value> = state["favorite_ids"].as_array().cloned().unwrap_or_default();
        if let Some(at) = favorites.iter().position(|row| row.as_str() == Some(chat)) {
            return Ok(FIRST_ROW + u32::try_from(at)? * ROW);
        }
        let rows = state["shown"].as_array().cloned().unwrap_or_default();
        let at = rows
            .iter()
            .position(|row| row.as_str() == Some(chat))
            .ok_or_else(|| format!("no row {chat} in {rows:?}"))?;
        let favorites = u32::try_from(favorites.len())?;
        let chats = if favorites == 0 {
            FIRST_ROW
        } else {
            FIRST_ROW + favorites * ROW + ROW / 2
        };
        Ok(chats + u32::try_from(at)? * ROW)
    }

    /// The writes of a that the mock got: `method` requests whose decoded path has `path`, with their bodies.
    fn writes_of_a(&self, method: &str, path: &str) -> SandboxResult<Vec<(String, String)>> {
        let token = self.service.mock.token(LAB_A).ok_or("no token")?;
        let bearer = format!("Bearer {token}");
        let requests = self.runtime.block_on(self.service.mock.received_requests());
        Ok(requests
            .iter()
            .filter(|request| {
                request.method.as_str() == method
                    && decoded(request.url.path()).contains(path)
                    && request
                        .headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        == Some(bearer.as_str())
            })
            .map(|request| {
                (
                    format!(
                        "{}?{}",
                        decoded(request.url.path()),
                        request.url.query().unwrap_or_default()
                    ),
                    String::from_utf8_lossy(&request.body).into_owned(),
                )
            })
            .collect())
    }

    /// a's leave writes of `chat` so far.
    fn leaves(&self, chat: &str) -> SandboxResult<usize> {
        Ok(self
            .writes_of_a("DELETE", &format!("/threads/{chat}/members/{LAB_A}"))?
            .len())
    }

    /// a's `clearHistoryTime` writes of `chat` so far, their bodies.
    fn removals(&self, chat: &str) -> SandboxResult<Vec<String>> {
        Ok(self
            .writes_of_a("PUT", &format!("/conversations/{chat}/properties"))?
            .into_iter()
            .filter(|(target, _)| target.contains("name=clearHistoryTime"))
            .map(|(_, body)| body)
            .collect())
    }
}

/// The menus, the flyout and the dialog on the screen.
impl Walk<'_> {
    /// The screen before and after a click at (`x`, `y`), the pointer kept there; the box of what changed in
    /// `region`, or `None`.
    fn opened_by_click(&mut self, x: u32, y: u32, region: Rect, name: &str) -> SandboxResult<Option<Rect>> {
        self.run.input.move_to(x, y)?;
        thread::sleep(SETTLE);
        let before = load(&self.sandbox.screenshot(&format!("qa1371-{name}-before.png"), false)?)?;
        self.run.click(x, y)?;
        thread::sleep(SETTLE);
        let after = load(&self.sandbox.screenshot(&format!("qa1371-{name}-after.png"), false)?)?;
        Ok(changed_box(&before, &after, region))
    }

    /// Points at the row of `chat`, clicks its "..." found on the screen, and finds the menu; the menu's entries, top
    /// first, as the middle of each line of ink in it.
    fn row_menu(&mut self, chat: &str) -> SandboxResult<Vec<(u32, u32)>> {
        let y = self.row_y(chat)?;
        self.run.input.move_to(self.run.rest.0, self.run.rest.1)?;
        thread::sleep(Duration::from_millis(400));
        let still = load(&self.sandbox.screenshot("qa1371-list-still.png", false)?)?;
        self.run.input.move_to(ROW_X, y)?;
        thread::sleep(SETTLE);
        let hover = load(&self.sandbox.screenshot("qa1371-list-hover.png", false)?)?;
        let band = Rect {
            x0: 60,
            y0: y.saturating_sub(ROW / 2 - 4),
            x1: SCREEN.0 / 2,
            y1: y + ROW / 2 - 4,
        };
        let row = changed_box(&still, &hover, band).ok_or_else(|| format!("no hovered row at y {y}"))?;
        let end = Rect {
            x0: row.x1.saturating_sub(72),
            ..row
        };
        let dots = pixels_box(&hover, end, |pixel| pixel.iter().all(|&channel| channel < 170))
            .ok_or_else(|| format!("no \"...\" in the hovered row of {chat}"))?
            .centre();
        let region = Rect {
            x0: 60,
            y0: dots.1 + 12,
            x1: SCREEN.0 / 2 + 240,
            y1: (dots.1 + 240).min(SCREEN.1),
        };
        let panel = self
            .opened_by_click(dots.0, dots.1, region, "row-menu")?
            .ok_or_else(|| format!("the \"...\" of {chat} opened nothing"))?;
        let state = self.run.state()?;
        if state["row_menu"] != chat {
            return Err(format!("the \"...\" of {chat} opened no row menu: {}", state["row_menu"]).into());
        }
        let shot = load(&self.sandbox.screenshot("qa1371-row-menu.png", false)?)?;
        Ok(menu_entries(&shot, panel))
    }

    /// The header's buttons at its right end, left to right: the middle of each group of dark marks.
    fn header_buttons(&self) -> SandboxResult<Vec<(u32, u32)>> {
        let shot = load(&self.sandbox.screenshot("qa1371-header.png", false)?)?;
        let band = Rect {
            x0: SCREEN.0 - 200,
            y0: HEADER.0,
            x1: SCREEN.0 - 4,
            y1: HEADER.1,
        };
        let groups = columns(&shot, band, 10);
        if groups.is_empty() {
            return Err("no mark in the header's right end".into());
        }
        Ok(groups
            .into_iter()
            .filter_map(|(x0, x1)| pixels_box(&shot, Rect { x0, x1, ..band }, ink).map(|marks| marks.centre()))
            .collect())
    }

    /// Clicks the header's "..." and finds its menu; the menu's entries, top first.
    fn header_menu(&mut self) -> SandboxResult<Vec<(u32, u32)>> {
        self.run.input.move_to(self.run.rest.0, self.run.rest.1)?;
        thread::sleep(Duration::from_millis(400));
        let (x, y) = *self.header_buttons()?.last().ok_or("no \"...\" in the header")?;
        let region = Rect {
            x0: SCREEN.0 - 420,
            y0: HEADER.1 + 2,
            x1: SCREEN.0,
            y1: HEADER.1 + 220,
        };
        let panel = self
            .opened_by_click(x, y, region, "header-menu")?
            .ok_or("the header's \"...\" opened nothing")?;
        let shot = load(&self.sandbox.screenshot("qa1371-header-menu.png", false)?)?;
        Ok(menu_entries(&shot, panel))
    }

    /// Clicks the header's people button (the one left of the "...") and finds the flyout; its lines of ink, top
    /// first.
    fn people_flyout(&mut self) -> SandboxResult<Vec<(u32, u32)>> {
        self.run.input.move_to(self.run.rest.0, self.run.rest.1)?;
        thread::sleep(Duration::from_millis(400));
        let buttons = self.header_buttons()?;
        let (x, y) = *buttons
            .len()
            .checked_sub(2)
            .and_then(|at| buttons.get(at))
            .ok_or("no people button in the header")?;
        let region = Rect {
            x0: SCREEN.0 - 520,
            y0: HEADER.1 + 2,
            x1: SCREEN.0,
            y1: HEADER.1 + 420,
        };
        let panel = self
            .opened_by_click(x, y, region, "flyout")?
            .ok_or("the people button opened nothing")?;
        let state = self.run.state()?;
        if state["people"].is_null() {
            return Err("the people button opened no flyout".into());
        }
        let shot = load(&self.sandbox.screenshot("qa1371-flyout.png", false)?)?;
        Ok(entries(&shot, panel))
    }

    /// Clicks `at`, a menu's or the flyout's entry, as `what`.
    fn choose(&mut self, at: (u32, u32), what: &str) -> SandboxResult {
        step(&format!("{what}: a click at {at:?}"));
        self.run.click(at.0, at.1)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// The dialog on the screen (Teams Light): its panel, its lines of ink, its filled button and its outline button.
    fn dialog_parts(&self) -> SandboxResult<DialogParts> {
        let shot = load(&self.sandbox.screenshot("qa1371-dialog.png", false)?)?;
        let x = SCREEN.0 / 2;
        let top = panel_top(&shot, x, 150..SCREEN.1 - 100).ok_or("no dialog panel on the screen")?;
        let left = (0..x)
            .rev()
            .find(|&px| at(&shot, px, top + 4) != SURFACE)
            .map_or(0, |px| px + 1);
        let right = (x..SCREEN.0)
            .find(|&px| at(&shot, px, top + 4) != SURFACE)
            .unwrap_or(SCREEN.0);
        let inner = left + 4;
        // past the rounded corner
        let bottom = (top + 12..SCREEN.1)
            .find(|&py| at(&shot, inner, py) != SURFACE)
            .unwrap_or(SCREEN.1);
        let panel = Rect {
            x0: left,
            y0: top,
            x1: right,
            y1: bottom,
        };
        // the buttons' row only: the text's subpixel edges are coloured too
        let buttons = Rect {
            y0: panel.y1.saturating_sub(60),
            ..panel
        };
        let brand = |pixel: [u8; 3]| spread(pixel) > 60 && pixel[2] > pixel[0].saturating_add(60);
        // a column of the filled button holds a solid run of the brand colour, a column of text a few pixels
        let solid = |x: u32| (buttons.y0..buttons.y1).filter(|&y| brand(at(&shot, x, y))).count() >= 15;
        let x0 = (buttons.x0..buttons.x1)
            .find(|&x| solid(x))
            .ok_or("no filled button in the dialog")?;
        let x1 = (x0..buttons.x1).find(|&x| !solid(x)).unwrap_or(buttons.x1);
        let filled = pixels_box(&shot, Rect { x0, x1, ..buttons }, brand).ok_or("no filled button in the dialog")?;
        let dark = |pixel: [u8; 3]| pixel.iter().map(|&channel| u32::from(channel)).sum::<u32>() < 3 * 160;
        let cancel = pixels_box(
            &shot,
            Rect {
                x0: left,
                y0: filled.y0,
                x1: filled.x0.saturating_sub(4),
                y1: filled.y1,
            },
            dark,
        )
        .ok_or("no Cancel left of the dialog's filled button")?;
        let lines = entries(
            &shot,
            Rect {
                y1: filled.y0.saturating_sub(2),
                ..panel
            },
        );
        Ok(DialogParts {
            panel,
            lines,
            confirm: filled.centre(),
            cancel: cancel.centre(),
        })
    }

    /// Waits for the dialog of `kind` on `chat`; a finding and `false` when it never shows.
    fn expect_dialog(&mut self, chat: &str, kind: &str, what: &str) -> bool {
        let shown = self.run.until(what, |state| {
            state["dialog"]["chat"] == chat && state["dialog"]["kind"] == kind
        });
        match shown {
            Ok(_) => {
                thread::sleep(SETTLE);
                true
            }
            Err(error) => {
                note(error.to_string());
                false
            }
        }
    }

    /// Ticks the dialog's "Remove chat history" with a click on its words (the third line of the dialog).
    fn tick(&mut self, parts: &DialogParts) -> SandboxResult {
        let line = *parts.lines.get(2).ok_or("no box line in the dialog")?;
        self.choose((parts.panel.x0 + 60, line.1), "the box")?;
        let state = self.run.state()?;
        expect(state["dialog"]["ticked"] == true, || {
            format!(
                "a click on \"Remove chat history\" left the box {}",
                state["dialog"]["ticked"]
            )
        });
        Ok(())
    }

    /// Waits until the dialog is gone; a finding when it stays.
    fn expect_dialog_closed(&mut self, what: &str) {
        if let Err(error) = self.run.until(what, |state| state["dialog"].is_null()) {
            note(error.to_string());
        }
    }

    /// Waits until `chat` shows left: its row stays and has no account, and, open, its box says why it takes nothing.
    fn expect_left(&mut self, chat: &str, what: &str) -> SandboxResult {
        let reached = self.run.until(what, |state| is_in(&state["left"], chat));
        if let Err(error) = reached {
            note(error.to_string());
        }
        let state = self.run.state()?;
        expect(is_in(&state["shown"], chat), || {
            format!("{what}: the chat left the list")
        });
        if state["conversation"] == chat {
            let reached = self.run.until(what, |state| state["note"] == NOT_A_MEMBER);
            if reached.is_err() {
                let state = self.run.state()?;
                note(format!("{what}: the box of the chat left says {}", state["note"]));
            }
        }
        Ok(())
    }

    /// Waits until `chat` is out of the list and no chat is shown in its place.
    fn expect_removed(&mut self, chat: &str, what: &str) -> SandboxResult {
        let reached = self.run.until(what, |state| !is_in(&state["shown"], chat));
        if let Err(error) = reached {
            note(error.to_string());
        }
        thread::sleep(Duration::from_secs(1));
        let state = self.run.state()?;
        expect(state["main"] == "nothing", || {
            format!(
                "{what}: the pane shows {} {}, not nothing",
                state["main"], state["conversation"]
            )
        });
        Ok(())
    }
}

/// The dialog's parts on the screen.
struct DialogParts {
    panel: Rect,
    /// The middle of each line of ink over the buttons: the title, the sentence, then the box's line and its note.
    lines: Vec<(u32, u32)>,
    confirm: (u32, u32),
    cancel: (u32, u32),
}

/// The walk.
impl Walk<'_> {
    /// The row menu and the header menu of a group chat, a 1:1 chat and a meeting chat: three entries (Mark, Mute,
    /// Leave) on the group chat, two (Mark, Mute) on the others. Shots in Light and Dark.
    fn menus_of_each_kind(&mut self) -> SandboxResult {
        self.open_chat(AB_CHAT)?;
        self.shots("start")?;
        for (chat, name, wanted) in [
            (ABC_CHAT, "group", 3),
            (AB_CHAT, "one-to-one", 2),
            (MEETING, "meeting", 2),
        ] {
            let got = self.row_menu(chat)?;
            step(&format!("the row menu of the {name} chat: {got:?}"));
            expect(got.len() == wanted, || {
                format!(
                    "the row menu of the {name} chat has {} entries, not {wanted}",
                    got.len()
                )
            });
            self.stills(&format!("row-menu-{name}"))?;
            self.escape()?;
            self.open_chat(chat)?;
            let got = self.header_menu()?;
            step(&format!("the header menu of the {name} chat: {got:?}"));
            expect(got.len() == wanted, || {
                format!(
                    "the header menu of the {name} chat has {} entries, not {wanted}",
                    got.len()
                )
            });
            self.stills(&format!("header-menu-{name}"))?;
            self.escape()?;
        }
        self.open_chat(AB_CHAT)?;
        let lines = self.people_flyout()?;
        step(&format!("the 1:1 chat's flyout: {} lines", lines.len()));
        self.stills("flyout-one-to-one")?;
        self.escape()?;
        step("the menus of each kind");
        Ok(())
    }

    /// The flyout's Leave on the first group chat: Cancel sends nothing; Leave, the box off, sends the leave alone. The
    /// chat stays left: the box's words, no Leave in the flyout, the header menu with no Mute and "Remove chat history".
    fn flyout_leave(&mut self) -> SandboxResult {
        let chat = self.groups.flyout.clone();
        self.open_chat(&chat)?;
        let lines = self.people_flyout()?;
        self.stills("flyout-group")?;
        let leave = *lines.last().ok_or("an empty flyout")?;
        self.choose(leave, "the flyout's Leave")?;
        if !self.expect_dialog(&chat, "leave", "the flyout's Leave asks") {
            return Ok(());
        }
        let state = self.run.state()?;
        expect(state["people"].is_null(), || {
            "the flyout stayed open under the dialog".to_owned()
        });
        self.shots("dialog-leave")?;
        let parts = self.dialog_parts()?;
        step(&format!(
            "the dialog: {} lines, Leave at {:?}, Cancel at {:?}",
            parts.lines.len(),
            parts.confirm,
            parts.cancel
        ));
        expect(parts.lines.len() == 4, || {
            format!(
                "the leave dialog has {} lines of words, not 4 (title, sentence, box, note)",
                parts.lines.len()
            )
        });
        self.choose(parts.cancel, "Cancel")?;
        self.expect_dialog_closed("Cancel closes the dialog");
        thread::sleep(Duration::from_secs(1));
        expect(self.leaves(&chat)? == 0, || "Cancel sent a leave".to_owned());

        let lines = self.people_flyout()?;
        let leave = *lines.last().ok_or("an empty flyout")?;
        self.choose(leave, "the flyout's Leave again")?;
        if !self.expect_dialog(&chat, "leave", "the flyout's Leave asks again") {
            return Ok(());
        }
        let parts = self.dialog_parts()?;
        self.choose(parts.confirm, "Leave")?;
        self.expect_dialog_closed("Leave closes the dialog");
        let sent = wait_until(WAIT, || self.leaves(&chat).ok().filter(|&count| count > 0));
        expect(sent == Some(1), || {
            format!("the flyout's Leave sent {sent:?} leaves, not 1")
        });
        thread::sleep(Duration::from_secs(1));
        let sent = self.leaves(&chat)?;
        expect(sent == 1, || {
            format!("the flyout's Leave sent {sent} leaves in the end, not 1")
        });
        expect(self.removals(&chat)?.is_empty(), || {
            "the box off, a removal went too".to_owned()
        });
        self.expect_left(&chat, "the flyout's Leave shows")?;
        let state = self.run.state()?;
        expect(state["conversation"] == chat.as_str(), || {
            format!("after the leave the pane shows {}", state["conversation"])
        });
        self.shots("left")?;
        self.views_of_the_chat_left(&chat)?;
        step("the flyout's Leave");
        Ok(())
    }

    /// The chat left, open: the flyout lists the others alone (as Teams lists them), the header menu offers Mark and
    /// "Remove chat history", the row menu Mark alone.
    fn views_of_the_chat_left(&mut self, chat: &str) -> SandboxResult {
        let lines = self.people_flyout()?;
        let state = self.run.state()?;
        step(&format!(
            "the flyout of the chat left: {} lines, people {}",
            lines.len(),
            state["people"]
        ));
        expect(state["people"]["members"] == 2, || {
            format!(
                "the flyout of the chat left lists {} people, not 2",
                state["people"]["members"]
            )
        });
        expect(people_are(&state, &[LAB_B, LAB_C]), || {
            format!(
                "the flyout of the chat left lists {}, not b and c alone",
                state["people"]
            )
        });
        self.stills("left-flyout")?;
        self.escape()?;
        let got = self.header_menu()?;
        step(&format!("the header menu of the chat left: {got:?}"));
        expect(got.len() == 2, || {
            format!(
                "the header menu of the chat left has {} entries, not 2 (Mark, Remove chat history)",
                got.len()
            )
        });
        self.stills("left-header-menu")?;
        self.escape()?;
        let got = self.row_menu(chat)?;
        step(&format!("the row menu of the chat left: {got:?}"));
        expect(got.len() == 1, || {
            format!("the row menu of the chat left has {} entries, not 1 (Mark)", got.len())
        });
        self.stills("left-row-menu")?;
        self.escape()
    }

    /// The header menu's "Remove chat history" on the chat left: its dialog, then Remove. The chat goes from the list,
    /// the removal carries a number, and no other chat opens.
    fn header_remove_history(&mut self) -> SandboxResult {
        let chat = self.groups.flyout.clone();
        self.open_chat(&chat)?;
        let got = self.header_menu()?;
        let remove = *got.last().ok_or("an empty header menu")?;
        self.choose(remove, "the header's Remove chat history")?;
        if !self.expect_dialog(&chat, "remove", "Remove chat history asks") {
            return Ok(());
        }
        self.shots("dialog-remove")?;
        let parts = self.dialog_parts()?;
        expect(parts.lines.len() == 2, || {
            format!(
                "the remove dialog has {} lines of words, not 2 (title, sentence)",
                parts.lines.len()
            )
        });
        self.choose(parts.confirm, "Remove")?;
        self.expect_dialog_closed("Remove closes the dialog");
        let bodies = wait_until(WAIT, || self.removals(&chat).ok().filter(|bodies| !bodies.is_empty()));
        match bodies.as_deref() {
            Some([body]) => {
                let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                expect(value["clearHistoryTime"].is_i64(), || {
                    format!("the removal's body {body} has no number")
                });
            }
            other => note(format!("Remove sent {other:?}, not one removal")),
        }
        self.expect_removed(&chat, "Remove takes the chat out of the list")?;
        self.shots("removed")?;
        step("the header's Remove chat history");
        Ok(())
    }

    /// The row menu's Leave on the second group chat, open, with the box ticked: the leave, then the removal; the chat
    /// goes and the pane shows no chat.
    fn row_menu_leave_ticked(&mut self) -> SandboxResult {
        let chat = self.groups.row.clone();
        self.open_chat(&chat)?;
        let got = self.row_menu(&chat)?;
        step(&format!("the row menu of the chat to leave: {got:?}"));
        self.still("qa1371-row-menu-leave-light.png")?;
        let leave = *got.last().ok_or("an empty row menu")?;
        self.choose(leave, "the row menu's Leave")?;
        let state = self.run.state()?;
        expect(state["row_menu"].is_null(), || {
            "the row menu stayed open under the dialog".to_owned()
        });
        if !self.expect_dialog(&chat, "leave", "the row menu's Leave asks") {
            return Ok(());
        }
        let parts = self.dialog_parts()?;
        self.tick(&parts)?;
        self.shots("dialog-ticked")?;
        let parts = self.dialog_parts()?;
        self.choose(parts.confirm, "Leave with the box ticked")?;
        self.expect_dialog_closed("Leave with the box closes the dialog");
        let sent = wait_until(WAIT, || self.leaves(&chat).ok().filter(|&count| count > 0));
        expect(sent == Some(1), || {
            format!("the row menu's Leave sent {sent:?} leaves, not 1")
        });
        let removed = wait_until(WAIT, || self.removals(&chat).ok().filter(|bodies| !bodies.is_empty()));
        expect(removed.as_ref().is_some_and(|bodies| bodies.len() == 1), || {
            format!("the ticked box sent {removed:?}, not one removal")
        });
        thread::sleep(Duration::from_secs(1));
        let (sent, removed) = (self.leaves(&chat)?, self.removals(&chat)?.len());
        expect(sent == 1 && removed == 1, || {
            format!("the ticked box sent {sent} leaves and {removed} removals in the end, not 1 each")
        });
        self.expect_removed(&chat, "the ticked box takes the chat out of the list")?;
        self.shots("removed-ticked")?;
        step("the row menu's Leave with the box");
        Ok(())
    }

    /// The header menu's Leave on [`ABC_CHAT`]; the mock refuses it (403): the dialog stays and says so, and the chat
    /// stays as it was. Cancel, then Leave again, which goes.
    fn refused_then_header_leave(&mut self) -> SandboxResult {
        self.open_chat(ABC_CHAT)?;
        let hold = self
            .service
            .mock
            .hold(|target| target.contains("/members/8") || target.contains("/members/8%3A"));
        let got = self.header_menu()?;
        let leave = *got.last().ok_or("an empty header menu")?;
        self.choose(leave, "the header's Leave")?;
        if !self.expect_dialog(ABC_CHAT, "leave", "the header's Leave asks") {
            return Ok(());
        }
        let parts = self.dialog_parts()?;
        self.choose(parts.confirm, "the Leave that is refused")?;
        if !hold.wait_entered(WAIT) {
            note("the refused leave never reached the service".to_owned());
        }
        let state = self.run.state()?;
        expect(state["dialog"]["busy"] == true, || {
            "the dialog is not busy while its leave is out".to_owned()
        });
        self.run.shot(self.sandbox, "qa1371-dialog-busy-light.png")?;
        self.escape()?;
        let state = self.run.state()?;
        expect(!state["dialog"].is_null(), || {
            "Escape closed the dialog while its leave was out".to_owned()
        });
        expect(hold.refuse(403), || {
            "the hold let the leave go before the refusal".to_owned()
        });
        let problem = self
            .run
            .until("the refusal said", |state| !state["dialog"]["problem"].is_null());
        match problem {
            Ok(state) => step(&format!("the dialog says {}", state["dialog"]["problem"])),
            Err(error) => note(error.to_string()),
        }
        self.shots("dialog-refused")?;
        let state = self.run.state()?;
        expect(!is_in(&state["left"], ABC_CHAT), || {
            "the chat shows left after a refused leave".to_owned()
        });
        expect(state["note"].is_null(), || {
            format!("the box says {} after a refused leave", state["note"])
        });
        let parts = self.dialog_parts()?;
        self.choose(parts.cancel, "Cancel after the refusal")?;
        self.expect_dialog_closed("Cancel closes the refused dialog");
        let state = self.run.state()?;
        expect(state["conversation"] == ABC_CHAT, || {
            format!("after the refusal the pane shows {}", state["conversation"])
        });
        let before = self.leaves(ABC_CHAT)?;
        let got = self.header_menu()?;
        let leave = *got.last().ok_or("an empty header menu")?;
        self.choose(leave, "the header's Leave again")?;
        if !self.expect_dialog(ABC_CHAT, "leave", "the header's Leave asks again") {
            return Ok(());
        }
        let parts = self.dialog_parts()?;
        self.choose(parts.confirm, "Leave")?;
        self.expect_dialog_closed("the header's Leave closes the dialog");
        let sent = wait_until(WAIT, || self.leaves(ABC_CHAT).ok().filter(|&count| count > before));
        expect(sent.is_some(), || "the header's Leave sent no leave".to_owned());
        self.expect_left(ABC_CHAT, "the header's Leave shows")?;
        self.shots("header-left")?;
        step("a refused leave, then the header's Leave");
        Ok(())
    }

    /// b leaves the third group chat: a sees "Lab B left the chat." and its people count goes to 2.
    fn other_member_leaves(&mut self) -> SandboxResult {
        let chat = self.groups.other.clone();
        self.open_chat(&chat)?;
        self.service.remove_as(self.runtime, LAB_B, &chat, LAB_B)?;
        let line = self.run.until("b's leave line", |state| {
            state["types"]
                .as_array()
                .is_some_and(|types| types.iter().any(|kind| kind == "ThreadActivity/DeleteMember"))
        });
        if let Err(error) = line {
            note(error.to_string());
        }
        thread::sleep(Duration::from_secs(2));
        self.shots("other-left")?;
        let lines = self.people_flyout()?;
        let state = self.run.state()?;
        step(&format!(
            "a's flyout after b left: {} lines, people {}",
            lines.len(),
            state["people"]
        ));
        expect(state["people"]["members"] == 2, || {
            format!(
                "after b left, a's flyout lists {} people, not 2",
                state["people"]["members"]
            )
        });
        self.stills("other-left-flyout")?;
        self.escape()?;
        let state = self.run.state()?;
        expect(!is_in(&state["left"], &chat), || {
            "b's leave shows the chat left for a".to_owned()
        });
        step("another member's leave");
        Ok(())
    }

    /// c takes a out of the third group chat while a's flyout is open, then adds a again: the open flyout follows each
    /// change, and lists the account only while it is a member.
    fn roster_changes_with_the_flyout_open(&mut self) -> SandboxResult {
        let chat = self.groups.other.clone();
        self.open_chat(&chat)?;
        self.people_flyout()?;
        let state = self.run.state()?;
        expect(people_are(&state, &[LAB_A, LAB_C]), || {
            format!("before c takes a out, a's flyout lists {}", state["people"])
        });
        self.service.remove_as(self.runtime, LAB_C, &chat, LAB_A)?;
        if let Err(error) = self.run.until("the open flyout without a", |state| {
            people_are(state, &[LAB_C]) && is_in(&state["left"], &chat)
        }) {
            note(error.to_string());
        }
        thread::sleep(Duration::from_secs(2));
        let state = self.run.state()?;
        step(&format!("a taken out, the flyout open: people {}", state["people"]));
        expect(people_are(&state, &[LAB_C]), || {
            format!(
                "after c took a out, the open flyout lists {}, not c alone",
                state["people"]
            )
        });
        self.stills("taken-out-flyout")?;
        self.service.add_as(self.runtime, LAB_C, &chat, LAB_A)?;
        self.service.pushes_of_the_add(self.runtime, LAB_A, &chat)?;
        // the mock keeps no AddMember line in the history: c's line keeps a's removal from being the chat's last message
        self.service.post(LAB_C, &chat, "Made-up line after c adds a again.")?;
        if let Err(error) = self.run.until("the open flyout with a again", |state| {
            people_are(state, &[LAB_A, LAB_C]) && !is_in(&state["left"], &chat)
        }) {
            note(error.to_string());
        }
        thread::sleep(Duration::from_secs(2));
        let state = self.run.state()?;
        step(&format!("a added again, the flyout open: people {}", state["people"]));
        expect(people_are(&state, &[LAB_A, LAB_C]), || {
            format!(
                "after c added a again, the open flyout lists {}, not a and c",
                state["people"]
            )
        });
        self.stills("added-again-flyout")?;
        self.escape()?;
        step("a roster change with the flyout open");
        Ok(())
    }

    /// After the restart: the chat left stays left, the removed chats stay out, b's leave stays. Then b adds a to the
    /// first removed chat again and writes there: the chat comes back.
    fn after_restart(&mut self) -> SandboxResult {
        let state = self.run.until("the list after the restart", |state| {
            state["shown"].as_array().is_some_and(|rows| !rows.is_empty())
        })?;
        thread::sleep(Duration::from_secs(3));
        let state = self.run.state().unwrap_or(state);
        step(&format!(
            "after the restart: shown {}, left {}",
            state["shown"], state["left"]
        ));
        for chat in [&self.groups.flyout, &self.groups.row] {
            expect(!is_in(&state["shown"], chat), || {
                format!("the removed chat {chat} is back in the list after the restart")
            });
        }
        self.open_chat(ABC_CHAT)?;
        self.expect_left(ABC_CHAT, "the chat left after the restart")?;
        self.shots("restart-left")?;
        let got = self.header_menu()?;
        expect(got.len() == 2, || {
            format!(
                "after the restart the header menu of the chat left has {} entries, not 2",
                got.len()
            )
        });
        self.stills("restart-left-header-menu")?;
        self.escape()?;
        let other = self.groups.other.clone();
        self.open_chat(&other)?;
        self.people_flyout()?;
        let state = self.run.state()?;
        expect(state["people"]["members"] == 2, || {
            format!(
                "after the restart a's flyout of b's left chat lists {} people",
                state["people"]["members"]
            )
        });
        self.escape()?;
        self.open_chat(AB_CHAT)?;

        let chat = self.groups.flyout.clone();
        self.service.add_as(self.runtime, LAB_B, &chat, LAB_A)?;
        self.service
            .post(LAB_B, &chat, "Made-up line after the add: welcome back.")?;
        let back = self.run.until("the removed chat back with b's new message", |state| {
            is_in(&state["shown"], &chat)
        });
        match back {
            Ok(state) => {
                expect(!is_in(&state["left"], &chat), || {
                    "the chat came back still left".to_owned()
                });
                expect(state["conversation"] == AB_CHAT, || {
                    format!("the chat's return opened {}", state["conversation"])
                });
            }
            Err(error) => note(error.to_string()),
        }
        thread::sleep(Duration::from_secs(2));
        self.shots("back")?;
        if is_in(&self.run.state()?["shown"], &chat) {
            self.open_chat(&chat)?;
            let state = self.run.state()?;
            expect(state["note"].is_null(), || {
                format!("the chat back says {}", state["note"])
            });
            self.shots("back-open")?;
        }
        step("after the restart");
        Ok(())
    }
}

/// The open flyout lists `mris` alone, in any order.
fn people_are(state: &Value, mris: &[&str]) -> bool {
    state["people"]["mris"]
        .as_array()
        .is_some_and(|got| got.len() == mris.len() && mris.iter().all(|mri| got.iter().any(|listed| listed == mri)))
}

fn is_in(list: &Value, chat: &str) -> bool {
    list.as_array().is_some_and(|ids| ids.iter().any(|id| id == chat))
}

fn load(shot: &Path) -> SandboxResult<image::RgbImage> {
    Ok(image::open(shot)?.to_rgb8())
}

fn near(pixel: [u8; 3], wanted: [u8; 3], within: u8) -> bool {
    pixel.iter().zip(wanted).all(|(got, want)| got.abs_diff(want) <= within)
}

fn at(shot: &image::RgbImage, x: u32, y: u32) -> [u8; 3] {
    if x < shot.width() && y < shot.height() {
        shot.get_pixel(x, y).0
    } else {
        [0, 0, 0]
    }
}

/// A pixel of text or of a glyph in Teams Light.
fn ink(pixel: [u8; 3]) -> bool {
    pixel.iter().all(|&channel| channel < 130)
}

/// The first `y` in `rows` of column `x` that starts a run of eight [`SURFACE`] pixels: a panel's top.
fn panel_top(shot: &image::RgbImage, x: u32, rows: std::ops::Range<u32>) -> Option<u32> {
    rows.into_iter()
        .find(|&y| (y..y + 8).all(|row| at(shot, x, row) == SURFACE))
}

/// The lines of ink in `panel` (inset by 3 px), top first: the middle of each, its x the middle of its ink.
fn entries(shot: &image::RgbImage, panel: Rect) -> Vec<(u32, u32)> {
    let inner = Rect {
        x0: panel.x0 + 3,
        y0: panel.y0 + 3,
        x1: panel.x1.saturating_sub(3),
        y1: panel.y1.saturating_sub(3),
    };
    let inked = |y: u32| (inner.x0..inner.x1).any(|x| ink(at(shot, x, y)));
    let mut lines = Vec::new();
    let mut y = inner.y0;
    while y < inner.y1 {
        if !inked(y) {
            y += 1;
            continue;
        }
        let start = y;
        let mut end = y;
        while end < inner.y1 && (end..end + 4).any(|row| row < inner.y1 && inked(row)) {
            end += 1;
        }
        let line = Rect {
            x0: inner.x0,
            y0: start,
            x1: inner.x1,
            y1: end,
        };
        if let Some(marks) = pixels_box(shot, line, ink) {
            lines.push((marks.centre().0, start + (end - start) / 2));
        }
        y = end + 1;
    }
    lines
}

/// The entries of a menu found in `panel`: the lines of ink up to the first gap that is not an entry's (what
/// changed under the menu when it took the focus is not one of them).
fn menu_entries(shot: &image::RgbImage, panel: Rect) -> Vec<(u32, u32)> {
    let lines = entries(shot, panel);
    let end = lines
        .windows(2)
        .position(|pair| !(24..=48).contains(&(pair[1].1 - pair[0].1)))
        .map_or(lines.len(), |at| at + 1);
    lines[..end].to_vec()
}

/// The groups of columns in `band` that hold ink, left first, apart by more than `gap` px.
fn columns(shot: &image::RgbImage, band: Rect, gap: u32) -> Vec<(u32, u32)> {
    let inked = |x: u32| (band.y0..band.y1).any(|y| ink(at(shot, x, y)));
    let mut groups: Vec<(u32, u32)> = Vec::new();
    for x in band.x0..band.x1 {
        if !inked(x) {
            continue;
        }
        match groups.last_mut() {
            Some(last) if x <= last.1 + gap => last.1 = x + 1,
            _ => groups.push((x, x + 1)),
        }
    }
    groups
}

/// How far a pixel is from grey.
fn spread(pixel: [u8; 3]) -> u8 {
    let (low, high) = pixel.iter().fold((u8::MAX, 0), |(low, high), &channel| {
        (low.min(channel), high.max(channel))
    });
    high - low
}

/// The bounds of the pixels in `region` that `taken` takes.
fn pixels_box(shot: &image::RgbImage, region: Rect, taken: impl Fn([u8; 3]) -> bool) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for y in region.y0..region.y1.min(shot.height()) {
        for x in region.x0..region.x1.min(shot.width()) {
            if taken(at(shot, x, y)) {
                bounds = Some(grow(bounds, x, y));
            }
        }
    }
    bounds
}

fn grow(bounds: Option<Rect>, x: u32, y: u32) -> Rect {
    bounds.map_or(
        Rect {
            x0: x,
            y0: y,
            x1: x + 1,
            y1: y + 1,
        },
        |known| Rect {
            x0: known.x0.min(x),
            y0: known.y0.min(y),
            x1: known.x1.max(x + 1),
            y1: known.y1.max(y + 1),
        },
    )
}

/// The bounds of the pixels that changed in `region`.
fn changed_box(before: &image::RgbImage, after: &image::RgbImage, region: Rect) -> Option<Rect> {
    let mut bounds: Option<Rect> = None;
    for y in region.y0..region.y1.min(before.height()) {
        for x in region.x0..region.x1.min(before.width()) {
            if !near(at(before, x, y), at(after, x, y), 8) {
                bounds = Some(grow(bounds, x, y));
            }
        }
    }
    bounds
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

/// Copies the shot `png` to `target/ui-shots/<name>`, and to the evidence directory when one is named.
fn keep(png: &Path, name: &str) -> SandboxResult {
    fs::copy(png, shots_dir()?.join(name))?;
    if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
        let evidence = PathBuf::from(evidence);
        fs::create_dir_all(&evidence)?;
        fs::copy(png, evidence.join(name))?;
    }
    Ok(())
}

/// A path as the chat service routes it, its `%3A` and `%40` read back.
fn decoded(path: &str) -> String {
    path.replace("%3A", ":").replace("%3a", ":").replace("%40", "@")
}

// --- the service ---

struct Service {
    mock: ChatServiceMock,
    trouter: TrouterMock,
    /// The app's way to the mock: a hold keeps a request there ([`ChatServiceMock::hold`]).
    front: teams_mock::Front,
}

impl Service {
    /// The mock with the made-up group chats, each with a line of b's, a meeting chat and b's line in the 1:1 chat.
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<(Self, Groups)> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        if !mock.add_meeting_chat(MEETING, "Made-up planning review", &[LAB_B, LAB_A]) {
            return Err("no meeting chat on the mock".into());
        }
        let group = |topic: &str| {
            mock.add_group(topic, &[LAB_B, LAB_A, LAB_C])
                .ok_or_else(|| format!("no group chat {topic} on the mock"))
        };
        let groups = Groups {
            flyout: group("Made-up flyout group")?,
            row: group("Made-up row group")?,
            other: group("Made-up other group")?,
        };
        let front = mock.start_front()?;
        let service = Self { mock, trouter, front };
        service.post(LAB_B, AB_CHAT, "Made-up line one: the plan is ready.")?;
        service.post(LAB_B, ABC_CHAT, "Made-up group line: the review is at two.")?;
        service.post(LAB_B, MEETING, "Made-up meeting line: the agenda is posted.")?;
        service.post(LAB_B, &groups.flyout, "Made-up flyout line: who has the notes?")?;
        service.post(LAB_B, &groups.row, "Made-up row line: the room is booked.")?;
        service.post(LAB_C, &groups.other, "Made-up other line: lunch at one.")?;
        let _ = service.mock.take_events(LAB_A);
        let _ = service.mock.take_events(LAB_B);
        let _ = service.mock.take_events(LAB_C);
        Ok((service, groups))
    }

    fn env(&self) -> Vec<(&'static str, String)> {
        vec![
            (ORIGIN_ENV, self.front.origin().to_owned()),
            (TROUTER_ENV, self.trouter.origin().to_owned()),
            (TOKEN_ENV, self.mock.token(LAB_A).unwrap_or_default()),
        ]
    }

    /// `from` posts `text`, as one of its clients does; its id.
    fn post(&self, from: &str, chat: &str, text: &str) -> SandboxResult<String> {
        self.mock
            .post_as(from, chat, &format!("<p>{text}</p>"))
            .ok_or_else(|| format!("the post {text:?} refused").into())
    }

    /// `by`'s client sends `method` to the mock's own origin at `path` (after the chat service's base) with `body`.
    fn send_as(
        &self,
        runtime: &tokio::runtime::Runtime,
        by: &str,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> SandboxResult {
        let url = format!("{}/api/chatsvc/amer/v1/{path}", self.mock.origin());
        let token = self.mock.token(by).ok_or("no token")?;
        let status = runtime.block_on(async {
            let mut request = reqwest::Client::new()
                .request(method, url)
                .bearer_auth(token)
                .header("X-MS-Migration", "True")
                .header("BehaviorOverride", "redirectAs404");
            if let Some(body) = body {
                request = request
                    .header("content-type", "application/json")
                    .body(body.to_string());
            }
            request.send().await.map(|answer| answer.status().as_u16())
        })?;
        if !(200..300).contains(&status) {
            return Err(format!("{path} answered {status}").into());
        }
        Ok(())
    }

    /// `by` takes `member` out of the group chat `chat` (itself: it leaves), as its Teams does.
    fn remove_as(&self, runtime: &tokio::runtime::Runtime, by: &str, chat: &str, member: &str) -> SandboxResult {
        self.send_as(
            runtime,
            by,
            reqwest::Method::DELETE,
            &format!("threads/{chat}/members/{member}"),
            None,
        )
    }

    /// What the service pushes to `added` after c adds it to `chat` again (the mock's add pushes nothing): the
    /// `ThreadActivity/AddMember` line, in the form of the mock's `DeleteMember` line of `added` there, then the
    /// thread's `ThreadUpdate` with its roster as it now stands.
    fn pushes_of_the_add(&self, runtime: &tokio::runtime::Runtime, added: &str, chat: &str) -> SandboxResult {
        let thread = self.read_as(runtime, LAB_C, &format!("threads/{chat}?view=msnp24Equivalent"))?;
        let roster = thread["rosterVersion"]
            .as_u64()
            .ok_or("a thread without its roster version")?;
        let page = self.read_as(
            runtime,
            LAB_C,
            &format!("users/ME/conversations/{chat}/messages?view=msnp24Equivalent&pageSize=200"),
        )?;
        let removal = format!("<target>{added}</target></deletemember>");
        let mut line = page["messages"]
            .as_array()
            .and_then(|messages| {
                messages.iter().find(|message| {
                    message["messagetype"] == "ThreadActivity/DeleteMember"
                        && message["content"]
                            .as_str()
                            .is_some_and(|content| content.ends_with(&removal))
                })
            })
            .cloned()
            .ok_or("no DeleteMember line of the account to copy")?;
        line["id"] = json!(roster.to_string());
        line["version"] = json!(roster.to_string());
        line["messagetype"] = json!("ThreadActivity/AddMember");
        line["content"] = json!(format!(
            "<addmember><eventtime>{roster}</eventtime><initiator>{LAB_C}</initiator><rosterVersion>{roster}</rosterVersion><target>{added}</target></addmember>"
        ));
        for (kind, resource) in [(EventKind::Message, line), (EventKind::ThreadUpdate, thread)] {
            let from = if kind == EventKind::Message { LAB_C } else { chat };
            self.mock.queue_event(
                added,
                ChatEvent {
                    conversation: chat.to_owned(),
                    from: from.to_owned(),
                    kind,
                    resource,
                },
            );
        }
        Ok(())
    }

    /// `by`'s client reads `path` (after the chat service's base) from the mock's own origin.
    fn read_as(&self, runtime: &tokio::runtime::Runtime, by: &str, path: &str) -> SandboxResult<Value> {
        let url = format!("{}/api/chatsvc/amer/v1/{path}", self.mock.origin());
        let token = self.mock.token(by).ok_or("no token")?;
        let body = runtime.block_on(async {
            reqwest::Client::new()
                .get(url)
                .bearer_auth(token)
                .header("X-MS-Migration", "True")
                .header("BehaviorOverride", "redirectAs404")
                .send()
                .await?
                .error_for_status()?
                .text()
                .await
        })?;
        Ok(serde_json::from_str(&body)?)
    }

    /// `by` adds `member` to the group chat `chat` with its whole history, as its Teams does.
    fn add_as(&self, runtime: &tokio::runtime::Runtime, by: &str, chat: &str, member: &str) -> SandboxResult {
        let body = json!({"members": [{"id": member, "role": "Admin", "shareHistoryTime": 0}]});
        self.send_as(
            runtime,
            by,
            reqwest::Method::PUT,
            &format!("threads/{chat}/members"),
            Some(body),
        )
    }
}

// --- the app in the sandbox ---

/// The app running in the sandbox: its process, its directory and the user's pointer and keys.
struct AppRun {
    running: Running,
    dir: PathBuf,
    input: VirtualInput,
    /// Where the pointer rests between clicks: on the empty title bar.
    rest: (u32, u32),
    asked: u32,
}

impl AppRun {
    /// Starts the app with `env` and its store and settings in `dir`; once its window is drawn.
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
            rest: (200, 24),
            asked: 0,
        };
        run.input.move_to(run.rest.0, run.rest.1)?;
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

    /// The state of the window.
    fn state(&mut self) -> SandboxResult<Value> {
        let answer = self.question("state")?;
        serde_json::from_str(&answer).map_err(|error| format!("the state {answer}: {error}").into())
    }

    /// Waits up to [`WAIT`] for a state that `wanted` takes, named `what` in the error.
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

    /// Shows the app in Teams Light or Dark (`dark`), as the user picks it in Settings; once it is applied.
    fn theme(&mut self, dark: bool) -> SandboxResult {
        let key = if dark { "dark" } else { "light" };
        fs::write(self.dir.join(THEME_FILE), key)?;
        let applied = format!("theme {key}");
        self.running
            .line_where(WAIT, |line| line == applied)
            .map_err(|error| format!("{applied} never applied: {error:?}"))?;
        Ok(())
    }

    /// A screenshot of the screen, the pointer at rest, kept as `target/ui-shots/<name>`; the sandbox's copy.
    fn shot(&mut self, sandbox: &Sandbox, name: &str) -> SandboxResult<PathBuf> {
        self.input.move_to(self.rest.0, self.rest.1)?;
        thread::sleep(Duration::from_millis(600));
        let png = sandbox.screenshot(name, false)?;
        keep(&png, name)?;
        Ok(png)
    }

    /// Clicks (`x`, `y`) as a user does.
    fn click(&mut self, x: u32, y: u32) -> SandboxResult {
        self.input.click(x, y, keys::BTN_LEFT)?;
        thread::sleep(Duration::from_millis(250));
        Ok(())
    }

    /// The error, with the last screen and the app's stderr.
    fn fail(&mut self, sandbox: &Sandbox, error: &dyn std::fmt::Display) -> Box<dyn std::error::Error> {
        let shot = self
            .shot(sandbox, "qa1371-failed-run.png")
            .map_or_else(|_| String::new(), |path| path.display().to_string());
        self.running.fail(&format!("{error} (last screen: {shot})"))
    }

    /// Quits the app; once it ended.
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

// --- the child ---

/// The account's mock token, for the transport and the push channel alike.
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

/// The engine of a on the parent's mock, its store in `dir`.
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
    let known_names = [(LAB_B, "Lab B"), (LAB_C, "Lab C")]
        .into_iter()
        .map(|(other, name)| (other.to_owned(), name.to_owned()))
        .collect();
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
        known_names,
    })?)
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

/// The settings as the Appearance page leaves them once theme `key` is picked; `false` once the settings are gone.
fn show_theme(settings: &gpui::WeakEntity<teams_ui::SettingsModel>, key: &'static str, cx: &mut App) -> bool {
    settings
        .update(cx, |model, cx| {
            model.change(
                |chosen| {
                    chosen.appearance.follow_system = false;
                    chosen.appearance.theme = key;
                },
                cx,
            );
        })
        .is_ok()
}

/// Shows the theme `file` names (`light` or `dark`) once it changes, and says `theme <name>` once it is applied.
fn follow_theme_file(settings: &Entity<teams_ui::SettingsModel>, file: PathBuf, cx: &mut App) {
    let settings = settings.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut applied = String::new();
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(wanted) = fs::read_to_string(&file) else {
                continue;
            };
            if wanted == applied {
                continue;
            }
            let key = if wanted == "dark" {
                teams_ui::theme::DARK_KEY
            } else {
                teams_ui::theme::LIGHT_KEY
            };
            if !cx.update(|cx| show_theme(&settings, key, cx)) {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(300)).await;
            say(&format!("theme {wanted}"));
            applied = wanted;
        }
    })
    .detach();
}

fn child() -> SandboxResult {
    ngteams::read_only::window_allowed_here()?;
    let dir = PathBuf::from(std::env::var(DIR_ENV)?);
    let first = support::started(Alias::A, engine_on_the_mock(&dir)?)?;
    let runner = support::runner(&dir)?;
    let settings = teams_ui::SettingsFile::new(dir.join("ui").join("a.toml"));
    let failed = Arc::new(Mutex::new(None));
    let failed_in_app = Arc::clone(&failed);
    let theme_file = dir.join(THEME_FILE);
    let _ = fs::remove_file(&theme_file);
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
                follow_theme_file(&settings, theme_file.clone(), cx);
                let window = launched.window;
                let _ = window.update(cx, |_, window, _| {
                    after_frames(window, 3, |_, _| say("ready"));
                });
                answer(window, ask.clone(), cx);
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

/// Answers the parent's questions as they come, until it asks to quit.
fn answer(window: WindowHandle<KitRoot>, ask: PathBuf, cx: &mut App) {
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
            let reply = window
                .update(cx, |kit, window, cx| {
                    let root = kit.view().clone().downcast::<Root>().ok()?;
                    Some(on_root(&root, verb, window, cx))
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| "no root".to_owned());
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

fn on_root(root: &Entity<Root>, verb: &str, window: &mut Window, cx: &mut App) -> String {
    let Some(shell) = root.read(cx).shell_in(cx).cloned() else {
        return "no shell".to_owned();
    };
    let (verb, rest) = verb.split_once(' ').unwrap_or((verb, ""));
    match verb {
        "state" => state_of(&shell, cx).to_string(),
        "open" => {
            shell.update(cx, |shell, cx| shell.open_chat(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        other => format!("unknown {other}"),
    }
}

/// The leave dialog the shell shows: its chat, what it asks, its box, whether its writes are out and its problem.
fn dialog_of(shell: &Shell, cx: &App) -> Value {
    let Some(dialog) = shell
        .team_dialog()
        .and_then(|view| view.clone().downcast::<LeaveChatDialog>().ok())
    else {
        return Value::Null;
    };
    let dialog = dialog.read(cx);
    json!({
        "chat": dialog.chat(),
        "kind": match dialog.kind() {
            LeaveKind::Leave => "leave",
            LeaveKind::RemoveHistory => "remove",
        },
        "ticked": dialog.ticked(),
        "busy": dialog.busy(),
        "problem": dialog.problem(),
    })
}

/// The window's state: the rows of the list in their drawn order, the rows of chats the account left, the row menu
/// open, the main view and the chat shown, its box's note and its messages' types, the people flyout and the dialog.
fn state_of(shell: &Entity<Shell>, cx: &App) -> Value {
    let list = shell.read(cx).list().read(cx);
    let shown: Vec<String> = list
        .shown_rows()
        .into_iter()
        .filter_map(|index| list.rows().get(index))
        .map(|row| row.id.clone())
        .collect();
    let left: Vec<&str> = list
        .rows()
        .iter()
        .filter(|row| row.left)
        .map(|row| row.id.as_str())
        .collect();
    let main = match shell.read(cx).main() {
        Main::Chat(_) => "chat",
        Main::Nothing => "nothing",
        _ => "other",
    };
    let chat = match shell.read(cx).main() {
        Main::Chat(_) => shell.read(cx).chat().map(|chat| chat.read(cx)),
        _ => None,
    };
    let conversation = chat.map(|chat| chat.conversation().to_owned());
    let note = chat.and_then(|chat| chat.compose().read(cx).read_only_note());
    let types: Vec<String> = chat
        .map(|chat| chat.message_items().map(|item| item.message_type.clone()).collect())
        .unwrap_or_default();
    let people = shell.read(cx).people().map(|people| {
        let people = people.read(cx);
        let mris: Vec<&str> = people.members().iter().map(|person| person.mri.as_str()).collect();
        json!({"chat": people.chat(), "members": people.members().len(), "mris": mris})
    });
    json!({
        "shown": shown,
        "favorite_ids": list.favorites().iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        "left": left,
        "row_menu": list.row_menu_open(),
        "main": main,
        "conversation": conversation,
        "note": note,
        "types": types,
        "people": people,
        "dialog": dialog_of(shell.read(cx), cx),
    })
}
