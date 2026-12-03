//! QA of task 1046 in the UI sandbox: "`ngteams <chat or channel link>` shows the window and says that the link did
//! not open". The real app runs mock account a as a child in the sandbox ([`child`]) and serves its control socket.
//! The parent is the second launch: it hands each link to the app as `ngteams <link>` does (`ngteams::handoff`), and
//! reads from the child what the window shows.
//!
//! - The app started with a group chat's link opens that chat once it runs.
//! - A 1:1 chat's link opens that chat. A message's link in it (the `msteams:` form) opens the chat at the message,
//!   an older one than the chat's first page shows.
//! - A channel's link opens the channel. A post's link opens the channel at the post. A reply's opens its thread.
//! - A chat's link and a channel's link that the account does not see: the launch fails with Teams' words, and the
//!   window shows them in a dialog, in Teams Light and Dark. Enter closes the dialog, and what was shown stays.
//! - The `msteams://teams.microsoft.com/l/…` form opens its chat. Two links handed one right after the other end
//!   on the second. A malformed link only shows the window. A link of a tenant that no account has fails, and the
//!   window says so in the dialog, in Teams Light and Dark.
//!
//! - Round 2: the same links given to `ngteamsctl open-link` ([`ctl`]).
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1046-*.png`; `QA_OL_EVIDENCE` names a
//! directory that gets a copy of each and the notes. Without weston 15, niri or `dbus-daemon` it says so and passes,
//! unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use ngteams::handoff::{self, HandOff};
use serde_json::Value;
use teams_ctl::protocol::Request;
use teams_mock::{AB_CHAT, ABC_CHAT, ChatServiceMock, LAB_B, TEAM_CHANNEL, TENANT};
use ui_sandbox::input::VirtualInput;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_open_links_child.rs"]
mod child;
#[path = "qa_open_links_ctl.rs"]
mod ctl;

const EVIDENCE_ENV: &str = "QA_OL_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const STEP: Duration = Duration::from_millis(250);
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
/// b's lines in the 1:1 chat: more than the chat view's first page, so the linked one is read back to.
const B_LINES: usize = 80;
/// The linked line among them.
const LINKED: usize = 3;
/// The channel's post whose replies the fixture holds, and a reply in it (`channel-messages.json`).
const POST: &str = "1760000300000";
const REPLY: &str = "1760000300200";
/// Chats and a channel that a is not in.
const OTHER_CHAT: &str = "19:5ynthet1cn0tamember000000000000@thread.v2";
const OTHER_CHANNEL: &str = "19:Synthetic_NotAMember-000000000000000001@thread.tacv2";

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_open_links_window: {error}");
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

/// A thread's id as a link's segment, as Copy link writes it.
fn encoded(id: &str) -> String {
    id.replace(':', "%3A").replace('@', "%40")
}

fn chat_link(chat: &str) -> String {
    format!(
        "https://teams.cloud.microsoft/l/chat/{}/conversations?context=%7B%22contextType%22%3A%22chat%22%7D",
        encoded(chat)
    )
}

fn channel_link(channel: &str) -> String {
    format!(
        "https://teams.cloud.microsoft/l/channel/{}/Made%20up?groupId=00000000-0000-4000-8000-0000000000e1&tenantId={TENANT}",
        encoded(channel)
    )
}

fn post_link(message: &str, post: &str) -> String {
    format!(
        "https://teams.cloud.microsoft/l/message/{TEAM_CHANNEL}/{message}?tenantId={TENANT}&groupId=00000000-0000-4000-8000-0000000000e1&parentMessageId={post}&teamName=Made%20up&channelName=Made%20up&createdTime={message}"
    )
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        width: WIDTH,
        height: HEIGHT,
        niri_extra: NIRI_FULL_WINDOW,
        fill_output: true,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_open_links_window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let linked = seed(&mock)?;
    let root = tempfile::tempdir()?;
    let socket = root.path().join("run").join("ctl.sock");
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (
            child::TOKEN_ENV.to_owned(),
            mock.token(teams_mock::LAB_A).ok_or("the mock's token")?,
        ),
        (child::SOCKET_ENV.to_owned(), socket.to_string_lossy().into_owned()),
        (child::LINK_ENV.to_owned(), chat_link(ABC_CHAT)),
    ];
    let mut user = User::start(&sandbox, root.path(), &env, socket)?;
    let outcome = flows(&mut user, &linked);
    user.finish(outcome)?;
    drop(trouter);
    say("qa_open_links_window: ok");
    Ok(())
}

/// b's made-up lines in the 1:1 chat; the id of the one a link names.
fn seed(mock: &ChatServiceMock) -> SandboxResult<String> {
    let mut linked = None;
    for at in 0..B_LINES {
        let id = mock
            .post_as(LAB_B, AB_CHAT, &format!("<p>Made-up line {at}</p>"))
            .ok_or("the mock refused b's message")?;
        if at == LINKED {
            linked = Some(id);
        }
    }
    Ok(linked.ok_or("no linked line")?)
}

// --- the user ---

/// The user at the app in the sandbox, and the second launch that hands it links.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    input: VirtualInput,
    socket: PathBuf,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, env: &[(String, String)], socket: PathBuf) -> SandboxResult<Self> {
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
            socket,
            asked: 0,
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

    /// `url` handed to the app as a second `ngteams <url>` hands it.
    fn hand(&self, url: &str) -> HandOff {
        handoff::hand_off(
            &self.socket,
            Request::OpenLink { url: url.to_owned() },
            handoff::TIMEOUTS,
        )
    }

    /// `url` handed until the app opens it (its first sync may still run), at most [`WAIT`].
    fn opens(&self, url: &str) -> SandboxResult {
        let start = Instant::now();
        loop {
            let handed = self.hand(url);
            if handed == (HandOff::Done { note: None }) {
                return Ok(());
            }
            if start.elapsed() > WAIT {
                return Err(format!("{url}: not opened: {handed:?}").into());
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

    /// A screenshot as `qa1046-<name>.png`, under `target/ui-shots/` and the evidence dir's `shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.input.move_to(30, HEIGHT - 60)?;
        thread::sleep(SETTLE);
        let file = format!("qa1046-{name}.png");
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
}

impl Drop for User<'_> {
    fn drop(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.fail(&"dropped");
        }
    }
}

// --- the flows ---

fn flows(user: &mut User<'_>, linked: &str) -> SandboxResult {
    let state = user.until("the link the app started with opened", |state| {
        state["chat"] == ABC_CHAT
    })?;
    note(&format!("started with the group chat's link: main {}", state["main"]));
    user.shot("1-started-with-group-chat")?;
    chats(user, linked)?;
    channel(user)?;
    not_seen(user)?;
    forms_and_bad_input(user)?;
    ctl::flows(user, linked)
}

fn chats(user: &mut User<'_>, linked: &str) -> SandboxResult {
    user.opens(&chat_link(AB_CHAT))?;
    user.until("the 1:1 chat's link opened it", |state| state["chat"] == AB_CHAT)?;
    user.shot("2-one-to-one-chat")?;
    let link = format!("msteams:/l/message/{AB_CHAT}/{linked}?context=%7B%22contextType%22%3A%22chat%22%7D");
    user.opens(&chat_link(ABC_CHAT))?;
    user.opens(&link)?;
    let state = user.until("the message's link selected it", |state| {
        state["chat"] == AB_CHAT && state["selected"] == linked
    })?;
    note(&format!(
        "message link: chat {}, selected {}",
        state["chat"], state["selected"]
    ));
    user.shot("3-message-in-chat")?;
    Ok(())
}

fn channel(user: &mut User<'_>) -> SandboxResult {
    user.opens(&channel_link(TEAM_CHANNEL))?;
    user.until("the channel's link opened it", |state| {
        state["channel"]["id"] == TEAM_CHANNEL && state["main"].as_str().is_some_and(|main| main.starts_with("Channel"))
    })?;
    user.shot("4-channel")?;
    user.opens(&post_link(POST, POST))?;
    let state = user.until("the post's link opened the channel", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
    })?;
    note(&format!("post link: thread {}", state["channel"]["thread"]));
    let state = user.until("the post shows selected, the newest in view", |state| {
        state["channel"]["posts_selected"] == POST
            && state["channel"]["posts_pill"] == false
            && state["channel"]["posts_pill_drawn"] == false
    })?;
    ensure(state["channel"]["thread"].is_null(), || {
        format!("a thread opened: {state}")
    })?;
    user.shot("5-post")?;
    let state = user.state()?;
    note(&format!(
        "post link, after the shot: pill {}, drawn {}",
        state["channel"]["posts_pill"], state["channel"]["posts_pill_drawn"]
    ));
    ensure(state["channel"]["posts_pill_drawn"] == false, || {
        format!("the post link drew \"Jump to newest\": {state}")
    })?;
    user.opens(&post_link(REPLY, POST))?;
    user.until("the reply's link opened its thread at the reply", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
            && state["channel"]["thread"] == POST
            && state["channel"]["thread_selected"] == REPLY
            && state["channel"]["thread_pill"] == false
            && state["channel"]["thread_pill_drawn"] == false
    })?;
    user.shot("6-reply-in-thread")?;
    Ok(())
}

fn not_seen(user: &mut User<'_>) -> SandboxResult {
    for (link, words, name, theme) in [
        (
            chat_link(OTHER_CHAT),
            "in a chat you're not in",
            "7-not-in-chat-light",
            "light",
        ),
        (
            channel_link(OTHER_CHANNEL),
            "in a team you're not in",
            "8-not-in-channel-dark",
            "dark",
        ),
    ] {
        user.ask(&format!("theme {theme}"))?;
        let HandOff::Failed(why) = user.hand(&link) else {
            return Err(format!("{link}: opened").into());
        };
        note(&format!("not seen: the launch says {why:?}"));
        ensure(why.contains(words), || format!("{why}: not Teams' words"))?;
        let state = user.until("the window's notice", |state| {
            state["notice"].as_str().is_some_and(|notice| notice.contains(words))
        })?;
        ensure(state["channel"]["thread"] == POST, || {
            format!("what was shown changed: {state}")
        })?;
        user.shot(name)?;
        user.keys(&["enter"])?;
        user.until("Enter closed the notice", |state| state["notice"].is_null())?;
    }
    user.ask("theme light")?;
    Ok(())
}

/// A tenant that no account here has.
const OTHER_TENANT: &str = "00000000-0000-4000-8000-0000000000f9";

fn forms_and_bad_input(user: &mut User<'_>) -> SandboxResult {
    let slashes = format!("msteams://teams.microsoft.com/l/chat/{}/0", encoded(AB_CHAT));
    user.opens(&slashes)?;
    // after the message link of the same chat: at the newest, nothing selected
    user.until("the msteams:// link opened its chat at the newest", |state| {
        state["chat"] == AB_CHAT
            && state["selected"].is_null()
            && state["pill"] == false
            && state["pill_drawn"] == false
    })?;
    user.shot("9-msteams-slashes-chat")?;
    let first = user.hand(&chat_link(ABC_CHAT));
    let second = user.hand(&channel_link(TEAM_CHANNEL));
    note(&format!("back to back: {first:?}, then {second:?}"));
    ensure(
        first == HandOff::Done { note: None } && second == HandOff::Done { note: None },
        || format!("back to back: {first:?}, {second:?}"),
    )?;
    // after the reply link of the same channel: no thread, the newest posts, nothing selected
    user.until("the second link of two won", |state| {
        state["channel"]["id"] == TEAM_CHANNEL
            && state["main"].as_str().is_some_and(|main| main.starts_with("Channel"))
            && state["channel"]["thread"].is_null()
            && state["channel"]["posts_selected"].is_null()
            && state["channel"]["posts_pill"] == false
            && state["channel"]["posts_pill_drawn"] == false
    })?;
    user.shot("10-back-to-back")?;
    let malformed = format!("https://teams.microsoft.com/l/message/{AB_CHAT}/not-a-message-id");
    let handed = user.hand(&malformed);
    note(&format!("malformed link: {handed:?}"));
    let HandOff::Done { note: Some(said) } = handed else {
        return Err(format!("malformed link: {handed:?}").into());
    };
    ensure(said.contains("window is shown"), || format!("malformed link: {said}"))?;
    let state = user.state()?;
    ensure(
        state["channel"]["id"] == TEAM_CHANNEL && state["notice"].is_null(),
        || format!("a malformed link changed the window: {state}"),
    )?;
    user.shot("11-malformed")?;
    other_tenant(user)
}

fn other_tenant(user: &mut User<'_>) -> SandboxResult {
    let link = channel_link(TEAM_CHANNEL).replace(TENANT, OTHER_TENANT);
    for theme in ["light", "dark"] {
        user.ask(&format!("theme {theme}"))?;
        let HandOff::Failed(why) = user.hand(&link) else {
            return Err(format!("{link}: opened in an account of another tenant").into());
        };
        note(&format!("other tenant: the launch says {why:?}"));
        ensure(why.contains(teams_ui::link_notice::NOT_SIGNED_IN), || {
            format!("{why}: unclear")
        })?;
        let state = user.until("the window's notice", |state| {
            state["notice"]
                .as_str()
                .is_some_and(|notice| notice.contains(teams_ui::link_notice::NOT_SIGNED_IN))
        })?;
        ensure(state["channel"]["id"] == TEAM_CHANNEL, || {
            format!("what was shown changed: {state}")
        })?;
        user.shot(&format!("12-other-tenant-{theme}"))?;
        user.keys(&["enter"])?;
        user.until("Enter closed the notice", |state| state["notice"].is_null())?;
    }
    user.ask("theme light")?;
    Ok(())
}
