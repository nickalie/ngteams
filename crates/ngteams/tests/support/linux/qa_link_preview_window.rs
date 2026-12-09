//! Task 1209 in the UI sandbox: "When I send url in a message it doesn't show as url in the chat". The real app runs
//! mock account a as a child in the sandbox ([`child`]) on the parent's mock, which answers the gateway's preview of a
//! made-up site (`link-preview-compose.json`). The parent is the user at the keyboard:
//!
//! - it types a message with the site's address and a space, and the box shows the link's preview card;
//! - Enter sends it: the post's `properties.links` carries the preview as Teams' box sends it, and the sent message
//!   shows the card;
//! - the same in Teams Dark;
//! - a click on the box card's close mark: the post carries the preview turned off, and its message shows no card;
//! - a click on the close mark of an own sent card: the `PUT …/properties?name=links` reaches the mock and the card
//!   goes away;
//! - after a restart of the app on the same store, that message still shows no card;
//! - Edit on an own message with a card: the box shows its card, and the edit carries the preview on;
//! - in a narrow window, the cards and their close marks stay in the window, in Teams Light and Teams Dark.
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1209-*.png`. Without weston 15, niri or
//! `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::Value;
use teams_mock::{AB_CHAT, ChatServiceMock, LAB_A, LAB_B};
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "../window.rs"]
#[expect(
    dead_code,
    reason = "the GUI tests share this support; this one uses its account only"
)]
mod support;

const FIXTURE: &str = include_str!("../../../../../tests/fixtures/chatsvc/link-preview-compose.json");
const SITE: &str = "https://www.example.org";
const PICTURE: &str = "https://www.example.org/static/made-up-social.jpg";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const STEP: Duration = Duration::from_millis(120);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const NARROW: u32 = 760;

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_link_preview_window: {error}");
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

fn sandbox_of(width: u32) -> SandboxResult<Option<Sandbox>> {
    let options = SandboxOptions {
        width,
        height: HEIGHT,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    sandbox_or_skip("qa_link_preview_window", &options)
}

fn parent() -> SandboxResult {
    let Some(sandbox) = sandbox_of(WIDTH)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    mock.post_as(LAB_B, AB_CHAT, "<p>Made-up hello from b</p>")
        .ok_or("the mock refused b's message")?;
    let fixture: Value = serde_json::from_str(FIXTURE)?;
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(240, 240, image::Rgba([206, 66, 43, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    runtime.block_on(mock.serve_link_preview(SITE, fixture["richInfo"].clone(), PICTURE, png));
    let root = tempfile::tempdir()?;
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (
            child::TOKEN_ENV.to_owned(),
            mock.token(LAB_A).ok_or("the mock's token")?,
        ),
    ];
    wide(&sandbox, root.path(), &env, &runtime, &mock, &fixture)?;
    drop(sandbox);
    let narrow_root = tempfile::tempdir()?;
    let sandbox = sandbox_of(NARROW)?.ok_or("no sandbox for the narrow window")?;
    let mut user = User::start(&sandbox, narrow_root.path(), &env)?;
    let outcome = narrow(&mut user, &runtime, &mock);
    user.finish(outcome)?;
    drop(trouter);
    say("qa_link_preview_window: ok");
    Ok(())
}

/// The flows in the window [`WIDTH`] px wide, and a restart on the same store.
fn wide(
    sandbox: &Sandbox,
    root: &Path,
    env: &[(String, String)],
    runtime: &tokio::runtime::Runtime,
    mock: &ChatServiceMock,
    fixture: &Value,
) -> SandboxResult {
    let mut user = User::start(sandbox, root, env)?;
    let outcome = flows(&mut user, runtime, mock, fixture)
        .and_then(|()| edit(&mut user, runtime, mock))
        .and_then(|()| box_close(&mut user, runtime, mock, fixture))
        .and_then(|()| card_close(&mut user, runtime, mock));
    let removed = user.removed.take();
    user.finish(outcome)?;
    let mut user = User::start(sandbox, root, env)?;
    let outcome = after_restart(&mut user, removed.as_deref().ok_or("no card was removed")?);
    user.finish(outcome)
}

// --- the user ---

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    asked: u32,
    looks: u32,
    /// The message whose sent card the user took off.
    removed: Option<String>,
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
        let user = Self {
            sandbox,
            running: Some(running),
            input: sandbox.input()?,
            asked: 0,
            looks: 0,
            removed: None,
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

    fn until(&mut self, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let start = Instant::now();
        loop {
            let state: Value = serde_json::from_str(&self.ask("state")?)?;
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
        self.input.click(x, y, keys::BTN_LEFT)?;
        thread::sleep(STEP);
        Ok(())
    }

    /// The screen as it is now, kept nowhere.
    fn look(&mut self) -> SandboxResult<image::RgbImage> {
        self.input.move_to(30, HEIGHT - 60)?;
        thread::sleep(SETTLE);
        self.looks += 1;
        let png = self.sandbox.screenshot(&format!("look-{}.png", self.looks), false)?;
        let shot = image::open(&png)?.to_rgb8();
        fs::remove_file(png)?;
        Ok(shot)
    }

    /// Asks the state until `wanted` holds for [`SETTLE`] times three, so that a change that comes late fails it.
    fn stays(&mut self, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let state = self.until(what, &wanted)?;
        let start = Instant::now();
        while start.elapsed() < SETTLE * 3 {
            let now: Value = serde_json::from_str(&self.ask("state")?)?;
            ensure(wanted(&now), || format!("{what}: changed after it held: {now}"))?;
            thread::sleep(POLL);
        }
        Ok(state)
    }

    /// A screenshot as `qa1209-<name>.png`, under `target/ui-shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.input.move_to(30, HEIGHT - 60)?;
        thread::sleep(SETTLE);
        let file = format!("qa1209-{name}.png");
        let png = self.sandbox.screenshot(&file, false)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        let kept = dir.join(&file);
        fs::copy(&png, &kept)?;
        say(&format!("shot {}", kept.display()));
        Ok(kept)
    }
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

// --- the flows ---

fn flows(
    user: &mut User<'_>,
    runtime: &tokio::runtime::Runtime,
    mock: &ChatServiceMock,
    fixture: &Value,
) -> SandboxResult {
    for (sent, (theme, words)) in [("light", "Made-up light check"), ("dark", "Made-up dark check")]
        .into_iter()
        .enumerate()
    {
        user.ask(&format!("theme {theme}"))?;
        user.ask("open")?;
        user.until("the a-b chat and its box", |state| {
            state["chat"] == AB_CHAT && state["focused"] == true
        })?;
        user.type_text(&format!("{words} {SITE}"))?;
        user.keys(&["space"])?;
        let state = user.until("the box shows the link's preview", |state| {
            state["box_preview"].as_str() == Some(SITE)
        })?;
        picture_read(runtime, mock)?;
        say(&format!("box preview: {}", state["box_title"]));
        user.shot(&format!("1-box-{theme}"))?;
        let shot = user.look()?;
        teams_size(close_mark(&shot, *pictures(&shot).last().ok_or("no card in the box")?)?)?;
        user.keys(&["enter"])?;
        let state = user.until("the sent message shows the card", |state| {
            state["box_preview"].is_null()
                && state["cards"].as_array().is_some_and(|cards| {
                    cards.len() == sent + 1 && cards.iter().all(|card| card == "A Made-up Example Site")
                })
        })?;
        say(&format!("sent cards: {}", state["cards"]));
        user.shot(&format!("2-sent-{theme}"))?;
        let shot = user.look()?;
        teams_size(close_mark(
            &shot,
            *pictures(&shot).last().ok_or("no sent card on the screen")?,
        )?)?;
        let body = posted(runtime, mock, "POST", words)?;
        let links: Value = serde_json::from_str(body["properties"]["links"].as_str().ok_or("no links")?)?;
        ensure(links == fixture["sent"]["on"], || format!("the post's links: {links}"))?;
    }
    Ok(())
}

/// The first `method` request whose body holds `words`, as the mock got it, waiting for it at most [`WAIT`].
fn posted(
    runtime: &tokio::runtime::Runtime,
    mock: &ChatServiceMock,
    method: &str,
    words: &str,
) -> SandboxResult<Value> {
    let start = Instant::now();
    loop {
        let found = runtime
            .block_on(mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() == method)
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .find(|body| body.contains(words));
        if let Some(body) = found {
            return Ok(serde_json::from_str(&body)?);
        }
        ensure(start.elapsed() < WAIT, || {
            format!("the {method} with {words:?} never reached the mock")
        })?;
        thread::sleep(POLL);
    }
}

fn card_count(state: &Value) -> usize {
    state["cards"].as_array().map_or(0, Vec::len)
}

fn ids(state: &Value, key: &str) -> Vec<String> {
    state[key]
        .as_array()
        .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The pixels of the made-up picture of the cards, as one box (left, top, right, bottom) for each card, from top to
/// bottom. The cards are one under another, so each run of rows with the picture's colour is one card.
fn pictures(shot: &image::RgbImage) -> Vec<(u32, u32, u32, u32)> {
    let mut found: Vec<(u32, u32, u32, u32)> = Vec::new();
    for y in 0..shot.height() {
        let row: Vec<u32> = (0..shot.width())
            .filter(|&x| shot.get_pixel(x, y).0 == [206, 66, 43])
            .collect();
        let (Some(&left), Some(&right)) = (row.first(), row.last()) else {
            continue;
        };
        match found.last_mut() {
            Some(last) if last.3 + 1 == y => {
                last.0 = last.0.min(left);
                last.2 = last.2.max(right);
                last.3 = y;
            }
            _ => found.push((left, y, right, y)),
        }
    }
    // the list clips a card at the bottom of the chat's header (y 96): its close mark can be out of sight
    found.retain(|&(left, top, right, bottom)| right - left > 60 && bottom - top > 60 && top > 100);
    found
}

/// The close mark of a card, as the screen shows it.
#[derive(Debug, Clone, Copy)]
struct Mark {
    /// Its centre.
    at: (u32, u32),
    /// The right edge of its card.
    right: u32,
    /// The width of its card.
    card: u32,
}

/// The close mark of the card whose picture is `picture`: the ink in the card's top band right of the title, ink
/// being the pixels far from the card's own colour, so that the search works in Teams Light and Teams Dark. The card
/// ends where its colour ends in the band; a card past the window's edge ends at the edge. The mark must be Teams'
/// × (about 13 px across) in the card's top right corner: else the ink is the end of the title.
fn close_mark(shot: &image::RgbImage, picture: (u32, u32, u32, u32)) -> SandboxResult<Mark> {
    let (left, top, right, _) = picture;
    let ground = shot.get_pixel(right + 6, top + 3).0;
    let far = |x: u32, y: u32| {
        shot.get_pixel(x, y)
            .0
            .iter()
            .zip(ground)
            .map(|(&a, b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
    };
    let end = (right + 6..shot.width())
        .find(|&x| far(x, top + 3) > 12)
        .unwrap_or(shot.width());
    let ink: Vec<(u32, u32)> = (top + 2..top + 30)
        .flat_map(|y| (right + 1..end).map(move |x| (x, y)))
        .filter(|&(x, y)| far(x, y) > 465)
        .collect();
    let edge = ink.iter().map(|&(x, _)| x).max().ok_or("no close mark on the card")?;
    let mark: Vec<&(u32, u32)> = ink.iter().filter(|&&(x, _)| x + 18 > edge).collect();
    let count = u32::try_from(mark.len())?;
    ensure(count > 0, || "no close mark on the card".to_owned())?;
    let across = edge - mark.iter().map(|&&(x, _)| x).min().unwrap_or(edge) + 1;
    let x = mark.iter().map(|&&(x, _)| x).sum::<u32>() / count;
    let y = mark.iter().map(|&&(_, y)| y).sum::<u32>() / count;
    let found = Mark {
        at: (x, y),
        right: end,
        card: end - left,
    };
    let seen = format!("{found:?}, the × {across} px across, its right edge at {edge}");
    say(&format!("close mark: {seen}"));
    ensure((11..=16).contains(&across) && (12..=24).contains(&(end - edge)), || {
        format!("no Teams × in the card's top right corner: {seen}")
    })?;
    Ok(found)
}

/// The mark on a card as wide as Teams draws it: 460 px.
fn teams_size(mark: Mark) -> SandboxResult<(u32, u32)> {
    ensure((455..=466).contains(&mark.card), || {
        format!("the card is about {} px wide", mark.card)
    })?;
    Ok(mark.at)
}

/// The user types a link, clicks the close mark of the box's card and sends: the post carries the preview turned off,
/// and the message shows no card.
fn box_close(
    user: &mut User<'_>,
    runtime: &tokio::runtime::Runtime,
    mock: &ChatServiceMock,
    fixture: &Value,
) -> SandboxResult {
    const WORDS: &str = "Made-up removed check";
    user.ask("theme light")?;
    let before = user.until("the box is empty", |state| state["box_preview"].is_null())?;
    let cards = card_count(&before);
    user.type_text(&format!("{WORDS} {SITE}"))?;
    user.keys(&["space"])?;
    user.until("the box shows the link's preview", |state| {
        state["box_preview"].as_str() == Some(SITE)
    })?;
    let shot = user.look()?;
    let in_box = *pictures(&shot).last().ok_or("no card in the box")?;
    ensure(in_box.1 > HEIGHT / 2, || {
        format!("the lowest card is not in the box: {in_box:?}")
    })?;
    let mark = teams_size(close_mark(&shot, in_box)?)?;
    user.click(mark)?;
    user.until("the box shows no card", |state| state["box_preview"].is_null())?;
    user.shot("3-box-removed-light")?;
    user.keys(&["enter"])?;
    let body = posted(runtime, mock, "POST", WORDS)?;
    let links: Value = serde_json::from_str(body["properties"]["links"].as_str().ok_or("no links")?)?;
    ensure(links == fixture["sent"]["removed"], || {
        format!("the post's links: {links}")
    })?;
    user.stays("the sent message shows no card", |state| {
        card_count(state) == cards && ids(state, "message_ids").len() > ids(&before, "message_ids").len()
    })?;
    user.shot("4-box-removed-sent-light")?;
    Ok(())
}

/// The user clicks the close mark of an own sent card: the links' `PUT` reaches the mock and the card goes away.
fn card_close(user: &mut User<'_>, runtime: &tokio::runtime::Runtime, mock: &ChatServiceMock) -> SandboxResult {
    let before = user.until("the sent cards", |state| card_count(state) == 2)?;
    let shot = user.look()?;
    let first = *pictures(&shot).first().ok_or("no sent card on the screen")?;
    let mark = teams_size(close_mark(&shot, first)?)?;
    user.click(mark)?;
    let after = user.stays("one card went away", |state| card_count(state) == 1)?;
    let gone: Vec<String> = ids(&before, "card_ids")
        .into_iter()
        .filter(|id| !ids(&after, "card_ids").contains(id))
        .collect();
    let [removed] = gone.as_slice() else {
        return Err(format!("not one card went away: {before} {after}").into());
    };
    ensure(ids(&after, "message_ids").contains(removed), || {
        format!("the message {removed} went away with its card: {after}")
    })?;
    let put = runtime.block_on(mock.received_requests()).into_iter().find(|request| {
        request.method.as_str() == "PUT"
            && request.url.path().ends_with(&format!("/messages/{removed}/properties"))
            && request.url.query().is_some_and(|query| query.contains("name=links"))
    });
    let put = put.ok_or("the links' PUT never reached the mock")?;
    let body: Value = serde_json::from_slice(&put.body)?;
    let links: Value = serde_json::from_str(body["links"].as_str().ok_or("no links in the PUT")?)?;
    ensure(links[0]["previewenabled"] == false, || {
        format!("the PUT's links: {links}")
    })?;
    say(&format!("removed the card of {removed}"));
    user.shot("5-card-removed-light")?;
    user.removed = Some(removed.clone());
    Ok(())
}

/// After a restart on the same store, the message whose card the user took off still shows none.
fn after_restart(user: &mut User<'_>, removed: &str) -> SandboxResult {
    user.ask("theme light")?;
    user.ask("open")?;
    let state = user.stays("the removed card stays away", |state| {
        ids(state, "message_ids").iter().any(|id| id == removed)
            && card_count(state) == 1
            && !ids(state, "card_ids").iter().any(|id| id == removed)
    })?;
    say(&format!("after the restart: {state}"));
    user.shot("6-restart-light")?;
    user.ask("theme dark")?;
    user.shot("6-restart-dark")?;
    Ok(())
}

/// The message's Edit action on the newest own card: the box shows the card, the edit carries the preview on and the
/// message keeps its card. Up in the empty box does not reach it: the mock dates its own messages after the new posts.
fn edit(user: &mut User<'_>, runtime: &tokio::runtime::Runtime, mock: &ChatServiceMock) -> SandboxResult {
    const WORDS: &str = "made-up edit";
    user.ask("theme light")?;
    let before = user.until("the box is empty", |state| {
        state["box_preview"].is_null() && state["focused"] == true
    })?;
    let message = ids(&before, "card_ids").pop().ok_or("no sent card to edit")?;
    user.ask(&format!("edit {message}"))?;
    user.until("the edit shows the message's card", |state| {
        state["box_preview"].as_str() == Some(SITE)
    })?;
    user.shot("7-edit-light")?;
    let shot = user.look()?;
    let in_box = *pictures(&shot).last().ok_or("no card in the box")?;
    ensure(in_box.1 > HEIGHT / 2, || {
        format!("the lowest card is not in the box: {in_box:?}")
    })?;
    teams_size(close_mark(&shot, in_box)?)?;
    user.keys(&["ctrl+End"])?;
    user.type_text(&format!(" {WORDS}"))?;
    user.keys(&["enter"])?;
    let body = posted(runtime, mock, "PUT", WORDS)?;
    let links: Value = serde_json::from_str(body["properties"]["links"].as_str().ok_or("no links in the edit")?)?;
    ensure(
        links[0]["url"].as_str().is_some_and(|url| url.starts_with(SITE)) && links[0]["previewenabled"] == true,
        || format!("the edit's links: {links}"),
    )?;
    user.stays("the edited message keeps its card", |state| {
        state["box_preview"].is_null() && card_count(state) == card_count(&before)
    })?;
    user.shot("7-edited-light")?;
    Ok(())
}

/// In a window [`NARROW`] px wide, the box's card and the sent card, with their close marks, stay in the window.
fn narrow(user: &mut User<'_>, runtime: &tokio::runtime::Runtime, mock: &ChatServiceMock) -> SandboxResult {
    const WORDS: &str = "Made-up narrow check";
    user.ask("theme light")?;
    user.ask("open")?;
    user.until("the a-b chat and its box", |state| {
        state["chat"] == AB_CHAT && state["focused"] == true
    })?;
    user.type_text(&format!("{WORDS} {SITE}"))?;
    user.keys(&["space"])?;
    // The new sandbox loads the history late; the wide run's cards in it mark it loaded.
    let before = user.until("the box shows the link's preview over the history", |state| {
        state["box_preview"].as_str() == Some(SITE) && card_count(state) > 0
    })?;
    user.shot("8-narrow-box-light")?;
    let shot = user.look()?;
    let in_box = *pictures(&shot).last().ok_or("no card in the box")?;
    ensure(in_box.1 > HEIGHT / 2, || {
        format!("the lowest card is not in the box: {in_box:?}")
    })?;
    in_window(&shot, close_mark(&shot, in_box)?)?;
    user.keys(&["enter"])?;
    posted(runtime, mock, "POST", WORDS)?;
    let after = user.until("the sent message shows its card", |state| {
        state["box_preview"].is_null() && card_count(state) == card_count(&before) + 1
    })?;
    let new: Vec<String> = ids(&after, "message_ids")
        .into_iter()
        .filter(|id| !ids(&before, "message_ids").contains(id))
        .collect();
    ensure(
        matches!(new.as_slice(), [id] if ids(&after, "card_ids").contains(id)),
        || format!("the new message has no card: {before} {after}"),
    )?;
    for theme in ["light", "dark"] {
        user.ask(&format!("theme {theme}"))?;
        user.shot(&format!("8-narrow-sent-{theme}"))?;
        let shot = user.look()?;
        in_window(
            &shot,
            close_mark(&shot, *pictures(&shot).last().ok_or("no sent card on the screen")?)?,
        )?;
    }
    Ok(())
}

/// The card's right edge, with its close mark, is in the window.
fn in_window(shot: &image::RgbImage, mark: Mark) -> SandboxResult {
    ensure(mark.right < shot.width(), || {
        format!("the card leaves the window: {mark:?}")
    })
}

/// Waits until a's app read the card's picture from the gateway's thumbnail, at most [`WAIT`].
fn picture_read(runtime: &tokio::runtime::Runtime, mock: &ChatServiceMock) -> SandboxResult {
    let start = Instant::now();
    loop {
        let read = runtime.block_on(mock.received_requests()).iter().any(|request| {
            request.url.path() == "/urlp/v1/url/image/Thumbnail" && request.url.as_str().contains("made-up-social")
        });
        if read {
            return Ok(());
        }
        ensure(start.elapsed() < WAIT, || {
            "the card's picture was not read from the gateway".to_owned()
        })?;
        thread::sleep(POLL);
    }
}

mod child {
    //! The child: the real app (`ngteams::app::launch`) in the sandbox, with mock account a on the parent's mock chat
    //! service, async gateway and Trouter. It answers the parent's questions through a file in the sandbox dir
    //! (`<n> <verb>`; the answer is `re <n> <answer>` on stdout): the state, open the a-b chat, edit a message, a theme, quit.

    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;
    use std::{fs, future};

    use gpui::{App, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
    use ngteams::accounts::Runner;
    use ngteams::app::{self, Launch};
    use ngteams::secrets::AppSecrets;
    use ngteams::setup::Setup;
    use serde_json::{Value, json};
    use teams_auth::secrets::Secret;
    use teams_auth::session::{AccessToken, Renewal};
    use teams_auth::token::TokenError;
    use teams_core::engine::{self, EngineHandle, EngineOptions, Parts, Push};
    use teams_core::{CallFloor, Outbox};
    use teams_mock::{AB_CHAT, AMS_BASE, CHAT_BASE, CSA_BASE, LAB_A};
    use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
    use teams_store::Store;
    use teams_trouter::{Options, Trouter, TrouterCredentials};
    use teams_ui::desktop::Desktop;
    use teams_ui::shell::Shell;
    use teams_ui::view::Root;
    use teams_ui::window::KitRoot;
    use tokio::sync::broadcast;
    use ui_sandbox::SandboxResult;

    use super::{say, support};

    pub const CHILD_ENV: &str = "QA1209_CHILD";
    pub const ROOT_ENV: &str = "QA1209_ROOT";
    pub const ORIGIN_ENV: &str = "QA1209_ORIGIN";
    pub const TROUTER_ENV: &str = "QA1209_TROUTER";
    pub const TOKEN_ENV: &str = "QA1209_TOKEN_A";
    pub const ASK: &str = "qa1209-ask";

    fn env(name: &str) -> SandboxResult<String> {
        Ok(std::env::var(name).map_err(|_| format!("{name} is not set"))?)
    }

    pub fn child() -> SandboxResult {
        ngteams::read_only::window_allowed_here()?;
        let root = PathBuf::from(env(ROOT_ENV)?);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let first = support::started(support::Alias::A, engine(&runtime, &root)?)?;
        let runner = Runner {
            setup: Setup::new(ngteams::accounts_file::PersonalPaths::new(
                root.join("ngteams-config"),
                root.join("ngteams-data"),
            ))?
            .with_secrets(AppSecrets::in_memory()),
            floor: CallFloor::new(),
            devices: None,
        };
        let outcome = run_app(&root, runner, first);
        drop(runtime);
        outcome
    }

    fn run_app(
        root: &Path,
        runner: Runner,
        first: ngteams::accounts::Started<teams_auth::secrets::MemorySecretStore>,
    ) -> SandboxResult {
        let settings = teams_ui::SettingsFile::new(root.join("ui").join("settings.toml"));
        let failed = Arc::new(Mutex::new(None));
        let failed_in_app = Arc::clone(&failed);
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
                    let _ = launched.window.update(cx, |_, window, _| {
                        after_frames(window, 3, |_, _| say("ready"));
                    });
                    answer(launched.window, launched.desktop, cx);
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
        say("quit");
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

    fn shell_of(kit: &KitRoot, cx: &App) -> Option<Entity<Shell>> {
        kit.view()
            .clone()
            .downcast::<Root>()
            .ok()?
            .read(cx)
            .shell_in(cx)
            .cloned()
    }

    fn answer(window: WindowHandle<KitRoot>, desktop: Entity<Desktop>, cx: &mut App) {
        let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
            say("no sandbox dir");
            return;
        };
        let ask = PathBuf::from(dir).join(ASK);
        cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(Duration::from_millis(20)).await;
                let Ok(question) = fs::read_to_string(&ask) else {
                    continue;
                };
                let _ = fs::remove_file(&ask);
                let (seq, verb) = question.split_once(' ').unwrap_or((question.as_str(), ""));
                if verb == "quit" {
                    say(&format!("re {seq} ok"));
                    cx.update(|cx| desktop.update(cx, Desktop::quit));
                    continue;
                }
                let reply = window
                    .update(cx, |kit, window, cx| on_window(kit, &desktop, verb, window, cx))
                    .unwrap_or_else(|_| "no window".to_owned());
                say(&format!("re {seq} {reply}"));
            }
        })
        .detach();
    }

    fn on_window(kit: &KitRoot, desktop: &Entity<Desktop>, verb: &str, window: &mut Window, cx: &mut App) -> String {
        let (head, rest) = verb.split_once(' ').unwrap_or((verb, ""));
        let Some(shell) = shell_of(kit, cx) else {
            return "no shell".to_owned();
        };
        match head {
            "state" => state_of(&shell, window, cx).to_string(),
            "open" => {
                shell.update(cx, |shell, cx| shell.open_chat(AB_CHAT.to_owned(), window, cx));
                if let Some(chat) = shell.read(cx).chat().cloned() {
                    let compose = chat.read(cx).compose().clone();
                    compose.update(cx, |compose, cx| compose.focus(window, cx));
                }
                "ok".to_owned()
            }
            "edit" => {
                if let Some(chat) = shell.read(cx).chat().cloned() {
                    chat.update(cx, |chat, cx| {
                        chat.act(teams_ui::chat_view::MessageAction::Edit, rest, window, cx);
                    });
                }
                "ok".to_owned()
            }
            "theme" => {
                let key = if rest == "dark" {
                    teams_ui::theme::DARK_KEY
                } else {
                    teams_ui::theme::LIGHT_KEY
                };
                let model = desktop.read(cx).settings().clone();
                model.update(cx, |model, cx| {
                    model.change(
                        move |settings| {
                            settings.appearance.follow_system = false;
                            settings.appearance.theme = key;
                        },
                        cx,
                    );
                });
                "ok".to_owned()
            }
            other => format!("unknown {other}"),
        }
    }

    /// The open chat, whether its box has the keys, the preview its box shows, and the titles of its messages' cards.
    fn state_of(shell: &Entity<Shell>, window: &Window, cx: &App) -> Value {
        let Some(chat) = shell.read(cx).chat() else {
            return json!({"chat": null});
        };
        let chat = chat.read(cx);
        let compose = chat.compose().read(cx);
        let preview = compose.shown_link_preview();
        let cards: Vec<String> = chat
            .message_items()
            .flat_map(|item| item.links.iter().map(|card| card.title.clone()))
            .collect();
        let card_ids: Vec<&str> = chat
            .message_items()
            .filter(|item| !item.links.is_empty())
            .map(|item| item.id.as_str())
            .collect();
        let message_ids: Vec<&str> = chat.message_items().map(|item| item.id.as_str()).collect();
        json!({
            "chat": chat.conversation(),
            "focused": compose.focused(window, cx),
            "box_preview": preview.map(|preview| preview.url.clone()),
            "box_title": preview.map(|preview| preview.title.trim().to_owned()),
            "cards": cards,
            "card_ids": card_ids,
            "message_ids": message_ids,
        })
    }

    fn engine(runtime: &tokio::runtime::Runtime, root: &Path) -> SandboxResult<EngineHandle> {
        let _entered = runtime.enter();
        let tokens = Arc::new(Tokens {
            token: env(TOKEN_ENV)?,
            renewals: broadcast::channel(4).0,
        });
        let origin = env(ORIGIN_ENV)?;
        let http = || -> SandboxResult<HttpTransport<Tokens>> {
            Ok(HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)?.with_ams(AMS_BASE)?)
        };
        let transport = Arc::new(http()?);
        let trouter = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), &env(TROUTER_ENV)?)?
            .with_options(Options {
                backoff_base: Duration::from_millis(50),
                backoff_cap: Duration::from_millis(50),
                backoff_jitter_percent: 0,
                ..Options::default()
            });
        let store = root.join("store").join("a.sqlite");
        if let Some(dir) = store.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(engine::start(Parts {
            calls: None,
            store: Store::open(&store)?,
            client: Arc::new(Client::new(http()?.with_csa(CSA_BASE)?)),
            outbox: Outbox::new(transport, Author::new(Mri::new(LAB_A), "bot-a".to_owned())),
            push: Some(Push::new(trouter)),
            options: EngineOptions::default(),
            known_names: Vec::new(),
        })?)
    }

    /// a's mock token, for the transport and the push channel alike; it never runs out in a test.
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
}
