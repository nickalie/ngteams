//! QA of task 1255, in the UI sandbox: "check each option from MS teams notifications settings and make sure it is
//! present in ngteams". The real app runs mock account a (and b) as a child in the sandbox ([`child`]), on the
//! parent's mock chat service, which keeps each account's own properties. The parent reads what the page shows and
//! what the app sent to the mock.
//!
//! - **Defaults and look**: a's saved properties hold only the seeded keys that the client does not know, so the page
//!   shows Teams' defaults. The page in Teams Light and Dark, scrolled part by part. b's page in **Two accounts** is
//!   the account that never saved a setting.
//! - **Each server option**: the change of each option (the `NotificationChange` that its control sends, given to the
//!   page; `crates/teams-ui/tests/notification_settings.rs` tests the controls) sends one PUT of its property. The
//!   PUT holds the documented value at each key of that option (`docs/protocol/notification-settings.md`), changes no
//!   other key and keeps the unknown keys seeded before the first run. The page shows the new values.
//! - **Restart**: a new app over the same mock shows the expected value of each option, read back from the mock.
//! - **Effects**: a message from b gives a banner or none, as mute all, chat messages and previews say.
//! - **Two accounts**: a change of b's options does not change a's.
//!
//! The status follows (Presence) and the local display options (dismiss time, position, size) are not server
//! properties of this QA; other tests cover them.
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
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B};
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
    /// Each PUT of an own property so far; one whose name or body does not parse is an error.
    fn puts(&self) -> SandboxResult<Vec<Put>> {
        self.runtime
            .block_on(self.mock.received_requests())
            .into_iter()
            .filter(|request| request.method.as_str() == "PUT" && request.url.path().ends_with("/users/ME/properties"))
            .map(|request| {
                let name = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "name")
                    .map(|(_, value)| value.into_owned())
                    .ok_or("a properties PUT without a name")?;
                let token = request
                    .headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.split_once(' '))
                    .map(|(_, token)| token.to_owned())
                    .unwrap_or_default();
                let object = serde_json::from_slice::<Value>(&request.body)
                    .ok()
                    .and_then(|body| serde_json::from_str(body.get(&name)?.as_str()?).ok())
                    .ok_or_else(|| format!("a PUT of {name} whose body does not parse"))?;
                Ok(Put { token, name, object })
            })
            .collect()
    }

    /// Puts `object` as `token`'s `name` property on the mock, as the starting server state, and keeps it.
    fn seed(&mut self, token: &str, name: &str, object: &Value) -> SandboxResult {
        let url = format!(
            "{}{}/v1/users/ME/properties?name={name}",
            self.mock.origin(),
            chat_path()
        );
        let mut body = serde_json::Map::new();
        body.insert(name.to_owned(), Value::from(object.to_string()));
        let status = self.runtime.block_on(async {
            reqwest::Client::new()
                .put(url)
                .bearer_auth(token)
                .header("content-type", "application/json")
                .header("x-ms-migration", "True")
                .header("behavioroverride", "redirectAs404")
                .body(Value::Object(body).to_string())
                .send()
                .await
                .map(|answer| answer.status())
        })?;
        ensure(status.is_success(), || format!("the seed of {name}: HTTP {status}"))?;
        self.seen = self.puts()?.len();
        self.kept.insert((token.to_owned(), name.to_owned()), object.clone());
        Ok(())
    }

    /// Waits for the next PUT and gives it with the leaf paths it changed.
    fn next_put(&mut self, what: &str) -> SandboxResult<(Put, BTreeSet<String>)> {
        let start = Instant::now();
        loop {
            let mut puts = self.puts()?;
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
        let count = self.puts()?.len();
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

/// The path of the mock's chat service, after its origin.
fn chat_path() -> &'static str {
    CHAT_BASE.trim_start_matches("https://teams.microsoft.com")
}

/// The unknown keys a's settings hold before the first run: each write must keep them.
fn seeded() -> [(&'static str, Value); 2] {
    [
        (
            "userPersonalSettings",
            json!({"qa1255Unknown": {"kept": "yes"}, "toastSettings": {"qa1255Unknown": 7}}),
        ),
        (
            "userGraphSettings",
            json!({"qa1255-other-app": {"toastSettings": {"qa1255Kind": true}}}),
        ),
    ]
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
    let token_a = mock.token(LAB_A).ok_or("a's token")?;
    let token_b = mock.token(LAB_B).ok_or("b's token")?;
    let mut lab = Lab {
        runtime,
        mock,
        kept: BTreeMap::new(),
        seen: 0,
    };
    for (name, object) in seeded() {
        lab.seed(&token_a, name, &object)?;
    }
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
    let outcome = restart(&mut user, &expected(), before_restart.as_ref());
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

/// a's page, with only the seeded unknown keys saved: Teams' defaults; the page in Light and Dark.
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

/// One option, the value the page sends, the leaf paths (with values) its PUT must hold and may change, and the other
/// fields of the page that the change also sets.
struct Case {
    change: Value,
    field: &'static str,
    value: Value,
    property: &'static str,
    writes: Vec<(String, Value)>,
    also: Vec<(&'static str, Value)>,
}

fn personal(option: &'static str, value: Value, writes: Vec<(String, Value)>) -> Case {
    Case {
        change: json!({"option": option, "value": value}),
        field: option,
        value,
        property: "userPersonalSettings",
        writes,
        also: Vec::new(),
    }
}

/// An option of one key.
fn single(option: &'static str, value: Value, path: &str, wire: Value) -> Case {
    personal(option, value, vec![(path.to_owned(), wire)])
}

/// The three-level rule: a banner sets the generation, toast and email `true`; Activity sets the generation `true`
/// and toast and email `false`; Off sets the generation `false` only.
fn level_writes(types: &[&str], level: &str) -> Vec<(String, Value)> {
    let (generation, rest) = match level {
        "banner" => (true, Some(true)),
        "activity" => (true, Some(false)),
        _ => (false, None),
    };
    types
        .iter()
        .flat_map(|kind| {
            let mut writes = vec![(format!("{}.{kind}", CATEGORIES[0]), json!(generation))];
            if let Some(rest) = rest {
                writes.extend(
                    CATEGORIES[1..]
                        .iter()
                        .map(|category| (format!("{category}.{kind}"), json!(rest))),
                );
            }
            writes
        })
        .collect()
}

/// The three categories of each type, all `on`.
fn all_writes(types: &[&str], on: bool) -> Vec<(String, Value)> {
    types
        .iter()
        .flat_map(|kind| {
            CATEGORIES
                .iter()
                .map(move |category| (format!("{category}.{kind}"), json!(on)))
        })
        .collect()
}

fn level(option: &'static str, value: &str, types: &[&str]) -> Case {
    personal(option, json!(value), level_writes(types, value))
}

/// Written out from `docs/protocol/notification-settings.md`, so that a slip in the client's lists fails here.
const CALENDAR_APP: &str = "ef56c0de-36fc-4ef8-b417-3d82ba9d073c";
const CALENDAR_INVITE_TYPES: &[&str] = &[
    "privateMeetingCreated",
    "privateMeetingUpdated",
    "privateMeetingCanceled",
    "channelMeetingCreated",
    "channelMeetingUpdated",
    "channelMeetingCanceled",
    "delegateMeetingCreated",
    "delegateMeetingUpdated",
    "delegateMeetingCanceled",
    "privateMeetingForwarded",
    "channelMeetingForwarded",
    "channelMeetingForwardedWithoutOrganizer",
];
const CALENDAR_FORWARD_TYPES: &[&str] = &[
    "privateMeetingForwardedNotification",
    "privateMeetingForwardedNotificationWithAttendee",
    "privateMeetingForwardedNotificationWithTwoAttendee",
    "privateMeetingForwardedNotificationWithAttendeeAndTotal",
];

/// A Calendar option: the generation and toast of each of its types under the Calendar app.
fn calendar(option: &'static str, value: &str, types: &[&str]) -> Case {
    let (generation, toast) = match value {
        "banner" => (true, true),
        "activity" => (true, false),
        _ => (false, false),
    };
    let writes = types
        .iter()
        .flat_map(|kind| {
            [
                (format!("{CALENDAR_APP}.{}.{kind}", CATEGORIES[0]), json!(generation)),
                (format!("{CALENDAR_APP}.{}.{kind}", CATEGORIES[1]), json!(toast)),
            ]
        })
        .collect();
    Case {
        property: "userGraphSettings",
        ..personal(option, json!(value), writes)
    }
}

/// Each server option, set away from its default, section by section; `meeting_cases` ends with the switches that
/// change more than one key.
fn cases() -> Vec<Case> {
    let mut cases = general_cases();
    cases.extend(chat_cases());
    cases.extend(meeting_cases());
    cases
}

/// What the page shows after all the cases: Teams' defaults, with each case's values (the last one wins).
fn expected() -> Value {
    let mut expected = defaults();
    for case in cases() {
        apply(&mut expected, &case);
    }
    expected
}

fn apply(shown: &mut Value, case: &Case) {
    shown[case.field] = case.value.clone();
    for (field, value) in &case.also {
        shown[*field] = value.clone();
    }
}

/// General, Sound, Display and Missed activity emails.
fn general_cases() -> Vec<Case> {
    vec![
        single(
            "missed_activity_emails",
            json!("every_ten_minutes"),
            "emailSettings.EmailNotificationDelay",
            json!("Every10Mins"),
        ),
        single(
            "mute_all",
            json!(true),
            "toastSettings.muteGenericNotifications",
            json!("On"),
        ),
        single(
            "allow_urgent",
            json!(false),
            "toastSettings.allowUrgentNotifications",
            json!("Off"),
        ),
        single(
            "alert_sound",
            json!("ping"),
            "toastSettings.alertSoundType",
            json!("Ping"),
        ),
        single("play_sounds", json!(false), "soundsSettings.alertSound", json!("Off")),
        single(
            "urgent_sound",
            json!("alarm"),
            "toastSettings.alertUrgentSoundType",
            json!("Alarm"),
        ),
        single(
            "urgent_sounds",
            json!(false),
            "toastSettings.PlayNotificationSoundsForUrgentAndPriority",
            json!("Off"),
        ),
        single(
            "call_sounds",
            json!(false),
            "soundsSettings.incomingCallsAndMeetingStartSound",
            json!("Off"),
        ),
        single(
            "busy_sounds",
            json!(false),
            "toastSettings.PlayNotificationSoundsWhenBusyOrInMeetings",
            json!("Off"),
        ),
        single(
            "previews",
            json!(false),
            "toastSettings.ShowPreviewInToasts",
            json!("Off"),
        ),
        // "Show notifications during meetings" off is "mute during meetings" on
        single(
            "during_meetings",
            json!(false),
            "toastSettings.MuteNotificationsDuringMeetings",
            json!("On"),
        ),
    ]
}

/// Chats and channels.
fn chat_cases() -> Vec<Case> {
    vec![
        level("chat_messages", "off", &["Chat"]),
        level(
            "channel_mentions",
            "activity",
            &["Mention_Team", "Visible_ChannelMention_v2"],
        ),
        level("tag_mentions", "off", &["Mention_Tag"]),
        level("everyone_mentions", "activity", &["MentionInChat_Everyone"]),
        level(
            "personal_mentions",
            "activity",
            &["Mention_Person", "MentionInChat_Person_v2"],
        ),
        level("replies", "off", &["Reply", "ReplyToReply"]),
        level("likes", "activity", &["Like", "LikeInChat_v2"]),
        level("channel_posts", "banner", &["Visible_ChannelNewMessage_v2"]),
        // with channel posts in a banner, the replies take the same level
        personal(
            "include_replies",
            json!(true),
            level_writes(&["Visible_ChannelReplyMessage_v2"], "banner"),
        ),
    ]
}

/// Meetings and Calendar, then the @Mentions switch and Meeting start notifications on again, which change more
/// than one key.
fn meeting_cases() -> Vec<Case> {
    let mut mentions_off = all_writes(&MENTION_TYPES, false);
    mentions_off.push(("activityGenerationSettings.Global_Mention".to_owned(), json!(false)));
    vec![
        single(
            "meeting_start",
            json!(false),
            "toastSettings.MeetingWentLiveNotification",
            json!(false),
        ),
        single(
            "meeting_join_bar",
            json!(false),
            "toastSettings.liveMeetingStatusBanner",
            json!(false),
        ),
        single(
            "meet_now_start",
            json!(true),
            "toastSettings.HuddleStartedNotification",
            json!(true),
        ),
        single(
            "accepted_meeting_chat",
            json!("mute"),
            "chatSettings.meetingChatNotificationForAcceptedMeetings",
            json!("MeetingsManuallyUnmuted"),
        ),
        single(
            "tentative_meeting_chat",
            json!("unmute"),
            "chatSettings.meetingChatNotificationForTentativeMeetings",
            json!("MeetingsUserIsInvitedTo"),
        ),
        calendar("calendar_invites", "off", CALENDAR_INVITE_TYPES),
        calendar("calendar_forwards", "banner", CALENDAR_FORWARD_TYPES),
        // the @Mentions switch off turns each mention type off
        Case {
            also: [
                "channel_mentions",
                "tag_mentions",
                "everyone_mentions",
                "personal_mentions",
            ]
            .into_iter()
            .map(|field| (field, json!("off")))
            .collect(),
            ..personal("mentions", json!(false), mentions_off)
        },
        personal(
            "meeting_start",
            json!(true),
            all_writes(&["MeetingWentLiveNotification"], true),
        ),
    ]
}

/// What is wrong with `put`, the PUT of `case`, which changed the leaf paths `changed`.
fn put_faults(case: &Case, put: &Put, changed: &BTreeSet<String>) -> Vec<String> {
    let what = &case.change;
    let mut faults = Vec::new();
    if put.name != case.property {
        faults.push(format!("{what}: PUT {} not {}", put.name, case.property));
    }
    if changed.is_empty() {
        faults.push(format!("{what}: the PUT changed no key"));
    }
    let mut held = BTreeMap::new();
    leaves(&put.object, "", &mut held);
    for (path, value) in &case.writes {
        if held.get(path) != Some(value) {
            faults.push(format!(
                "{what}: the PUT has {path} = {:?}, not {value}",
                held.get(path)
            ));
        }
    }
    let stray: Vec<&String> = changed
        .iter()
        .filter(|path| !case.writes.iter().any(|(written, _)| written == *path))
        .collect();
    if !stray.is_empty() {
        faults.push(format!("{what}: the PUT also changed {stray:?}"));
    }
    faults
}

fn each_option(user: &mut User<'_>, lab: &mut Lab) -> SandboxResult {
    let mut wrong = Vec::new();
    let mut expected = defaults();
    for case in cases() {
        user.change(&case.change)?;
        let what = format!("{}", case.change);
        let (put, changed) = lab.next_put(&what)?;
        note(&format!("{what}: PUT {} changed {changed:?}", put.name));
        wrong.extend(put_faults(&case, &put, &changed));
        apply(&mut expected, &case);
        let state = user.until(&format!("{what} shown"), |state| state["shown"] == expected)?;
        note(&format!("{what}: shown {}", state["shown"][case.field]));
    }
    thread::sleep(SETTLE);
    lab.no_new_put("after the last change")?;
    user.page_shots("changed-light")?;
    ensure(wrong.is_empty(), || wrong.join("; "))
}

/// The values of the first run, read back from the mock by a new app: the expected values, as the first run showed.
fn restart(user: &mut User<'_>, expected: &Value, before: Option<&Value>) -> SandboxResult {
    let before = before.ok_or("the first run gave no values")?;
    let shown = user.page()?;
    note(&format!("after the restart: {shown}"));
    user.shot("restart-light-1")?;
    ensure(&shown == expected, || {
        format!("the restart shows {shown}; expected {expected}")
    })?;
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

/// Sets `option` (also the page's field) to `value` and waits until its PUT went, the page shows it and the banner
/// rules hold it (the engine read it back after the write).
fn set(user: &mut User<'_>, lab: &mut Lab, option: &str, value: &Value) -> SandboxResult {
    let change = json!({"option": option, "value": value});
    user.change(&change)?;
    lab.next_put(&change.to_string())?;
    user.until(&format!("{change} shown"), |state| state["shown"][option] == *value)?;
    user.until(&format!("{change} in the banner rules"), |state| {
        state["rules"][option] == *value
    })?;
    Ok(())
}

/// b posts `text` in the 1:1 chat, and the engine tells the app of the change in that chat.
fn post_from_b(user: &mut User<'_>, lab: &Lab, text: &str) -> SandboxResult {
    let changed = |state: &Value| state["chat_changed"].as_u64().unwrap_or_default();
    let before = changed(&user.state()?);
    ensure(
        lab.mock.post_as(LAB_B, AB_CHAT, &format!("<p>{text}</p>")).is_some(),
        || "the mock refused b's message".to_owned(),
    )?;
    user.until(&format!("{text:?} told to the app"), |state| changed(state) > before)?;
    Ok(())
}

/// b posts `text` in the 1:1 chat; the banner that comes after the app was told of it.
fn banner_of(user: &mut User<'_>, lab: &Lab, text: &str) -> SandboxResult<ui_sandbox::bus::Notification> {
    let shown = user.sandbox.bus().notifications().len();
    post_from_b(user, lab, text)?;
    let banner = ui_sandbox::wait_until(WAIT, || user.sandbox.bus().notifications().get(shown).cloned())
        .ok_or_else(|| format!("no banner for {text:?}"))?;
    note(&format!(
        "{text:?}: banner {:?} / {:?}, expire {}",
        banner.summary, banner.body, banner.expire_timeout
    ));
    Ok(banner)
}

/// b posts `text` in the 1:1 chat; after the app was told of it, no banner comes.
fn no_banner(user: &mut User<'_>, lab: &Lab, text: &str) -> SandboxResult {
    let shown = user.sandbox.bus().notifications().len();
    post_from_b(user, lab, text)?;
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
