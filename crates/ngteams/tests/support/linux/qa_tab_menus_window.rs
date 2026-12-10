//! QA of task 1485 (round 1), in the UI sandbox: Tab and Shift+Tab in a popup menu close it, and the keyboard goes on
//! to the stop after (or before) what opened the menu, as browser Teams' menus do. The real app runs mock account a
//! as a child in the sandbox ([`child`]). The user presses the keys on the sandbox's keyboard (a click opens the
//! chat's "More options"), and the parent reads from the child which element has the keyboard.
//!
//! For each menu, the parent first presses Tab, then Shift+Tab, from the menu's opener with no menu open, and keeps
//! where the keyboard went and a screenshot. Then it opens the menu and presses Tab (then Shift+Tab, then Escape) in
//! it. The keyboard must go to the same element as from the opener, and the screen must look the same: the menu is
//! gone. Escape gives the keyboard back to the opener.
//!
//! - "Your teams and channels": Sort (and Enter on one of its rows), "N more", the create menu and a team's "..."
//!   menu; the sidebar's "..." menu of a team; the role menu of "Add members", whose dialog keeps the keyboard; the
//!   chat's "More options", opened by a click.
//! - A narrow window: the tabs dropdown of "Your teams and channels" and of "Manage team".
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1485-*.png`; `QA_TM_EVIDENCE` names a
//! directory that gets a copy of each and the notes. `QA_TM_PROBE=1` only walks the stops and takes a screenshot of
//! each, to find the key paths. Without weston 15, niri or `dbus-daemon` it says so and passes, unless
//! `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::Value;
use teams_mock::{AB_CHAT, ChatServiceMock, LAB_A};
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_tab_menus_child.rs"]
mod child;

const EVIDENCE_ENV: &str = "QA_TM_EVIDENCE";
const PROBE_ENV: &str = "QA_TM_PROBE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(900);
const STEP: Duration = Duration::from_millis(300);
const WIDE: (u32, u32) = (1280, 800);
/// A window this narrow stacks the header of a page, with its tabs in a dropdown.
const NARROW: (u32, u32) = (760, 800);
/// Fewer pixels than an open menu changes: two shots that differ less look the same (a caret's blink, a ring's edge).
const SAME: usize = 600;
/// More pixels than a closed menu leaves: an open menu changes more.
const MENU: usize = 2_000;
/// The rail, low: the pointer rests there, over no control.
const PARK: (u32, u32) = (30, 600);

/// From the teams' rows of "Your teams and channels", Shift+Tab this often: Sort, "N more", the create menu's chevron.
const TO_SORT: usize = 2;
const TO_MORE: usize = 3;
const TO_CREATE_MORE: usize = 6;
/// From the teams' rows of a narrow "Your teams and channels", Shift+Tab this often: the tabs dropdown.
const TO_PAGE_TABS: usize = 8;
/// The tabs dropdown of a narrow "Manage team": a click on it and Escape leave the keyboard on it.
const MANAGE_TABS: (u32, u32) = (385, 88);
/// The chat's "More options" in its header.
const CHAT_MORE: (u32, u32) = (1246, 71);

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_tab_menus_window: {error}");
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

fn probing() -> bool {
    std::env::var_os(PROBE_ENV).is_some()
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (
            child::TOKEN_ENV.to_owned(),
            mock.token(LAB_A).ok_or("the mock's token")?,
        ),
    ];
    for (size, flows) in [(WIDE, wide as Flows), (NARROW, narrow as Flows)] {
        let options = SandboxOptions {
            width: size.0,
            height: size.1,
            niri_extra: NIRI_FULL_WINDOW,
            fill_output: true,
            ..SandboxOptions::default()
        };
        let Some(sandbox) = sandbox_or_skip("qa_tab_menus_window", &options)? else {
            return Ok(());
        };
        let root = tempfile::tempdir()?;
        let mut user = User::start(&sandbox, root.path(), &env, size)?;
        let outcome = user
            .until("the shell shown", |state| state["main"].is_string())
            .and_then(|_| flows(&mut user));
        user.finish(outcome)?;
    }
    drop(trouter);
    say("qa_tab_menus_window: ok");
    Ok(())
}

type Flows = fn(&mut User<'_>) -> SandboxResult;

// --- the user ---

/// What the user sees after a step: the element with the keyboard and a screenshot.
struct Look {
    focused: Value,
    shot: PathBuf,
}

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
    size: (u32, u32),
    /// The mock's team.
    team: String,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, env: &[(String, String)], size: (u32, u32)) -> SandboxResult<Self> {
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
            size,
            team: String::new(),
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

    fn times(&mut self, key: &str, count: usize) -> SandboxResult {
        for _ in 0..count {
            self.keys(&[key])?;
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> SandboxResult {
        self.input.type_text(text)?;
        thread::sleep(STEP);
        Ok(())
    }

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(PARK.0, PARK.1.min(self.size.1 - 1))
    }

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(STEP);
        self.input.click(x, y, ui_sandbox::input::keys::BTN_LEFT)?;
        thread::sleep(STEP);
        self.park()
    }

    /// A screenshot as `qa1485-<name>.png`, under `target/ui-shots/` and the evidence dir's `shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        thread::sleep(SETTLE);
        let file = format!("qa1485-{name}.png");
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

    fn look(&mut self, name: &str) -> SandboxResult<Look> {
        let shot = self.shot(name)?;
        let focused = self.state()?["focused"].clone();
        Ok(Look { focused, shot })
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

/// Below the teams' two rows, where the Sort menu draws its last rows: (x0, y0, x1, y1).
const SORT_MENU_LOW: (u32, u32, u32, u32) = (785, 300, 980, 330);

/// The pixels that differ between two screenshots.
fn changed(a: &Path, b: &Path) -> SandboxResult<usize> {
    changed_in(a, b, (0, 0, u32::MAX, u32::MAX))
}

/// The pixels that differ between two screenshots in the area `(x0, y0, x1, y1)`.
fn changed_in(a: &Path, b: &Path, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> SandboxResult<usize> {
    let a = image::open(a)?.to_rgb8();
    let b = image::open(b)?.to_rgb8();
    ensure(a.dimensions() == b.dimensions(), || {
        "the shots differ in size".to_owned()
    })?;
    Ok(a.enumerate_pixels()
        .zip(b.pixels())
        .filter(|((x, y, _), _)| (x0..x1).contains(x) && (y0..y1).contains(y))
        .filter(|((_, _, p), q)| {
            p.0.iter()
                .zip(q.0.iter())
                .map(|(x, y)| u32::from(x.abs_diff(*y)))
                .sum::<u32>()
                > 24
        })
        .count())
}

// --- one menu ---

/// Puts the keyboard on a menu's opener.
type Reach<'r> = dyn Fn(&mut User<'_>) -> SandboxResult + 'r;

/// How the user opens a menu once the keyboard is on its opener.
enum Open {
    Keys(&'static [&'static str]),
    Click((u32, u32)),
}

/// A menu to check: `reach` puts the keyboard on its opener (or, for a menu opened by a click, where it stays).
struct Menu<'m> {
    name: &'static str,
    reach: &'m Reach<'m>,
    open: Open,
    /// A dialog holds the menu: it stays open.
    in_dialog: bool,
}

/// Tab, Shift+Tab and Escape in `menu`, each against the same key from its opener with no menu open.
fn check(user: &mut User<'_>, menu: &Menu<'_>) -> SandboxResult {
    let name = menu.name;
    (menu.reach)(user)?;
    let at = user.look(&format!("{name}-0-opener"))?;
    ensure(!at.focused.is_null(), || {
        format!("{name}: nothing has the keyboard at the opener")
    })?;
    user.keys(&["tab"])?;
    let next = user.look(&format!("{name}-1-tab-from-opener"))?;
    (menu.reach)(user)?;
    user.keys(&["shift+tab"])?;
    let before = user.look(&format!("{name}-2-shift-tab-from-opener"))?;
    for (key, want) in [("tab", &next), ("shift+tab", &before), ("escape", &at)] {
        (menu.reach)(user)?;
        let again = user.state()?;
        ensure(again["focused"] == at.focused, || {
            format!(
                "{name}: the opener is not reached again: {} then {}",
                at.focused, again["focused"]
            )
        })?;
        open(user, &menu.open)?;
        let shown = user.look(&format!("{name}-3-open-for-{key}"))?;
        let drawn = changed(&shown.shot, &at.shot)?;
        ensure(drawn > MENU, || {
            format!("{name}: the menu did not open ({drawn} pixels changed)")
        })?;
        user.keys(&[key])?;
        let after = user.look(&format!("{name}-4-after-{key}"))?;
        let left = changed(&after.shot, &want.shot)?;
        note(&format!(
            "{name}: open changed {drawn} px; {key} in the menu: keyboard {} (from the opener {}), {left} px differ",
            after.focused, want.focused
        ));
        ensure(after.focused == want.focused, || {
            format!(
                "{name}: {key} in the menu put the keyboard on {}; from the opener it goes to {}",
                after.focused, want.focused
            )
        })?;
        ensure(left < SAME, || {
            format!("{name}: after {key} the screen is not as {key} from the opener leaves it ({left} px differ)")
        })?;
        if menu.in_dialog {
            ensure(user.state()?["dialog"] == true, || {
                format!("{name}: {key} closed the dialog")
            })?;
        }
    }
    Ok(())
}

fn open(user: &mut User<'_>, how: &Open) -> SandboxResult {
    match how {
        Open::Keys(keys) => user.keys(keys),
        Open::Click(at) => user.click(*at),
    }
}

// --- the flows ---

/// "Your teams and channels", the keyboard on its rows.
fn teams_page(user: &mut User<'_>) -> SandboxResult {
    user.ask("teams-page")?;
    user.until("the teams page", |state| {
        state["teams_page"] == true && state["main"] == "TeamsPage"
    })?;
    thread::sleep(SETTLE);
    Ok(())
}

/// Opens "Your teams and channels", which reads the teams, and keeps the mock's team.
fn team_loaded(user: &mut User<'_>) -> SandboxResult {
    user.ask("teams-page")?;
    let state = user.until("the team loaded", |state| {
        state["teams"].as_array().is_some_and(|teams| !teams.is_empty())
    })?;
    state["teams"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .clone_into(&mut user.team);
    Ok(())
}

fn page_stop(back: usize) -> impl Fn(&mut User<'_>) -> SandboxResult {
    move |user| {
        teams_page(user)?;
        user.times("shift+tab", back)
    }
}

fn wide(user: &mut User<'_>) -> SandboxResult {
    team_loaded(user)?;
    if probing() {
        return probe_wide(user);
    }
    let menus: [(&'static str, Box<Reach<'static>>, Open); 5] = [
        ("sort", Box::new(page_stop(TO_SORT)), Open::Keys(&["enter"])),
        ("n-more", Box::new(page_stop(TO_MORE)), Open::Keys(&["enter"])),
        (
            "create-menu",
            Box::new(page_stop(TO_CREATE_MORE)),
            Open::Keys(&["enter"]),
        ),
        ("page-team-menu", Box::new(page_stop(0)), Open::Keys(&["shift+f10"])),
        (
            "sidebar-team-menu",
            Box::new(|user: &mut User<'_>| {
                user.ask("take-focus")?;
                user.keys(&["ctrl+2", "end", "up", "left"])
            }),
            Open::Keys(&["shift+f10"]),
        ),
    ];
    for (name, reach, open) in menus {
        check(
            user,
            &Menu {
                name,
                reach: &*reach,
                open,
                in_dialog: false,
            },
        )?;
    }
    sort_enter_chooses(user)?;
    role_menu(user)?;
    chat_more(user)
}

/// Enter on a row of Sort chooses it: the menu closes, the button shows the order chosen, and the keyboard is back
/// on Sort. When the menu opens, no row has the keyboard: the first Down goes to its first row.
fn sort_enter_chooses(user: &mut User<'_>) -> SandboxResult {
    page_stop(TO_SORT)(user)?;
    let at = user.look("sort-enter-0-opener")?;
    user.keys(&["enter", "down", "down", "enter"])?;
    let after = user.look("sort-enter-1-chosen-z-a")?;
    let differ = changed(&after.shot, &at.shot)?;
    let menu_left = changed_in(&after.shot, &at.shot, SORT_MENU_LOW)?;
    note(&format!(
        "sort: Enter on Z-A: keyboard {} (Sort {}), {differ} px differ, {menu_left} px where the menu was",
        after.focused, at.focused
    ));
    ensure(after.focused == at.focused, || {
        "Enter in Sort did not give the keyboard back to Sort".to_owned()
    })?;
    ensure(differ > 0 && menu_left == 0, || {
        format!("Enter on Z-A: the menu stays ({menu_left} px) or the order did not change ({differ} px)")
    })?;
    user.keys(&["enter", "down", "enter"])?;
    let back = user.look("sort-enter-2-chosen-a-z")?;
    let differ = changed(&back.shot, &at.shot)?;
    ensure(differ < SAME, || {
        format!("Enter on A-Z did not give the first order back ({differ} px)")
    })
}

/// The role menu of a person picked in "Add members": Tab leaves it and the dialog keeps the keyboard.
fn role_menu(user: &mut User<'_>) -> SandboxResult {
    let role = std::cell::RefCell::new(Value::Null);
    let reach = |user: &mut User<'_>| -> SandboxResult {
        if user.state()?["dialog"] != true {
            user.ask(&format!("add-member {}", user.team))?;
            user.until("Add members", |state| state["dialog"] == true)?;
            thread::sleep(SETTLE);
            user.type_text("lab")?;
            thread::sleep(Duration::from_secs(2));
            // Tab: the one found, Enter picks them; Tab: their role
            user.keys(&["tab", "enter", "tab"])?;
            *role.borrow_mut() = user.state()?["focused"].clone();
            return Ok(());
        }
        // the dialog traps Tab: it comes round to the role
        for _ in 0..12 {
            if user.state()?["focused"] == *role.borrow() {
                return Ok(());
            }
            user.keys(&["tab"])?;
        }
        Err("Tab in the dialog never came back to the role".into())
    };
    let outcome = check(
        user,
        &Menu {
            name: "add-members-role",
            reach: &reach,
            open: Open::Keys(&["enter"]),
            in_dialog: true,
        },
    );
    user.ask("close-dialog")?;
    outcome
}

/// The chat's "More options", opened by a click: the keyboard stays in the compose box, and Tab goes on from there.
fn chat_more(user: &mut User<'_>) -> SandboxResult {
    let reach = |user: &mut User<'_>| -> SandboxResult {
        user.ask(&format!("open-chat {AB_CHAT}"))?;
        user.until("the chat", |state| {
            state["main"].as_str().is_some_and(|main| main.starts_with("Chat"))
        })?;
        user.ask("focus-compose")?;
        thread::sleep(SETTLE);
        Ok(())
    };
    check(
        user,
        &Menu {
            name: "chat-more",
            reach: &reach,
            open: Open::Click(CHAT_MORE),
            in_dialog: false,
        },
    )
}

fn narrow(user: &mut User<'_>) -> SandboxResult {
    team_loaded(user)?;
    if probing() {
        return probe_narrow(user);
    }
    check(
        user,
        &Menu {
            name: "narrow-page-tabs",
            reach: &page_stop(TO_PAGE_TABS),
            open: Open::Keys(&["enter"]),
            in_dialog: false,
        },
    )?;
    let manage = |user: &mut User<'_>| -> SandboxResult {
        // a new Manage team has new elements: open it once
        if user.state()?["manage"] != true {
            user.ask(&format!("manage {}", user.team))?;
            user.until("Manage team", |state| state["manage"] == true)?;
            thread::sleep(SETTLE);
        }
        user.click(MANAGE_TABS)?;
        user.keys(&["escape"])
    };
    check(
        user,
        &Menu {
            name: "narrow-manage-tabs",
            reach: &manage,
            open: Open::Keys(&["enter"]),
            in_dialog: false,
        },
    )
}

// --- the probe: a screenshot at each stop, to find the key paths ---

fn walk(user: &mut User<'_>, name: &str, key: &str, count: usize) -> SandboxResult {
    for step in 0..=count {
        let look = user.look(&format!("probe-{name}-{step}"))?;
        note(&format!("probe {name} {step}: {}", look.focused));
        user.keys(&[key])?;
    }
    Ok(())
}

fn probe_wide(user: &mut User<'_>) -> SandboxResult {
    teams_page(user)?;
    walk(user, "page", "shift+tab", 8)?;
    user.ask("take-focus")?;
    user.keys(&["ctrl+2", "end", "up", "left"])?;
    walk(user, "sidebar", "shift+f10", 1)?;
    user.keys(&["escape"])?;
    user.ask(&format!("add-member {}", user.team))?;
    user.until("Add members", |state| state["dialog"] == true)?;
    thread::sleep(SETTLE);
    user.type_text("lab")?;
    thread::sleep(Duration::from_secs(2));
    user.keys(&["tab", "enter"])?;
    walk(user, "add-members", "tab", 6)?;
    user.ask("close-dialog")?;
    user.ask(&format!("open-chat {AB_CHAT}"))?;
    user.until("the chat", |state| {
        state["main"].as_str().is_some_and(|main| main.starts_with("Chat"))
    })?;
    user.ask("focus-compose")?;
    user.look("probe-chat")?;
    Ok(())
}

fn probe_narrow(user: &mut User<'_>) -> SandboxResult {
    teams_page(user)?;
    walk(user, "narrow-page", "shift+tab", 8)?;
    user.ask(&format!("manage {}", user.team))?;
    user.until("Manage team", |state| state["manage"] == true)?;
    thread::sleep(SETTLE);
    walk(user, "narrow-manage", "shift+tab", 4)
}
