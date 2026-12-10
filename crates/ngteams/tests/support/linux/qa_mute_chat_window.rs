//! "Mute" and "Unmute" of a chat as a user does them in the app's window in the UI sandbox (`harness = false`: GPUI
//! runs on the process's main thread). It is the QA test of task 1240.
//!
//! The parent runs the mock (`teams-mock`) with made-up messages and runs the app of account a as a child in the
//! sandbox, its store and settings in one directory, so a later run is a restart of the same app. The parent moves
//! the sandbox's pointer, finds the chat rows' "..." and the header's "..." on the screen, reads the views (the
//! rows' mute, the rail's and the tray's counts) from the child, the writes on the mock and the banners on the
//! sandbox's notification bus.
//!
//! - **The row menu**: "Mute" on the group chat, which has unread messages: the mock gets `alerts` `false`, the row
//!   draws the bell and no count while the chat stays unread, and the rail and the tray leave the chat out.
//! - **Banners**: a message to the muted chat shows none; a message that mentions a by name shows one.
//! - **The header menu**: "Unmute" and "Mute" again from the header's "...", the header's bell drawn or not.
//! - **Another client of the account**: its Mute and Unmute of the meeting chat, pushed by the mock.
//! - **A refused write**: the mock refuses a Mute; the chat does not show muted.
//! - **A channel and a meeting chat**: the channel's "..." opens its own menu, not the chat row menu (what it offers
//!   is in the shots only); the meeting chat's row offers "Mute".
//! - **A restart** keeps the mute from the store (the mock holds the conversation list until it is read), and a mute
//!   made by another client while the app was closed comes with the list.
//!
//! The bell and the count are read from Teams Light shots: the bell is a grey glyph on a grey disc in the avatar's
//! place, the count a brand-coloured badge at the row's end.
//!
//! Every name, id and text is made up. Screenshots are kept under `target/ui-shots/qa1240-*.png`. `QA1240_ONLY`
//! (`walk`, or `walk,restart`: the restart needs the walk's store) runs only those runs; `QA1240_EVIDENCE` names a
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
    AB_CHAT, ABC_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, MAX_HOLD, MIDDLE_TIER_BASE,
    PRESENCE_BASE, PROVISIONING_BASE, TEAM_CHANNEL, TrouterMock, USER_PROFILE_BASE,
};
use teams_proto::{Author, Client as ChatClient, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Options, Trouter, TrouterCredentials};
use teams_ui::Desktop;
use teams_ui::shell::{Main, Shell};
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use tokio::sync::broadcast;
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

const CHILD_ENV: &str = "QA1240_CHILD";
const ORIGIN_ENV: &str = "QA1240_ORIGIN";
const TROUTER_ENV: &str = "QA1240_TROUTER";
const TOKEN_ENV: &str = "QA1240_TOKEN";
const DIR_ENV: &str = "QA1240_DIR";
const ONLY_ENV: &str = "QA1240_ONLY";
const EVIDENCE_ENV: &str = "QA1240_EVIDENCE";
/// The file in the app's directory the parent asks the child about its views through.
const ASK: &str = "qa1240-ask";
/// The file in the app's directory the child reads the theme to show from (`light` or `dark`).
const THEME_FILE: &str = "theme";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(100);
/// How long the screen gets to settle before a shot.
const SETTLE: Duration = Duration::from_millis(900);
/// How long a banner may take to come, and how long none coming counts as none.
const BANNER_WAIT: Duration = Duration::from_secs(8);
const SCREEN: (u32, u32) = (1280, 800);

/// Teams Light's surface.
const SURFACE: [u8; 3] = [255, 255, 255];
/// The chat list's rows on the 1280×800 screen: their height, a point inside the list's column, the first row's
/// middle, the avatars' centre and radius, and the columns of the count badge.
const ROW: u32 = 64;
const ROW_X: u32 = 200;
const FIRST_ROW: u32 = 160;
const AVATAR_X: u32 = 110;
const AVATAR_R: u32 = 19;
const BADGE_XS: (u32, u32) = (410, 450);
/// The header's avatar: its centre and radius.
const HEADER_AVATAR: (u32, u32, u32) = (479, 71, 10);
/// A menu's entries: 32 px apart, the first one's middle 16 px under the panel's top.
const ENTRY: u32 = 32;
const ENTRY_TOP: u32 = 16;
/// The conversation header's band on the 1280×800 screen.
const HEADER: (u32, u32) = (52, 92);
/// The made-up meeting chat.
const MEETING: &str = "19:meeting_made-up-qa1240@thread.v2";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV).as_deref() {
        Ok("app") => child(),
        Ok(other) => Err(format!("unknown mode {other}").into()),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_mute_chat_window: {error}");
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
    let Some(sandbox) = sandbox_or_skip("ngteams mute a chat", &options)? else {
        return Ok(());
    };
    let service = Service::start(&runtime)?;
    let dir = tempfile::tempdir()?;
    if let Err(error) = runs(&sandbox, &runtime, &service, dir.path()) {
        return Err(format!("{error}{}", sandbox.logs()).into());
    }
    let findings = std::mem::take(&mut *FINDINGS.lock().unwrap_or_else(PoisonError::into_inner));
    if !findings.is_empty() {
        return Err(format!("the walk ended with findings:\n- {}", findings.join("\n- ")).into());
    }
    say("ngteams mute a chat: ok");
    Ok(())
}

fn runs(sandbox: &Sandbox, runtime: &tokio::runtime::Runtime, service: &Service, dir: &Path) -> SandboxResult {
    if wanted("restart") && !wanted("walk") {
        return Err("the restart run needs the walk run before it, in the same process".into());
    }
    if wanted("walk") {
        step("--- run walk ---");
        let mut run = AppRun::launch(sandbox, &service.env(), dir)?;
        let outcome = (|| -> SandboxResult {
            let mut walk = Walk::new(&mut run, sandbox, runtime, service);
            walk.row_menu_mute()?;
            walk.banners_of_the_muted_chat()?;
            walk.header_menu()?;
            walk.other_client()?;
            walk.refused()?;
            walk.channel_and_meeting()?;
            walk.kept_for_the_restart()
        })();
        if let Err(error) = outcome {
            return Err(run.fail(sandbox, &*error));
        }
        run.quit()?;
    }
    if wanted("restart") {
        step("--- run restart ---");
        // a's other client mutes the 1:1 chat while this app is closed
        service.alerts_as(runtime, AB_CHAT, false)?;
        // only the conversation list may bring that mute, not the push the mock queued for it
        let _ = service.mock.take_events(LAB_A);
        let list = service.mock.hold(|target| target.contains("/conversations?"));
        let mut run = AppRun::launch(sandbox, &service.env(), dir)?;
        let outcome = Walk::new(&mut run, sandbox, runtime, service).after_restart(list);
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
    /// The centre of the "..." clicked last.
    dots: (u32, u32),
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
    ) -> Self {
        Self {
            run,
            sandbox,
            runtime,
            service,
            dots: (0, 0),
        }
    }
}

impl Walk<'_> {
    /// The shots of `name` in Teams Light, then Teams Dark, then back to Light.
    fn shots(&mut self, name: &str) -> SandboxResult<(PathBuf, PathBuf)> {
        let light = self.run.shot(self.sandbox, &format!("qa1240-{name}-light.png"))?;
        self.run.theme(true)?;
        thread::sleep(SETTLE);
        let dark = self.run.shot(self.sandbox, &format!("qa1240-{name}-dark.png"))?;
        self.run.theme(false)?;
        thread::sleep(SETTLE);
        Ok((light, dark))
    }

    /// The shot of the screen as it is now (a menu open stays open: the pointer does not move).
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

    /// Waits until the list shows `chat` muted (`muted`) or not; a finding when it never does.
    fn expect_muted(&mut self, chat: &str, muted: bool, what: &str) {
        let reached = self.run.until(what, |state| is_muted(state, chat) == muted);
        if let Err(error) = reached {
            note(error.to_string());
        }
    }

    /// Waits until the rail's Chat count and the tray's total are `rail` and `tray`; a finding for each that is not.
    fn expect_counts(&mut self, rail: u64, tray: u64, what: &str) -> SandboxResult {
        let reached = self.run.until(what, |state| {
            state["rail_chats"].as_u64() == Some(rail) && state["tray"].as_u64() == Some(tray)
        });
        if reached.is_err() {
            let state = self.run.state()?;
            note(format!(
                "{what}: the rail's Chat counts {}, the tray {}; expected {rail} and {tray}",
                state["rail_chats"], state["tray"]
            ));
        }
        Ok(())
    }

    /// The rail's Chat count and the tray's total now.
    fn counts(&mut self) -> SandboxResult<(u64, u64)> {
        let state = self.run.state()?;
        Ok((
            state["rail_chats"].as_u64().unwrap_or(0),
            state["tray"].as_u64().unwrap_or(0),
        ))
    }

    /// Waits until a's `alerts` puts on `chat` are more than `since`; the new ones, or a finding and none.
    fn expect_alerts(&self, chat: &str, since: usize, what: &str) -> Vec<String> {
        let found = wait_until(WAIT, || {
            let all = self.service.alerts(self.runtime, chat).ok()?;
            (all.len() > since).then(|| all[since..].to_vec())
        });
        found.unwrap_or_else(|| {
            note(format!("{what}: no alerts put on {chat} reached the service"));
            Vec::new()
        })
    }

    fn alerts_count(&self, chat: &str) -> SandboxResult<usize> {
        Ok(self.service.alerts(self.runtime, chat)?.len())
    }

    /// The banners on the bus after `seen` of them whose body has `text`.
    fn banners(&self, seen: usize, text: &str) -> Vec<ui_sandbox::bus::Notification> {
        self.sandbox
            .bus()
            .notifications()
            .into_iter()
            .skip(seen)
            .filter(|notice| notice.body.contains(text) || notice.summary.contains(text))
            .collect()
    }

    fn seen(&self) -> usize {
        self.sandbox.bus().notifications().len()
    }
}

/// The chat list on the screen: its rows' places and their menus.
impl Walk<'_> {
    /// The y of the row `chat` (its middle): a favourite's from the top of the list, a chat's under the "Chats" header.
    fn row_y(&mut self, chat: &str) -> SandboxResult<u32> {
        let state = self.run.state()?;
        let favorites: Vec<Value> = state["favorite_ids"].as_array().cloned().unwrap_or_default();
        let first = FIRST_ROW;
        if let Some(at) = favorites.iter().position(|row| row.as_str() == Some(chat)) {
            return Ok(first + u32::try_from(at)? * ROW);
        }
        let rows = state["shown"].as_array().cloned().unwrap_or_default();
        let at = rows
            .iter()
            .position(|row| row.as_str() == Some(chat))
            .ok_or_else(|| format!("no row {chat} in {rows:?}"))?;
        let favorites = u32::try_from(favorites.len())?;
        let chats = if favorites == 0 {
            first
        } else {
            first + favorites * ROW + ROW / 2
        };
        Ok(chats + u32::try_from(at)? * ROW)
    }

    /// The row of `chat` in the Teams Light shot `png` (the pointer at rest): a finding unless it draws the bell when
    /// `muted` and its face when not, and unless it draws a count exactly when the chat is unread and not muted.
    fn expect_row_drawn(&mut self, png: &Path, chat: &str, muted: bool, what: &str) -> SandboxResult {
        let state = self.run.state()?;
        let unread = state["counts"][chat].as_u64().unwrap_or(0) > 0;
        let y = self.row_y(chat)?;
        let shot = load(png)?;
        expect(bell_drawn(&shot, (AVATAR_X, y, AVATAR_R)) == muted, || {
            format!("{what}: the row of {chat} draws the bell {}, not {muted}", !muted)
        });
        let counted = unread && !muted;
        expect(count_drawn(&shot, y) == counted, || {
            format!("{what}: the row of {chat} draws a count {}, not {counted}", !counted)
        });
        Ok(())
    }

    /// The header in the Teams Light shot `png`: a finding unless it draws the bell exactly when `muted`.
    fn expect_header_drawn(png: &Path, muted: bool, what: &str) -> SandboxResult {
        let drawn = bell_drawn(&load(png)?, HEADER_AVATAR);
        expect(drawn == muted, || {
            format!("{what}: the header draws the bell {drawn}, not {muted}")
        });
        Ok(())
    }

    /// Points at the row of `chat` and clicks its "...", found on the screen; the shot of the hovered row is kept as
    /// `shot`. `Ok(false)` when the click opened no chat row menu (a channel's own menu, say).
    fn open_row_menu(&mut self, chat: &str, shot: Option<&str>) -> SandboxResult<bool> {
        let y = self.row_y(chat)?;
        self.run.input.move_to(self.run.rest.0, self.run.rest.1)?;
        thread::sleep(Duration::from_millis(400));
        let still = load(&self.sandbox.screenshot("qa1240-list-still.png", false)?)?;
        self.run.input.move_to(ROW_X, y)?;
        thread::sleep(SETTLE);
        let hover_png = self.sandbox.screenshot("qa1240-list-hover.png", false)?;
        let hover = load(&hover_png)?;
        if let Some(name) = shot {
            keep(&hover_png, &format!("qa1240-{name}.png"))?;
        }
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
            .ok_or_else(|| format!("no \"...\" in the hovered row of {chat}"))?;
        self.dots = dots.centre();
        self.run.click(self.dots.0, self.dots.1)?;
        thread::sleep(SETTLE);
        let state = self.run.state()?;
        Ok(state["row_menu"] == chat)
    }

    /// Like [`Walk::open_row_menu`], but a menu that does not open is an error.
    fn row_menu(&mut self, chat: &str, shot: Option<&str>) -> SandboxResult {
        if self.open_row_menu(chat, shot)? {
            return Ok(());
        }
        Err(format!("the \"...\" of {chat} opened no row menu").into())
    }

    /// Clicks entry `index` (0 the first) of the open menu whose panel's top is found in column `x` from `y` down.
    fn choose_entry(&mut self, x: u32, y: u32, index: u32, what: &str) -> SandboxResult {
        let png = self.run.shot(self.sandbox, "qa1240-menu.png")?;
        let shot = load(&png)?;
        let top = panel_top(&shot, x, y..(y + 80).min(shot.height()))
            .ok_or_else(|| format!("{what}: no menu under y {y}"))?;
        let entry_y = top + ENTRY_TOP + ENTRY * index;
        step(&format!(
            "{what}: the menu's entry {index} at ({x}, {entry_y}), its top {top}"
        ));
        self.run.click(x, entry_y)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Chooses the open row menu's entry `index`: the menu opens under the row's "...", its left edge the button's.
    fn choose_row_entry(&mut self, chat: &str, index: u32, what: &str) -> SandboxResult {
        let (x, y) = (self.dots.0 + 60, self.dots.1 + 6);
        self.choose_entry(x, y, index, what)?;
        let state = self.run.state()?;
        expect(state["row_menu"].is_null(), || {
            format!("the row menu of {chat} stayed open after {what}")
        });
        Ok(())
    }

    /// The header's "..." on the screen: the right-most dark mark in the header's band.
    fn header_dots(&self) -> SandboxResult<(u32, u32)> {
        let shot = load(&self.sandbox.screenshot("qa1240-header.png", false)?)?;
        let band = Rect {
            x0: SCREEN.0 - 90,
            y0: HEADER.0,
            x1: SCREEN.0 - 4,
            y1: HEADER.1,
        };
        let dark = |pixel: [u8; 3]| pixel.iter().all(|&channel| channel < 130);
        let all = pixels_box(&shot, band, dark).ok_or("no mark in the header's right end")?;
        let last = Rect {
            x0: all.x1.saturating_sub(20),
            ..band
        };
        let dots = pixels_box(&shot, last, dark).ok_or("no \"...\" in the header")?;
        Ok(dots.centre())
    }

    /// Clicks the header's "..." and its entry `index`; the open menu's shots are kept as `shots` first.
    fn header_entry(&mut self, index: u32, shots: Option<&str>, what: &str) -> SandboxResult {
        let (x, y) = self.header_dots()?;
        step(&format!("the header's \"...\" at ({x}, {y})"));
        self.run.click(x, y)?;
        thread::sleep(SETTLE);
        if let Some(name) = shots {
            self.still(&format!("qa1240-{name}-light.png"))?;
            self.run.theme(true)?;
            thread::sleep(SETTLE);
            self.still(&format!("qa1240-{name}-dark.png"))?;
            self.run.theme(false)?;
            thread::sleep(SETTLE);
        }
        self.choose_entry(x.saturating_sub(100), y + 6, index, what)
    }
}

/// The walk.
impl Walk<'_> {
    /// The group chat has b's unread messages. Its row's "..." offers "Mute" second; chosen, the mock gets `alerts`
    /// `false`, the row draws the bell and no count while the chat stays unread, and the rail and the tray leave it out.
    fn row_menu_mute(&mut self) -> SandboxResult {
        self.open_chat(AB_CHAT)?;
        self.run.until("the group chat unread", |state| {
            state["counts"][ABC_CHAT].as_u64().unwrap_or(0) > 0
        })?;
        thread::sleep(Duration::from_secs(2));
        let (rail, tray) = self.counts()?;
        step(&format!("before the mute: rail {rail}, tray {tray}"));
        let start = self.run.shot(self.sandbox, "qa1240-start-light.png")?;
        self.expect_row_drawn(&start, ABC_CHAT, false, "before the Mute")?;
        let puts = self.alerts_count(ABC_CHAT)?;
        self.row_menu(ABC_CHAT, Some("row-hover-light"))?;
        let state = self.run.state()?;
        expect(state["row_menu_mute"] == "Mute", || {
            format!("the row menu of a chat that notifies offers {}", state["row_menu_mute"])
        });
        self.shots("row-menu-mute")?;
        self.choose_row_entry(ABC_CHAT, 1, "Mute")?;
        let new = self.expect_alerts(ABC_CHAT, puts, "the row's Mute");
        expect(new == ["false"], || {
            format!("the row's Mute put {new:?}, not [\"false\"]")
        });
        self.expect_muted(ABC_CHAT, true, "the row's Mute shows");
        self.expect_counts(
            rail.saturating_sub(1),
            tray.saturating_sub(1),
            "the rail and the tray after the Mute",
        )?;
        let (muted, _) = self.shots("row-muted")?;
        self.expect_row_drawn(&muted, ABC_CHAT, true, "the row's Mute")?;
        let state = self.run.state()?;
        expect(state["counts"][ABC_CHAT].as_u64().unwrap_or(0) > 0, || {
            "the muted group chat lost its unread messages".to_owned()
        });
        self.row_menu(ABC_CHAT, None)?;
        let state = self.run.state()?;
        expect(state["row_menu_mute"] == "Unmute", || {
            format!("the row menu of a muted chat offers {}", state["row_menu_mute"])
        });
        self.shots("row-menu-unmute")?;
        self.run.input.key(keys::ESC)?;
        thread::sleep(SETTLE);
        step("the row menu's Mute");
        Ok(())
    }

    /// b writes to the muted group chat: no banner, no count. b mentions a by name there: a banner.
    fn banners_of_the_muted_chat(&mut self) -> SandboxResult {
        let (rail, tray) = self.counts()?;
        let seen = self.seen();
        self.service
            .post(LAB_B, ABC_CHAT, "Made-up muted line: nobody is told.")?;
        self.run.until("b's message listed", |state| {
            state["previews"][ABC_CHAT]
                .as_str()
                .is_some_and(|text| text.contains("nobody is told"))
        })?;
        thread::sleep(BANNER_WAIT);
        let banners = self.banners(seen, "nobody is told");
        expect(banners.is_empty(), || {
            format!("a message to a muted chat showed a banner: {banners:?}")
        });
        self.expect_counts(rail, tray, "the counts after a message to the muted chat")?;
        self.run.shot(self.sandbox, "qa1240-muted-new-message-light.png")?;
        let seen = self.seen();
        self.service.mention_a(ABC_CHAT, "please look at this")?;
        let banner = wait_until(BANNER_WAIT, || {
            self.banners(seen, "please look at this").first().cloned()
        });
        match banner {
            Some(banner) => step(&format!(
                "the mention's banner: {:?} / {:?}",
                banner.summary, banner.body
            )),
            None => note("a mention of a by name in a muted chat showed no banner".to_owned()),
        }
        self.expect_counts(rail, tray, "the counts after a mention in the muted chat")?;
        step("banners of the muted chat");
        Ok(())
    }

    /// The muted group chat opened: the header shows the bell; its "..." offers "Unmute" second, then "Mute" again.
    fn header_menu(&mut self) -> SandboxResult {
        self.open_chat(ABC_CHAT)?;
        let (shot, _) = self.shots("header-muted")?;
        Self::expect_header_drawn(&shot, true, "the muted chat opened")?;
        let puts = self.alerts_count(ABC_CHAT)?;
        self.header_entry(1, Some("header-menu-unmute"), "the header's Unmute")?;
        let new = self.expect_alerts(ABC_CHAT, puts, "the header's Unmute");
        expect(new == ["true"], || {
            format!("the header's Unmute put {new:?}, not [\"true\"]")
        });
        self.expect_muted(ABC_CHAT, false, "the header's Unmute shows");
        let (shot, _) = self.shots("header-unmuted")?;
        Self::expect_header_drawn(&shot, false, "the header's Unmute")?;
        self.header_entry(1, Some("header-menu-mute"), "the header's Mute")?;
        let new = self.expect_alerts(ABC_CHAT, puts + 1, "the header's Mute");
        expect(new == ["false"], || {
            format!("the header's Mute put {new:?}, not [\"false\"]")
        });
        self.expect_muted(ABC_CHAT, true, "the header's Mute shows");
        let (shot, _) = self.shots("header-muted-again")?;
        Self::expect_header_drawn(&shot, true, "the header's Mute")?;
        self.expect_row_drawn(&shot, ABC_CHAT, true, "the header's Mute")?;
        self.open_chat(AB_CHAT)?;
        step("the header menu");
        Ok(())
    }

    /// a's other client mutes the meeting chat, then unmutes it: the mock pushes each to this app.
    fn other_client(&mut self) -> SandboxResult {
        let (rail, tray) = self.counts()?;
        self.service.alerts_as(self.runtime, MEETING, false)?;
        self.expect_muted(MEETING, true, "the other client's Mute of the meeting chat");
        self.expect_counts(
            rail.saturating_sub(1),
            tray.saturating_sub(1),
            "the counts after the other client's Mute",
        )?;
        let shot = self.run.shot(self.sandbox, "qa1240-other-client-muted-light.png")?;
        self.expect_row_drawn(&shot, MEETING, true, "the other client's Mute")?;
        self.service.alerts_as(self.runtime, MEETING, true)?;
        self.expect_muted(MEETING, false, "the other client's Unmute of the meeting chat");
        self.expect_counts(rail, tray, "the counts after the other client's Unmute")?;
        let shot = self.run.shot(self.sandbox, "qa1240-other-client-unmuted-light.png")?;
        self.expect_row_drawn(&shot, MEETING, false, "the other client's Unmute")?;
        step("another client's Mute and Unmute");
        Ok(())
    }

    /// The mock refuses the Mute of the meeting chat (403): the chat does not show muted.
    fn refused(&mut self) -> SandboxResult {
        let hold = self.service.mock.hold(|target| target.contains("name=alerts"));
        self.row_menu(MEETING, None)?;
        self.choose_row_entry(MEETING, 1, "the Mute that is refused")?;
        if !hold.wait_entered(WAIT) {
            note("the Mute of the meeting chat never reached the service".to_owned());
        }
        thread::sleep(Duration::from_secs(1));
        self.run.shot(self.sandbox, "qa1240-refused-pending-light.png")?;
        let state = self.run.state()?;
        step(&format!("while the write waits: muted {}", is_muted(&state, MEETING)));
        expect(hold.refuse(403), || {
            "the hold let a request go before the refusal".to_owned()
        });
        thread::sleep(Duration::from_secs(3));
        let state = self.run.state()?;
        expect(!is_muted(&state, MEETING), || {
            "the meeting chat shows muted after the service refused the Mute".to_owned()
        });
        self.shots("refused")?;
        self.open_chat(MEETING)?;
        self.shots("refused-chat")?;
        self.open_chat(AB_CHAT)?;
        step("a refused Mute");
        Ok(())
    }

    /// The favourite channel's row and the meeting chat's row: what their "..." offers.
    fn channel_and_meeting(&mut self) -> SandboxResult {
        let state = self.run.state()?;
        step(&format!("the favourites: {}", state["favorite_ids"]));
        if state["favorite_ids"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row == TEAM_CHANNEL))
        {
            let opened = self.open_row_menu(TEAM_CHANNEL, None)?;
            expect(!opened, || "the channel's \"...\" opened the chat row menu".to_owned());
            let shot = load(&self.shots("channel-row-menu")?.0)?;
            let (x, y) = (self.dots.0 + 60, self.dots.1 + 6);
            expect(panel_top(&shot, x, y..(y + 80).min(shot.height())).is_some(), || {
                "the channel's \"...\" opened no menu of its own".to_owned()
            });
            self.run.input.key(keys::ESC)?;
            thread::sleep(SETTLE);
        }
        self.row_menu(MEETING, None)?;
        let state = self.run.state()?;
        expect(state["row_menu_mute"] == "Mute", || {
            format!("the meeting chat's row offers {}", state["row_menu_mute"])
        });
        self.shots("meeting-row-menu")?;
        self.run.input.key(keys::ESC)?;
        thread::sleep(SETTLE);
        self.open_chat(MEETING)?;
        let (x, y) = self.header_dots()?;
        self.run.click(x, y)?;
        thread::sleep(SETTLE);
        self.still("qa1240-meeting-header-menu-light.png")?;
        self.run.input.key(keys::ESC)?;
        thread::sleep(SETTLE);
        self.open_chat(AB_CHAT)?;
        step("a channel and a meeting chat");
        Ok(())
    }

    /// The app quits with the group chat muted (from the header) and the rest not.
    fn kept_for_the_restart(&mut self) -> SandboxResult {
        let state = self.run.state()?;
        step(&format!(
            "before the restart: muted {}, rail {}, tray {}",
            state["muted"], state["rail_chats"], state["tray"]
        ));
        expect(is_muted(&state, ABC_CHAT), || {
            "the group chat is not muted before the restart".to_owned()
        });
        Ok(())
    }

    /// After the restart: the group chat's mute is kept in the store, read while the mock holds the conversation `list`;
    /// the 1:1 chat's mute from the other client comes with the list once it goes.
    fn after_restart(&mut self, list: teams_mock::Hold) -> SandboxResult {
        if !list.wait_entered(WAIT) {
            return Err("the conversation list after the restart was never held".into());
        }
        let held = Instant::now();
        let state = self.run.until("the list after the restart", |state| {
            state["shown"].as_array().is_some_and(|rows| !rows.is_empty())
        })?;
        let read = held.elapsed();
        if list.release() {
            expect(is_muted(&state, ABC_CHAT), || {
                "the store did not keep the group chat's mute over the restart".to_owned()
            });
        } else {
            note(format!(
                "the held conversation list went at the mock's {} s limit, before the store's list was read at least {} \
                 s after it came: a slow start, the store's mute not checked",
                MAX_HOLD.as_secs(),
                read.as_secs()
            ));
        }
        self.expect_muted(
            AB_CHAT,
            true,
            "the other client's mute of the 1:1 chat while the app was closed",
        );
        thread::sleep(Duration::from_secs(3));
        let state = self.run.state()?;
        step(&format!(
            "after the restart: muted {}, rail {}, tray {}, counts {}",
            state["muted"], state["rail_chats"], state["tray"], state["counts"]
        ));
        let (shot, _) = self.shots("restart")?;
        self.expect_row_drawn(&shot, ABC_CHAT, true, "after the restart")?;
        self.expect_row_drawn(&shot, AB_CHAT, true, "after the restart")?;
        // the 1:1 chat unmuted from its row, as the last step
        let puts = self.alerts_count(AB_CHAT)?;
        self.row_menu(AB_CHAT, None)?;
        self.choose_row_entry(AB_CHAT, 1, "the row's Unmute after the restart")?;
        let new = self.expect_alerts(AB_CHAT, puts, "the row's Unmute after the restart");
        expect(new == ["true"], || {
            format!("the row's Unmute put {new:?}, not [\"true\"]")
        });
        self.expect_muted(AB_CHAT, false, "the row's Unmute after the restart shows");
        let (shot, _) = self.shots("restart-unmuted")?;
        self.expect_row_drawn(&shot, AB_CHAT, false, "the row's Unmute after the restart")?;
        step("after the restart");
        Ok(())
    }
}

fn is_muted(state: &Value, chat: &str) -> bool {
    state["muted"]
        .as_array()
        .is_some_and(|muted| muted.iter().any(|id| id == chat))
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

/// The first `y` in `rows` of column `x` that starts a run of eight [`SURFACE`] pixels: a menu panel's top (Teams
/// Light; the list and the chat around it are not pure white there).
fn panel_top(shot: &image::RgbImage, x: u32, rows: std::ops::Range<u32>) -> Option<u32> {
    rows.into_iter()
        .find(|&y| (y..y + 8).all(|row| at(shot, x, row) == SURFACE))
}

/// Whether the disc at (`x`, `y`) of radius `r` is Teams' muted bell: no tinted pixel in it (a face has its tint or
/// its picture), and a grey glyph on it.
fn bell_drawn(shot: &image::RgbImage, (x, y, r): (u32, u32, u32)) -> bool {
    let inner = r * 4 / 5;
    let disc: Vec<[u8; 3]> = (y.saturating_sub(inner)..=y + inner)
        .flat_map(|py| (x.saturating_sub(inner)..=x + inner).map(move |px| (px, py)))
        .filter(|&(px, py)| px.abs_diff(x).pow(2) + py.abs_diff(y).pow(2) <= inner.pow(2))
        .map(|(px, py)| at(shot, px, py))
        .collect();
    let glyph = disc
        .iter()
        .filter(|pixel| pixel.iter().all(|&channel| channel < 170))
        .count();
    disc.iter().all(|&pixel| spread(pixel) <= 6) && glyph >= 10
}

/// Whether the row whose middle is at `y` draws its count: the brand-coloured badge at the end of its second line, a
/// solid area (the text's subpixel edges there are a few coloured pixels only).
fn count_drawn(shot: &image::RgbImage, y: u32) -> bool {
    let coloured = (y..y + 28)
        .flat_map(|py| (BADGE_XS.0..BADGE_XS.1).map(move |px| (px, py)))
        .filter(|&(px, py)| spread(at(shot, px, py)) > 60)
        .count();
    coloured >= 60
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
    /// The mock with the made-up messages: b's in the a–b chat, in the a–b–c chat and in a meeting chat.
    fn start(runtime: &tokio::runtime::Runtime) -> SandboxResult<Self> {
        let mock = runtime.block_on(ChatServiceMock::start())?;
        let trouter = mock.start_trouter()?;
        if !mock.add_meeting_chat(MEETING, "Made-up planning review", &[LAB_B, LAB_A]) {
            return Err("no meeting chat on the mock".into());
        }
        let front = mock.start_front()?;
        let service = Self { mock, trouter, front };
        service.post(LAB_B, AB_CHAT, "Made-up line one: the plan is ready.")?;
        service.post(LAB_B, ABC_CHAT, "Made-up group line one: the review is at two.")?;
        service.post(LAB_B, ABC_CHAT, "Made-up group line two: bring the notes.")?;
        service.post(LAB_B, MEETING, "Made-up meeting line one: the agenda is posted.")?;
        let _ = service.mock.take_events(LAB_A);
        let _ = service.mock.take_events(LAB_B);
        Ok(service)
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

    /// b posts `text` to `chat` with a mention of a by name before it, as Teams writes a mention.
    fn mention_a(&self, chat: &str, text: &str) -> SandboxResult<String> {
        let html = format!(
            "<p><span itemscope=\"\" itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">Lab A</span> {text}</p>"
        );
        let mentions = json!([{
            "@type": "http://schema.skype.com/Mention",
            "itemid": "0",
            "mri": LAB_A,
            "mentionType": "person",
            "displayName": "Lab A",
        }])
        .to_string();
        self.mock
            .add_message_with(chat, (LAB_B, "Lab B"), "RichText/Html", &html, |message| {
                message["properties"]["mentions"] = Value::String(mentions);
            })
            .ok_or_else(|| "b's mention refused".into())
    }

    /// The values of a's `alerts` puts on `chat` the mock got, oldest first.
    fn alerts(&self, runtime: &tokio::runtime::Runtime, chat: &str) -> SandboxResult<Vec<String>> {
        let token = self.mock.token(LAB_A).ok_or("no token")?;
        let bearer = format!("Bearer {token}");
        let path = format!("/api/chatsvc/amer/v1/users/ME/conversations/{chat}/properties");
        let requests = runtime.block_on(self.mock.received_requests());
        Ok(requests
            .iter()
            .filter(|request| {
                request.method.as_str() == "PUT"
                    && decoded(request.url.path()) == path
                    && request
                        .url
                        .query_pairs()
                        .any(|(key, value)| key == "name" && value == "alerts")
                    && request
                        .headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        == Some(bearer.as_str())
            })
            .filter_map(|request| {
                let body: Value = serde_json::from_slice(&request.body).ok()?;
                body["alerts"].as_str().map(str::to_owned)
            })
            .collect())
    }

    /// a's other client puts `alerts` (`on`: the chat notifies) on `chat`, as Teams on another device does. The
    /// request goes to the mock's own origin, so it is not one of this app's.
    fn alerts_as(&self, runtime: &tokio::runtime::Runtime, chat: &str, on: bool) -> SandboxResult {
        let url = format!(
            "{}/api/chatsvc/amer/v1/users/ME/conversations/{chat}/properties?name=alerts",
            self.mock.origin()
        );
        let token = self.mock.token(LAB_A).ok_or("no token")?;
        let status = runtime.block_on(async {
            reqwest::Client::new()
                .put(url)
                .bearer_auth(token)
                .header("X-MS-Migration", "True")
                .header("BehaviorOverride", "redirectAs404")
                .header("x-qa1240-other-client", "1")
                .header("content-type", "application/json")
                .body(json!({"alerts": on.to_string()}).to_string())
                .send()
                .await
                .map(|answer| answer.status().as_u16())
        })?;
        if !(200..300).contains(&status) {
            return Err(format!("the other client's alerts answered {status}").into());
        }
        Ok(())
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
            .shot(sandbox, "qa1240-failed-run.png")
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
                answer(window, launched.desktop, ask.clone(), cx);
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
fn answer(window: WindowHandle<KitRoot>, desktop: Entity<Desktop>, ask: PathBuf, cx: &mut App) {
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
            let tray = cx.update(|cx| desktop.read(cx).tray().read(cx).total());
            let reply = window
                .update(cx, |kit, window, cx| {
                    let root = kit.view().clone().downcast::<Root>().ok()?;
                    Some(on_root(&root, verb, tray, window, cx))
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| "no root".to_owned());
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

fn on_root(root: &Entity<Root>, verb: &str, tray: Option<u64>, window: &mut Window, cx: &mut App) -> String {
    let Some(shell) = root.read(cx).shell_in(cx).cloned() else {
        return "no shell".to_owned();
    };
    let (verb, rest) = verb.split_once(' ').unwrap_or((verb, ""));
    match verb {
        "state" => {
            let mut state = state_of(&shell, cx);
            state["tray"] = json!(tray);
            state.to_string()
        }
        "open" => {
            shell.update(cx, |shell, cx| shell.open_chat(rest.to_owned(), window, cx));
            "ok".to_owned()
        }
        other => format!("unknown {other}"),
    }
}

/// The window's state: the rows of the list in their drawn order, each chat's count, preview and mute, the row menu
/// open and the Mute entry it offers, the rail's count and the chat shown.
fn state_of(shell: &Entity<Shell>, cx: &App) -> Value {
    let list = shell.read(cx).list().read(cx);
    let shown: Vec<String> = list
        .shown_rows()
        .into_iter()
        .filter_map(|index| list.rows().get(index))
        .map(|row| row.id.clone())
        .collect();
    let rows = || list.rows().iter().chain(list.favorites());
    let counts: serde_json::Map<String, Value> = rows().map(|row| (row.id.clone(), json!(row.unread))).collect();
    let previews: serde_json::Map<String, Value> = rows()
        .map(|row| (row.id.clone(), json!(row.preview.to_string())))
        .collect();
    let muted: Vec<&str> = rows().filter(|row| row.muted).map(|row| row.id.as_str()).collect();
    let menu = list.row_menu_open().and_then(|id| list.row(id));
    let conversation = match shell.read(cx).main() {
        Main::Chat(_) => shell
            .read(cx)
            .chat()
            .map(|chat| chat.read(cx).conversation().to_owned()),
        _ => None,
    };
    json!({
        "shown": shown,
        "favorite_ids": list.favorites().iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        "counts": counts,
        "previews": previews,
        "muted": muted,
        "row_menu": list.row_menu_open(),
        "row_menu_mute": menu.and_then(teams_ui::chat_list::ChatRow::mute_state).map(|muted| {
            if muted { teams_ui::chat_list::UNMUTE } else { teams_ui::chat_list::MUTE }
        }),
        "rail_chats": shell.read(cx).unread_chats(),
        "conversation": conversation,
    })
}
