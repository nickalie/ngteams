//! QA of task 1198 (round 1), in the UI sandbox: a channel's "Get email address" as a user meets it ("I can't get
//! email address for channel", "remove email address should go with confirmation"). The real app runs as a child in
//! the sandbox ([`child`]); the user works with the sandbox's pointer and keyboard. The test finds the dialog's parts
//! in screenshots, as a user's eye does: the brand line under the address box, the lines of text under it, the filled
//! brand button (Copy, Save, Remove or OK) and the button just left of it (Close, Back or Try again).
//!
//! Scenes ([`SCENES`]; `QA_CE_SCENES` names the ones to run):
//! - `mock`: mock account a on `teams-mock`, its team's General channel, once in Teams Light and once in Teams Dark.
//!   The channel has no address: the dialog makes one at once (one POST) and shows it selected, with no error. Copy
//!   copies "<channel> - <team> <address>" and closes. Advanced settings: the domains radio with an empty box and with
//!   a bad domain disables Save and shows the problem; a good list saves with one PUT. The dialog shows the saved
//!   domains again; anyone and members save with one PUT each. Remove asks first: Back and Escape keep the address and
//!   send nothing; Remove sends one DELETE. A failed read (500) shows Teams' failure with Try again and makes nothing;
//!   Try again reads and makes the address. A refused read (403) shows a failure and makes nothing; the teams-ui view
//!   test checks that it is the access failure.
//! - `own`: the real `ngteams-server` binary on SQLite. Ada (the app) owns a team with the channel "Mail drop"; Bert
//!   is its member, a client in the parent that reads what the server keeps. The address, settings and remove flows,
//!   each checked by what the server keeps after it. The server can't fail a read and its log has no requests, so
//!   this scene has no failure flows and counts no writes.
//!
//! `QA_CE_EVIDENCE` names a directory that gets the screenshots and notes too; they also go to
//! `target/ui-shots/qa1198-*.png`. Synthetic names only. Without weston 15, niri, `dbus-daemon` (or, for `own`, the
//! server binary) it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use image::RgbImage;
use serde_json::{Value, json};
use teams_mock::{CHANNEL_EMAIL, ChatServiceMock, LAB_A};
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_channel_email_child.rs"]
mod child;
#[path = "qa_channel_email_own.rs"]
mod own;
#[path = "qa_channel_email_pixels.rs"]
mod pixels;

use pixels::{Blob, Rgb};

const EVIDENCE_ENV: &str = "QA_CE_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const STEP: Duration = Duration::from_millis(250);
/// The mock's team and its general channel (`csa/teams.json`).
const MOCK_TEAM: &str = "A made-up team";
const MOCK_CHANNEL: &str = "General";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(child::CHILD_ENV) {
        Ok(mode) => child::child(&mode),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_channel_email_window: {error}");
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

type Scene = (&'static str, fn() -> SandboxResult);

const SCENES: [Scene; 2] = [("mock", mock_scene), ("own", own::scene)];

fn parent() -> SandboxResult {
    let only = std::env::var("QA_CE_SCENES").unwrap_or_default();
    let wanted: Vec<&str> = only.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    let unknown = wanted.iter().any(|name| !SCENES.iter().any(|(scene, _)| scene == name));
    if unknown {
        return Err(format!("QA_CE_SCENES={only:?} names an unknown scene; the scenes: mock,own").into());
    }
    let mut failed = Vec::new();
    let mut passed = 0_usize;
    for (name, scene) in SCENES {
        if !wanted.is_empty() && !wanted.contains(&name) {
            continue;
        }
        match scene() {
            Ok(()) => {
                passed += 1;
                say(&format!("ok {name}"));
            }
            Err(error) => {
                say(&format!("FAILED {name}: {error}"));
                failed.push(format!("{name}: {error}"));
            }
        }
    }
    say(&format!("scenes: {passed} passed, {} failed", failed.len()));
    if failed.is_empty() {
        say("qa_channel_email_window: ok");
        Ok(())
    } else {
        Err(failed.join("\n").into())
    }
}

fn sandbox() -> SandboxResult<Option<Sandbox>> {
    let options = SandboxOptions {
        width: 1280,
        height: 800,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    sandbox_or_skip("qa_channel_email_window", &options)
}

/// The dialog as the screen shows it.
#[derive(Debug)]
enum Seen {
    /// The address box, the address selected in it, and the lines of text under it.
    Address {
        under: Blob,
        selected: bool,
        lines: Vec<Blob>,
        primary: Option<Blob>,
        problem: bool,
    },
    /// No address box; a filled brand button (the question's Remove, the failure's OK).
    Buttons { primary: Blob },
    /// No dialog part the test knows.
    Other,
}

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
    rest: (u32, u32),
    /// The theme's name in shot names.
    theme: &'static str,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, mode: &str, env: &[(String, String)]) -> SandboxResult<Self> {
        let root = root.to_string_lossy().into_owned();
        let mut vars: Vec<(&str, &str)> = vec![(child::CHILD_ENV, mode), (child::ROOT_ENV, &root)];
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
            rest: (38, 560),
            theme: "light",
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

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.move_to(x, y)?;
        thread::sleep(Duration::from_millis(80));
        self.input.click(x, y, keys::BTN_LEFT)?;
        thread::sleep(STEP);
        self.park()?;
        thread::sleep(STEP);
        Ok(())
    }

    fn park(&mut self) -> SandboxResult {
        self.input.move_to(self.rest.0, self.rest.1)
    }

    /// A screenshot as `qa1198-<scene>-<name>-<theme>.png`, under `target/ui-shots/` and the evidence dir's `shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.park()?;
        thread::sleep(SETTLE);
        let file = format!("qa1198-{name}-{}.png", self.theme);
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

    fn image(&mut self) -> SandboxResult<RgbImage> {
        self.park()?;
        thread::sleep(STEP);
        let png = self.sandbox.screenshot("qa1198-probe.png", false)?;
        Ok(image::open(&png)?.to_rgb8())
    }

    fn colour(&mut self, name: &str) -> SandboxResult<Rgb> {
        let state = self.state()?;
        pixels::rgb_of(state["palette"][name].as_str().unwrap_or_default())
            .ok_or_else(|| format!("no palette colour {name}: {}", state["palette"]).into())
    }

    fn theme(&mut self, theme: &'static str) -> SandboxResult {
        self.ask(&format!("theme {theme}"))?;
        self.theme = theme;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn dialog_open(&mut self) -> SandboxResult<bool> {
        Ok(self.state()?["dialog"] == true)
    }

    /// What the dialog shows now.
    fn seen(&mut self) -> SandboxResult<Seen> {
        let brand = self.colour("brand")?;
        let selected_colours = (self.colour("selection")?, self.colour("foreground")?);
        let image = self.image()?;
        let primary = pixels::primary(&image, brand);
        let Some(under) = pixels::underline(&image, brand) else {
            return Ok(primary.map_or(Seen::Other, |primary| Seen::Buttons { primary }));
        };
        let selected = pixels::selection(&image, selected_colours, under).is_some();
        let bottom = primary.map_or(under.y1 + 260, |button| button.y0.saturating_sub(4));
        let lines = pixels::lines(&image, (under.x0, under.x1), (under.y1 + 3, bottom));
        // the problem shows only under the domains box (line 5)
        let problem = lines
            .get(6)
            .is_some_and(|line| pixels::reddish(&image, (line.x0, line.y0, line.x1, line.y1)) >= 20);
        Ok(Seen::Address {
            under,
            selected,
            lines,
            primary,
            problem,
        })
    }

    /// Waits until the dialog shows `what` (`wanted` holds).
    fn until_seen(&mut self, what: &str, wanted: impl Fn(&Seen) -> bool) -> SandboxResult<Seen> {
        let start = Instant::now();
        loop {
            let seen = self.seen()?;
            if wanted(&seen) {
                return Ok(seen);
            }
            if start.elapsed() > WAIT {
                let _ = self.shot(&format!("never-{}", what.replace(' ', "-")));
                return Err(format!("{what}: never shown; last {seen:?}").into());
            }
            thread::sleep(POLL);
        }
    }

    fn until_address(&mut self) -> SandboxResult<Seen> {
        self.until_seen("the address", |seen| {
            matches!(
                seen,
                Seen::Address {
                    selected: true,
                    primary: Some(_),
                    ..
                }
            )
        })
    }

    /// Opens "Get email address" of channel `channel`.
    fn open_email(&mut self, channel: &str) -> SandboxResult {
        let answer = self.ask(&format!("open-email {channel}"))?;
        ensure(answer == "ok", || format!("open-email {channel}: {answer}"))?;
        self.until("the dialog open", |state| state["dialog"] == true)?;
        Ok(())
    }

    /// The line of text `n` under the address box.
    fn line(&mut self, n: usize) -> SandboxResult<Blob> {
        match self.seen()? {
            Seen::Address { lines, .. } => lines
                .get(n)
                .copied()
                .ok_or_else(|| format!("no line {n} under the address box: {lines:?}").into()),
            other => Err(format!("no address box: {other:?}").into()),
        }
    }

    fn primary(&mut self) -> SandboxResult<Blob> {
        match self.seen()? {
            Seen::Address {
                primary: Some(primary), ..
            }
            | Seen::Buttons { primary } => Ok(primary),
            other => Err(format!("no filled brand button: {other:?}").into()),
        }
    }

    /// The outline button just left of the filled one (8 px apart).
    fn secondary(&mut self) -> SandboxResult<(u32, u32)> {
        let primary = self.primary()?;
        Ok((primary.x0.saturating_sub(24), primary.centre().1))
    }

    /// A click on "Remove email address" (line 0) or "Advanced settings" (line 1).
    fn click_line(&mut self, n: usize) -> SandboxResult {
        let line = self.line(n)?;
        self.click(line.centre())
    }

    /// A click on the radio of line `n` (2 anyone, 3 members, 4 domains).
    fn click_radio(&mut self, n: usize) -> SandboxResult {
        let line = self.line(n)?;
        self.click((line.x0 + 7, line.centre().1))
    }

    /// The advanced settings open: Remove, Advanced, the three radios and the domains box.
    fn open_advanced(&mut self) -> SandboxResult {
        self.click_line(1)?;
        self.until_seen(
            "the advanced settings",
            |seen| matches!(seen, Seen::Address { lines, .. } if lines.len() >= 5),
        )?;
        Ok(())
    }

    /// Types `text` in the domains box in place of what it holds.
    fn type_domains(&mut self, text: &str) -> SandboxResult {
        let Seen::Address { lines, under, .. } = self.seen()? else {
            return Err("no address box".into());
        };
        let radio = lines.get(4).copied().ok_or("no domains radio")?;
        // the box sits under the domains radio, as wide as the radios' column
        let y = radio.y1 + 22;
        self.click((u32::midpoint(radio.x0 + 30, under.x1), y))?;
        self.keys(&["ctrl+a", "backspace"])?;
        self.type_text(text)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn clipboard(&self) -> SandboxResult<String> {
        let offers = self.sandbox.read_clipboard()?;
        Ok(offers
            .iter()
            .find(|(mime, _)| mime.starts_with("text/plain"))
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default())
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

/// What the service side keeps and got: the address now and the writes so far.
trait World {
    /// The channel's address now, if any, and the senders key.
    fn address(&self) -> SandboxResult<Option<(String, String, Vec<String>)>>;
    /// How many writes of `method` (POST, PUT, DELETE) the service took so far; `None` when it can't tell.
    fn writes(&self, method: &str) -> Option<usize>;
    /// The body of the last PUT, when the service can tell.
    fn last_put(&self) -> Option<Value>;
    /// The next read of the address fails with `status`; `false` when the service can't.
    fn fail_next_read(&self, status: u16) -> bool;
}

/// The writes of each kind, to compare with later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    post: Option<usize>,
    put: Option<usize>,
    delete: Option<usize>,
}

fn counts(world: &dyn World) -> Counts {
    Counts {
        post: world.writes("POST"),
        put: world.writes("PUT"),
        delete: world.writes("DELETE"),
    }
}

/// What a flow's note may claim: `wire` when the world counts the writes, else only the kept state.
fn checked(world: &dyn World, wire: &str) -> String {
    if world.writes("PUT").is_some() {
        format!("{wire}, counted on the wire")
    } else {
        "the server's kept state read back; the writes are not counted".to_owned()
    }
}

fn plus(before: Option<usize>, more: usize) -> Option<usize> {
    before.map(|n| n + more)
}

/// Checks that the writes since `before` are `post`, `put` and `delete` more of each.
fn writes_since(
    world: &dyn World,
    before: Counts,
    (post, put, delete): (usize, usize, usize),
    what: &str,
) -> SandboxResult {
    let now = counts(world);
    let wanted = Counts {
        post: plus(before.post, post),
        put: plus(before.put, put),
        delete: plus(before.delete, delete),
    };
    ensure(now == wanted, || {
        format!("{what}: the writes are {now:?}; expected {wanted:?}")
    })
}

/// The channel the flows work on and what its line shows.
struct Target<'a> {
    channel: &'a str,
    team: &'a str,
    /// A prefix of the theme's shot names.
    scene: &'a str,
}

/// The flows of one theme, from a channel with no address to one with no address again.
fn flows(user: &mut User<'_>, world: &dyn World, target: &Target<'_>) -> SandboxResult {
    let scene = target.scene;
    ensure(world.address()?.is_none(), || {
        "the channel has an address at the start".to_owned()
    })?;
    let start = counts(world);
    user.open_email(target.channel)?;
    let seen = user.until_address()?;
    user.shot(&format!("{scene}-01-made"))?;
    if let Seen::Address { problem, lines, .. } = &seen {
        ensure(!problem, || "the made address shows a problem".to_owned())?;
        note(&format!(
            "{scene}/{}: the address shows; lines under it: {}",
            user.theme,
            lines.len()
        ));
    }
    writes_since(world, start, (1, 0, 0), "a channel with no address")?;
    let (address, senders, _) = world
        .address()?
        .ok_or("the service keeps no address after the dialog opened")?;
    ensure(senders == "members", || {
        format!("the made address takes {senders}; expected members")
    })?;

    let primary = user.primary()?;
    user.click(primary.centre())?;
    user.until("Copy closed the dialog", |state| state["dialog"] == false)?;
    let clip = user.clipboard()?;
    let line = format!("{} - {} <{address}>", target.channel, target.team);
    ensure(clip == line, || {
        format!("the clipboard holds {clip}; expected {line:?}")
    })?;
    note(&format!(
        "{scene}/{}: Copy put the line on the clipboard and closed",
        user.theme
    ));
    writes_since(world, start, (1, 0, 0), "Copy")?;

    settings(user, world, target)?;
    remove(user, world, target)?;
    failures(user, world, target)
}

/// Advanced settings: the radios, the domains check, Save.
fn settings(user: &mut User<'_>, world: &dyn World, target: &Target<'_>) -> SandboxResult {
    let scene = target.scene;
    let before = counts(world);
    user.open_email(target.channel)?;
    user.until_address()?;
    writes_since(world, before, (0, 0, 0), "a channel with an address")?;
    user.open_advanced()?;
    user.shot(&format!("{scene}-02-advanced"))?;
    user.click_radio(4)?;
    let seen = user.until_seen("the domains radio, Save off", |seen| {
        matches!(seen, Seen::Address { primary: None, .. })
    })?;
    note(&format!(
        "{scene}/{}: the domains radio with an empty box: Save off ({seen:?})",
        user.theme
    ));
    user.type_domains("bad domain")?;
    user.until_seen("the domains problem, Save off", |seen| {
        matches!(
            seen,
            Seen::Address {
                primary: None,
                problem: true,
                ..
            }
        )
    })?;
    user.shot(&format!("{scene}-03-domains-bad"))?;
    user.keys(&["enter"])?;
    writes_since(world, before, (0, 0, 0), "a bad domain")?;
    user.type_domains("example.test, Other.Example")?;
    user.until_seen("good domains, Save on", |seen| {
        matches!(
            seen,
            Seen::Address {
                primary: Some(_),
                problem: false,
                ..
            }
        )
    })?;
    user.shot(&format!("{scene}-04-domains-good"))?;
    let save = user.primary()?;
    user.click(save.centre())?;
    user.until("Save closed the dialog", |state| state["dialog"] == false)?;
    writes_since(world, before, (0, 1, 0), "Save of domains")?;
    let (_, senders, domains) = world.address()?.ok_or("no address after Save")?;
    ensure(
        senders == "domains" && domains == ["example.test", "other.example"],
        || format!("the service keeps {senders} {domains:?}; expected domains [example.test, other.example]"),
    )?;
    if let Some(body) = world.last_put() {
        note(&format!("{scene}/{}: Save sent {body}", user.theme));
    }

    for (radio, key) in [(2, "anyone"), (3, "members")] {
        let before = counts(world);
        user.open_email(target.channel)?;
        user.until_address()?;
        user.open_advanced()?;
        if key == "anyone" {
            user.shot(&format!("{scene}-05-reopen-domains"))?;
        }
        user.click_radio(radio)?;
        thread::sleep(SETTLE);
        let save = user.primary()?;
        user.click(save.centre())?;
        user.until("Save closed the dialog", |state| state["dialog"] == false)?;
        writes_since(world, before, (0, 1, 0), &format!("Save of {key}"))?;
        let (_, senders, _) = world.address()?.ok_or("no address after Save")?;
        ensure(senders == key, || {
            format!("the service keeps {senders}; expected {key}")
        })?;
    }
    note(&format!(
        "{scene}/{}: domains, anyone and members each saved ({})",
        user.theme,
        checked(world, "one PUT each")
    ));
    Ok(())
}

/// Remove asks first; Back and Escape keep the address; Remove sends one DELETE.
fn remove(user: &mut User<'_>, world: &dyn World, target: &Target<'_>) -> SandboxResult {
    let scene = target.scene;
    let before = counts(world);
    user.open_email(target.channel)?;
    user.until_address()?;
    user.click_line(0)?;
    user.until_seen("the question", |seen| matches!(seen, Seen::Buttons { .. }))?;
    user.shot(&format!("{scene}-06-confirm"))?;
    let back = user.secondary()?;
    user.click(back)?;
    user.until_address()?;
    user.click_line(0)?;
    user.until_seen("the question", |seen| matches!(seen, Seen::Buttons { .. }))?;
    user.keys(&["escape"])?;
    user.until_address()?;
    ensure(user.dialog_open()?, || {
        "Escape on the question closed the dialog".to_owned()
    })?;
    writes_since(world, before, (0, 0, 0), "Back and Escape")?;
    ensure(world.address()?.is_some(), || {
        "Back or Escape removed the address".to_owned()
    })?;
    note(&format!(
        "{scene}/{}: Back and Escape kept the address ({})",
        user.theme,
        checked(world, "nothing sent")
    ));
    user.click_line(0)?;
    user.until_seen("the question", |seen| matches!(seen, Seen::Buttons { .. }))?;
    let confirm = user.primary()?;
    user.click(confirm.centre())?;
    user.until("Remove closed the dialog", |state| state["dialog"] == false)?;
    writes_since(world, before, (0, 0, 1), "Remove")?;
    ensure(world.address()?.is_none(), || {
        "the address stays after Remove".to_owned()
    })?;
    note(&format!(
        "{scene}/{}: Remove removed the address ({})",
        user.theme,
        checked(world, "one DELETE")
    ));
    Ok(())
}

/// A failed read, then Try again; a refused read.
fn failures(user: &mut User<'_>, world: &dyn World, target: &Target<'_>) -> SandboxResult {
    let scene = target.scene;
    if !world.fail_next_read(500) {
        note(&format!(
            "{scene}/{}: the failure flows are skipped: this server can't fail a read",
            user.theme
        ));
        return Ok(());
    }
    let before = counts(world);
    user.open_email(target.channel)?;
    user.until_seen("the read failure", |seen| matches!(seen, Seen::Buttons { .. }))?;
    user.shot(&format!("{scene}-07-failed"))?;
    writes_since(world, before, (0, 0, 0), "a failed read")?;
    let again = user.secondary()?;
    user.click(again)?;
    user.until_address()?;
    writes_since(world, before, (1, 0, 0), "Try again on a channel with no address")?;
    note(&format!(
        "{scene}/{}: a failed read made nothing; Try again made the address",
        user.theme
    ));
    user.keys(&["escape"])?;
    user.until("Escape closed the dialog", |state| state["dialog"] == false)?;

    ensure(world.fail_next_read(403), || "no refused read".to_owned())?;
    user.open_email(target.channel)?;
    user.until_seen("the access failure", |seen| matches!(seen, Seen::Buttons { .. }))?;
    user.shot(&format!("{scene}-08-forbidden"))?;
    let ok = user.primary()?;
    user.click(ok.centre())?;
    user.until("OK closed the dialog", |state| state["dialog"] == false)?;
    writes_since(world, before, (1, 0, 0), "a refused read")?;

    // the next theme starts from a channel with no address
    remove(user, world, target)
}

// --- the mock ---

struct Mock {
    runtime: tokio::runtime::Runtime,
    service: ChatServiceMock,
    trouter: teams_mock::TrouterMock,
}

impl Mock {
    fn start() -> SandboxResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let service = runtime.block_on(ChatServiceMock::start())?;
        let trouter = service.start_trouter()?;
        Ok(Self {
            runtime,
            service,
            trouter,
        })
    }

    fn env(&self) -> SandboxResult<Vec<(String, String)>> {
        Ok(vec![
            (child::ORIGIN_ENV.to_owned(), self.service.origin()),
            (child::TROUTER_ENV.to_owned(), self.trouter.origin().to_owned()),
            (
                child::TOKEN_ENV.to_owned(),
                self.service.token(LAB_A).ok_or("the mock's token")?,
            ),
        ])
    }

    /// The email requests of `method` the mock got, in order, with their bodies.
    fn email_requests(&self, method: &str) -> Vec<Value> {
        self.runtime
            .block_on(self.service.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == method && request.url.path().ends_with("/email"))
            .map(|request| serde_json::from_slice(&request.body).unwrap_or(Value::Null))
            .collect()
    }
}

impl World for Mock {
    fn address(&self) -> SandboxResult<Option<(String, String, Vec<String>)>> {
        // the mock keeps the address as its writes left it: POST makes it members-only, PUT changes, DELETE removes
        let mut now: Option<(String, Vec<String>)> = None;
        for write in self.service.channel_writes() {
            if !write.path.ends_with("/email") {
                continue;
            }
            match write.method.as_str() {
                "POST" => {
                    now.get_or_insert_with(|| ("members".to_owned(), Vec::new()));
                }
                "PUT" => {
                    let senders = write.body["allowedSenderType"].as_str().unwrap_or_default().to_owned();
                    let domains = write.body["allowedDomains"]
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .filter_map(|domain| domain.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    now = Some((senders, domains));
                }
                "DELETE" => now = None,
                _ => {}
            }
        }
        Ok(now.map(|(senders, domains)| (CHANNEL_EMAIL.to_owned(), senders, domains)))
    }

    fn writes(&self, method: &str) -> Option<usize> {
        Some(self.email_requests(method).len())
    }

    fn last_put(&self) -> Option<Value> {
        self.email_requests("PUT").pop()
    }

    fn fail_next_read(&self, status: u16) -> bool {
        self.runtime.block_on(self.service.refuse_next("GET", "/email", status));
        true
    }
}

fn mock_scene() -> SandboxResult {
    let Some(sandbox) = sandbox()? else {
        return Ok(());
    };
    let mock = Mock::start()?;
    let env = mock.env()?;
    let root = tempfile::tempdir()?;
    let mut user = User::start(&sandbox, root.path(), "mock", &env)?;
    let outcome = mock_flows(&mut user, &mock);
    let outcome = user.finish(outcome);
    if let Some(dir) = evidence() {
        let writes: Vec<Value> = mock
            .service
            .channel_writes()
            .into_iter()
            .filter(|write| write.path.ends_with("/email"))
            .map(|write| json!({"method": write.method, "path": write.path, "body": write.body}))
            .collect();
        let _ = fs::write(dir.join("mock-email-writes.json"), Value::Array(writes).to_string());
    }
    outcome.map_err(|error| format!("{error}{}", sandbox.logs()).into())
}

fn mock_flows(user: &mut User<'_>, mock: &Mock) -> SandboxResult {
    user.ask("teams-page")?;
    user.until("the team's channels listed", |state| {
        state["channels"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == MOCK_CHANNEL))
    })?;
    let target = Target {
        channel: MOCK_CHANNEL,
        team: MOCK_TEAM,
        scene: "mock",
    };
    for theme in ["light", "dark"] {
        user.theme(theme)?;
        flows(user, mock, &target)?;
    }
    Ok(())
}
