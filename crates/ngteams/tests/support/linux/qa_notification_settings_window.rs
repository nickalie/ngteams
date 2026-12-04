//! QA of task 1255, in the UI sandbox: "check each option from MS teams notifications settings and make sure it is
//! present in ngteams". The real app runs mock account a (and b) as a child in the sandbox ([`child`]), on the
//! parent's mock chat service, which keeps each account's own properties. The parent reads what the page shows and
//! what the app sent to the mock.
//!
//! - **Defaults and look**: an account that never saved a setting shows Teams' defaults. The page in Teams Light and
//!   Dark, scrolled part by part.
//! - **Each server option**: the page's change of each option (as its control makes it) sends one PUT of its
//!   property. The PUT changes only the keys of that option (`docs/protocol/notification-settings.md`), and the page
//!   shows the new value.
//! - **Restart**: a new app over the same mock shows each value again, read back from the mock.
//! - **Effects**: a message from b gives a banner or none, as mute all, chat messages and previews say.
//! - **Two accounts**: a change of b's options does not change a's.
//!
//! Every name, id and text is made up. Screenshots go to `target/ui-shots/qa1255-*.png`; `QA1255_EVIDENCE` names a
//! directory that gets a copy of each and the notes. Without weston 15, niri or `dbus-daemon` it says so and passes,
//! unless `GPUI_SMOKE_REQUIRE=1`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use std::{fs, thread};

use serde_json::{Value, json};
use teams_mock::{AB_CHAT, ChatServiceMock, LAB_A, LAB_B};
use teams_proto::NotificationSettings;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

#[path = "qa_notification_settings_child.rs"]
mod child;

const EVIDENCE_ENV: &str = "QA1255_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
/// How long a banner that must not come is waited for.
const NO_BANNER: Duration = Duration::from_secs(6);
const WIDTH: u32 = 1440;
const HEIGHT: u32 = 900;
/// How far each shot scrolls past the one before, px.
const STEP: f32 = 650.0;
const PARTS: u16 = 7;
/// The Calendar app's entry in `userGraphSettings`.
const CALENDAR_APP: &str = "ef56c0de-36fc-4ef8-b417-3d82ba9d073c";
/// The activity categories of a three-level option.
const CATEGORIES: [&str; 3] = ["activityGenerationSettings", "toastSettings", "emailSettings"];
const MENTION_TYPES: [&str; 6] = [
    "Mention_Team",
    "Visible_ChannelMention_v2",
    "Mention_Tag",
    "MentionInChat_Everyone",
    "Mention_Person",
    "MentionInChat_Person_v2",
];

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_notification_settings_window: {error}");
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

/// The parent's side of the mock: its services and the PUTs read so far.
struct Lab {
    runtime: tokio::runtime::Runtime,
    mock: ChatServiceMock,
    /// Each (token, property) object as the last PUT left it.
    kept: BTreeMap<(String, String), Value>,
    /// The PUTs read so far.
    seen: usize,
}

/// One PUT of an own property.
struct Put {
    token: String,
    name: String,
    object: Value,
}

impl Lab {
    fn puts(&self) -> Vec<Put> {
        self.runtime
            .block_on(self.mock.received_requests())
            .into_iter()
            .filter(|request| request.method.as_str() == "PUT" && request.url.path().ends_with("/users/ME/properties"))
            .filter_map(|request| {
                let name = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "name")
                    .map(|(_, value)| value.into_owned())?;
                let token = request
                    .headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.split_once(' '))
                    .map(|(_, token)| token.to_owned())
                    .unwrap_or_default();
                let body: Value = serde_json::from_slice(&request.body).ok()?;
                let object = serde_json::from_str(body.get(&name)?.as_str()?).ok()?;
                Some(Put { token, name, object })
            })
            .collect()
    }

    /// Waits for the next PUT and gives it with the leaf paths it changed.
    fn next_put(&mut self, what: &str) -> SandboxResult<(Put, BTreeSet<String>)> {
        let start = Instant::now();
        loop {
            let mut puts = self.puts();
            if puts.len() > self.seen {
                ensure(puts.len() == self.seen + 1, || {
                    format!("{what}: {} PUTs came, not one", puts.len() - self.seen)
                })?;
                self.seen = puts.len();
                let put = puts.remove(self.seen - 1);
                let key = (put.token.clone(), put.name.clone());
                let before = self.kept.get(&key).cloned().unwrap_or_else(|| json!({}));
                let changed = changed_leaves(&before, &put.object);
                self.kept.insert(key, put.object.clone());
                return Ok((put, changed));
            }
            if start.elapsed() > WAIT {
                return Err(format!("{what}: no PUT came").into());
            }
            thread::sleep(POLL);
        }
    }

    /// No PUT came since the last one read.
    fn no_new_put(&self, what: &str) -> SandboxResult {
        let count = self.puts().len();
        ensure(count == self.seen, || {
            format!("{what}: {} unexpected PUTs", count - self.seen)
        })
    }
}

/// The leaf paths (`a.b.c`) whose values differ between `before` and `after`.
fn changed_leaves(before: &Value, after: &Value) -> BTreeSet<String> {
    let (mut old, mut new) = (BTreeMap::new(), BTreeMap::new());
    leaves(before, "", &mut old);
    leaves(after, "", &mut new);
    old.keys()
        .chain(new.keys())
        .filter(|path| old.get(*path) != new.get(*path))
        .cloned()
        .collect()
}

fn leaves(value: &Value, at: &str, into: &mut BTreeMap<String, Value>) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, inner) in map {
                let path = if at.is_empty() {
                    key.clone()
                } else {
                    format!("{at}.{key}")
                };
                leaves(inner, &path, into);
            }
        }
        // the object before the first PUT is empty, which is no key
        Value::Object(_) if at.is_empty() => {}
        other => {
            into.insert(at.to_owned(), other.clone());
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
    let Some(sandbox) = sandbox_or_skip("qa_notification_settings_window", &options)? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
    let trouter = mock.start_trouter()?;
    let mut env = vec![
        (child::ORIGIN_ENV.to_owned(), mock.origin()),
        (child::TROUTER_ENV.to_owned(), trouter.origin().to_owned()),
        (child::TOKEN_A_ENV.to_owned(), mock.token(LAB_A).ok_or("a's token")?),
    ];
    let token_b = mock.token(LAB_B).ok_or("b's token")?;
    let mut lab = Lab {
        runtime,
        mock,
        kept: BTreeMap::new(),
        seen: 0,
    };
    let root = tempfile::tempdir()?;
    let mut failures = Vec::new();
    let mut check = |name: &str, outcome: SandboxResult| match outcome {
        Ok(()) => say(&format!("check {name}: ok")),
        Err(error) => {
            say(&format!("check {name}: FAILED: {error}"));
            failures.push(format!("{name}: {error}"));
        }
    };

    let mut user = User::start(&sandbox, root.path(), &env)?;
    let outcome = defaults_and_look(&mut user);
    check("defaults and look", outcome);
    let outcome = each_option(&mut user, &mut lab);
    let before_restart = user.shown().ok();
    check("each server option", outcome);
    check("quit", user.quit());

    let mut user = User::start(&sandbox, root.path(), &env)?;
    let outcome = restart(&mut user, before_restart.as_ref());
    check("restart", outcome);
    let outcome = effects(&mut user, &mut lab);
    let a_last = user.shown().ok();
    check("effects", outcome);
    check("quit after the effects", user.quit());

    env.push((child::TOKEN_B_ENV.to_owned(), token_b.clone()));
    let mut user = User::start(&sandbox, root.path(), &env)?;
    let outcome = two_accounts(&mut user, &mut lab, &token_b, a_last.as_ref());
    check("two accounts", outcome);
    check("quit two accounts", user.quit());
    drop(trouter);
    if failures.is_empty() {
        say("qa_notification_settings_window: ok");
        Ok(())
    } else {
        Err(format!(
            "{} check(s) failed:\n{}{}",
            failures.len(),
            failures.join("\n"),
            sandbox.logs()
        )
        .into())
    }
}

// --- the user ---

/// The user at the app in the sandbox.
struct User<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    asked: u32,
}

impl<'a> User<'a> {
    fn start(sandbox: &'a Sandbox, root: &Path, env: &[(String, String)]) -> SandboxResult<Self> {
        let _ = fs::remove_file(sandbox.path(child::ASK));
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
            asked: 0,
        };
        user.until("the shell shown", |state| state["main"].is_string())?;
        Ok(user)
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

    /// Opens Settings > Notifications and activity, and waits until it shows the values it read.
    fn page(&mut self) -> SandboxResult<Value> {
        let answer = self.ask("page")?;
        ensure(answer == "ok", || format!("page: {answer}"))?;
        let state = self.until("the page shows its values", |state| state["shown"].is_object())?;
        Ok(state["shown"].clone())
    }

    fn shown(&mut self) -> SandboxResult<Value> {
        Ok(self.state()?["shown"].clone())
    }

    fn change(&mut self, change: &Value) -> SandboxResult {
        let answer = self.ask(&format!("change {change}"))?;
        ensure(answer == "ok", || format!("change {change}: {answer}"))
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

    /// A screenshot as `qa1255-<name>.png`, under `target/ui-shots/` and the evidence dir's `shots/`.
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.sandbox.input()?.move_to(5, HEIGHT - 10)?;
        thread::sleep(SETTLE);
        let file = format!("qa1255-{name}.png");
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

    /// The whole page, part by part, as `<name>-<part>`.
    fn page_shots(&mut self, name: &str) -> SandboxResult {
        for part in 0..PARTS {
            self.ask(&format!("scroll {}", f32::from(part) * STEP))?;
            thread::sleep(SETTLE);
            self.shot(&format!("{name}-{}", part + 1))?;
        }
        self.ask("scroll 0")?;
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

fn defaults() -> Value {
    child::settings_json(&NotificationSettings::default())
}

// --- the flows ---

/// The page of an account that never saved a setting: Teams' defaults; the page in Light and Dark.
fn defaults_and_look(user: &mut User<'_>) -> SandboxResult {
    let shown = user.page()?;
    note(&format!("first read: {shown}"));
    ensure(shown == defaults(), || {
        format!(
            "the page does not show Teams' defaults: {shown}; defaults {}",
            defaults()
        )
    })?;
    user.page_shots("light")?;
    user.ask("theme dark")?;
    user.page_shots("dark")?;
    user.ask("theme light")?;
    Ok(())
}

/// One option, the value the page sends, and the keys (leaf paths) its PUT may change.
struct Case {
    change: Value,
    field: &'static str,
    value: Value,
    property: &'static str,
    allowed: Vec<String>,
}

fn personal(option: &str, value: Value, field: &'static str, keys: &[&str]) -> Case {
    Case {
        change: json!({"option": option, "value": value}),
        field,
        value,
        property: "userPersonalSettings",
        allowed: keys.iter().map(|key| (*key).to_owned()).collect(),
    }
}

/// The three categories of each activity type.
fn typed(types: &[&str]) -> Vec<String> {
    types
        .iter()
        .flat_map(|kind| CATEGORIES.iter().map(move |category| format!("{category}.{kind}")))
        .collect()
}

fn level(option: &str, value: &str, field: &'static str, types: &[&str]) -> Case {
    Case {
        allowed: typed(types),
        ..personal(option, json!(value), field, &[])
    }
}

fn calendar(option: &str, value: &str, field: &'static str) -> Case {
    Case {
        change: json!({"option": option, "value": value}),
        field,
        value: json!(value),
        property: "userGraphSettings",
        allowed: Vec::new(),
    }
}

/// Each server option, set away from its default, in an order where each control is enabled when Teams enables it.
fn cases() -> Vec<Case> {
    let mut cases = general_cases();
    cases.extend(chat_cases());
    cases.extend(meeting_cases());
    cases
}

/// General, Sound, Display and Missed activity emails.
fn general_cases() -> Vec<Case> {
    vec![
        personal(
            "missed_activity_emails",
            json!("every_ten_minutes"),
            "missed_activity_emails",
            &["emailSettings.EmailNotificationDelay"],
        ),
        personal(
            "mute_all",
            json!(true),
            "mute_all",
            &["toastSettings.muteGenericNotifications"],
        ),
        personal(
            "allow_urgent",
            json!(false),
            "allow_urgent",
            &["toastSettings.allowUrgentNotifications"],
        ),
        personal(
            "alert_sound",
            json!("ping"),
            "alert_sound",
            &["toastSettings.alertSoundType"],
        ),
        personal(
            "play_sounds",
            json!(false),
            "play_sounds",
            &["soundsSettings.alertSound"],
        ),
        personal(
            "urgent_sound",
            json!("alarm"),
            "urgent_sound",
            &["toastSettings.alertUrgentSoundType"],
        ),
        personal(
            "urgent_sounds",
            json!(false),
            "urgent_sounds",
            &["toastSettings.PlayNotificationSoundsForUrgentAndPriority"],
        ),
        personal(
            "call_sounds",
            json!(false),
            "call_sounds",
            &["soundsSettings.incomingCallsAndMeetingStartSound"],
        ),
        personal(
            "busy_sounds",
            json!(false),
            "busy_sounds",
            &["toastSettings.PlayNotificationSoundsWhenBusyOrInMeetings"],
        ),
        personal(
            "previews",
            json!(false),
            "previews",
            &["toastSettings.ShowPreviewInToasts"],
        ),
        personal(
            "during_meetings",
            json!(false),
            "during_meetings",
            &["toastSettings.MuteNotificationsDuringMeetings"],
        ),
    ]
}

/// Chats and channels.
fn chat_cases() -> Vec<Case> {
    vec![
        level("chat_messages", "off", "chat_messages", &["Chat"]),
        level(
            "channel_mentions",
            "activity",
            "channel_mentions",
            &["Mention_Team", "Visible_ChannelMention_v2"],
        ),
        level("tag_mentions", "off", "tag_mentions", &["Mention_Tag"]),
        level(
            "everyone_mentions",
            "activity",
            "everyone_mentions",
            &["MentionInChat_Everyone"],
        ),
        level(
            "personal_mentions",
            "activity",
            "personal_mentions",
            &["Mention_Person", "MentionInChat_Person_v2"],
        ),
        level("replies", "off", "replies", &["Reply", "ReplyToReply"]),
        level("likes", "activity", "likes", &["Like", "LikeInChat_v2"]),
        level(
            "channel_posts",
            "banner",
            "channel_posts",
            &["Visible_ChannelNewMessage_v2"],
        ),
        Case {
            allowed: typed(&["Visible_ChannelReplyMessage_v2"]),
            ..personal("include_replies", json!(true), "include_replies", &[])
        },
    ]
}

/// Meetings and Calendar, then the @Mentions switch and Meeting start notifications on again, which change more
/// than one key.
fn meeting_cases() -> Vec<Case> {
    let mut mentions = typed(&MENTION_TYPES);
    mentions.push("activityGenerationSettings.Global_Mention".to_owned());
    vec![
        personal(
            "meeting_start",
            json!(false),
            "meeting_start",
            &["toastSettings.MeetingWentLiveNotification"],
        ),
        personal(
            "meeting_join_bar",
            json!(false),
            "meeting_join_bar",
            &["toastSettings.liveMeetingStatusBanner"],
        ),
        personal(
            "meet_now_start",
            json!(true),
            "meet_now_start",
            &["toastSettings.HuddleStartedNotification"],
        ),
        personal(
            "accepted_meeting_chat",
            json!("mute"),
            "accepted_meeting_chat",
            &["chatSettings.meetingChatNotificationForAcceptedMeetings"],
        ),
        personal(
            "tentative_meeting_chat",
            json!("unmute"),
            "tentative_meeting_chat",
            &["chatSettings.meetingChatNotificationForTentativeMeetings"],
        ),
        calendar("calendar_invites", "off", "calendar_invites"),
        calendar("calendar_forwards", "banner", "calendar_forwards"),
        Case {
            allowed: mentions,
            ..personal("mentions", json!(false), "mentions", &[])
        },
        personal(
            "meeting_start",
            json!(true),
            "meeting_start",
            &[
                "toastSettings.MeetingWentLiveNotification",
                "activityGenerationSettings.MeetingWentLiveNotification",
                "emailSettings.MeetingWentLiveNotification",
            ],
        ),
    ]
}

/// Whether `path`, a leaf `userGraphSettings` changed, belongs to `field`'s Calendar types.
fn calendar_path(field: &str, path: &str) -> bool {
    if !path.contains(CALENDAR_APP) {
        return false;
    }
    let forward = path.contains("ForwardedNotification");
    let meeting = ["privateMeeting", "channelMeeting", "delegateMeeting"]
        .iter()
        .any(|kind| path.contains(kind));
    match field {
        "calendar_forwards" => forward,
        _ => meeting && !forward,
    }
}

fn each_option(user: &mut User<'_>, lab: &mut Lab) -> SandboxResult {
    let mut wrong = Vec::new();
    for case in cases() {
        user.change(&case.change)?;
        let what = format!("{}", case.change);
        let (put, changed) = lab.next_put(&what)?;
        let stray: Vec<&String> = changed
            .iter()
            .filter(|path| {
                if case.property == "userGraphSettings" {
                    !calendar_path(case.field, path)
                } else {
                    !case.allowed.contains(path)
                }
            })
            .collect();
        note(&format!("{what}: PUT {} changed {changed:?}", put.name));
        if put.name != case.property {
            wrong.push(format!("{what}: PUT {} not {}", put.name, case.property));
        }
        if changed.is_empty() {
            wrong.push(format!("{what}: the PUT changed no key"));
        }
        if !stray.is_empty() {
            wrong.push(format!("{what}: the PUT also changed {stray:?}"));
        }
        let field = case.field;
        let value = case.value.clone();
        let state = user.until(&format!("{what} shown"), |state| state["shown"][field] == value)?;
        note(&format!("{what}: shown {}", state["shown"][field]));
    }
    thread::sleep(SETTLE);
    lab.no_new_put("after the last change")?;
    user.page_shots("changed-light")?;
    ensure(wrong.is_empty(), || wrong.join("; "))
}

/// The values of the first run, read back from the mock by a new app.
fn restart(user: &mut User<'_>, before: Option<&Value>) -> SandboxResult {
    let before = before.ok_or("the first run gave no values")?;
    let shown = user.page()?;
    note(&format!("after the restart: {shown}"));
    user.shot("restart-light-1")?;
    ensure(&shown == before, || {
        format!("the restart shows {shown}; before it {before}")
    })
}

/// The banners of b's messages, while the page is on screen (no chat shown).
fn effects(user: &mut User<'_>, lab: &mut Lab) -> SandboxResult {
    set(user, lab, "chat_messages", &json!("banner"))?;
    note("mute all on, chat messages in a banner, previews off");
    no_banner(user, lab, "qa1255 while muted")?;
    set(user, lab, "mute_all", &json!(false))?;
    let banner = banner_of(user, lab, "qa1255 hidden words")?;
    ensure(
        !banner.body.contains("hidden words") && banner.body.contains("Sent a message"),
        || format!("previews off: the banner says {:?} / {:?}", banner.summary, banner.body),
    )?;
    ensure(banner.expire_timeout == 5_000, || {
        format!("the default dismiss time: expire {}", banner.expire_timeout)
    })?;
    set(user, lab, "previews", &json!(true))?;
    let banner = banner_of(user, lab, "qa1255 shown words")?;
    ensure(banner.body.contains("qa1255 shown words"), || {
        format!("previews on: the banner says {:?} / {:?}", banner.summary, banner.body)
    })?;
    set(user, lab, "chat_messages", &json!("off"))?;
    no_banner(user, lab, "qa1255 chats off")
}

/// Sets `option` (also the page's field) to `value` and waits until its PUT went and the page shows it.
fn set(user: &mut User<'_>, lab: &mut Lab, option: &str, value: &Value) -> SandboxResult {
    let change = json!({"option": option, "value": value});
    user.change(&change)?;
    lab.next_put(&change.to_string())?;
    user.until(&format!("{change} shown"), |state| state["shown"][option] == *value)?;
    Ok(())
}

/// b posts `text` in the 1:1 chat; the banner that comes.
fn banner_of(user: &mut User<'_>, lab: &Lab, text: &str) -> SandboxResult<ui_sandbox::bus::Notification> {
    let shown = user.sandbox.bus().notifications().len();
    ensure(
        lab.mock.post_as(LAB_B, AB_CHAT, &format!("<p>{text}</p>")).is_some(),
        || "the mock refused b's message".to_owned(),
    )?;
    let banner = ui_sandbox::wait_until(WAIT, || user.sandbox.bus().notifications().get(shown).cloned())
        .ok_or_else(|| format!("no banner for {text:?}"))?;
    note(&format!(
        "{text:?}: banner {:?} / {:?}, expire {}",
        banner.summary, banner.body, banner.expire_timeout
    ));
    Ok(banner)
}

/// b posts `text` in the 1:1 chat; no banner comes.
fn no_banner(user: &mut User<'_>, lab: &Lab, text: &str) -> SandboxResult {
    let shown = user.sandbox.bus().notifications().len();
    ensure(
        lab.mock.post_as(LAB_B, AB_CHAT, &format!("<p>{text}</p>")).is_some(),
        || "the mock refused b's message".to_owned(),
    )?;
    thread::sleep(NO_BANNER);
    let after = user.sandbox.bus().notifications();
    let new: Vec<_> = after
        .iter()
        .skip(shown)
        .map(|banner| (&banner.summary, &banner.body))
        .collect();
    note(&format!("{text:?}: banners after {}s: {new:?}", NO_BANNER.as_secs()));
    ensure(new.is_empty(), || format!("{text:?}: a banner came: {new:?}"))
}

/// b's page shows b's own values; a change of b's goes with b's token only, and a's values stay.
fn two_accounts(user: &mut User<'_>, lab: &mut Lab, token_b: &str, a_last: Option<&Value>) -> SandboxResult {
    let a_last = a_last.ok_or("the second run gave no values")?;
    let shown_a = user.page()?;
    ensure(&shown_a == a_last, || format!("a shows {shown_a}; before {a_last}"))?;
    let answer = user.ask("switch b")?;
    ensure(answer == "ok", || format!("switch b: {answer}"))?;
    user.until("b shown", |state| {
        state["account"]
            .as_str()
            .is_some_and(|account| account.starts_with("bot-b@"))
    })?;
    let shown_b = user.page()?;
    note(&format!("b's page: {shown_b}"));
    user.shot("two-accounts-b")?;
    ensure(shown_b == defaults(), || format!("b shows {shown_b}, not its defaults"))?;
    user.change(&json!({"option": "missed_activity_emails", "value": "daily"}))?;
    let (put, changed) = lab.next_put("b's change")?;
    note(&format!("b's change: PUT {} changed {changed:?}", put.name));
    ensure(put.token == token_b, || "b's change went with another token".to_owned())?;
    user.until("b's change shown", |state| {
        state["shown"]["missed_activity_emails"] == "daily"
    })?;
    let answer = user.ask("switch a")?;
    ensure(answer == "ok", || format!("switch a: {answer}"))?;
    user.until("a shown", |state| {
        state["account"]
            .as_str()
            .is_some_and(|account| account.starts_with("bot-a@"))
    })?;
    let shown_a = user.page()?;
    user.shot("two-accounts-a")?;
    note(&format!("a's page after b's change: {shown_a}"));
    ensure(&shown_a == a_last, || {
        format!("a's values changed: {shown_a}; before {a_last}")
    })?;
    thread::sleep(SETTLE);
    lab.no_new_put("after the switch back")
}
