//! QA of task 1188, rounds 1 and 2: the cases of a sent message's status that the `qa1188_*` checks of
//! [`super::qa1188`] do not drive, as a user sends each one. A check that holds a file's share starts the app again on
//! the mock's front, where the share's grant (`/driveItem/invite`) waits.
//!
//! - **Several files**: the message shows at once with both cards while the files are shared, then sent once.
//! - **A slow share**: the message stays in the chat, sending, for the whole share; nothing is posted until it ends.
//! - **A failed share**: the message shows failed and posts nothing; "Send again" shares the file again and posts once.
//! - **A close while the share waits**: the share stops and the app closes at once; after the restart the message
//!   shows failed and unsent, and goes only after "Send again", once.
//! - **A close while the share waits, a later text sent to the same chat**: the later text does not go before the
//!   stopped message; after the restart both show failed and unsent, and each goes only after "Send again", in order.
//! - **The app killed while the share waits**: after the restart the message is still there, failed and not sent; it
//!   goes only after "Send again", once.
//! - **A reply** in a chat, **a channel's post** and **a channel's reply**: each shows at once, then once.
//! - **A group chat**: seen only after every other person read it ("Seen by everyone").
//! - **Read receipts off**: the other person reads it, and the message stays sent; on again, it shows seen.

use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

use gpui::{App, Entity, Window};
use serde_json::{Value, json};
use teams_mock::{AB_CHAT, ABC_CHAT, LAB_B, LAB_C, PostTwist};
use teams_ui::chat_view::{Body, ChatView};
use teams_ui::shell::{Main, Shell};
use ui_sandbox::SandboxResult;

use super::{SETTLE, User, WAIT, ensure, launch_on, say, text_line, unnumbered};

/// How late the mock answers a post: long enough for the shots of the sending state.
const SLOW: Duration = Duration::from_secs(8);
/// The longest time from Enter to the frame that draws the post, by the app's clock.
const AT_ONCE: Duration = Duration::from_secs(2);
/// How long a check holds a file's share: longer than the time the user saw the message gone.
const SHARE_HELD: Duration = Duration::from_secs(15);
/// The longest wait for "Seen": the view reads the horizons again every 10 s.
const SEEN_WAIT: Duration = Duration::from_secs(40);
/// How long "Seen" must not come: past two reads of the horizons.
const NOT_SEEN: Duration = Duration::from_secs(25);
/// How soon the app must close after the close request while a share is held.
const CLOSE_AT_ONCE: Duration = Duration::from_secs(5);
/// How long a post left by an earlier run must stay unsent.
const NOT_RESENT: Duration = Duration::from_secs(8);
/// Where the newest own message's status mark is in the window, when that message is one line.
const NEWEST_MARK: (u32, u32) = (1244, 697);

pub(super) const CHECKS: [super::Check; 11] = [
    ("qa1188_several_files", several_files),
    ("qa1188_slow_share", slow_share),
    ("qa1188_failed_share", failed_share),
    ("qa1188_close_during_share", close_during_share),
    ("qa1188_close_keeps_order", close_keeps_order),
    ("qa1188_killed_during_share", killed_during_share),
    ("qa1188_reply", reply),
    ("qa1188_channel_post", channel_post),
    ("qa1188_channel_reply", channel_reply),
    ("qa1188_group_seen", group_seen),
    ("qa1188_receipts_off", receipts_off),
];

// --- the child's side ---

/// How long a watch of an Enter looks for its post before it gives up.
const WATCHED: Duration = Duration::from_secs(30);

/// The last Enter in the app, by the app's clock: the posts on their way the shown views held as it came, whether a
/// frame held one more, and how long after the Enter the frame after that one began, the post drawn. Also each
/// thread's CPU wait at the Enter, so a loaded host's delay doesn't count.
struct Enter {
    at: Instant,
    waited: HashMap<String, u64>,
    before: usize,
    held: bool,
    drawn: Option<(Duration, Duration)>,
}

/// The time each thread on the way from an Enter to its frame (the app's main thread and the engine's `teams-core`
/// threads) waited for a CPU so far, in ns, by tid: the second field of its `schedstat`. Empty without schedstats,
/// so the check is then not made looser.
fn cpu_waits() -> HashMap<String, u64> {
    let main = std::process::id().to_string();
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return HashMap::new();
    };
    tasks
        .flatten()
        .filter_map(|task| {
            let tid = task.file_name().into_string().ok()?;
            let on_the_way = tid == main
                || std::fs::read_to_string(task.path().join("comm")).is_ok_and(|name| name.trim() == "teams-core");
            let stat = std::fs::read_to_string(task.path().join("schedstat"))
                .ok()
                .filter(|_| on_the_way)?;
            Some((tid, stat.split_whitespace().nth(1)?.parse::<u64>().ok()?))
        })
        .collect()
}

/// The longest CPU wait of one thread since `then`: the threads' waits can overlap in time, so their sum can be
/// longer than the delay they made.
fn cpu_waited_since(then: &HashMap<String, u64>) -> Duration {
    let longest = cpu_waits()
        .iter()
        .map(|(tid, now)| now.saturating_sub(then.get(tid).copied().unwrap_or(0)))
        .max()
        .unwrap_or(0);
    Duration::from_nanos(longest)
}

static ENTER: std::sync::Mutex<Option<Enter>> = std::sync::Mutex::new(None);

fn last_enter() -> std::sync::MutexGuard<'static, Option<Enter>> {
    ENTER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Watches each Enter for the frame that draws its post: the "at once" checks measure in the app's own clock, so a
/// loaded host's delays in the input and in the parent's polls don't count.
pub(super) fn watch_enter(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        if event.keystroke.key != "enter" {
            return;
        }
        let before = shell_of(window, cx).map_or(0, |shell| on_their_way(&shell, cx));
        *last_enter() = Some(Enter {
            at: Instant::now(),
            waited: cpu_waits(),
            before,
            held: false,
            drawn: None,
        });
        window.on_next_frame(after_enter);
    })
    .detach();
}

/// Each frame after an Enter, before it draws: once a frame held one more post on its way, this one began after it
/// was drawn.
fn after_enter(window: &mut Window, cx: &mut App) {
    let held = {
        let mut enter = last_enter();
        let Some(enter) = enter.as_mut().filter(|enter| enter.drawn.is_none()) else {
            return;
        };
        if enter.held {
            let waited = cpu_waited_since(&enter.waited);
            enter.drawn = Some((enter.at.elapsed(), waited));
            return;
        }
        if enter.at.elapsed() > WATCHED {
            return;
        }
        enter.before
    };
    let more = shell_of(window, cx).is_some_and(|shell| on_their_way(&shell, cx) > held);
    if let Some(enter) = last_enter().as_mut() {
        enter.held = more;
    }
    window.on_next_frame(after_enter);
}

/// How long after the last Enter a frame drew its post, and how long of that its threads waited for a CPU, in ms;
/// `null` before a frame drew it.
pub(super) fn enter_drawn_ms() -> Value {
    last_enter().as_ref().and_then(|enter| enter.drawn).map_or(
        Value::Null,
        |(drawn, waited)| json!({ "drawn": drawn.as_millis(), "cpu_waited": waited.as_millis() }),
    )
}

fn shell_of(window: &Window, cx: &App) -> Option<Entity<Shell>> {
    let kit = window.root::<teams_ui::window::KitRoot>()??;
    let root = kit.read(cx).view().clone().downcast::<teams_ui::view::Root>().ok()?;
    root.read(cx).shell_in(cx).cloned()
}

/// The posts on their way in the shown chat, or in the shown channel's posts and reply.
fn on_their_way(shell: &Entity<Shell>, cx: &App) -> usize {
    let shell = shell.read(cx);
    let count = |view: &Entity<ChatView>| view.read(cx).pending_items().count();
    let chat = shell
        .chat()
        .filter(|_| matches!(shell.main(), Main::Chat(_)))
        .map_or(0, count);
    let channel = shell
        .channel()
        .filter(|_| matches!(shell.main(), Main::Channel(_)))
        .map_or(0, |channel| {
            let channel = channel.read(cx);
            count(channel.posts()) + channel.thread().map_or(0, |(_, thread)| count(thread))
        });
    chat + channel
}

/// The status of the newest own message in `view`, and its posts on their way and their files.
pub(super) fn send_state(view: &Entity<ChatView>, cx: &App) -> Value {
    let view = view.read(cx);
    let status = view
        .own_status(cx)
        .map(|(id, status)| json!({"id": id, "status": status.name()}));
    json!({
        "status": status,
        "pending": view.pending_items().count(),
        "pending_files": view.pending_items().map(|pending| pending.files.len()).sum::<usize>(),
        "rows": pending_rows(view),
    })
}

/// The status of each post on `view`'s way, by `pending-<row>`: `{"status", "state"}`, as the view and its label
/// name them.
pub(super) fn pending_rows(view: &ChatView) -> Value {
    view.pending_items()
        .map(|pending| {
            let state = pending.note.state;
            let status = teams_ui::chat_view::SendStatus::of_row(state).name();
            (
                format!("pending-{}", pending.note.row),
                json!({"status": status, "state": state.name()}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The send states of the shown channel's posts and of its open reply, as [`send_state`] gives them.
pub(super) fn channel_send(shell: &Shell, cx: &App) -> (Option<Value>, Option<Value>) {
    let channel = shell.channel().filter(|_| matches!(shell.main(), Main::Channel(_)));
    let post = channel.map(|channel| send_state(channel.read(cx).posts(), cx));
    let thread = channel.and_then(|channel| channel.read(cx).thread().map(|(_, thread)| send_state(thread, cx)));
    (post, thread)
}

/// The verbs of these checks: `receipts on|off`, `copies <text>`; `None` for another verb.
pub(super) fn on_shell(shell: &Entity<Shell>, verb: &str, cx: &mut App) -> Option<String> {
    if let Some(on) = verb.strip_prefix("receipts ") {
        let on = on == "on";
        super::change_settings(shell, cx, |settings| settings.send_read_receipts = on);
        return Some("ok".to_owned());
    }
    let text = verb.strip_prefix("copies ")?;
    let shell = shell.read(cx);
    let chat = shell.chat().filter(|_| matches!(shell.main(), Main::Chat(_)));
    let channel = shell.channel().filter(|_| matches!(shell.main(), Main::Channel(_)));
    let post = channel.map(|channel| channel.read(cx).posts().clone());
    let thread = channel.and_then(|channel| channel.read(cx).thread().map(|(_, thread)| thread.clone()));
    let count = |view: Option<&Entity<ChatView>>| view.map(|view| copies(view.read(cx), text));
    Some(json!({"chat": count(chat), "post": count(post.as_ref()), "thread": count(thread.as_ref())}).to_string())
}

/// The messages of `view` the service holds whose text has `text`, and its posts on their way that have it.
fn copies(view: &ChatView, text: &str) -> [usize; 2] {
    let has = |rendered: &teams_ui::rich_text::Rendered| {
        rendered
            .blocks
            .iter()
            .flat_map(teams_ui::rich_text::Block::plain_lines)
            .any(|line| line.contains(text))
    };
    let held = view
        .message_items()
        .filter(|item| matches!(&item.body, Body::Text(rendered) if has(&rendered.0)))
        .count();
    let pending = view
        .pending_items()
        .filter(|pending| pending.body.as_ref().is_some_and(|rendered| has(&rendered.0)))
        .count();
    [held, pending]
}

// --- the user's side ---

/// The status of the newest own message in `send` (a `send_state`): `sending`, `sent`, `seen`, `failed`, or empty.
fn status(send: &Value) -> &str {
    send["status"]["status"].as_str().unwrap_or_default()
}

/// The id the status of `send` is on: a held message's id, or `pending-<row>` for a post on its way.
fn status_id(send: &Value) -> &str {
    send["status"]["id"].as_str().unwrap_or_default()
}

/// The shown chat's part of `state` as a `send_state`.
fn chat_send(state: &Value) -> Value {
    json!({
        "status": state["status"],
        "pending": state["pending"],
        "pending_files": state["pending_files"],
        "rows": state["rows"],
    })
}

fn sending(send: &Value) -> bool {
    status(send) == "sending" && status_id(send).starts_with("pending-")
}

fn row_of(send: &Value) -> String {
    status_id(send).trim_start_matches("pending-").to_owned()
}

/// The mock's clock moved to now, so the check's posts are the chat's newest, after the fixtures' messages.
fn after_the_fixtures(user: &User<'_>) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
    user.mock.advance_clock_to(now);
}

impl User<'_> {
    /// Starts the app again on the mock's front, once, so a check can hold a request.
    fn on_front(&mut self) -> SandboxResult {
        if self.front.is_some() {
            return Ok(());
        }
        self.front = Some(self.mock.start_front()?);
        self.restart()
    }

    /// Quits the app and starts it again as a, on the same store and settings.
    fn restart(&mut self) -> SandboxResult {
        self.quit()?;
        self.start_again()
    }

    /// Starts the app as a, on the same store and settings, after it quit or was killed.
    fn start_again(&mut self) -> SandboxResult {
        let origin = self
            .front
            .as_ref()
            .map_or_else(|| self.mock.origin(), |front| front.origin().to_owned());
        let running = launch_on(
            self.sandbox,
            self.mock,
            &origin,
            &self.trouter.clone(),
            &self.dir.clone(),
            "a",
        )?;
        self.running = Some(running);
        self.park()?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Holds every grant of a file's share until the hold is let go.
    fn hold_share(&self) -> teams_mock::Hold {
        self.mock.hold(|target| target.contains("/driveItem/invite"))
    }

    /// Puts made-up files of `names` in the shown chat's box with Attach, once each is uploaded.
    fn stage_files(&mut self, names: &[&str]) -> SandboxResult {
        for name in names {
            let path = self.made_up_of(name, 4096)?;
            self.attach_by_button("chat", &path)?;
        }
        self.until("the files ready", |state| {
            state["chat"]["files"]
                .as_array()
                .is_some_and(|files| names.iter().all(|name| files.iter().any(|file| ready_as(file, name))))
        })?;
        Ok(())
    }

    /// The copies of `text` in the shown views: `[held, pending]` for `view` (`chat`, `post` or `thread`).
    fn copies_in(&mut self, view: &str, text: &str) -> SandboxResult<[u64; 2]> {
        let answer: Value = serde_json::from_str(&self.ask(&format!("copies {text}"))?)?;
        let pair = &answer[view];
        Ok([pair[0].as_u64().unwrap_or(0), pair[1].as_u64().unwrap_or(0)])
    }

    /// Waits until `view`'s send state (`chat`, `post_send` or `thread_send`) shows a post on its way, a frame having
    /// drawn it within [`AT_ONCE`] of the Enter by the app's clock: that state.
    fn shown_at_once(&mut self, view: &str, sent_at: Instant) -> SandboxResult<Value> {
        let send = self.send_until(view, "the post as sending", AT_ONCE + WAIT, sending)?;
        say(&format!("  seen {:?} after Enter", sent_at.elapsed()));
        self.drawn_at_once()?;
        Ok(send)
    }

    /// How long after the last Enter a frame drew its post, by the app's clock, less the time one of its threads
    /// waited for a CPU: under [`AT_ONCE`]. At most half the time is taken off, so a post drawn after two times
    /// [`AT_ONCE`] always fails, however loaded the host.
    pub(super) fn drawn_at_once(&mut self) -> SandboxResult {
        let state = self.until("a frame with the post", |state| {
            state["enter_drawn_ms"]["drawn"].is_u64()
        })?;
        let ms = |field: &str| Duration::from_millis(state["enter_drawn_ms"][field].as_u64().unwrap_or(u64::MAX));
        let (drawn, waited) = (ms("drawn"), ms("cpu_waited"));
        say(&format!(
            "  drawn {drawn:?} after Enter by the app's clock, {waited:?} of it waiting for a CPU"
        ));
        ensure(drawn.saturating_sub(waited.min(drawn / 2)) < AT_ONCE, || {
            format!("a frame drew the post {drawn:?} after Enter, {waited:?} of it waiting for a CPU: {state}")
        })
    }

    /// Waits until `view`'s send state takes `wanted`, within `wait`.
    fn send_until(
        &mut self,
        view: &str,
        what: &str,
        wait: Duration,
        wanted: impl Fn(&Value) -> bool,
    ) -> SandboxResult<Value> {
        let state = self.until_within(what, wait, |state| wanted(&send_of(state, view)))?;
        Ok(send_of(&state, view))
    }

    /// Waits until the post of `line` in the shown chat is sent and held once, with `posts` posts of it at the mock.
    fn sent_once(&mut self, line: &str, posts: usize) -> SandboxResult<String> {
        let send = self.send_until("chat", "the post as sent", SLOW + WAIT, |send| {
            matches!(status(send), "sent" | "seen") && send["pending"] == 0
        })?;
        self.once(line, posts, "chat")?;
        Ok(status_id(&send).to_owned())
    }

    /// `line` is held once in `view` with no copy on its way, and the mock got `posts` posts of it.
    fn once(&mut self, line: &str, posts: usize, view: &str) -> SandboxResult {
        let copies = self.copies_in(view, line)?;
        ensure(copies == [1, 0], || {
            format!("{view} has {copies:?} copies of {line} (held, on its way), not one")
        })?;
        let got = self.posted_with(line).len();
        ensure(got == posts, || {
            format!("the mock got {got} posts of {line}, not {posts}")
        })
    }

    /// Types a made-up line into the focused box and sends it with Enter, the post answered late when `slow`: the line
    /// and when.
    fn send_typed(&mut self, slow: bool) -> SandboxResult<(String, Instant)> {
        let line = format!("A made-up status {}", self.mark());
        if slow {
            self.mock.twist_next_post(PostTwist::Slow(SLOW));
        }
        self.type_text(&line)?;
        self.press("enter")?;
        Ok((line, Instant::now()))
    }

    /// Clicks the text line of the box of `view` (`chat`, `post` or `thread`) and sends a made-up line, as
    /// [`User::send_typed`].
    fn send_in(&mut self, view: &str, slow: bool) -> SandboxResult<(String, Instant)> {
        let state = self.state()?;
        let at = self.on_screen(text_line(&state[view])?);
        self.click(at)?;
        self.send_typed(slow)
    }

    /// Holds the share, sends a file's message in the 1:1 chat and waits until the share's grant is held.
    fn send_file_held(&mut self, name: &str) -> SandboxResult<(teams_mock::Hold, String, Value)> {
        self.on_front()?;
        after_the_fixtures(self);
        self.fresh_chat(AB_CHAT)?;
        self.stage_files(&[name])?;
        let hold = self.hold_share();
        let (line, sent_at) = self.send_in("chat", true)?;
        let send = self.shown_at_once("chat", sent_at)?;
        ensure(hold.wait_entered(WAIT), || "the share's grant never came".to_owned())?;
        Ok((hold, line, send))
    }

    /// Hovers the newest own message's status mark, for its tooltip.
    fn hover_newest_mark(&mut self) -> SandboxResult {
        let (x, y) = self.on_screen(NEWEST_MARK);
        self.input.move_to(x, y)?;
        thread::sleep(SETTLE * 2);
        Ok(())
    }
}

/// Whether the staged `file` is ready and is `name`, with or without the number the drive adds to a name it has.
fn ready_as(file: &Value, name: &str) -> bool {
    file["state"] == "ready" && file["name"].as_str().map(unnumbered).as_deref() == Some(name)
}

/// The send state of `view` in `state`: `chat` (the shown chat), `post_send` or `thread_send` (a channel's).
fn send_of(state: &Value, view: &str) -> Value {
    if view == "chat" {
        chat_send(state)
    } else {
        state[view].clone()
    }
}

fn several_files(user: &mut User<'_>) -> SandboxResult {
    const NAMES: [&str; 2] = ["made-up first.txt", "made-up second.txt"];
    user.on_front()?;
    after_the_fixtures(user);
    user.fresh_chat(AB_CHAT)?;
    user.stage_files(&NAMES)?;
    let hold = user.hold_share();
    let (line, sent_at) = user.send_in("chat", true)?;
    let send = user.shown_at_once("chat", sent_at)?;
    ensure(send["pending_files"] == 2, || {
        format!("not both cards on the post: {send}")
    })?;
    ensure(hold.wait_entered(WAIT), || "the share's grant never came".to_owned())?;
    user.shots_light_and_dark("qa1188-files-sharing")?;
    ensure(user.posted_with(&line).is_empty(), || {
        "posted before the share".to_owned()
    })?;
    ensure(hold.release(), || "the share went before its release".to_owned())?;
    let id = user.sent_once(&line, 1)?;
    let state = user.state()?;
    let newest = state["cards"]
        .as_array()
        .and_then(|cards| cards.last())
        .cloned()
        .unwrap_or_default();
    let names: Vec<&str> = newest["files"]
        .as_array()
        .map(|files| files.iter().filter_map(|file| file["name"].as_str()).collect())
        .unwrap_or_default();
    ensure(NAMES.iter().all(|name| names.contains(name)), || {
        format!("the sent message's cards are {names:?}")
    })?;
    say(&format!("  {id}: two files, sending, then sent once"));
    user.shots_light_and_dark("qa1188-files-sent")
}

fn slow_share(user: &mut User<'_>) -> SandboxResult {
    let (hold, line, _) = user.send_file_held("made-up slow.txt")?;
    let held_from = Instant::now();
    let mut shot = false;
    while held_from.elapsed() < SHARE_HELD {
        let send = chat_send(&user.state()?);
        ensure(sending(&send) && send["pending_files"] == 1, || {
            format!("{:?} into the share: {send}", held_from.elapsed())
        })?;
        let copies = user.copies_in("chat", &line)?;
        ensure(copies == [0, 1], || {
            format!("{:?} into the share: copies {copies:?}", held_from.elapsed())
        })?;
        if !shot && held_from.elapsed() > SHARE_HELD / 2 {
            user.shot("qa1188-share-held")?;
            shot = true;
        }
        thread::sleep(Duration::from_millis(500));
    }
    ensure(user.posted_with(&line).is_empty(), || {
        "posted before the share".to_owned()
    })?;
    ensure(hold.release(), || "the share went before its release".to_owned())?;
    let id = user.sent_once(&line, 1)?;
    say(&format!(
        "  {id}: in the chat for the whole share of {SHARE_HELD:?}, then sent once"
    ));
    Ok(())
}

fn failed_share(user: &mut User<'_>) -> SandboxResult {
    let (hold, line, send) = user.send_file_held("made-up refused.txt")?;
    let row = row_of(&send);
    ensure(hold.refuse(403), || "the share went before its refusal".to_owned())?;
    let send = user.send_until("chat", "the post as failed", WAIT, |send| {
        status(send) == "failed" && status_id(send) == format!("pending-{row}")
    })?;
    ensure(user.posted_with(&line).is_empty(), || {
        format!("posted after a failed share: {send}")
    })?;
    ensure(user.copies_in("chat", &line)? == [0, 1], || {
        "the failed message left the chat".to_owned()
    })?;
    user.shots_light_and_dark("qa1188-share-failed")?;
    let asked = user.ask(&format!("send-again {row}"))?;
    ensure(asked == "ok", || format!("send again: {asked}"))?;
    let id = user.sent_once(&line, 1)?;
    thread::sleep(SLOW);
    user.once(&line, 1, "chat")?;
    say(&format!("  {id}: failed share, then sent once after Send again"));
    Ok(())
}

fn close_during_share(user: &mut User<'_>) -> SandboxResult {
    let (hold, line, send) = user.send_file_held("made-up close.txt")?;
    let row = row_of(&send);
    user.ask("quit")?;
    let running = user.running.take().ok_or("the app has quit")?;
    let asked_at = Instant::now();
    let (exit, stderr) = running.finish(WAIT)?;
    let closed = asked_at.elapsed();
    ensure(exit.success(), || format!("the app exited {exit}: {stderr}"))?;
    ensure(closed < CLOSE_AT_ONCE, || {
        format!("the app closed {closed:?} after the close request: it waited for the share")
    })?;
    say(&format!("  the app closed {closed:?} after the close request"));
    drop(hold);
    user.start_again()?;
    user.fresh_chat(AB_CHAT)?;
    let send = user.send_until("chat", "the post left by the closed run", WAIT, |send| {
        status_id(send) == format!("pending-{row}")
    })?;
    ensure(status(&send) == "failed", || {
        format!("not offered again after the restart: {send}")
    })?;
    thread::sleep(NOT_RESENT);
    ensure(user.posted_with(&line).is_empty(), || {
        "posted by itself after the restart".to_owned()
    })?;
    user.shots_light_and_dark("qa1188-close-left")?;
    let asked = user.ask(&format!("send-again {row}"))?;
    ensure(asked == "ok", || format!("send again: {asked}"))?;
    let id = user.sent_once(&line, 1)?;
    say(&format!(
        "  {id}: the share stopped at the close, sent once after Send again"
    ));
    Ok(())
}

fn close_keeps_order(user: &mut User<'_>) -> SandboxResult {
    let (hold, first, send) = user.send_file_held("made-up order.txt")?;
    let first_row = row_of(&send);
    let (second, sent_at) = user.send_in("chat", false)?;
    let send = user.send_until("chat", "the later text as sending", AT_ONCE + WAIT, |send| {
        sending(send) && status_id(send) != format!("pending-{first_row}") && send["pending"] == 2
    })?;
    say(&format!("  seen {:?} after Enter", sent_at.elapsed()));
    user.drawn_at_once()?;
    let second_row = row_of(&send);
    thread::sleep(SETTLE);
    ensure(user.posted_with(&second).is_empty(), || {
        "the later text went before the message whose files are shared".to_owned()
    })?;
    user.ask("quit")?;
    let running = user.running.take().ok_or("the app has quit")?;
    let asked_at = Instant::now();
    let (exit, stderr) = running.finish(WAIT)?;
    let closed = asked_at.elapsed();
    ensure(exit.success(), || format!("the app exited {exit}: {stderr}"))?;
    ensure(closed < CLOSE_AT_ONCE, || {
        format!("the app closed {closed:?} after the close request")
    })?;
    drop(hold);
    for line in [&first, &second] {
        ensure(user.posted_with(line).is_empty(), || {
            format!("{line} went before the close")
        })?;
    }
    user.start_again()?;
    user.fresh_chat(AB_CHAT)?;
    let send = user.send_until("chat", "both posts left by the closed run", WAIT, |send| {
        send["pending"] == 2 && status_id(send) == format!("pending-{second_row}")
    })?;
    for row in [&first_row, &second_row] {
        let shown = &send["rows"][format!("pending-{row}")];
        ensure(
            shown["status"] == "failed" && shown["state"] == "earlier-session",
            || format!("row {row} not shown as left by the closed run: {send}"),
        )?;
    }
    thread::sleep(NOT_RESENT);
    for line in [&first, &second] {
        ensure(user.posted_with(line).is_empty(), || {
            format!("{line} posted by itself after the restart")
        })?;
    }
    user.shots_light_and_dark("qa1188-close-order-left")?;
    for row in [&first_row, &second_row] {
        let asked = user.ask(&format!("send-again {row}"))?;
        ensure(asked == "ok", || format!("send again {row}: {asked}"))?;
    }
    let id = user.sent_once(&second, 1)?;
    user.once(&first, 1, "chat")?;
    let posts = user.posted_with("A made-up status");
    let at = |line: &str| posts.iter().position(|body| body.contains(line));
    ensure(at(&first).zip(at(&second)).is_some_and(|(a, b)| a < b), || {
        format!("the later text went first: {:?} {:?}", at(&first), at(&second))
    })?;
    say(&format!(
        "  {id}: closed {closed:?} after the request; both kept unsent, sent once each after Send again, in order"
    ));
    Ok(())
}

fn killed_during_share(user: &mut User<'_>) -> SandboxResult {
    let (hold, line, send) = user.send_file_held("made-up killed.txt")?;
    let row = row_of(&send);
    // dropped, the app is killed, as at a crash or a power loss
    user.running = None;
    user.start_again()?;
    user.fresh_chat(AB_CHAT)?;
    let send = user.send_until("chat", "the post left by the run before", WAIT, |send| {
        status_id(send) == format!("pending-{row}")
    })?;
    say(&format!("  after the restart: {send}"));
    let copies = user.copies_in("chat", &line)?;
    ensure(copies == [0, 1], || {
        format!("after the restart the chat has {copies:?} copies")
    })?;
    thread::sleep(NOT_RESENT);
    let send = chat_send(&user.state()?);
    ensure(user.posted_with(&line).is_empty(), || {
        format!("posted by itself after the restart: {send}")
    })?;
    ensure(status(&send) == "failed", || {
        format!("not failed after the restart: {send}")
    })?;
    user.shots_light_and_dark("qa1188-restart-left")?;
    drop(hold);
    let asked = user.ask(&format!("send-again {row}"))?;
    ensure(asked == "ok", || format!("send again: {asked}"))?;
    let id = user.sent_once(&line, 1)?;
    say(&format!("  {id}: kept over the restart, sent once after Send again"));
    Ok(())
}

fn reply(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.fresh_chat(AB_CHAT)?;
    // a reply waits for the files of an earlier message to go
    user.send_until("chat", "no earlier post on its way", SLOW + WAIT, |send| {
        send["pending"] == 0
    })?;
    let state = user.state()?;
    let at = user.on_screen(text_line(&state["chat"])?);
    user.click(at)?;
    user.press("escape")?;
    user.press("up")?;
    user.press("r")?;
    user.until("the box in reply", |state| state["chat"]["mode"] == "reply")?;
    let (line, sent_at) = user.send_typed(true)?;
    user.shown_at_once("chat", sent_at)?;
    user.shots_light_and_dark("qa1188-reply-sending")?;
    let id = user.sent_once(&line, 1)?;
    say(&format!("  {id}: the reply sent once"));
    Ok(())
}

fn channel_post(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.ask("theme-light")?;
    user.ask("close-thread")?;
    user.ask("open-channel")?;
    user.until("the channel", |state| {
        state["main"].as_str().is_some_and(|main| main.starts_with("channel:")) && state["post"]["bounds"].is_array()
    })?;
    user.ask("clear")?;
    let (line, sent_at) = user.send_in("post", true)?;
    user.shown_at_once("post_send", sent_at)?;
    user.shots_light_and_dark("qa1188-channel-post-sending")?;
    user.send_until("post_send", "the post held", SLOW + WAIT, |send| send["pending"] == 0)?;
    user.once(&line, 1, "post")?;
    say("  the channel's post sent once");
    Ok(())
}

fn channel_reply(user: &mut User<'_>) -> SandboxResult {
    user.on_front()?;
    after_the_fixtures(user);
    user.ask("theme-light")?;
    user.ask("open-channel")?;
    user.ask("open-thread")?;
    user.until("the thread", |state| state["thread"]["bounds"].is_array())?;
    user.ask("clear")?;
    // the mock makes no reply late, so the front holds the reply's post
    let hold = user
        .mock
        .hold(|target| target.contains("messageid") && target.ends_with("/messages"));
    let (line, sent_at) = user.send_in("thread", false)?;
    user.shown_at_once("thread_send", sent_at)?;
    user.shots_light_and_dark("qa1188-channel-reply-sending")?;
    ensure(hold.release(), || "the reply went before its release".to_owned())?;
    user.send_until("thread_send", "the reply held", SLOW + WAIT, |send| {
        send["pending"] == 0
    })?;
    user.once(&line, 1, "thread")?;
    user.ask("close-thread")?;
    say("  the channel's reply sent once");
    Ok(())
}

fn group_seen(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.fresh_chat(ABC_CHAT)?;
    let (line, sent_at) = user.send_in("chat", true)?;
    user.shown_at_once("chat", sent_at)?;
    let id = user.sent_once(&line, 1)?;
    ensure(user.mock.read_as(LAB_B, ABC_CHAT, &id), || format!("b can't read {id}"))?;
    let read_from = Instant::now();
    while read_from.elapsed() < NOT_SEEN {
        let send = chat_send(&user.state()?);
        ensure(status(&send) == "sent", || {
            format!("b alone read it, and it shows {send}")
        })?;
        thread::sleep(Duration::from_secs(1));
    }
    ensure(user.mock.read_as(LAB_C, ABC_CHAT, &id), || format!("c can't read {id}"))?;
    user.send_until("chat", "the message as seen", SEEN_WAIT, |send| {
        status(send) == "seen" && status_id(send) == id
    })?;
    user.shots_light_and_dark("qa1188-group-seen")?;
    user.hover_newest_mark()?;
    user.shot("qa1188-group-seen-tip")?;
    user.park()?;
    say(&format!("  {id}: sent while b alone read it, seen once c read it too"));
    Ok(())
}

fn receipts_off(user: &mut User<'_>) -> SandboxResult {
    let outcome = sent_with_receipts_off(user);
    // the next checks need the receipts on, also after a failure here
    user.ask("receipts on")?;
    outcome
}

fn sent_with_receipts_off(user: &mut User<'_>) -> SandboxResult {
    after_the_fixtures(user);
    user.ask("receipts off")?;
    user.fresh_chat(AB_CHAT)?;
    let (line, sent_at) = user.send_in("chat", true)?;
    user.shown_at_once("chat", sent_at)?;
    let id = user.sent_once(&line, 1)?;
    ensure(user.mock.read_as(LAB_B, AB_CHAT, &id), || format!("b can't read {id}"))?;
    let read_from = Instant::now();
    while read_from.elapsed() < NOT_SEEN {
        let send = chat_send(&user.state()?);
        ensure(status(&send) == "sent", || format!("receipts off, and it shows {send}"))?;
        thread::sleep(Duration::from_secs(1));
    }
    user.shots_light_and_dark("qa1188-receipts-off")?;
    user.ask("receipts on")?;
    user.send_until("chat", "the message as seen with receipts on", SEEN_WAIT, |send| {
        status(send) == "seen" && status_id(send) == id
    })?;
    say(&format!("  {id}: sent with receipts off, seen with them on"));
    Ok(())
}
